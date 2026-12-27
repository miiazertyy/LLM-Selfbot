//! Shared by the call tests. They need two virtual speakers that nobody is listening to: CALLBOT_EARS and CALLBOT_MOUTH.
#![allow(dead_code)] // no test uses all of it
use callbot::{audio, engine::{Engine, Kind, State}, settings::Settings};
use sherpa_onnx::*;
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicU32, Ordering::SeqCst}, mpsc}, thread::sleep, time::{Duration, Instant}};

pub fn ms(n: u64) -> Duration { Duration::from_millis(n) }
pub fn until(secs: u64, f: impl Fn() -> bool) -> bool { let t = Instant::now(); while t.elapsed().as_secs() < secs { if f() { return true } sleep(ms(20)) } false }

static FAILED: AtomicU32 = AtomicU32::new(0);
pub fn check(ok: bool, what: &str, more: impl std::fmt::Display) -> bool { if !ok { FAILED.fetch_add(1, SeqCst); } println!("{} {what}  {more}", if ok { "PASS" } else { "FAIL" }); ok }
/// Ends the test. The run is red if anything failed.
pub fn done() -> ! { let n = FAILED.load(SeqCst); println!("{}", if n == 0 { "all good".into() } else { format!("{n} failed") }); std::process::exit((n > 0) as i32) }

pub fn devices() -> (String, String) {
    let all = audio::outputs();
    let find = |var: &str| { let v = std::env::var(var).unwrap_or_else(|_| panic!("set {var} to one of {all:?}")); all.iter().find(|o| **o == v).unwrap_or_else(|| panic!("no {v} in {all:?}")).clone() };
    (find("CALLBOT_EARS"), find("CALLBOT_MOUTH"))
}
/// The app folder, from the first argument, and a settings file nothing else uses, with no memory of people.
pub fn folders(name: &str) -> (PathBuf, PathBuf) {
    let home = PathBuf::from(std::env::args().nth(1).expect("app folder"));
    let dir = std::env::temp_dir().join(format!("callbot-{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["people.json", "calls-today.txt", "settings.json"] { let _ = std::fs::remove_file(dir.join(f)); }
    (home, dir.join("settings.json"))
}
/// An engine on the two test speakers.
pub fn engine(home: &Path, file: PathBuf, s: Settings) -> Arc<Engine> {
    let (ears, mouth) = devices();
    Settings { ears, mouth, ..s }.save(&file).unwrap();
    let e = Engine::new(home, file).unwrap();
    until(30, || e.shared().models.is_some());
    e
}
pub fn turn_on(e: &Arc<Engine>) { let t = Instant::now(); e.start(); let ok = until(60, || e.shared().state == State::On); check(ok, "turns on", format!("{:.1}s {}", t.elapsed().as_secs_f32(), e.shared().detail)); }

pub fn said(e: &Engine) -> Vec<String> { e.shared().events.iter().filter(|x| matches!(x.kind, Kind::Said { by_you: false, .. })).map(|x| x.text.clone()).collect() }
pub fn heard(e: &Engine) -> Vec<(String, String)> { e.shared().events.iter().filter_map(|x| if let Kind::Heard { who } = &x.kind { Some((who.clone(), x.text.clone())) } else { None }).collect() }
pub fn notes(e: &Engine) -> Vec<String> { e.shared().events.iter().filter(|x| matches!(x.kind, Kind::Quiet | Kind::Note { .. })).map(|x| x.text.clone()).collect() }
/// Waits for it to start and finish talking.
pub fn let_it_talk(e: &Engine) { until(8, || e.shared().talking); until(20, || !e.shared().talking); }

/// People in the call: 0 is Siwis, 1 is Jessica, 2 is Pierre.
pub struct Cast { voices: [OfflineTts; 2], ears: String }
impl Cast {
    pub fn new(e: &Arc<Engine>, home: &Path) -> Self {
        for v in ["fr_FR-siwis-medium", "fr_FR-upmc-medium"] { if !e.has_voice(v) { e.get_voice(v); until(180, || !matches!(e.shared().downloads.get(v), Some(Ok(_)))); } }
        Self::open(home)
    }
    /// Their voices are already in the app folder.
    pub fn open(home: &Path) -> Self {
        let load = |v: &'static str| {
            let at = |p: String| Some(home.join(p).to_string_lossy().into_owned());
            let mut c = OfflineTtsConfig::default();
            c.model.vits.model = at(format!("voices/{v}/model.onnx"));
            c.model.vits.tokens = at(format!("voices/{v}/tokens.txt"));
            c.model.vits.data_dir = at("speech".into());
            OfflineTts::create(&c).unwrap_or_else(|| panic!("no {v}"))
        };
        Self { voices: [load("fr_FR-siwis-medium"), load("fr_FR-upmc-medium")], ears: devices().0 }
    }
    /// Says it in the call, and waits until it's said.
    pub fn say(&self, who: usize, text: &str) { let (x, rate) = self.make(who, text); play(&self.ears, &x, rate) }
    pub fn make(&self, who: usize, text: &str) -> (Vec<f32>, u32) {
        let g = GenerationConfig { speed: 1.0, sid: (who == 2) as i32, ..Default::default() };
        let a = self.voices[(who > 0) as usize].generate_with_config(text, &g, None::<fn(&[f32], f32) -> bool>).unwrap();
        (a.samples().to_vec(), a.sample_rate() as u32)
    }
}
pub fn play(on: &str, x: &[f32], rate: u32) { let p = audio::Player::start(x, rate, Some(on), 0.4, |_| {}).unwrap(); while !p.done() { sleep(ms(10)) } }
/// Middle pitch in Hz, by autocorrelation on the loud frames. The bot talks quietly, so loud is next to its loudest.
pub fn pitch(x: &[f32], rate: usize) -> f32 {
    let (n, mut all) = (rate / 20, Vec::new());
    let loud = x.chunks_exact(n).map(|f| f.iter().map(|v| v * v).sum::<f32>()).fold(0.0, f32::max);
    for f in x.chunks_exact(n).step_by(2) {
        let e: f32 = f.iter().map(|v| v * v).sum();
        if e < loud * 0.1 || e <= 0.0 { continue }
        let score = |lag: usize| f[lag..].iter().zip(f).map(|(a, b)| a * b).sum::<f32>() / e;
        let (best, s) = (rate / 400..rate / 65).map(|l| (l, score(l))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        if s > 0.45 { all.push(rate as f32 / best as f32) }
    }
    all.sort_by(f32::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(0.0)
}
/// Two notes over and over, like a phone.
pub fn ring_tone(secs: f32) -> Vec<f32> { (0..(secs * 24000.0) as usize).map(|i| { let t = i as f32 / 24000.0; let hz = if (t * 4.0) as u32 % 2 == 0 { 660.0 } else { 880.0 }; if (t % 2.0) < 1.4 { (t * hz * std::f32::consts::TAU).sin() * 0.5 } else { 0.0 } }).collect() }

/// What the call hears from it.
pub struct Tape { pub sound: Arc<Mutex<Vec<f32>>>, pub rate: u32, _keep: Box<dyn std::any::Any> }
pub fn tape() -> Tape {
    let (tx, rx) = mpsc::channel::<Vec<f32>>();
    let (keep, rate) = audio::listen(&devices().1, tx, Default::default(), |_| {}).unwrap();
    let sound = Arc::new(Mutex::new(Vec::<f32>::new()));
    let to = sound.clone();
    std::thread::spawn(move || while let Ok(x) = rx.recv() { to.lock().unwrap().extend(x) });
    Tape { sound, rate: rate as u32, _keep: Box::new(keep) }
}
pub fn listener(home: &Path) -> OfflineRecognizer {
    let at = |p: &str| Some(home.join("models/parakeet").join(p).to_string_lossy().into_owned());
    let mut r = OfflineRecognizerConfig::default();
    let m = &mut r.model_config;
    (m.transducer.encoder, m.transducer.decoder, m.transducer.joiner) = (at("encoder.int8.onnx"), at("decoder.int8.onnx"), at("joiner.int8.onnx"));
    (m.tokens, m.model_type, m.num_threads) = (at("tokens.txt"), Some("nemo_transducer".into()), 4);
    OfflineRecognizer::create(&r).unwrap()
}

/// A stand-in for Discord's window: examples/discord.rs, copied next to the test under Discord's name.
pub struct Fake { child: std::process::Child, pub pressed: Arc<Mutex<Vec<String>>> }
impl Fake {
    pub fn open() -> Self {
        let me = std::env::current_exe().unwrap();
        let exe = std::env::temp_dir().join("callbot-fake").join("DiscordPTB.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::copy(me.with_file_name("discord.exe"), &exe).unwrap();
        let mut child = std::process::Command::new(exe).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let pressed = Arc::new(Mutex::new(vec![]));
        let (out, to) = (child.stdout.take().unwrap(), pressed.clone());
        std::thread::spawn(move || for l in std::io::BufRead::lines(std::io::BufReader::new(out)).map_while(Result::ok) { to.lock().unwrap().push(l) });
        sleep(ms(700));
        Self { child, pressed }
    }
    pub fn tell(&mut self, line: &str) { use std::io::Write; let i = self.child.stdin.as_mut().unwrap(); writeln!(i, "{line}").unwrap(); i.flush().unwrap(); sleep(ms(150)) }
    pub fn was_pressed(&self, what: &str) -> bool { self.pressed.lock().unwrap().iter().any(|p| p == what) }
}
impl Drop for Fake { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }
