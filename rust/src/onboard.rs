//! This computer's own voice, from the app's side (app/voice/onboard.py): which program hears and which speaks (voice.rs), started
//! when one is needed and ended when it has not been for a while. What it takes is asked for under Calls, which is Python's still.
use crate::{ai::Fail, health::program, local::{machine, servers::TABLES}, paths::Paths, sound::Sound, speech};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{io, process::Stdio, sync::{Arc, LazyLock}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, process::{Child, ChildStdin, ChildStdout, Command}, sync::Mutex, time::{Instant, sleep_until, timeout}};

static NO_WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*(\[[^\]]*\]|\([^)]*\)|\*[^*]*\*)[\s.]*)+$").unwrap());
/// Let go of a voice this long after it last said something: it holds a few hundred MB, and is back in a second.
static IDLE: LazyLock<Duration> = LazyLock::new(|| Duration::from_secs(std::env::var("LLMSELFBOT_VOICE_IDLE").ok().and_then(|n| n.parse().ok()).unwrap_or(300)));
/// The most one line or one recording may take.
const SLOW: Duration = Duration::from_secs(120);

/// Whether this program has it in it.
pub const HERE: bool = cfg!(feature = "voice");

struct Helper { ask: ChildStdin, say: ChildStdout, of: Child }
#[derive(Default)]
struct Seat { helper: Option<Helper>, used: Option<Instant> }

/// One hears and one speaks, so that it can listen while it is thinking of its next line.
static SEATS: LazyLock<[Arc<Mutex<Seat>>; 2]> = LazyLock::new(Default::default);

fn start() -> io::Result<Helper> {
    let mut c: Command = machine::quiet(std::env::current_exe()?);
    let mut child = c.arg("--voice").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
    Ok(Helper { ask: child.stdin.take().expect("its input"), say: child.stdout.take().expect("its output"), of: child })
}

impl Helper {
    async fn asked(&mut self, q: &str, sound: &[u8]) -> io::Result<(Value, Vec<u8>)> {
        self.ask.write_all(&[q.len() as u32, sound.len() as u32].map(u32::to_le_bytes).concat()).await?;
        self.ask.write_all(q.as_bytes()).await?;
        self.ask.write_all(sound).await?;
        self.ask.flush().await?;
        let (head, more) = (self.say.read_u32_le().await? as usize, self.say.read_u32_le().await? as usize);
        let (mut h, mut s) = (vec![0; head], vec![0; more]);
        self.say.read_exact(&mut h).await?;
        self.say.read_exact(&mut s).await?;
        Ok((serde_json::from_slice(&h)?, s))
    }
}

/// Asked in turn. It is out of its seat meanwhile: whoever stops waiting for an answer ends it, or the next one would get that answer.
async fn ask(paths: &Paths, model: &str, mut q: Value, sound: &[u8]) -> Result<(Value, Vec<u8>), Fail> {
    let m = TABLES["on_board"].as_array().into_iter().flatten().find(|m| m["id"] == model).ok_or_else(|| Fail::Nobody("There is no such voice on this computer.".into()))?;
    let (name, at) = (m["name"].as_str().unwrap_or(""), paths.data.join("voice").join("models").join(m["folder"].as_str().unwrap_or("")));
    if !at.join(".ready").is_file() { return Err(Fail::Nobody(format!("{name} is not on this computer yet: get it under Settings > Calls."))) }
    (q["folder"], q["job"], q["threads"]) = (at.to_string_lossy().into(), m["job"].clone(), threads().into());
    let (q, arc) = (q.to_string(), &SEATS[(m["job"] == "tts") as usize]);
    let mut seat = arc.lock().await;
    let got = loop {
        let (old, before) = (seat.helper.take(), seat.used);
        let was = old.is_some();
        let one = async {
            let mut h = match old { Some(h) => h, None => start()? };
            let got = timeout(SLOW, h.asked(&q, sound)).await.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
            Ok::<_, io::Error>((h, got))
        };
        match one.await {
            Ok((h, got)) => {
                (seat.helper, seat.used) = (Some(h), Some(Instant::now()));
                if !was || before.is_none() { tokio::spawn(leave(arc.clone())); }
                break got
            }
            // It ended while nobody was asking it anything.
            Err(e) if was && e.kind() != io::ErrorKind::TimedOut => continue,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Err(Fail::Nobody(format!("{name} took too long."))),
            Err(e) => return Err(Fail::Nobody(format!("{name} stopped working ({e})."))),
        }
    };
    match got.0["error"].as_str() { Some(e) => Err(Fail::Nobody(format!("{name}: {e}"))), None => Ok(got) }
}

/// Ends it once nobody has needed it for a while.
async fn leave(seat: Arc<Mutex<Seat>>) {
    loop {
        let Some(at) = seat.lock().await.used.map(|u| u + *IDLE) else { return };
        sleep_until(at).await;
        let mut s = seat.lock().await;
        if s.helper.is_none() || s.used.is_none_or(|u| u + *IDLE <= Instant::now()) { *s = Seat::default(); return }
    }
}

/// Ends them now, and waits until they have.
pub async fn let_go() {
    for s in SEATS.iter() { if let Some(mut h) = std::mem::take(&mut *s.lock().await).helper { let _ = h.of.kill().await; } }
}

/// The programs that are there now.
pub async fn running() -> Vec<u32> {
    let mut all = Vec::new();
    for s in SEATS.iter() { all.extend(s.lock().await.helper.as_mut().and_then(|h| matches!(h.of.try_wait(), Ok(None)).then(|| h.of.id()).flatten())); }
    all
}

/// Measured: four take twice the processor and are no quicker. A game has the rest.
fn threads() -> usize { std::thread::available_parallelism().map_or(1, |n| n.get().min(2)) }

pub async fn say(paths: &Paths, model: &str, voice: &str, text: &str) -> Result<Sound, Fail> {
    let (head, pcm) = ask(paths, model, json!({ "sid": speech::near(voice), "lang": speech::language(text), "text": text }), &[]).await?;
    if pcm.is_empty() { return Err(Fail::Nobody("The voice on this computer said nothing.".into())) }
    Ok(Sound { pcm, rate: head["rate"].as_u64().unwrap_or(24000) as u32 })
}

pub async fn hear(paths: &Paths, model: &str, recording: &[u8]) -> Result<String, Fail> {
    let s = decode(paths, recording).await.map_err(Fail::Nobody)?;
    let said = ask(paths, model, json!({ "rate": s.rate }), &s.pcm).await?.0["text"].as_str().unwrap_or("").trim().to_string();
    // Whisper writes down what isn't words too: "[Music]", "(laughs)".
    Ok(if NO_WORDS.is_match(&said) { String::new() } else { said })
}

/// A WAV as it is, anything else (a voice note's Ogg) through ffmpeg.
async fn decode(paths: &Paths, recording: &[u8]) -> Result<Sound, String> {
    if recording.starts_with(b"RIFF") { return Sound::from_wav(recording).map_err(|e| format!("That recording can't be read: {e}.")) }
    let ffmpeg = program(paths, "ffmpeg").ok_or("Hearing a voice note on this computer needs ffmpeg (System has it).")?;
    let run = async {
        let mut c = machine::quiet(ffmpeg);
        let mut child = c.args(["-v", "error", "-i", "pipe:0", "-f", "s16le", "-ac", "1", "-ar", "16000", "pipe:1"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
        let mut into = child.stdin.take().expect("its input");
        // It may stop reading before the end, which is its business.
        let (_, out) = tokio::join!(async { let _ = into.write_all(recording).await; drop(into) }, child.wait_with_output());
        out
    };
    match timeout(Duration::from_secs(60), run).await { Ok(Ok(o)) if o.status.success() => Ok(Sound { pcm: o.stdout, rate: 16000 }), _ => Err("ffmpeg could not read that recording.".into()) }
}
