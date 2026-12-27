//! How it says things: shouting, whispering, slow, fast. The model writes [shout] or [whisper] before the words.
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood { Normal, Loud, Shout, Quiet, Whisper }

/// One stretch of words said the same way.
#[derive(Clone, PartialEq, Debug)]
pub struct Bit { pub text: String, pub mood: Mood, pub speed: f32 }

/// Splits "[shout] GOAL! [whisper] sorry" into its parts, and adds up any [volume up] / [volume down].
pub fn read(text: &str) -> (Vec<Bit>, i32) {
    let (mut out, mut volume, mut mood, mut speed) = (Vec::<Bit>::new(), 0, Mood::Normal, 1.0);
    let mut rest = text;
    let mut say = |t: &str, mood, speed| { let t = words(t); if t.chars().any(char::is_alphanumeric) { out.push(Bit { text: t, mood, speed }) } };
    while let Some(a) = rest.find('[') {
        let Some(b) = rest[a..].find(']').map(|b| a + b) else { break };
        say(&rest[..a], mood, speed);
        match rest[a + 1..b].trim().to_lowercase().as_str() {
            "shout" | "shouting" | "yell" | "scream" => (mood, speed) = (Mood::Shout, 1.0),
            "loud" | "louder" => (mood, speed) = (Mood::Loud, 1.0),
            "quiet" | "soft" | "quieter" => (mood, speed) = (Mood::Quiet, 1.0),
            "whisper" | "whispering" => (mood, speed) = (Mood::Whisper, 1.0),
            "slow" => speed = 0.7,
            "fast" => speed = 1.4,
            "volume up" => volume += 1,
            "volume down" => volume -= 1,
            _ => (mood, speed) = (Mood::Normal, 1.0), // [normal], a closing [/shout], or something it made up
        }
        rest = &rest[b + 1..];
    }
    say(rest, mood, speed);
    (out, volume)
}

/// The words alone, for the chat and for the voice: no voice can do a <laugh>, it reads it out or makes a noise.
pub fn words(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(a) = rest.find(['[', '<']) {
        let end = if rest[a..].starts_with('[') { ']' } else { '>' };
        let tag = rest[a + 1..].find(end).filter(|n| (1..=20).contains(n) && rest[a + 1..a + 1 + n].chars().all(|c| c.is_ascii_alphabetic() || " _/-".contains(c)));
        out.push_str(&rest[..a]);
        match tag { Some(n) => rest = &rest[a + n + 2..], None => { out.push_str(&rest[a..a + 1]); rest = &rest[a + 1..] } } // "3 < 5" isn't one
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// On top of the volume you picked. Measured: a shout ends up 12 dB over normal, loud 6 dB. Funny, not painful.
pub fn gain(m: Mood) -> f32 { match m { Mood::Shout => 0.7, Mood::Loud => 0.65, Mood::Quiet => 0.45, Mood::Whisper => 0.75, Mood::Normal => 1.0 } }

/// Changes the sound itself, not only how loud it is.
pub fn act(x: Vec<f32>, rate: u32, m: Mood) -> Vec<f32> {
    match m {
        Mood::Normal | Mood::Quiet => x,
        Mood::Loud => push(&x, rate, 1.8, 0.35),
        Mood::Shout => push(&faster(&x, 1.12), rate, 4.0, 0.9), // people's pitch goes up when they shout
        Mood::Whisper => whisper(&x, rate),
    }
}

/// Something done to the finished voice.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Fx { #[default] None, Phone, Robot, Cave }
pub const FX: [(Fx, &str); 4] = [(Fx::None, "None"), (Fx::Phone, "Phone"), (Fx::Robot, "Robot"), (Fx::Cave, "Cave")];

/// Higher or lower. The voice was made slower or faster by as much before, so the words take as long as they did.
pub fn ratio(pitch: f32) -> f32 { (pitch / 12.0).exp2() }
pub fn dress(x: Vec<f32>, rate: u32, pitch: f32, fx: Fx) -> Vec<f32> {
    let x = if pitch == 0.0 { x } else { faster(&x, ratio(pitch)) };
    let hz = |f: f32| 1.0 - (-2.0 * PI * f / rate as f32).exp();
    match fx {
        Fx::None => x,
        Fx::Phone => { // only the middle of the voice gets through, twice over so the edges are steep
            let (lo, hi) = (hz(350.0), hz(3000.0));
            let mut s = [0.0f32; 4];
            let y: Vec<f32> = x.iter().map(|v| { let mut v = *v; for i in 0..2 { s[i] += lo * (v - s[i]); v -= s[i]; s[i + 2] += hi * (v - s[i + 2]); v = s[i + 2] } (v * 3.0).tanh() * 0.6 }).collect();
            level(y, &x)
        }
        Fx::Robot => { let y = x.iter().enumerate().map(|(i, v)| v * (0.25 + (2.0 * PI * 55.0 * i as f32 / rate as f32).sin())).collect(); level(y, &x) }
        Fx::Cave => {
            let gaps = [0.083, 0.127, 0.211].map(|s| (s * rate as f32) as usize);
            let mut y = x.clone();
            y.resize(x.len() + rate as usize * 7 / 10, 0.0);
            for i in 0..y.len() { y[i] += gaps.iter().map(|g| if i >= *g { y[i - g] * 0.24 } else { 0.0 }).sum::<f32>() }
            level(y, &x)
        }
    }
}
/// As loud as it was before.
fn level(y: Vec<f32>, x: &[f32]) -> Vec<f32> {
    let power = |a: &[f32]| (a.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt();
    let k = power(x) / power(&y).max(1e-9);
    y.iter().map(|v| (v * k).clamp(-0.98, 0.98)).collect()
}

fn faster(x: &[f32], by: f32) -> Vec<f32> { (0..(x.len() as f32 / by) as usize).map(|i| { let p = i as f32 * by; let (a, f) = (p as usize, p.fract()); x[a] * (1.0 - f) + x.get(a + 1).unwrap_or(&0.0) * f }).collect() }

/// More bite and less room between loud and soft, like someone raising their voice. Never goes past full level.
fn push(x: &[f32], rate: u32, drive: f32, edge: f32) -> Vec<f32> {
    let k = 1.0 - (-2.0 * PI * 1200.0 / rate as f32).exp();
    let top = x.iter().fold(1e-6f32, |m, v| m.max(v.abs()));
    let mut low = 0.0;
    x.iter().map(|v| { let v = v / top; low += k * (v - low); (drive * (v + edge * (v - low))).tanh() * 0.95 }).collect()
}

/// Keeps the shape of the words and swaps the voice itself for breath.
fn whisper(x: &[f32], rate: u32) -> Vec<f32> {
    const N: usize = 1024;
    const HOP: usize = N / 4;
    let win: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / N as f32).cos()).collect();
    let hz = rate as f32 / N as f32;
    let wide = (260.0 / hz).ceil() as usize; // wider than the gaps between a voice's harmonics
    let mut seed = 0x2545F4914F6CDD1Du64;
    let mut out = vec![0.0; x.len() + N];
    let before = (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt();
    for start in (0..x.len()).step_by(HOP) {
        let mut re: Vec<f32> = (0..N).map(|i| x.get(start + i).unwrap_or(&0.0) * win[i]).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im, false);
        let size: Vec<f32> = (0..=N / 2).map(|i| re[i].hypot(im[i])).collect();
        (re, im) = (vec![0.0; N], vec![0.0; N]);
        for i in 1..N / 2 {
            let (a, b) = (i.saturating_sub(wide), (i + wide).min(N / 2));
            let s = size[a..=b].iter().sum::<f32>() / (b - a + 1) as f32;
            let f = i as f32 * hz;
            let tilt = (f / 700.0).min(1.0).powi(2) * (1.0 + (f / 3000.0).min(1.2)); // breath has no chest in it
            seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
            let ph = (seed >> 40) as f32 / 16_777_216.0 * 2.0 * PI;
            (re[i], im[i]) = (s * tilt * ph.cos(), s * tilt * ph.sin());
            (re[N - i], im[N - i]) = (re[i], -im[i]);
        }
        fft(&mut re, &mut im, true);
        for i in 0..N { out[start + i] += re[i] * win[i] }
    }
    out.truncate(x.len());
    let after = (out.iter().map(|v| v * v).sum::<f32>() / out.len().max(1) as f32).sqrt().max(1e-9);
    out.iter().map(|v| (v * before / after).clamp(-0.95, 0.95)).collect()
}

fn fft(re: &mut [f32], im: &mut [f32], back: bool) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n { let mut bit = n >> 1; while j & bit != 0 { j ^= bit; bit >>= 1 } j |= bit; if i < j { re.swap(i, j); im.swap(i, j) } }
    let mut len = 2;
    while len <= n {
        let a = 2.0 * PI / len as f32 * if back { 1.0 } else { -1.0 };
        for i in (0..n).step_by(len) { for k in 0..len / 2 {
            let (s, c) = (a * k as f32).sin_cos();
            let (p, q) = (i + k, i + k + len / 2);
            let (r, m) = (re[q] * c - im[q] * s, re[q] * s + im[q] * c);
            (re[q], im[q]) = (re[p] - r, im[p] - m);
            re[p] += r; im[p] += m;
        } }
        len <<= 1;
    }
    if back { for v in re.iter_mut().chain(im) { *v /= n as f32 } }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt() }
    /// Loudest repeat between 80 and 400 Hz: near 1 for a voice, near 0 for breath.
    fn voiced(x: &[f32], rate: usize) -> f32 { let f = &x[x.len() / 2..x.len() / 2 + 4096]; let e: f32 = f.iter().map(|v| v * v).sum(); (rate / 400..rate / 80).map(|l| f[l..].iter().zip(f).map(|(a, b)| a * b).sum::<f32>() / e).fold(0.0, f32::max) }

    #[test]
    fn reads_the_tags() {
        let b = |t: &str, mood, speed| Bit { text: t.into(), mood, speed };
        assert_eq!(read("Salut ! [shout] BUUUT ! [whisper] pardon"), (vec![b("Salut !", Mood::Normal, 1.0), b("BUUUT !", Mood::Shout, 1.0), b("pardon", Mood::Whisper, 1.0)], 0));
        assert_eq!(read("[volume up] Et là ?"), (vec![b("Et là ?", Mood::Normal, 1.0)], 1));
        assert_eq!(read("[whisper][slow] viens"), (vec![b("viens", Mood::Whisper, 0.7)], 0));
        assert_eq!(read("[shout] AH [/shout] bref").0[1], b("bref", Mood::Normal, 1.0).clone());
        assert_eq!(read("pas fini [sho").0, [b("pas fini [sho", Mood::Normal, 1.0)]);
        assert_eq!(words("[shout] BUT ! <laugh> trop bien"), "BUT ! trop bien");
        assert_eq!(words("3 < 5, et [sho"), "3 < 5, et [sho");
        assert!(read("<laugh> [whisper] <sigh>").0.is_empty()); // nothing to say
    }
    #[test]
    fn whispers_and_shouts() {
        let rate = 44100;
        let x: Vec<f32> = (0..rate).map(|i| (1..12).map(|h| (2.0 * PI * 200.0 * h as f32 * i as f32 / rate as f32).sin() / h as f32).sum::<f32>() * 0.08).collect();
        let w = act(x.clone(), rate as u32, Mood::Whisper);
        assert!(voiced(&x, rate) > 0.8 && voiced(&w, rate) < 0.45, "{} {}", voiced(&x, rate), voiced(&w, rate));
        assert_eq!(w.len(), x.len());
        let s = act(x.clone(), rate as u32, Mood::Shout);
        assert!(rms(&s) * gain(Mood::Shout) > rms(&x) * 1.5 && s.iter().all(|v| v.abs() <= 1.0));
    }
}
