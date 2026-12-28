//! Sound: 16-bit samples, one channel, and how fast they go (app/voice/audio.py). A WAV in and out, and from one speed to another.
use std::io;

/// Some of it: `pcm` is 16-bit little-endian, one channel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound { pub pcm: Vec<u8>, pub rate: u32 }

pub fn samples(pcm: &[u8]) -> impl Iterator<Item = i16> + '_ { pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])) }

impl Sound {
    /// What came back from a provider: a WAV says its own speed and kind of samples, anything else is 16-bit at the speed asked for.
    pub fn of(data: Vec<u8>, rate: u32) -> io::Result<Self> {
        if data.starts_with(b"RIFF") { return Self::from_wav(&data) }
        let mut pcm = data;
        pcm.truncate(pcm.len() / 2 * 2);
        Ok(Sound { pcm, rate })
    }

    /// Read by hand, because of what speech servers write: a head that says the file never ends, sent before they know how long
    /// it will be, and 32-bit floats.
    pub fn from_wav(data: &[u8]) -> io::Result<Self> {
        let no = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why);
        if data.get(..4) != Some(b"RIFF") || data.get(8..12) != Some(b"WAVE") { return Err(no("not a WAV file")) }
        let n = |at: usize, len: usize| data.iter().skip(at).take(len).rev().fold(0u32, |a, b| a << 8 | *b as u32);
        let or = |n: u32, other: u32| if n == 0 { other } else { n };
        let (mut at, mut rate, mut channels, mut kind, mut bits) = (12, 24000, 1, 1, 16);
        while at + 8 <= data.len() {
            let size = n(at + 4, 4) as usize;
            match &data[at..at + 4] {
                b"fmt " => {
                    (kind, channels, rate, bits) = (n(at + 8, 2), or(n(at + 10, 2), 1), or(n(at + 12, 4), rate), or(n(at + 22, 2), bits));
                    // The longer form has its real kind further in.
                    if kind == 0xFFFE && size >= 26 { kind = n(at + 32, 2) }
                }
                b"data" => {
                    let all = &data[at + 8..];
                    let pcm = sixteen(if size > 0 && size < all.len() { &all[..size] } else { all }, kind, bits);
                    return Ok(Sound { pcm: if channels > 1 { mono(&pcm, channels as usize) } else { pcm }, rate })
                }
                _ => {}
            }
            at = at.saturating_add(8 + size + (size & 1));
        }
        Err(no("no audio in the WAV file"))
    }

    pub fn wav(&self) -> Vec<u8> {
        let len = (self.pcm.len() / 2 * 2) as u32;
        let mut out = Vec::with_capacity(44 + len as usize);
        for part in [&b"RIFF"[..], &(36 + len).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &self.rate.to_le_bytes(), &(self.rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &len.to_le_bytes(), &self.pcm[..len as usize]] { out.extend_from_slice(part) }
        out
    }

    /// As one whole piece.
    pub fn at(self, rate: u32) -> Self { if rate == self.rate || self.pcm.is_empty() { self } else { Sound { pcm: Resample::new(self.rate, rate).more(&self.pcm), rate } } }

    /// One after the other, at the speed of the first.
    pub fn then(mut self, next: Sound) -> Self {
        if self.pcm.is_empty() { return next }
        self.pcm.extend(next.at(self.rate).pcm);
        self
    }
}

/// Samples of any common kind, as 16-bit.
fn sixteen(all: &[u8], kind: u32, bits: u32) -> Vec<u8> {
    let of = |s: f64| ((s * 32767.0) as i64).clamp(-32768, 32767) as i16;
    match (kind, bits / 8) {
        (3, 8) => all.chunks_exact(8).flat_map(|b| of(f64::from_le_bytes(b.try_into().unwrap())).to_le_bytes()).collect(),
        (3, _) => all.chunks_exact(4).flat_map(|b| of(f32::from_le_bytes(b.try_into().unwrap()) as f64).to_le_bytes()).collect(),
        // Eight bits have no sign.
        (_, ..=1) => all.iter().flat_map(|b| ((*b as i16 - 128) << 8).to_le_bytes()).collect(),
        // Of a wider one, its two highest bytes.
        (_, wide) => { let wide = wide as usize; all.chunks_exact(wide).flat_map(|b| [b[wide - 2], b[wide - 1]]).collect() }
    }
}

/// The first two channels, half of each. What a voice comes in has no more.
fn mono(pcm: &[u8], channels: usize) -> Vec<u8> {
    pcm.chunks_exact(2 * channels).flat_map(|f| { let mut s = samples(f); (((s.next().unwrap_or(0) as i32 + s.next().unwrap_or(0) as i32) >> 1) as i16).to_le_bytes() }).collect()
}

/// From one speed to another, a piece at a time with nothing heard where they join: the same sums as Python's audioop, which are
/// a line drawn between two samples, and going down a simple filter before it, or the top of 48 kHz would come back as a hiss.
pub struct Resample { from: i64, to: i64, at: i64, last: f64, now: f64, soft: bool }
impl Resample {
    pub fn new(from: u32, to: u32) -> Self {
        let (mut a, mut b) = (from.max(1), to.max(1));
        while b != 0 { (a, b) = (b, a % b) }
        let (from, to) = ((from.max(1) / a) as i64, (to.max(1) / a) as i64);
        Resample { from, to, at: -to, last: 0.0, now: 0.0, soft: to < from }
    }
    pub fn more(&mut self, pcm: &[u8]) -> Vec<u8> {
        if self.from == self.to { return pcm[..pcm.len() / 2 * 2].to_vec() }
        let mut out = Vec::with_capacity(pcm.len() * self.to as usize / self.from as usize + 4);
        for s in samples(pcm) {
            self.last = self.now;
            self.now = ((s as i32) << 16) as f64;
            if self.soft { self.now = ((self.now + self.last) / 2.0).trunc() }
            self.at += self.to;
            while self.at >= 0 {
                let v = (self.last * self.at as f64 + self.now * (self.to - self.at) as f64) / self.to as f64;
                out.extend_from_slice(&((v as i32 >> 16) as i16).to_le_bytes());
                self.at -= self.from;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pcm(all: &[i16]) -> Vec<u8> { all.iter().flat_map(|s| s.to_le_bytes()).collect() }
    #[test]
    fn a_wav_and_back() {
        let s = Sound { pcm: pcm(&[1, -2, 300]), rate: 8000 };
        let mut w = s.wav();
        assert_eq!((w.len(), Sound::from_wav(&w).unwrap()), (50, s.clone()));
        // The head was sent before anybody knew how long it would be.
        w[40..44].fill(0xff);
        assert_eq!(Sound::of(w, 1).unwrap(), s);
        assert_eq!(Sound::of(vec![1, 2, 3], 24000).unwrap(), Sound { pcm: vec![1, 2], rate: 24000 });
        for bad in [&b"RIFF"[..], b"RIFF1234WAVE", b"RIFF1234WAVEfmt \xff\xff\xff\xff", b"junk"] { assert!(Sound::from_wav(bad).is_err()) }
    }
    #[test]
    fn in_pieces_it_is_the_same() {
        let all: Vec<i16> = (0..960).map(|i| ((i * 7919) % 60000 - 30000) as i16).collect();
        for (from, to) in [(48000, 16000), (24000, 48000), (44100, 16000), (16000, 24000)] {
            let whole = Sound { pcm: pcm(&all), rate: from }.at(to).pcm;
            let mut r = Resample::new(from, to);
            let pieces: Vec<u8> = pcm(&all).chunks(320).flat_map(|p| r.more(p)).collect();
            assert_eq!(whole, pieces);
            assert!((whole.len() as i64 / 2 - 960 * to as i64 / from as i64).abs() <= 1);
        }
    }
}
