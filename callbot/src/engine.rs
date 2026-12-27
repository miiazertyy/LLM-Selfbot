//! Hears the call, asks the model, talks back.
use crate::{acting, audio, brain::{self, Brain, Model, Question}, calls::{self, Answer}, files, own::{self, Made, Own}, people::{self, Look, People}, piper, screen::{self, Eyes, Found, Picture}, settings::{Chatty, SUPER, Settings, Voice, plain}};
use sherpa_onnx::{GenerationConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineTts, OfflineTtsConfig, SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig, VadModelConfig, VoiceActivityDetector};
use std::{
    collections::{HashMap, HashSet, VecDeque}, fs, io::{Read, Write}, path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst}, mpsc::{Receiver, RecvTimeoutError, Sender, channel}},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const EARS_URL: &str = "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/main/";
const EARS_FILES: [&str; 4] = ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"];
const PEOPLE_URL: &str = "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/main/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";
const SUPER_URL: &str = "https://huggingface.co/csukuangfj2/sherpa-onnx-supertonic-3-tts-int8-2026-05-11/resolve/main/";
const SUPER_FILES: [(&str, u32); 7] = [("vector_estimator.int8.onnx", 54), ("text_encoder.int8.onnx", 79), ("vocoder.int8.onnx", 97), ("duration_predictor.int8.onnx", 99), ("unicode_indexer.bin", 99), ("tts.json", 99), ("voice.bin", 100)]; // and how far along each one gets us, in %

include!(concat!(env!("OUT_DIR"), "/speech.rs")); // how French and English words are pronounced, inside the .exe

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State { Off, Loading, On, Error }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab { Call, People, Model, Personality, Voice, Screen, Setup, About }
#[derive(Clone, PartialEq, Debug)]
pub enum Kind { Heard { who: String }, Said { by_you: bool, secs: f32, saw: Option<String> }, Asked, Quiet, Note { go: Option<Tab> } }
#[derive(Clone, Debug)]
pub struct Event { pub id: u64, pub time: String, pub kind: Kind, pub text: String }
#[derive(Clone, PartialEq, Debug)]
pub enum Trial { Trying(Instant), Failed(String) }

/// One line of the first-start list, ticked by itself when it's true.
pub struct Step { pub name: &'static str, pub ok: bool, pub help: String, pub fix: Fix }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fix { None, Open(Tab), TryModel, TurnOn, TestLine }

pub struct Shared {
    pub state: State,
    pub detail: String,
    pub muted: bool,
    pub thinking: bool,
    pub talking: bool,
    pub heard_any: bool,
    pub heard_once: bool, // since the app opened, even if it was turned off since
    pub talked_once: bool,
    pub outputs: Vec<String>, // every speaker on this PC
    pub on_call: Option<String>, // who called, while it's in a call it picked up
    pub rang: Vec<String>, // buttons that showed up when something rang and it didn't know which one picks up
    pub on_since: Instant,
    pub events: VecDeque<Event>,
    pub models: Option<Result<Vec<Model>, String>>,
    pub trials: HashMap<String, Trial>,
    pub downloads: HashMap<String, Result<u32, String>>, // percent, or what went wrong
    pub saying: String, // what it's saying or about to say
    saying_id: u64,
    pub reloading: bool,
    pub reloaded: String, // what the last reload found
    pub screen: Found,
    pub bringing: bool, // looking at a file you opened
    pub brought: Option<Result<String, String>>, // how that went
    pub before: Option<Box<Settings>>, // what you had before you opened someone's setup
    pub preview: Option<Arc<Picture>>, // what it sees right now, only taken while you're looking at the app
    history: VecDeque<String>,
    next_id: u64,
}

struct Line { who: String, text: String, force: bool, react: bool }
enum Eye { Watch(String), Unwatch(String), Snap(Sender<Option<Picture>>), Look, Sound, PickUp { who: String, minutes: u32 }, HangUp }
enum Mouth { Say { text: String, cut: u64, id: u64 }, Preview(Box<Settings>, String), Warm, Rest, Nap }
/// A call it picked up by itself, so it also has to end it.
struct Call { since: Instant, minutes: u32, said_bye: bool, alone: Option<Instant> }

pub struct Engine {
    home: PathBuf,
    settings_path: PathBuf,
    settings: Mutex<Settings>,
    shared: Mutex<Shared>,
    pub brain: Arc<Brain>,
    about: Mutex<String>, // who it is and who it's talking to, when LLM-Selfbot says so
    calmly: AtomicBool, // doesn't say hi when it turns on
    run: AtomicU64, // goes up on every start and stop, so old work gets dropped
    cut: AtomicU64, // goes up on every "shut up"
    level_call: AtomicU32,
    level_bot: AtomicU32,
    last_loud: AtomicU64,
    called_at: AtomicU64,
    spoke_at: AtomicU64,
    peeking: AtomicU64, // last time the window showed the preview
    eyes: Sender<Eye>,
    people: Mutex<People>,
    looks: Mutex<VecDeque<Look>>, // whose ring was lit lately
    rings_work: AtomicBool,
    rings_at: OnceLock<std::thread::Thread>,
    sound_at: AtomicU64, // any sound in the call, not only voices
    pub nap_after: AtomicU64, // ms without a voice before it lets go of the memory it hears and talks with
    inbox: Sender<Line>,
    mouth: Sender<Mouth>,
    wake: OnceLock<Box<dyn Fn() + Send + Sync>>, // asks the window to redraw
}

fn now() -> u64 { static T: OnceLock<Instant> = OnceLock::new(); T.get_or_init(Instant::now).elapsed().as_millis() as u64 + 60_000 }
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn peak(a: &AtomicU32, v: f32) { if v > f32::from_bits(a.load(SeqCst)) { a.store(v.to_bits(), SeqCst) } }

impl Engine {
    pub fn new(home: &Path, settings_path: PathBuf) -> std::io::Result<Arc<Self>> {
        let people = People::load(settings_path.with_file_name("people.json"));
        now();
        let first = !settings_path.exists();
        for (file, bytes) in SPEECH {
            let to = home.join("speech").join(file);
            if fs::metadata(&to).is_ok_and(|m| m.len() == bytes.len() as u64) { continue }
            if let Some(dir) = to.parent() { fs::create_dir_all(dir)? }
            fs::write(to, bytes)?;
        }
        let (inbox, lines) = channel();
        let (mouth, jobs) = channel();
        let (eyes, asks) = channel();
        let mut settings = Settings::load(&settings_path);
        if first && !french_pc() { settings.greeting = "Hi, it's {name}. I can hear the call, talk to me.".into() }
        let me = Arc::new(Self {
            home: home.into(), settings: Mutex::new(settings), settings_path, brain: Arc::new(Brain::new(home)?), about: Mutex::default(), calmly: false.into(),
            shared: Mutex::new(Shared {
                state: State::Off, detail: String::new(), muted: false, thinking: false, talking: false, heard_any: false, heard_once: false, talked_once: false, outputs: vec![], on_call: None, rang: vec![], on_since: Instant::now(),
                events: VecDeque::new(), models: None, trials: HashMap::new(), downloads: HashMap::new(), saying: String::new(), saying_id: 0, reloading: false, reloaded: String::new(), screen: Found::default(), bringing: false, brought: None, before: None, preview: None, history: VecDeque::new(), next_id: 0,
            }),
            run: 0.into(), cut: 0.into(), level_call: 0.into(), level_bot: 0.into(), last_loud: 0.into(), called_at: 0.into(), spoke_at: 0.into(), peeking: 0.into(), eyes, people: Mutex::new(people), looks: Default::default(), rings_work: false.into(), rings_at: OnceLock::new(), sound_at: 0.into(), nap_after: 300_000.into(),
            inbox, mouth, wake: OnceLock::new(),
        });
        let (a, b, c, d) = (me.clone(), me.clone(), me.clone(), me.clone());
        std::thread::spawn(move || d.rings());
        std::thread::spawn(move || a.think(lines));
        std::thread::spawn(move || c.see(asks));
        std::thread::spawn(move || b.talk(jobs));
        Ok(me)
    }

    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) { let _ = self.wake.set(Box::new(f)); }
    fn changed(&self) { if let Some(f) = self.wake.get() { f() } }
    pub fn poke(&self) { self.changed() }
    pub fn shared(&self) -> MutexGuard<'_, Shared> { lock(&self.shared) }
    pub fn settings(&self) -> Settings { lock(&self.settings).clone() }
    /// Loudest moment since the last look: the call, then the bot.
    pub fn levels(&self) -> (f32, f32) { (f32::from_bits(self.level_call.swap(0, SeqCst)), f32::from_bits(self.level_bot.swap(0, SeqCst))) }
    pub fn quiet_for(&self) -> u64 { now().saturating_sub(self.last_loud.load(SeqCst)) }

    pub fn update(self: &Arc<Self>, change: impl FnOnce(&mut Settings)) {
        let (before, after) = {
            let mut s = lock(&self.settings);
            let before = s.clone();
            change(&mut s);
            *s = s.clone().tidy();
            (before, s.clone())
        };
        if before == after { return }
        if let Err(e) = after.save(&self.settings_path) { self.note(format!("Couldn't save your settings: {e}"), None) }
        if (&before.voice, &before.voices) != (&after.voice, &after.voices) && self.shared().state == State::On { let _ = self.mouth.send(Mouth::Warm); } // so its next line doesn't have to wait
        if before.ears != after.ears && matches!(self.shared().state, State::On | State::Loading) { self.stop(); self.start() }
        self.changed();
    }

    fn post(&self, kind: Kind, text: String) {
        {
            let mut s = self.shared();
            if matches!(kind, Kind::Quiet | Kind::Note { .. }) && s.events.back().is_some_and(|e| e.kind == kind && e.text == text) { return }
            s.next_id += 1;
            let id = s.next_id;
            s.events.push_back(Event { id, time: clock(), kind, text });
            if s.events.len() > 500 { s.events.pop_front(); }
        }
        self.changed();
    }
    /// A small line in the middle of the chat.
    pub fn tell(&self, text: impl Into<String>) { self.post(Kind::Quiet, text.into()) }
    fn note(&self, text: String, go: Option<Tab>) { self.post(Kind::Note { go }, text) }
    fn remember(&self, line: String) { let keep = if self.settings().whole_call { 5000 } else { 30 }; let mut s = self.shared(); s.history.push_back(line); while s.history.len() > keep { s.history.pop_front(); } }
    pub fn clear(&self) { let mut s = self.shared(); s.events.clear(); s.history.clear() }

    /// Who it is, in LLM-Selfbot's words.
    pub fn about(&self, text: String) { *lock(&self.about) = text }

    // ---------- on / off ----------
    /// `hello: false`: a call is about to be picked up, and it says hi then.
    pub fn start_for(self: &Arc<Self>, hello: bool) { self.calmly.store(!hello, SeqCst); self.start() }
    pub fn start(self: &Arc<Self>) {
        {
            let mut s = self.shared();
            if matches!(s.state, State::On | State::Loading) { return }
            s.state = State::Loading;
            s.detail = "Loading its ears".into();
        }
        let run = self.run.fetch_add(1, SeqCst) + 1;
        let me = self.clone();
        std::thread::spawn(move || if let Err(e) = me.hear(run) && me.current(run) {
            me.halt(State::Error, e.clone());
            me.note(format!("It can't hear the call: {e}"), Some(Tab::Setup));
        });
        self.changed();
    }
    pub fn stop(&self) { self.halt(State::Off, String::new()) }
    fn halt(&self, state: State, detail: String) {
        self.run.fetch_add(1, SeqCst);
        { let mut s = self.shared(); s.state = state; s.detail = detail; }
        self.hush();
        let _ = self.mouth.send(Mouth::Rest);
        let _ = self.eyes.send(Eye::Look);
        self.changed();
    }
    fn current(&self, run: u64) -> bool { self.run.load(SeqCst) == run }
    pub fn mute(&self, on: bool) { self.shared().muted = on; if on { self.hush() } self.changed() }
    pub fn toggle_mute(&self) { let m = self.shared().muted; self.mute(!m) }
    /// Stops what it's saying or thinking about.
    pub fn hush(&self) { self.cut.fetch_add(1, SeqCst); self.shared().saying.clear() }

    // ---------- first start ----------
    /// Which speakers there are. If the two it uses are gone, picks two that exist.
    pub fn find_devices(&self) {
        let all = audio::outputs();
        let s = self.settings();
        if !(all.contains(&s.ears) && all.contains(&s.mouth)) && let (Some(ears), Some(mouth)) = audio::pick(&all) {
            { let mut s = lock(&self.settings); (s.ears, s.mouth) = (ears.clone(), mouth.clone()); let _ = s.save(&self.settings_path); }
            self.tell(format!("It listens to {ears} and talks into {mouth} now"));
        }
        self.shared().outputs = all;
        self.changed();
    }

    /// What has to work before it can be in a call. Ticks itself off as things start working.
    pub fn steps(&self) -> [Step; 6] {
        let s = self.settings();
        let x = self.shared();
        let app = crate::settings::discord_name(&s.discord);
        let step = |name, ok, help: String, fix| Step { name, ok, help: if ok { String::new() } else { help }, fix: if ok { Fix::None } else { fix } };
        let ai = match &x.models {
            _ if s.latency.contains_key(&s.speed_key(&s.model)) => (true, String::new(), Fix::None),
            None => (false, "Getting your models…".into(), Fix::None),
            Some(Err(e)) => (false, e.clone(), Fix::Open(Tab::Model)),
            Some(Ok(l)) => match (l.iter().find(|m| m.id == s.model), x.trials.get(&s.model)) {
                (_, Some(Trial::Trying(_))) => (false, "Trying it…".into(), Fix::None),
                (_, Some(Trial::Failed(e))) => (false, format!("It didn't answer: {e}"), Fix::Open(Tab::Model)),
                (Some(m), _) => (false, format!("{} hasn't been tried yet.", m.name), Fix::TryModel),
                _ => (false, "Pick the AI that does the thinking.".into(), Fix::Open(Tab::Model)),
            },
        };
        let devices = x.outputs.contains(&s.ears) && x.outputs.contains(&s.mouth);
        let on = x.state == State::On;
        [
            step("The AI is ready", ai.0, ai.1, ai.2),
            step("Audio devices found", devices, audio::NO_CABLES.into(), Fix::Open(Tab::Setup)),
            step("The bot's Discord is open", x.screen.open, format!("Open {app} with the bot's account. It has to be in English."), Fix::Open(Tab::Setup)),
            step("It's in the call", x.screen.in_call, if x.screen.minimised { format!("{app} is minimised. Open its window, it can stay behind others.") } else { format!("Join the call in {app}.") }, Fix::None),
            step("It hears the call", x.heard_once, if on { format!("Say something in the call. In {app}, the output device has to be {}.", s.ears) } else { "Turn it on first.".into() }, if on || x.state == State::Loading { Fix::None } else { Fix::TurnOn }),
            step("It can talk", x.talked_once, format!("In {app}, the input device has to be {}.", audio::discord_side(&s.mouth)), Fix::TestLine),
        ]
    }

    // ---------- ears ----------
    fn load_ears(&self, run: u64) -> Result<OfflineRecognizer, String> {
        let dir = self.home.join("models/parakeet");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for f in EARS_FILES {
            if dir.join(f).exists() { continue }
            fetch(&format!("{EARS_URL}{f}"), &dir.join(f), |p| {
                self.shared().detail = format!("Downloading its ears, first time only ({p}%)");
                self.changed();
                self.current(run)
            })?;
        }
        let at = |f: &str| Some(dir.join(f).to_string_lossy().into_owned());
        let mut c = OfflineRecognizerConfig::default();
        c.model_config.transducer.encoder = at(EARS_FILES[0]);
        c.model_config.transducer.decoder = at(EARS_FILES[1]);
        c.model_config.transducer.joiner = at(EARS_FILES[2]);
        c.model_config.tokens = at(EARS_FILES[3]);
        c.model_config.model_type = Some("nemo_transducer".into());
        c.model_config.num_threads = 4;
        OfflineRecognizer::create(&c).ok_or_else(|| {
            for f in EARS_FILES { let _ = fs::remove_file(dir.join(f)); }
            "its hearing files were damaged, so it removed them. Turn it on again and it'll download fresh ones.".into()
        })
    }

    fn hear(self: &Arc<Self>, run: u64) -> Result<(), String> {
        self.find_devices();
        let mut ears = Some(self.load_ears(run)?);
        let s = self.settings();
        let file = s.voice_of(&s.voice).file;
        if !self.has_voice(&file) {
            self.fetch_voice(&file, |p| {
                self.shared().detail = format!("Downloading its voice, first time only ({p}%)");
                self.changed();
                self.current(run)
            })?;
        }
        if !self.current(run) { return Ok(()) }
        if let Some(e) = &ears { transcribe(e, 16000, &[0.0; 8000]); } // the first one is slow, so get it out of the way
        let _ = self.mouth.send(Mouth::Warm);
        let mut c = VadModelConfig::default();
        c.silero_vad.model = Some(self.home.join("speech/vad.onnx").to_string_lossy().into_owned());
        (c.silero_vad.threshold, c.silero_vad.min_silence_duration, c.silero_vad.min_speech_duration, c.silero_vad.window_size, c.silero_vad.max_speech_duration) = (0.5, 0.25, 0.1, 512, 30.0);
        (c.sample_rate, c.num_threads) = (16000, 1);
        let vad = VoiceActivityDetector::create(&c, 40.0).ok_or("its speech detector didn't load")?;
        let (tx, rx) = channel();
        let broken = Arc::new(AtomicBool::new(false));
        let (_stream, rate) = audio::listen(&self.settings().ears, tx, broken.clone(), |_| {})?;
        {
            let mut s = self.shared();
            if !self.current(run) { return Ok(()) }
            s.state = State::On;
            s.detail.clear();
            s.on_since = Instant::now();
            s.heard_any = false;
        }
        let s = self.settings();
        if !self.calmly.swap(false, SeqCst) { self.say_hi(&s, "You just joined the call.") }
        self.changed();
        let _ = self.eyes.send(Eye::Look);

        let mut knows = None;
        self.load_people(&mut knows);

        // Cuts the call into sentences. Only voices count, so games and music in a stream don't keep it waiting.
        let sec = |n: usize| n as f32 / 16000.0;
        let (mut down, mut wait, mut buf, mut before, mut quiet) = (audio::Down::new(rate), Vec::<f32>::new(), Vec::<f32>::new(), VecDeque::<f32>::new(), 0.0);
        let (mut voice_at, mut told) = (now(), 0);
        while self.current(run) {
            if broken.load(SeqCst) { return Err("its speaker was unplugged or changed. Turn it back on.".into()) }
            if buf.is_empty() && ears.is_some() && now() - voice_at > self.nap_after.load(SeqCst) { // nobody's there: gives back about 1 GB
                (ears, knows) = (None, None);
                let _ = self.mouth.send(Mouth::Nap);
            }
            match rx.recv_timeout(Duration::from_millis(if buf.is_empty() { 1000 } else { 100 })) {
                Ok(x) if buf.is_empty() && x.iter().all(|v| *v == 0.0) => { before.clear(); wait.clear(); continue } // an open but silent call
                Ok(x) => {
                    if audio::rms(&x) > 0.001 {
                        self.sound_at.store(now(), SeqCst);
                        if now() - told > 2000 { told = now(); let _ = self.eyes.send(Eye::Sound); }
                    }
                    down.push(&x, &mut wait)
                }
                Err(RecvTimeoutError::Timeout) => quiet += 0.1,
                Err(RecvTimeoutError::Disconnected) => return Err("its speaker stopped. Turn it back on.".into()),
            }
            let whole = wait.len() / 512 * 512;
            for x in wait[..whole].chunks_exact(512) {
                vad.accept_waveform(x);
                while !vad.is_empty() { vad.pop() } // sentences are cut below, this is only the detector
                if vad.detected() {
                    if buf.is_empty() { buf.extend(before.drain(..)) }
                    (quiet, voice_at) = (0.0, now());
                    peak(&self.level_call, audio::rms(x));
                    if now() - self.last_loud.swap(now(), SeqCst) > 40 { self.changed() }
                    self.look_at_rings();
                } else { quiet += sec(512) }
                if !buf.is_empty() { buf.extend_from_slice(x) } else {
                    before.extend(x);
                    let extra = before.len().saturating_sub(8000);
                    before.drain(..extra);
                }
            }
            wait.drain(..whole);
            if !buf.is_empty() && ears.is_none() { // back from a nap. What's said meanwhile waits in line.
                let _ = self.mouth.send(Mouth::Warm);
                ears = Some(self.load_ears(run)?);
            }
            if !buf.is_empty() && (quiet >= 0.35 || sec(buf.len()) >= 20.0) {
                self.load_people(&mut knows);
                for (who, x) in self.split(std::mem::take(&mut buf), now(), knows.as_ref()) {
                    let Some(ears) = &ears else { break };
                    let text = transcribe(ears, 16000, &x);
                    if plain(&text).len() > 1 && self.current(run) { self.heard(who, text) }
                }
            }
        }
        Ok(())
    }

    pub fn heard(&self, who: Option<String>, text: String) {
        let who = who.unwrap_or_default();
        let busy = { let mut s = self.shared(); (s.heard_any, s.heard_once) = (true, true); s.thinking || !s.saying.is_empty() };
        self.post(Kind::Heard { who: who.clone() }, text.clone());
        if busy && wants_quiet(&text, self.settings().named(&text)) { // no need to ask the model
            self.hush();
            self.remember(format!("{}: {text}\n(You were told to be quiet, so you stopped.)", or_someone(&who)));
            self.post(Kind::Quiet, "Stopped talking".into());
            return
        }
        let _ = self.inbox.send(Line { who, text, force: false, react: false });
    }

    // ---------- people ----------
    pub fn people(&self) -> MutexGuard<'_, People> { lock(&self.people) }
    /// Whose ring is lit right now.
    pub fn talking_now(&self) -> Vec<String> {
        let l = lock(&self.looks).back().filter(|l| now() - l.0 < 500).map(|l| l.1.clone()).unwrap_or_default();
        let p = self.people();
        l.into_iter().map(|w| p.list.iter().find(|x| x.discord == w).map_or(w, |x| x.name())).collect()
    }

    fn load_people(self: &Arc<Self>, to: &mut Option<SpeakerEmbeddingExtractor>) {
        if !self.settings().people { *to = None; return }
        if to.is_some() { return }
        if self.has_voice(people::MODEL) {
            *to = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig { model: Some(self.home.join("models/people.onnx").to_string_lossy().into_owned()), num_threads: 2, ..Default::default() });
        } else if !self.shared().downloads.contains_key(people::MODEL) { self.get_voice(people::MODEL) } // names from the ring already work meanwhile
    }

    fn look_at_rings(&self) { if let Some(t) = self.rings_at.get() { t.unpark() } }
    /// Watches Discord's rings while someone's talking, and sleeps the rest of the time.
    fn rings(&self) {
        let _ = self.rings_at.set(std::thread::current());
        let mut mine = HashMap::<String, i32>::new(); // the bot's own ring lights up when it talks
        loop {
            let (tiles, bot) = { let s = self.shared(); (if s.state == State::On { s.screen.people.clone() } else { vec![] }, s.talking) };
            if tiles.is_empty() || !(bot || self.quiet_for() < 400) || !self.settings().people { std::thread::park(); continue }
            if let Some(mut lit) = screen::talking(&tiles) {
                for w in &lit { let v = mine.entry(w.clone()).or_default(); *v = (*v + if bot { 1 } else { -1 }).clamp(-8, 40) }
                lit.retain(|w| mine.get(w).is_none_or(|v| *v < 6));
                if !lit.is_empty() { self.rings_work.store(true, SeqCst) }
                let mut l = lock(&self.looks);
                l.push_back((now(), lit));
                if l.len() > 200 { l.pop_front(); }
            }
            std::thread::sleep(Duration::from_millis(170));
        }
    }

    /// Puts a name on a phrase. If two people took turns in it, cuts it where the ring changed.
    fn split(&self, x: Vec<f32>, end: u64, knows: Option<&SpeakerEmbeddingExtractor>) -> Vec<(Option<String>, Vec<f32>)> {
        if !self.settings().people { return vec![(None, x)] }
        let from = end.saturating_sub(x.len() as u64 / 16);
        let looks: Vec<Look> = lock(&self.looks).iter().filter(|l| l.0 >= from && l.0 <= end).cloned().collect();
        let turns = people::turns(&looks);
        // everyone's ring stayed dark: that's a stream or a soundboard, not one of them
        if turns.is_empty() && looks.len() >= 4 && self.rings_work.load(SeqCst) { return vec![(None, x)] }
        let mut cuts: Vec<usize> = turns.iter().skip(1).map(|t| quietest(&x, (t.2.saturating_sub(from + 150) * 16) as usize)).collect();
        cuts.push(x.len());
        let (mut out, mut at) = (Vec::new(), 0);
        for (i, to) in cuts.into_iter().enumerate() {
            if to <= at { continue }
            let part = x[at..to].to_vec();
            at = to;
            let voice = voiced(&part);
            let secs = voice.len() as f32 / 16000.0;
            let print = knows.filter(|_| secs >= 0.6).and_then(|k| {
                let st = k.create_stream()?;
                st.accept_waveform(16000, &voice);
                st.input_finished();
                let mut e = k.compute(&st)?;
                people::unit(&mut e);
                Some(e)
            });
            let who = self.people().hear(turns.get(i).map(|t| (t.0.as_str(), t.1)), print.as_deref(), secs);
            out.push((who, part));
        }
        out
    }

    // ---------- brain ----------
    pub fn ask(&self, text: &str) { self.post(Kind::Asked, text.into()); let _ = self.inbox.send(Line { who: "Typed to you".into(), text: text.into(), force: true, react: false }); }
    pub fn answer(&self, who: &str, text: &str) { let _ = self.inbox.send(Line { who: who.into(), text: text.into(), force: true, react: false }); }

    fn think(&self, lines: Receiver<Line>) {
        while let Ok(first) = lines.recv() {
            let s = self.settings();
            if first.react { if self.quiet_for() > 3000 { self.react(&s) } continue }
            let mut batch = vec![first];
            let t = Instant::now();
            // Called by name: answer now. Otherwise let people finish first.
            while batch.last().is_some_and(|l| !l.force && !s.named(&l.text)) && t.elapsed() < Duration::from_secs(5) {
                match lines.recv_timeout(Duration::from_millis(200)) {
                    Ok(l) => batch.push(l),
                    Err(_) if self.quiet_for() > 1600 => break,
                    Err(_) => {}
                }
            }
            batch.extend(lines.try_iter());
            batch.retain(|l| !l.react);
            let text = batch.iter().map(|l| format!("{}: {}", or_someone(&l.who), l.text)).collect::<Vec<_>>().join("\n");
            let force = batch.iter().any(|l| l.force);
            if batch.iter().any(|l| s.named(&l.text)) { self.called_at.store(now(), SeqCst) }
            let ignore = { let sh = self.shared(); sh.muted || sh.state != State::On }
                || (s.chatty == Chatty::Named && now() - self.called_at.load(SeqCst) > 25_000);
            if ignore && !force { self.remember(text); continue }
            self.reply(&s, text, force);
        }
    }

    fn reply(&self, s: &Settings, text: String, force: bool) {
        let mut past = self.shared().history.iter().cloned().collect::<Vec<_>>().join("\n");
        if let Some((i, _)) = past.char_indices().rev().nth(if s.whole_call { 60_000 } else { 6000 }) { past = past[i..].into() }
        let how = if force { "Reply to this one, never PASS." } else { match s.chatty {
            Chatty::Named => "They are talking to you, or following up on what you said. Reply, unless it clearly isn't for you, then PASS.",
            Chatty::Normal => "If they are talking among themselves and you have nothing useful or funny to add, reply exactly PASS.",
            Chatty::Lots => "Join in often. PASS only for noise.",
        } };
        let saying = self.shared().saying.clone();
        let still = if saying.is_empty() { String::new() } else { format!("\n\nYou are still talking, saying this out loud: “{saying}”") };
        let msg = format!("{how}\n\nEarlier in the call:\n{}\n\nJust said:\n{text}{still}\n\nYour reply{}:",
            if past.is_empty() { "(nothing yet)" } else { &past }, if force { "" } else if saying.is_empty() { ", or PASS" } else { ", or PASS, or STOP" });
        self.remember(text);
        let (cut, run) = (self.cut.load(SeqCst), self.run.load(SeqCst));
        self.shared().thinking = true;
        self.changed();
        let (msg, picture, saw) = self.with_picture(s, msg);
        let answer = self.brain.ask(Question { model: s.model.clone(), effort: s.effort_of(&s.model), about: self.who_it_is(s), text: msg, picture }, 40, &|| self.cut.load(SeqCst) != cut);
        self.shared().thinking = false;
        self.changed();
        if self.cut.load(SeqCst) != cut || (!force && (!self.current(run) || self.shared().muted)) { return }
        match answer {
            Err(e) => self.note(format!("{} didn't answer: {e}", s.model.rsplit('/').next().unwrap_or(&s.model)), Some(Tab::Model)),
            Ok((a, secs)) => {
                let (stop, a) = brain::split_stop(&a);
                let busy = !self.shared().saying.is_empty();
                if stop { self.hush() }
                if a.is_empty() || brain::is_pass(a) { self.post(Kind::Quiet, if stop && busy { "Stopped talking" } else if busy { "Nothing to add" } else { "Kept quiet" }.into()); return }
                self.learn_speed(s, secs);
                self.called_at.store(now(), SeqCst); // keeps the back-and-forth going in "when called" mode
                self.speak(a.strip_suffix("PASS").unwrap_or(a).trim().into(), false, secs, saw);
            }
        }
    }

    fn who_it_is(&self, s: &Settings) -> String {
        let model = match &self.shared().models { Some(Ok(l)) => l.iter().find(|m| m.id == s.model).map(|m| m.name.clone()), _ => None }.unwrap_or_else(|| s.model.clone());
        let theirs = lock(&self.about).clone();
        format!("Your name is {}. {}{}{}\nThe model running you is {model}: say so if someone seriously asks.\n", s.name, theirs, if theirs.is_empty() { "" } else { "\n" }, s.persona)
    }

    /// Adds what's being shared in the call, if this model can see.
    fn with_picture(&self, s: &Settings, msg: String) -> (String, Option<Arc<Vec<u8>>>, Option<String>) {
        if !s.look || !self.sees(&s.model) || !self.shared().screen.streams.iter().any(|x| x.watched) { return (msg, None, None) }
        let (tx, rx) = channel();
        let _ = self.eyes.send(Eye::Snap(tx));
        let Ok(Some(p)) = rx.recv_timeout(Duration::from_millis(1500)) else { return (msg, None, None) };
        (format!("The picture is what {} is sharing in the call right now.\n{msg}", p.who), Some(Arc::new(p.jpeg)), Some(p.who))
    }
    pub fn sees(&self, model: &str) -> bool { matches!(&self.shared().models, Some(Ok(l)) if l.iter().any(|m| m.id == model && m.sees)) }

    /// Nobody's talking: says something about the stream, if it's worth it.
    fn react(&self, s: &Settings) {
        let past = self.shared().history.iter().rev().take(8).rev().cloned().collect::<Vec<_>>().join("\n");
        let msg = format!("Nobody is talking right now, you're just watching along. If something funny, impressive or surprising is on the screen, say one short line about it, in the language of the call. If not, or if you'd repeat yourself, reply exactly PASS.\n\nEarlier in the call:\n{}\n\nYour line, or PASS:", if past.is_empty() { "(nothing yet)" } else { &past });
        let cut = self.cut.load(SeqCst);
        let (msg, picture, saw) = self.with_picture(s, msg);
        if picture.is_none() { return }
        let stop = || self.cut.load(SeqCst) != cut || self.quiet_for() < 400; // someone started talking: they go first
        if let Ok((a, secs)) = self.brain.ask(Question { model: s.model.clone(), effort: s.effort_of(&s.model), about: self.who_it_is(s), text: msg, picture }, 30, &stop) && let (_, a) = brain::split_stop(&a) && !a.is_empty() && !brain::is_pass(a) && !stop() && !self.shared().muted { self.speak(a.into(), false, secs, saw) }
    }

    fn learn_speed(&self, asked: &Settings, secs: f32) {
        let mut s = lock(&self.settings);
        let key = asked.speed_key(&asked.model);
        let avg = s.latency.get(&key).map_or(secs, |old| 0.7 * old + 0.3 * secs);
        s.latency.insert(key, (avg * 10.0).round() / 10.0);
        let _ = s.save(&self.settings_path);
    }

    /// Gets the list of models. `fresh` also picks up ones you just added.
    pub fn load_models(self: &Arc<Self>, fresh: bool) {
        { let mut s = self.shared(); if s.reloading { return } s.reloading = true; s.reloaded.clear(); if fresh { s.trials.retain(|_, t| matches!(t, Trial::Trying(_))) } }
        self.changed();
        let me = self.clone();
        std::thread::spawn(move || {
            if fresh { me.brain.restart() }
            let new = me.brain.models();
            {
                let mut s = me.shared();
                s.reloading = false;
                match (&new, &s.models) {
                    (Ok(n), Some(Ok(old))) => {
                        let added = n.iter().filter(|m| !old.iter().any(|o| o.id == m.id)).count();
                        s.reloaded = if added > 0 { format!("{} models, {added} new", n.len()) } else { format!("{} models, nothing new", n.len()) };
                        s.models = Some(new);
                    }
                    (Err(e), Some(Ok(_))) => s.reloaded = format!("Couldn't reload: {e}"), // keeps the list it had
                    _ => s.models = Some(new),
                }
            }
            me.changed();
            if me.brain.hosted() && me.settings().model.starts_with(brain::HOST) { me.brain.restart() } // OpenCode was only needed for its list
            else if !fresh { me.brain.forget() }
        });
    }

    /// Tries a model first, and only switches to it if it answers.
    pub fn try_model(self: &Arc<Self>, id: String) {
        self.shared().trials.insert(id.clone(), Trial::Trying(Instant::now()));
        let me = self.clone();
        std::thread::spawn(move || {
            let mut s = me.settings();
            s.model = id.clone();
            let q = Question { model: id.clone(), effort: s.effort_of(&id), text: "Someone in the call says hi to you. Reply with one short sentence.".into(), ..Default::default() };
            match me.brain.ask(q, 60, &|| false) {
                Ok((_, secs)) => { me.shared().trials.clear(); me.learn_speed(&s, secs); me.update(|s| s.model = id) }
                Err(e) => { let mut s = me.shared(); s.trials.retain(|_, t| matches!(t, Trial::Trying(_))); s.trials.insert(id, Trial::Failed(e)); }
            }
            me.changed();
        });
    }

    // ---------- eyes ----------
    pub fn watch(&self, who: &str, on: bool) { let _ = self.eyes.send(if on { Eye::Watch(who.into()) } else { Eye::Unwatch(who.into()) }); }
    /// The window is showing what it sees, so keep that fresh.
    pub fn peek(&self) { if now() - self.peeking.swap(now(), SeqCst) > 4000 { let _ = self.eyes.send(Eye::Look); } }

    fn see(&self, asks: Receiver<Eye>) {
        let Ok(eyes) = Eyes::new() else { return };
        let (mut skip, mut was, mut next) = (HashSet::<String>::new(), None::<String>, None::<Instant>);
        let (mut reacted, mut last): (u64, Vec<u8>) = (0, Vec::new());
        let (mut call, mut buttons, mut let_ring) = (None::<Call>, None::<HashSet<String>>, None::<(String, Instant)>);
        loop {
            // with nothing to watch it sleeps until it's asked something, or a sound comes in
            let ask = match next { Some(t) => asks.recv_timeout(t.saturating_duration_since(Instant::now())), None => asks.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            let s = self.settings();
            let app = s.discord.as_str();
            let (on, muted, in_call) = { let x = self.shared(); (x.state == State::On, x.muted, x.screen.in_call) };
            let answers = s.calls.answer != Answer::Nobody;
            match ask {
                Ok(Eye::Snap(tx)) => { // the layout may have moved since the last look
                    let f = eyes.look(app);
                    let _ = tx.send(f.streams.iter().find(|x| x.watched).and_then(screen::picture));
                    continue
                }
                Ok(Eye::Watch(who)) => { skip.remove(&who); eyes.watch(app, &who, true); std::thread::sleep(Duration::from_millis(1500)) }
                Ok(Eye::Unwatch(who)) => { eyes.watch(app, &who, false); skip.insert(who); std::thread::sleep(Duration::from_millis(700)) }
                Ok(Eye::PickUp { who, minutes }) => {
                    let before: HashSet<String> = buttons.take().unwrap_or_default();
                    let t = Instant::now();
                    let ok = loop { if eyes.pick_up(app) { break true } if t.elapsed() > Duration::from_secs(5) { break false } std::thread::sleep(Duration::from_millis(400)) };
                    if ok { call = Some(self.picked_up(&s, who, minutes)) } else {
                        let new: Vec<String> = call_words(eyes.names(app)).filter(|n| !before.contains(n)).collect();
                        self.shared().rang = new;
                        self.note(format!("{who} is calling, but it couldn't find the button to pick up in {}. Is its window open?", crate::settings::discord_name(app)), Some(Tab::Setup));
                    }
                }
                Ok(Eye::HangUp) => { if eyes.hang_up(app) { self.tell("Hung up") } }
                Ok(Eye::Sound) if on && answers && !in_call && call.is_none() => call = self.ringing(&eyes, &s, buttons.get_or_insert_default(), &mut let_ring),
                Ok(Eye::Sound) => { // wakes it up if it was looking less often
                    let t = Instant::now();
                    if next.is_some_and(|n| n > t + Duration::from_secs(5)) { next = Some(t + Duration::from_secs(1)) }
                    continue
                }
                Ok(Eye::Look) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let peeking = now() - self.peeking.load(SeqCst) < 4000;
            if !(peeking || on && (s.look || s.people || answers)) {
                { let mut x = self.shared(); (x.screen, x.preview) = (Found::default(), None); }
                (next, call, buttons) = (None, None, None);
                continue
            }
            if on && answers && buttons.is_none() { buttons = Some(call_words(eyes.names(app)).collect()) }
            let mut f = eyes.look(app);
            if !s.look { f.streams.clear() }
            let mut watching = f.streams.iter().find(|x| x.watched).cloned();
            if watching.is_none() {
                skip.retain(|w| f.streams.iter().any(|x| x.who == *w)); // that stream ended, so a new one counts again
                if let Some(w) = was.take() && f.streams.iter().any(|x| x.who == w) { skip.insert(w); } // closed by hand in Discord: leave it closed
                if on && s.open_streams && let Some(x) = f.streams.iter().find(|x| !skip.contains(&x.who)) && eyes.watch(app, &x.who, true) {
                    std::thread::sleep(Duration::from_millis(1800));
                    f = eyes.look(app);
                    watching = f.streams.iter().find(|x| x.watched).cloned();
                }
            }
            was = watching.as_ref().map(|x| x.who.clone());
            let calm = on && s.react && !muted && self.quiet_for() > 4000 && now() - self.spoke_at.load(SeqCst) > 40_000 && now() - reacted > 45_000;
            let shot = if peeking || (calm && self.sees(&s.model)) { watching.as_ref().and_then(screen::picture) } else { None };
            if calm && let Some(p) = &shot && changed_a_lot(&last, &p.rgba) {
                (reacted, last) = (now(), p.rgba.clone());
                let _ = self.inbox.send(Line { who: String::new(), text: String::new(), force: false, react: true });
            }
            if let Some(c) = &mut call && self.should_hang_up(c, &f) {
                if f.in_call { eyes.hang_up(app); f.in_call = false }
                call = None;
                self.shared().on_call = None;
            }
            { let mut x = self.shared(); x.screen = f; x.preview = if peeking { shot.map(Arc::new) } else { None }; }
            self.changed();
            let asleep = call.is_none() && !(s.react && watching.is_some()) && now() - self.sound_at.load(SeqCst) > 60_000;
            next = Some(Instant::now() + Duration::from_millis(if peeking { 2500 } else if asleep { 30_000 } else { 5000 }));
        }
    }

    // ---------- calls ----------
    /// Something rang. If it's a call it may take, lets it ring a little and picks up.
    fn ringing(&self, eyes: &Eyes, s: &Settings, buttons: &mut HashSet<String>, let_ring: &mut Option<(String, Instant)>) -> Option<Call> {
        let app = s.discord.as_str();
        let Some(words) = eyes.ringing(app) else {
            let new: Vec<String> = call_words(eyes.names(app)).filter(|n| !buttons.contains(n)).collect();
            if !new.is_empty() { buttons.extend(new.iter().cloned()); self.shared().rang = new; self.changed() }
            return None
        };
        let known = { let p = self.people(); words.iter().find(|w| p.list.iter().any(|x| x.heard > 0 && x.discord.eq_ignore_ascii_case(w))).cloned() };
        let who = known.clone().or_else(|| words.first().cloned()).unwrap_or_else(|| "Someone".into());
        let file = self.settings_path.with_file_name("calls-today.txt");
        let (day, hour) = today();
        if let Some(why) = s.calls.refuse(known.is_some(), calls::today(&file, &day), hour) {
            if let_ring.as_ref().is_none_or(|(w, t)| *w != who || t.elapsed() > Duration::from_secs(60)) { self.tell(format!("{who} is calling. It lets it ring: {why}.")) }
            *let_ring = Some((who, Instant::now()));
            return None
        }
        let chance = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.5, |d| d.subsec_micros() as f32 / 1e6);
        std::thread::sleep(Duration::from_secs_f32(s.calls.ring_for(chance)));
        if !eyes.pick_up(app) { self.tell(format!("{who} stopped calling")); return None }
        calls::count(&file, &day);
        Some(self.picked_up(s, who, s.calls.max_minutes))
    }
    fn picked_up(&self, s: &Settings, who: String, minutes: u32) -> Call {
        self.tell(format!("Picked up, {who} is calling"));
        std::thread::sleep(Duration::from_millis(1500));
        self.say_hi(s, &format!("{who} is calling you, and you just picked up."));
        self.shared().on_call = Some(who);
        Call { since: Instant::now(), minutes, said_bye: false, alone: None }
    }
    /// With no greeting of its own, the model finds one.
    fn say_hi(&self, s: &Settings, why: &str) {
        if !s.greet || self.shared().muted { return }
        if s.greeting.trim().is_empty() { self.answer("Note to you", &format!("{why} Say hello the way you would, in a few words.")) } else { self.speak(s.greeting.replace("{name}", &s.name), false, 0.0, None) }
    }
    /// LLM-Selfbot knows who's calling, and decided to take it.
    pub fn pick_up(&self, who: &str, minutes: u32) { let _ = self.eyes.send(Eye::PickUp { who: who.into(), minutes: minutes.clamp(1, 600) }); }
    pub fn hang_up(&self) { let _ = self.eyes.send(Eye::HangUp); }

    /// Too long, or everyone left. Says goodbye first when time is nearly up.
    fn should_hang_up(&self, c: &mut Call, f: &Found) -> bool {
        let minutes = c.minutes;
        let (left, age) = ((minutes as f32 * 60.0) - c.since.elapsed().as_secs_f32(), c.since.elapsed());
        if age < Duration::from_secs(8) || f.minimised { return left <= 0.0 }
        if !f.in_call { self.tell("The call ended"); return true }
        if left <= 0.0 { self.tell(format!("Hung up after {minutes} minutes")); return true }
        if left < 22.0 && !c.said_bye { c.said_bye = true; self.answer("Note to you", "This call has to end in 20 seconds. Say goodbye in one short sentence.") }
        if f.streams.is_empty() && f.people.len() == 1 { c.alone.get_or_insert_with(Instant::now); } else { c.alone = None }
        let left_alone = c.alone.is_some_and(|t| t.elapsed() > Duration::from_secs(20));
        if left_alone { self.tell("Everyone left, so it hung up") }
        left_alone
    }

    // ---------- voice ----------
    /// `text` can have [shout], [whisper] and so on in it. The chat only shows the words.
    fn speak(&self, text: String, by_you: bool, secs: f32, saw: Option<String>) {
        let text = if by_you { text } else { self.settings().bleep(&text) };
        let (bits, volume) = acting::read(&text);
        if volume != 0 { // someone asked it to be louder or quieter from now on
            let v = { let mut s = lock(&self.settings); s.volume = (s.volume as i32 + 15 * volume.signum()).clamp(5, 100) as u32; let _ = s.save(&self.settings_path); s.volume };
            self.post(Kind::Quiet, format!("Its volume is {v} now"));
        }
        self.remember(format!("You: {text}"));
        self.spoke_at.store(now(), SeqCst);
        if bits.is_empty() { return }
        let words = acting::words(&text);
        let id = { let mut s = self.shared(); s.saying = words.clone(); s.saying_id += 1; s.saying_id };
        self.post(Kind::Said { by_you, secs, saw }, words);
        let _ = self.mouth.send(Mouth::Say { text, cut: self.cut.load(SeqCst), id });
    }
    pub fn say(&self, text: &str) { let t = text.trim(); if !t.is_empty() { self.speak(t.chars().take(600).collect(), true, 0.0, None) } }
    /// Lets you hear a voice, with settings that don't have to be saved yet.
    pub fn preview(&self, s: Settings, id: &str) { let _ = self.mouth.send(Mouth::Preview(Box::new(s), id.into())); }
    pub fn has_voice(&self, file: &str) -> bool { if file == people::MODEL { return self.home.join("models/people.onnx").exists() } self.home.join("voices").join(file).join(if file == SUPER { "voice.bin" } else { "voice.json" }).exists() }

    pub fn get_voice(self: &Arc<Self>, file: &str) {
        self.shared().downloads.insert(file.into(), Ok(0));
        let (me, file) = (self.clone(), file.to_string());
        std::thread::spawn(move || {
            let done = me.fetch_voice(&file, |p| { me.shared().downloads.insert(file.clone(), Ok(p)); me.changed(); true });
            { let mut s = me.shared(); match done { Ok(_) => { s.downloads.remove(&file); } Err(e) => { s.downloads.insert(file, Err(e)); } } }
            me.changed();
        });
    }

    fn fetch_voice(&self, file: &str, progress: impl Fn(u32) -> bool) -> Result<(), String> {
        if file == people::MODEL { return fetch(PEOPLE_URL, &self.home.join("models/people.onnx"), progress) }
        let dir = self.home.join("voices").join(file);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if file == SUPER {
            let mut from = 0;
            for (f, to) in SUPER_FILES { fetch(&format!("{SUPER_URL}{f}"), &dir.join(f), |p| progress(from + (to - from) * p / 100))?; from = to }
            return Ok(())
        }
        let from = piper::url(file).ok_or("there's no voice like that")?;
        fetch(&format!("{from}.onnx.json"), &dir.join("raw.json"), |_| true)?;
        fetch(&format!("{from}.onnx"), &dir.join("raw.onnx"), progress)?;
        piper::settle(&dir)
    }

    // ---------- your own voices and files ----------
    /// Opens the files you dropped on the window, or asks for one. A Piper voice is two files, so its .json doesn't count.
    pub fn open_files(self: &Arc<Self>, dropped: Vec<PathBuf>) {
        let me = self.clone();
        std::thread::spawn(move || {
            let list = if dropped.is_empty() { files::open().into_iter().collect() } else { dropped };
            let twin = |p: &Path| list.iter().any(|q| q != p && p.with_extension("") == *q);
            for p in list.iter().filter(|p| !twin(p)) {
                me.shared().bringing = true;
                me.changed();
                let done = me.bring(p);
                { let mut s = me.shared(); (s.bringing, s.brought) = (false, Some(done)); }
                me.changed();
            }
        });
    }
    /// Asks where, then writes it there.
    pub fn save_file(self: &Arc<Self>, name: &str, text: Result<String, String>) {
        let (me, name) = (self.clone(), name.to_string());
        std::thread::spawn(move || {
            let done = match text { Err(e) => Err(e), Ok(t) => match files::save(&name) { None => return, Some(p) => fs::write(&p, t).map(|_| format!("Saved as {}", p.file_name().unwrap_or_default().to_string_lossy())).map_err(|e| format!("Couldn't save it: {e}")) } };
            me.shared().brought = Some(done);
            me.changed();
        });
    }
    /// Reads one file: a Piper voice, a Supertonic one, a way to act, or a whole setup.
    pub fn bring(self: &Arc<Self>, path: &Path) -> Result<String, String> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let stem = name.split('.').next().unwrap_or("voice").to_string();
        let is = |e: &str| name.to_lowercase().ends_with(e);
        if is(".onnx") || is(".onnx.json") {
            let o = self.bring_piper(&if is(".json") { path.with_extension("") } else { path.into() }, &stem)?;
            let done = format!("{} is here, and it's the voice now", o.name);
            self.update(|s| { s.voice = o.id.clone(); s.voices.push(o) });
            return Ok(done)
        }
        if fs::metadata(path).map_err(|e| e.to_string())?.len() > 30_000_000 { return Err("That file is too big to be one of these".into()) }
        let text = fs::read_to_string(path).map_err(|_| "That file isn't one the app can read")?;
        let mut done = Err(String::new());
        let before = self.settings();
        self.update(|s| done = own::unpack(&text, &stem, s, &self.home));
        if done.is_ok() { self.shared().before = Some(Box::new(before)) }
        done
    }
    /// Back to how it was before the last file. The voices that came with it stay in the list.
    pub fn put_back(self: &Arc<Self>) {
        let Some(old) = self.shared().before.take() else { return };
        self.update(|s| { let voices = std::mem::take(&mut s.voices); *s = Settings { ears: s.ears.clone(), mouth: s.mouth.clone(), model: s.model.clone(), latency: s.latency.clone(), voices, ..*old } });
    }
    fn bring_piper(&self, from: &Path, stem: &str) -> Result<Own, String> {
        let about = [from.with_extension("onnx.json"), from.with_extension("json")].into_iter().find_map(|p| fs::read_to_string(p).ok()).ok_or("A Piper voice is two files. Put its .onnx.json next to the .onnx")?;
        if !from.exists() { return Err("A Piper voice is two files. Put its .onnx next to the .onnx.json".into()) }
        let f = piper::Facts::read(&about, stem)?;
        let o = Own { id: own::new_id(&f.name, &self.settings().voices), name: f.name, about: f.about, kind: Made::Piper { french: f.french, speaker: 0, speakers: f.speakers } };
        let dir = self.home.join("voices").join(&o.id);
        let put = || -> Result<(), String> {
            fs::create_dir_all(&dir).and_then(|_| fs::copy(from, dir.join("raw.onnx"))).and_then(|_| fs::write(dir.join("raw.json"), &about)).map_err(|e| e.to_string())?;
            piper::settle(&dir)?;
            // A file that only looks like a voice can take the whole program down with it, so another one tries it first.
            let me = std::env::current_exe().map_err(|e| e.to_string())?;
            let mut child = std::process::Command::new(me).arg("--try-voice").arg(&dir).arg(self.home.join("speech")).spawn().map_err(|e| e.to_string())?;
            let t = Instant::now();
            let ok = loop {
                if let Some(s) = child.try_wait().map_err(|e| e.to_string())? { break s.success() }
                if t.elapsed() > Duration::from_secs(60) { let _ = (child.kill(), child.wait()); break false }
                std::thread::sleep(Duration::from_millis(50));
            };
            if ok { Ok(()) } else { Err("That voice doesn't work here. It has to be a Piper voice.".into()) }
        };
        if let Err(e) = put() { drop_files(&dir); return Err(e) }
        Ok(o)
    }
    /// Takes away one of your voices, and its files.
    pub fn forget_voice(self: &Arc<Self>, id: &str) {
        let s = self.settings();
        let Some(o) = s.voices.iter().find(|o| o.id == id && o.sane()) else { return };
        self.update(|s| { s.voices.retain(|v| v.id != id); s.tune.remove(id); });
        match o.kind { Made::Style => { let _ = fs::remove_file(own::mine(&self.home).join(format!("{id}.json"))); } Made::Piper { .. } => drop_files(&self.home.join("voices").join(id)), _ => {} }
    }
    pub fn voice_file(&self, id: &str) -> Result<String, String> {
        let v = self.settings().every_voice().into_iter().find(|v| v.id == id && v.file == SUPER).ok_or("Only natural voices can be saved as a file")?;
        let own = self.settings().voices.into_iter().find(|o| o.id == id).unwrap_or(Own { id: id.into(), name: v.name.into(), about: v.about.into(), kind: Made::Mix { a: v.speaker, b: v.speaker, share: 0.0 } });
        own::pack_voice(&own, &self.home)
    }
    pub fn setup_file(&self) -> String { own::pack_setup(&self.settings(), &self.home) }

    fn load_voice(&self, file: &str, own: &[Own]) -> Result<OfflineTts, String> {
        if !self.has_voice(file) { return Err("that voice isn't downloaded yet".into()) }
        let at = |p: PathBuf| Some(p.to_string_lossy().into_owned());
        let voices = self.home.join("voices");
        let mut c = OfflineTtsConfig::default();
        if file == SUPER {
            let mut style = "voice.bin";
            if own.iter().any(Own::natural) { // the app's ten and yours, in a file next to it
                let all = fs::read(voices.join(SUPER).join(style)).ok().and_then(|b| own::with_mine(&b, own, &own::mine(&self.home))).ok_or("the natural voices' files look damaged")?;
                style = "mine.bin";
                fs::write(voices.join(SUPER).join(style), all).map_err(|e| e.to_string())?;
            }
            let f = |n: &str| at(voices.join(SUPER).join(n));
            let m = &mut c.model.supertonic;
            (m.duration_predictor, m.text_encoder, m.vector_estimator, m.vocoder) = (f("duration_predictor.int8.onnx"), f("text_encoder.int8.onnx"), f("vector_estimator.int8.onnx"), f("vocoder.int8.onnx"));
            (m.tts_json, m.unicode_indexer, m.voice_style) = (f("tts.json"), f("unicode_indexer.bin"), f(style));
            c.model.num_threads = 4;
            return OfflineTts::create(&c).ok_or_else(|| "that voice's files look damaged".into())
        }
        piper_voice(&voices.join(file), &self.home.join("speech")).ok_or_else(|| "that voice's files look damaged".into())
    }

    fn talk(&self, jobs: Receiver<Mouth>) {
        let mut loaded: Option<(String, OfflineTts)> = None;
        while let Ok(job) = jobs.recv() {
            let here = matches!(job, Mouth::Preview(..));
            let done = match job {
                Mouth::Rest => { if self.shared().state != State::On { loaded = None } Ok(()) }
                Mouth::Nap => { loaded = None; Ok(()) }
                Mouth::Warm => { let s = self.settings(); self.voice_for(&mut loaded, &s, &s.voice_of(&s.voice)).map(|_| ()) }
                Mouth::Preview(s, id) => {
                    let line = if s.voice_of(&id).lang != "English" { "Salut ! Si tu m'entends, c'est que ça marche." } else { "Hey! If you can hear me, it works." };
                    self.utter(&mut loaded, &s, &id, line, None)
                }
                Mouth::Say { text, cut, id } => {
                    let r = if self.cut.load(SeqCst) == cut { let s = self.settings(); self.utter(&mut loaded, &s, &s.voice, &text, Some(cut)) } else { Ok(()) };
                    let mut s = self.shared();
                    if s.saying_id == id { s.saying.clear() }
                    r
                }
            };
            self.shared().talking = false;
            self.changed();
            if let Err(e) = done { self.note(format!("Its voice didn't work: {e}"), Some(if here || e.contains("voice") { Tab::Voice } else { Tab::Setup })) }
        }
    }

    fn voice_for<'a>(&self, loaded: &'a mut Option<(String, OfflineTts)>, s: &Settings, v: &Voice) -> Result<&'a OfflineTts, String> {
        // yours are loaded together with the app's natural ones, so a changed mix means loading them again
        let mut key = v.file.to_string();
        if v.file == SUPER { for o in s.voices.iter().filter(|o| o.natural()) { key += &format!("|{} {:?}", o.id, o.kind) } }
        if loaded.as_ref().is_none_or(|l| l.0 != key) { *loaded = None; *loaded = Some((key, self.load_voice(&v.file, &s.voices)?)) }
        loaded.as_ref().map(|l| &l.1).ok_or_else(|| "no voice".into())
    }

    /// `cut: None` is a preview: only in your own headphones.
    fn utter(&self, loaded: &mut Option<(String, OfflineTts)>, s: &Settings, id: &str, text: &str, cut: Option<u64>) -> Result<(), String> {
        let (v, tune) = (s.voice_of(id), s.tune_of(id));
        let tts = self.voice_for(loaded, s, &v)?;
        let text = text.replace('\0', "");
        let french = is_french(&acting::words(&text));
        let parts: Vec<(String, acting::Mood, GenerationConfig)> = acting::read(&text).0.into_iter().flat_map(|b| {
            let (line, c) = lines_for(&v, &s.say_it(&b.text), s.speed * b.speed / acting::ratio(tune.pitch), french);
            pieces(&line).into_iter().map(move |t| (t, b.mood, c.clone())).collect::<Vec<_>>()
        }).collect();
        let make = |(t, mood, c): &(String, acting::Mood, GenerationConfig)| tts.generate_with_config(t, c, None::<fn(&[f32], f32) -> bool>).map(|x| {
            let (rate, k) = (x.sample_rate() as u32, acting::gain(*mood));
            (acting::dress(acting::act(x.samples().to_vec(), rate, *mood), rate, tune.pitch, tune.fx).into_iter().map(|v| v * k).collect::<Vec<f32>>(), rate)
        });
        let stopped = || cut.is_some_and(|c| self.cut.load(SeqCst) != c);
        let mut parts = parts.into_iter();
        let sound = parts.next().and_then(|t| make(&t)).ok_or("it couldn't say that")?;
        if cut.is_some() { // don't talk over people, but don't wait forever either
            let t = Instant::now();
            while self.quiet_for() < 350 && t.elapsed() < Duration::from_millis(2500) && !stopped() { std::thread::sleep(Duration::from_millis(30)) }
        }
        if stopped() { return Ok(()) }
        let bot = Arc::new(AtomicU32::new(0));
        let lv = bot.clone();
        let p = audio::Player::start(&sound.0, sound.1, cut.map(|_| s.mouth.as_str()), if cut.is_some() { s.gain() } else { 0.6 }, move |v| peak(&lv, v))?;
        if cut.is_some() { { let mut s = self.shared(); (s.talking, s.talked_once) = (true, true) } self.look_at_rings(); self.changed() }
        // It starts talking after the first sentence and makes the next ones meanwhile.
        std::thread::scope(|scope| {
            let (tx, rx) = channel();
            scope.spawn(move || for t in parts { if stopped() { return } if let Some(x) = make(&t) && tx.send(x).is_err() { return } });
            let mut coming = true;
            while (coming || !p.done()) && !stopped() {
                if p.broken() { return Err("the speaker it talks into was unplugged or changed".into()) }
                std::thread::sleep(Duration::from_millis(25));
                match rx.try_recv() { Ok((x, rate)) => p.add(&x, rate), Err(e) => coming = e == std::sync::mpsc::TryRecvError::Empty }
                if cut.is_some() { p.set_gain(self.settings().gain()); peak(&self.level_bot, f32::from_bits(bot.swap(0, SeqCst))) }
            }
            drop(p); // silent right away, even while the next sentence is still being made
            if stopped() { let mut s = self.shared(); s.talking = false; drop(s); self.changed() }
            Ok(())
        })
    }
}

/// A light voice, from its folder.
fn piper_voice(dir: &Path, speech: &Path) -> Option<OfflineTts> {
    let at = |p: PathBuf| Some(p.to_string_lossy().into_owned());
    let mut c = OfflineTtsConfig::default();
    (c.model.vits.model, c.model.vits.tokens, c.model.vits.data_dir) = (at(dir.join("model.onnx")), at(dir.join("tokens.txt")), at(speech.into()));
    if let Some(f) = piper::feel(dir) { (c.model.vits.noise_scale, c.model.vits.noise_scale_w) = f }
    c.model.num_threads = 2;
    OfflineTts::create(&c)
}
/// The program can be asked to only try a voice file, and to end with 0 if it really says something.
pub fn try_voice(args: &[String]) {
    let [_, what, voice, speech] = args else { return };
    if what != "--try-voice" { return }
    unsafe { windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(3) }; // no window about it if it crashes
    std::process::exit(!can_speak(voice.as_ref(), speech.as_ref()) as i32)
}
fn can_speak(dir: &Path, speech: &Path) -> bool {
    piper_voice(dir, speech).and_then(|t| t.generate_with_config("Bonjour, un, deux, trois.", &GenerationConfig { speed: 1.0, ..Default::default() }, None::<fn(&[f32], f32) -> bool>)).is_some_and(|x| x.samples().len() > x.sample_rate() as usize / 3 && audio::rms(x.samples()) > 0.003)
}
fn drop_files(dir: &Path) { for f in ["raw.onnx", "raw.json", "model.onnx", "tokens.txt", "voice.json"] { let _ = fs::remove_file(dir.join(f)); } let _ = fs::remove_dir(dir); }

/// The words and settings a voice needs. The natural voices speak both languages, so they get told which one this is.
pub fn lines_for(v: &Voice, text: &str, speed: f32, french: bool) -> (String, GenerationConfig) {
    if v.file != SUPER { return (pronounce(&acting::words(text), v.lang), GenerationConfig { speed, sid: v.speaker, ..Default::default() }) }
    let extra = HashMap::from([("lang".to_string(), serde_json::json!(if french { "fr" } else { "en" }))]);
    (pronounce(text, if french { "French" } else { "English" }), GenerationConfig { speed: speed * 1.05, sid: v.speaker, num_steps: 5, extra: Some(extra), ..Default::default() })
}

pub fn is_french(text: &str) -> bool {
    let count = |list: &str, t: &str| t.split(' ').filter(|w| list.split(' ').any(|l| l == *w)).count();
    let t = plain(text);
    let fr = count("le la les l de des du d un une est et je j tu il elle on nous vous c ce ca pas que qu qui pour dans avec mais ouais oui non salut mdr t es a au sur ton ta mon ma en y ne", &t) + 2 * text.chars().filter(|c| "éèêàùçôîûœ".contains(*c)).count();
    fr >= count("the is are am you and of to it that what not for in with but yeah yes no hey hi i my your this he she we they was be do don can just have on", &t)
}

fn or_someone(who: &str) -> &str { if who.is_empty() { "Someone" } else { who } }

/// Someone clearly telling it to shut up. Short lines only: anything less obvious is up to the model.
fn wants_quiet(text: &str, named: bool) -> bool {
    let t = plain(text);
    let n = t.split_whitespace().count();
    let line = format!(" {} ", t.trim());
    let has = |list: &[&str]| list.iter().any(|w| line.contains(&format!(" {w} ")));
    // said fast, "ta gueule" and "tais-toi" come back as something shorter
    (n <= 3 && ["tagle", "tagueul", "tageul", "tagueule", "tageule", "tagel", "tagueulle", "testoi", "tetoi", "taitoi", "taistoi"].contains(&t.replace(' ', "").as_str()))
        || (n <= 9 && (has(&["tais toi", "taisez vous", "ta gueule", "ferme ta gueule", "ferme ta bouche", "la ferme", "tg", "chut", "arrete de parler", "shut up", "shut the fuck up", "stfu", "be quiet", "stop talking"]) || line.ends_with(" ferme la ")))
        || ((n <= 2 || (named && n <= 5)) && has(&["stop", "arrete", "silence", "quiet", "enough", "assez", "ca suffit"]))
}

/// Only the parts with a voice in them.
fn voiced(x: &[f32]) -> Vec<f32> {
    let loud = x.chunks(512).map(audio::rms).fold(0.0, f32::max);
    x.chunks(512).filter(|c| audio::rms(c) > loud * 0.12).flatten().copied().collect()
}
/// The quietest moment within a quarter second, so a cut doesn't land in the middle of a word.
fn quietest(x: &[f32], at: usize) -> usize {
    let (a, b) = (at.saturating_sub(4000), (at + 4000).min(x.len()));
    if a >= b { return at.min(x.len()) }
    (a..b).step_by(160).min_by(|p, q| { let l = |i: usize| audio::rms(&x[i..(i + 480).min(x.len())]); l(*p).total_cmp(&l(*q)) }).unwrap_or(at)
}

/// Cuts a reply into sentences, so it can start talking before the whole thing is ready.
fn pieces(text: &str) -> Vec<String> {
    let (mut out, mut cur) = (Vec::<String>::new(), String::new());
    let all: Vec<char> = text.chars().collect();
    for (i, c) in all.iter().enumerate() {
        cur.push(*c);
        if !all.get(i + 1).is_none_or(|n| n.is_whitespace()) { continue }
        let long = cur.trim().chars().count();
        if (".!?…".contains(*c) && long >= 12) || (*c == ',' && out.is_empty() && long >= 40) { out.push(std::mem::take(&mut cur).trim().into()) }
    }
    let rest = cur.trim();
    if rest.chars().any(char::is_alphanumeric) || out.is_empty() { out.push(rest.into()) } else if let Some(l) = out.last_mut() { l.push_str(rest) }
    out
}

fn changed_a_lot(a: &[u8], b: &[u8]) -> bool { a.len() != b.len() || a.iter().zip(b).step_by(31).map(|(x, y)| x.abs_diff(*y) as usize).sum::<usize>() / (a.len() / 31).max(1) > 10 }

/// The French voices stumble on "ChatGPT", so it gets spelled the way it sounds.
pub fn pronounce(text: &str, lang: &str) -> String {
    if lang != "French" { return text.into() }
    ["ChatGPT", "Chat GPT", "Chat-GPT", "chatgpt"].iter().fold(text.to_string(), |t, n| t.replace(n, "Tchatte gé pé té")).replace("GPT", "gé pé té")
}

pub fn transcribe(ears: &OfflineRecognizer, rate: i32, x: &[f32]) -> String {
    let s = ears.create_stream();
    s.accept_waveform(rate, x);
    ears.decode(&s);
    s.get_result().map(|r| r.text.trim().to_string()).unwrap_or_default()
}

/// Downloads next to the target first, so a cut connection never leaves a half file.
fn fetch(url: &str, to: &Path, progress: impl Fn(u32) -> bool) -> Result<(), String> {
    let oops = |e: &dyn std::fmt::Display| format!("the download failed ({e}). Check your internet and try again.");
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build(); // Windows' own
    let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).build().into();
    let mut r = agent.get(url).call().map_err(|e| oops(&e))?;
    let total = r.body().content_length().unwrap_or(0).max(1);
    let part = to.with_extension("part");
    let mut f = fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut body = r.body_mut().with_config().limit(u64::MAX).reader();
    let (mut b, mut got, mut last) = (vec![0; 1 << 16], 0u64, 0);
    loop {
        let n = body.read(&mut b).map_err(|e| oops(&e))?;
        if n == 0 { break }
        f.write_all(&b[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        let p = (got * 100 / total).min(100) as u32;
        if p != last { last = p; if !progress(p) { return Err("stopped".into()) } }
    }
    drop(f);
    if total > 1 && got < total { return Err(oops(&"it got cut off")) }
    fs::rename(part, to).map_err(|e| e.to_string())
}

/// The names that could have to do with a call, so nothing else on the bot's Discord gets shown.
fn call_words(names: Vec<String>) -> impl Iterator<Item = String> { names.into_iter().filter(|n| n.len() < 32 && { let n = n.to_lowercase(); ["call", "answer", "accept", "join", "decline", "ignore", "dismiss", "reject", "pick up"].iter().any(|w| n.contains(w)) }) }

fn french_pc() -> bool { let l = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() }; l & 0x3ff == 0x0c }

fn local() -> windows_sys::Win32::Foundation::SYSTEMTIME { let mut t = unsafe { std::mem::zeroed() }; unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) }; t }
/// The day, and the hour.
fn today() -> (String, u32) { let t = local(); (format!("{}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay), t.wHour as u32) }

fn clock() -> String {
    // local time without pulling in a whole date library
    let t = local();
    if t.wYear == 0 { return format!("{}", SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)) }
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn knows_when_to_shut_up() {
        for t in ["Ta gueule !", "Tagle.", "T'es toi !", "Stop.", "Tais-toi un peu, ChatGPT", "Arrête !", "shut up bro", "Oh ferme-la", "Mais arrête de parler", "chut chut"] { assert!(wants_quiet(t, false), "{t}") }
        assert!(wants_quiet("ChatGPT, stop, stop", true));
        for t in ["Ferme la porte", "Arrête de tricher frère", "On s'arrête où ?", "Non-stop depuis hier", "Il m'a dit stop alors j'ai arrêté", "C'est bon"] { assert!(!wants_quiet(t, false), "{t}") }
    }
    #[test]
    fn cuts_in_the_quiet_part() {
        let x: Vec<f32> = (0..32000).map(|i| if (17000..18500).contains(&i) { 0.0 } else { (i as f32 * 0.3).sin() * 0.3 }).collect();
        assert!((17000..18500).contains(&quietest(&x, 16000)));
        assert!(voiced(&x).len() < 31500);
    }
    #[test]
    fn cuts_into_sentences() {
        assert_eq!(pieces("Salut ! Ça va bien ? Moi oui."), ["Salut ! Ça va bien ?", "Moi oui."]);
        assert_eq!(pieces("Il fait 3.5 degrés dehors"), ["Il fait 3.5 degrés dehors"]);
        assert_eq!(pieces("C'était vraiment bien joué ! !"), ["C'était vraiment bien joué !!"]);
        assert_eq!(pieces("ok"), ["ok"]);
        let long = "Franchement je pense que tu devrais essayer autre chose, parce que là c'est mort.";
        assert_eq!(pieces(long).join(" "), long);
        assert_eq!(pieces(long).len(), 2);
    }
    #[test]
    fn tells_french_from_english() {
        for t in ["Salut, c'est ChatGPT.", "Mdr t'es nul", "Tokyo.", "Bien joué !", "On y va ou pas ?"] { assert!(is_french(t), "{t}") }
        for t in ["Hey, what's up?", "No way, that was clean.", "I can only talk.", "You just lost to a bot"] { assert!(!is_french(t), "{t}") }
    }
}
