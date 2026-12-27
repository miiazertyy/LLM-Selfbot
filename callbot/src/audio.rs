//! Speakers: listening to one, and talking into one.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed}, mpsc::Sender};

pub fn outputs() -> Vec<String> {
    let mut names: Vec<String> = cpal::default_host().output_devices().map(|d| d.filter_map(|d| name(&d)).collect()).unwrap_or_default();
    names.sort();
    names.dedup();
    names
}

fn name(d: &cpal::Device) -> Option<String> { d.description().ok().map(|d| d.name().to_string()) }

/// What went wrong, in words.
fn plain(e: cpal::Error) -> String { if e.kind() == cpal::ErrorKind::DeviceBusy { "another app keeps that speaker for itself".into() } else { e.to_string() } }
fn find(want: &str) -> Result<cpal::Device, String> {
    let mut all = cpal::default_host().output_devices().map_err(plain)?;
    all.find(|d| name(d).as_deref() == Some(want)).ok_or_else(|| format!("can't find “{want}”. Pick another one in Sound."))
}

/// Speakers that aren't real: what their name starts or ends with, which cable they belong to, the microphone at the
/// other end, and what they're good for. Best ones first.
struct Cable { name: &'static str, cable: &'static str, mic: &'static str, hear: bool, talk: bool }
const fn cable(name: &'static str, cable: &'static str, mic: &'static str, hear: bool, talk: bool) -> Cable { Cable { name, cable, mic, hear, talk } }
const CABLES: [Cable; 13] = [
    cable("(Steam Streaming Speakers)", "steam speakers", "", true, false),
    cable("(Steam Streaming Microphone)", "steam microphone", "Microphone (Steam Streaming Microphone)", false, true),
    cable("Hi-Fi Cable Input", "hi-fi", "Hi-Fi Cable Output (VB-Audio Hi-Fi Cable)", true, false),
    cable("CABLE-A Input", "a", "CABLE-A Output (VB-Audio Cable A)", true, true),
    cable("CABLE-B Input", "b", "CABLE-B Output (VB-Audio Cable B)", true, true),
    cable("CABLE Input", "cable", "CABLE Output (VB-Audio Virtual Cable)", true, true),
    cable("CABLE In 16", "cable", "CABLE Output (VB-Audio Virtual Cable)", true, true), // a second way into the same cable
    cable("(VB-Audio Virtual Cable)", "cable", "CABLE Output (VB-Audio Virtual Cable)", true, true), // what Windows calls it if its installer didn't get to
    cable("Voicemeeter VAIO3 Input", "b3", "Voicemeeter Out B3 (VB-Audio Voicemeeter VAIO)", true, true),
    cable("Voicemeeter AUX Input", "b2", "Voicemeeter Out B2 (VB-Audio Voicemeeter VAIO)", true, true),
    cable("Voicemeeter Input", "b1", "Voicemeeter Out B1 (VB-Audio Voicemeeter VAIO)", true, true),
    cable("Voicemeeter In ", "in", "Voicemeeter Out B1 (VB-Audio Voicemeeter VAIO)", true, true),
    cable("(VB-Audio Hi-Fi Cable)", "hi-fi", "Hi-Fi Cable Output (VB-Audio Hi-Fi Cable)", false, true),
];
fn which(output: &str) -> Option<&'static Cable> { CABLES.iter().find(|c| output.starts_with(c.name) || output.ends_with(c.name)) }

/// The microphone to pick in Discord so the call hears what goes into this speaker.
pub fn discord_side(output: &str) -> String { which(output).filter(|c| !c.mic.is_empty()).map_or_else(|| format!("The microphone side of “{output}”"), |c| c.mic.into()) }

/// Which of these speakers to listen to, and which to talk into. Never the same cable: the call would hear itself.
pub fn pick(outputs: &[String]) -> (Option<String>, Option<String>) {
    let best = |ok: &dyn Fn(&Cable) -> bool| CABLES.iter().filter(|c| ok(c)).find_map(|c| outputs.iter().find(|o| o.starts_with(c.name) || o.ends_with(c.name)).map(|o| (o.clone(), c.cable)));
    let Some((mouth, used)) = best(&|c| c.talk) else { return (best(&|c| c.hear).map(|x| x.0), None) };
    // with only one cable left to talk into, it's better heard on another one
    let ears = best(&|c| c.hear && c.cable != used);
    (ears.map(|x| x.0), Some(mouth))
}
pub const NO_CABLES: &str = "It needs two virtual audio cables. Install VB-CABLE and Hi-Fi Cable, both free on vb-audio.com/Cable, then restart the PC. Steam's two streaming devices and Voicemeeter work too.";

pub fn rms(x: &[f32]) -> f32 { if x.is_empty() { 0.0 } else { (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt() } }

/// Turns any speaker's rate into the 16 kHz the speech models want.
pub struct Down { step: f64, at: f64, sum: f32, n: u32 }
impl Down {
    pub fn new(rate: u32) -> Self { Self { step: 16000.0 / rate as f64, at: 0.0, sum: 0.0, n: 0 } }
    pub fn push(&mut self, x: &[f32], out: &mut Vec<f32>) {
        for v in x {
            (self.sum, self.n, self.at) = (self.sum + v, self.n + 1, self.at + self.step);
            if self.at >= 1.0 { out.push(self.sum / self.n as f32); (self.sum, self.n, self.at) = (0.0, 0, self.at - 1.0) }
        }
    }
}

/// Hears whatever plays on a speaker. Windows sends nothing while it's silent.
pub fn listen(want: &str, tx: Sender<Vec<f32>>, broken: Arc<AtomicBool>, on_level: impl Fn(f32) + Send + 'static) -> Result<(cpal::Stream, u32), String> {
    let dev = find(want)?;
    let cfg = dev.default_output_config().map_err(plain)?.config();
    let (ch, rate) = (cfg.channels as usize, cfg.sample_rate);
    let stream = dev.build_input_stream(cfg, move |x: &[f32], _: &_| {
        let mono: Vec<f32> = x.chunks_exact(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect();
        on_level(rms(&mono));
        let _ = tx.send(mono);
    }, move |e| if is_fatal(&e) { broken.store(true, Relaxed) }, None).map_err(plain)?;
    stream.play().map_err(plain)?;
    Ok((stream, rate))
}

fn is_fatal(e: &cpal::Error) -> bool { !matches!(e.kind(), cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied | cpal::ErrorKind::DeviceChanged) }

pub struct Player { _stream: cpal::Stream, state: Arc<Playing>, more: std::sync::mpsc::Sender<Vec<f32>>, out_rate: u32 }
struct Playing { pos: AtomicUsize, len: AtomicUsize, gain: AtomicU32, broken: AtomicBool }

impl Player {
    /// `to: None` plays on your own default speakers.
    pub fn start(samples: &[f32], rate: u32, to: Option<&str>, gain: f32, on_level: impl Fn(f32) + Send + 'static) -> Result<Self, String> {
        let dev = match to { Some(n) => find(n)?, None => cpal::default_host().default_output_device().ok_or("no speakers found")? };
        let cfg = dev.default_output_config().map_err(plain)?.config();
        let (ch, out_rate) = (cfg.channels as usize, cfg.sample_rate);
        let mut buf = vec![0.0; out_rate as usize / 5];
        let state = Arc::new(Playing { pos: AtomicUsize::new(0), len: AtomicUsize::new(buf.len()), gain: AtomicU32::new(gain.to_bits()), broken: AtomicBool::new(false) });
        let (st, er) = (state.clone(), state.clone());
        let (more, rx) = std::sync::mpsc::channel::<Vec<f32>>();
        let stream = dev.build_output_stream(cfg, move |out: &mut [f32], _: &_| {
            while let Ok(x) = rx.try_recv() { buf.extend(x) }
            let (p, g) = (st.pos.load(Relaxed), f32::from_bits(st.gain.load(Relaxed)));
            let n = out.len() / ch;
            let part = &buf[p.min(buf.len())..(p + n).min(buf.len())];
            on_level(rms(part));
            for (i, frame) in out.chunks_exact_mut(ch).enumerate() { frame.fill((part.get(i).unwrap_or(&0.0) * g).clamp(-1.0, 1.0)) }
            st.pos.store((p + n).min(buf.len()), Relaxed); // waits here if the next sentence isn't ready
        }, move |e| if is_fatal(&e) { er.broken.store(true, Relaxed) }, None).map_err(plain)?;
        let me = Self { _stream: stream, state, more, out_rate };
        me.add(samples, rate);
        me._stream.play().map_err(plain)?;
        Ok(me)
    }
    /// Queues more sound right after what's already playing, with a short breath.
    pub fn add(&self, samples: &[f32], rate: u32) {
        let step = rate as f64 / self.out_rate as f64;
        let mut x: Vec<f32> = (0..(samples.len() as f64 / step) as usize).map(|i| {
            let p = i as f64 * step;
            let (a, f) = (p as usize, p.fract() as f32);
            samples[a] * (1.0 - f) + samples.get(a + 1).unwrap_or(&0.0) * f
        }).collect();
        x.extend(std::iter::repeat_n(0.0, self.out_rate as usize / 8));
        self.state.len.fetch_add(x.len(), Relaxed);
        let _ = self.more.send(x);
    }
    pub fn set_gain(&self, g: f32) { self.state.gain.store(g.to_bits(), Relaxed) }
    pub fn done(&self) -> bool { self.state.pos.load(Relaxed) >= self.state.len.load(Relaxed) }
    pub fn broken(&self) -> bool { self.state.broken.load(Relaxed) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn picks_two_different_cables() {
        let go = |l: &[&str]| { let (a, b) = super::pick(&l.iter().map(|x| x.to_string()).collect::<Vec<_>>()); (a.unwrap_or_default(), b.unwrap_or_default()) };
        let is = |a: &str, b: &str| (a.to_string(), b.to_string());
        let (hifi, vb, vb16) = ("Hi-Fi Cable Input (VB-Audio Hi-Fi Cable)", "CABLE Input (VB-Audio Virtual Cable)", "CABLE In 16ch (VB-Audio Virtual Cable)");
        assert_eq!(go(&["Headset (Arctis)", "Speakers (Steam Streaming Microphone)", "Speakers (Steam Streaming Speakers)", vb]), is("Speakers (Steam Streaming Speakers)", "Speakers (Steam Streaming Microphone)"));
        assert_eq!(go(&["Speakers (Realtek)", vb, vb16, hifi]), is(hifi, vb));
        assert_eq!(go(&["Speakers (Realtek)", vb, vb16]), is("", vb)); // one cable isn't enough
        assert_eq!(go(&[vb, "Voicemeeter Input (VB-Audio Voicemeeter VAIO)"]), is("Voicemeeter Input (VB-Audio Voicemeeter VAIO)", vb));
        assert_eq!(go(&["Speakers (Realtek)"]), is("", ""));
        assert_eq!(super::discord_side(vb), "CABLE Output (VB-Audio Virtual Cable)");
    }
    #[test]
    fn slows_down_to_16k() {
        for rate in [48000, 44100] { let mut o = Vec::new(); super::Down::new(rate).push(&vec![0.5; rate as usize], &mut o); assert!((o.len() as i32 - 16000).abs() <= 1 && (o[100] - 0.5).abs() < 1e-3) }
    }
}
