//! The videos among the pictures (app/utils/videos.py): any kind in, one that every chat plays out, and small enough to be
//! sent. ffmpeg and ffprobe do the work.
use crate::{config, gallery::ending, health::program, paths::{Paths, write_whole}, pictures};
use image::{DynamicImage, Rgb, RgbImage, imageops};
use serde_json::Value;
use std::{ffi::OsStr, fs, io::{self, BufRead, BufReader, Read}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Once, mpsc}, thread, time::Duration};

pub struct Info { pub duration: f64, pub fps: f64, pub sound: bool }

const ENDINGS: [&str; 36] = ["mp4", "m4v", "mov", "qt", "webm", "mkv", "avi", "wmv", "asf", "flv", "f4v", "3gp", "3g2", "mpg", "mpeg", "mpe", "m2v", "ts", "mts", "m2ts", "vob", "ogv", "dv", "mxf", "rm", "rmvb", "divx", "xvid", "hevc", "h264", "h265", "264", "265", "y4m", "nut", "gifv"];
/// The longest side one is kept at: as sharp as a phone shows it in a chat, at a fraction of 4K's size.
const SIDE: u32 = 1280;
const FPS: u32 = 30;
/// Under this many kilobits a second of picture it is mush: too long for what it has to fit in.
const MUSH: f64 = 90.0;

/// A video by its name, or by its first bytes for one that has the wrong one or none.
pub fn is_one(name: &str, head: &[u8]) -> bool {
    if ENDINGS.contains(&&ending(name)[..]) { return true }
    if head.len() < 12 { return false }
    if &head[4..8] == b"ftyp" { return !matches!(&head[8..12], b"heic" | b"heix" | b"hevc" | b"heim" | b"heis" | b"mif1" | b"msf1" | b"avif" | b"avis" | b"jpeg") }
    [&b"\x1aE\xdf\xa3"[..], b"FLV", b"\0\0\x01\xba", b"\x30\x26\xb2\x75", b".RMF"].iter().any(|s| head.starts_with(s)) || head.starts_with(b"RIFF") && &head[8..12] == b"AVI "
}

/// A file that is only there while it is worked on.
pub struct Aside(pub PathBuf);
impl Aside {
    pub fn new(p: &Paths, ending: &str) -> io::Result<Aside> {
        static OLD: Once = Once::new();
        let on = p.data.join("cache").join("convert");
        fs::create_dir_all(&on)?;
        // What was left behind when the computer went off in the middle of one.
        OLD.call_once(|| for e in fs::read_dir(&on).into_iter().flatten().flatten() {
            if e.metadata().ok().and_then(|m| m.modified().ok()?.elapsed().ok()).is_some_and(|t| t > Duration::from_secs(86400)) { let _ = fs::remove_file(e.path()); }
        });
        Ok(Aside(on.join(format!("{:016x}.{ending}", getrandom::u64().map_err(io::Error::other)?))))
    }
}
impl Drop for Aside { fn drop(&mut self) { let _ = fs::remove_file(&self.0); } }

pub fn tools(p: &Paths) -> Result<(PathBuf, PathBuf), String> {
    program(p, "ffmpeg").zip(program(p, "ffprobe")).ok_or_else(|| "Videos need ffmpeg. Get it on the System page, then add the video again.".into())
}

fn quiet(with: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(with);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000 | 0x4000); // no console window, below normal
    c
}

/// What a program wrote, and whether it was happy: nothing when it took too long.
pub fn run<A: AsRef<OsStr>>(with: &Path, args: impl IntoIterator<Item = A>, limit: u64) -> Option<(bool, Vec<u8>)> {
    let mut c = quiet(with).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let (mut out, (done, wait)) = (c.stdout.take()?, mpsc::channel());
    thread::spawn(move || { let mut all = Vec::new(); let _ = out.read_to_end(&mut all); let _ = done.send(all); });
    let said = wait.recv_timeout(Duration::from_secs(limit)).ok();
    if said.is_none() { let _ = c.kill(); }
    let fine = c.wait().is_ok_and(|s| s.success());
    Some((fine, said?))
}

fn num(v: &Value) -> f64 { v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|n| n.is_finite()).unwrap_or(0.0) }

pub fn probe(p: &Paths, path: &Path) -> Result<Info, String> {
    let (_, ffprobe) = tools(p)?;
    let args = ["-v", "error", "-print_format", "json", "-show_format", "-show_streams"].map(OsStr::new);
    let said = run(&ffprobe, args.into_iter().chain([path.as_os_str()]), 60).and_then(|(_, out)| if out.is_empty() { Some(Value::Null) } else { serde_json::from_slice::<Value>(&out).ok() }).ok_or("That video could not be read.")?;
    // The cover of a song is a picture in it too.
    let streams = || said["streams"].as_array().into_iter().flatten();
    let video = streams().find(|s| s["codec_type"] == "video" && num(&s["disposition"]["attached_pic"]) == 0.0).ok_or("There is no picture in that file: it is sound only, or not a video.")?;
    let part = |k: &str| video[k].as_str()?.split_once('/').map(|(a, b)| num(&a.into()) / num(&b.into())).filter(|n| n.is_finite() && *n != 0.0);
    Ok(Info {
        duration: [&said["format"]["duration"], &video["duration"]].map(num).into_iter().find(|n| *n != 0.0).unwrap_or(0.0),
        fps: part("avg_frame_rate").or_else(|| part("r_frame_rate")).unwrap_or(0.0),
        sound: streams().any(|s| s["codec_type"] == "audio"),
    })
}

// ── Converting, and making it smaller ──

/// How big one may be, with room to spare: a megabyte is not the same everywhere.
pub fn most(p: &Paths, who: &str) -> u64 {
    let mb = config::scoped(p, who).map(|(_, c)| num(&c["bot"]["pictures"]["video_max_mb"])).unwrap_or(0.0);
    ((if mb == 0.0 { 10.0 } else { mb }).max(1.0) * 1_000_000.0 * 0.96) as u64
}

/// How it is made: the longest side, what the picture may take and the sound, in kilobits a second, and which part of all the
/// work this is, in percent.
struct How { side: u32, video: Vec<String>, sound: u32, part: (f64, f64) }

/// How big it came out: nothing when that is more than `most`. It isn't finished then, as nobody would use it.
fn encode(with: &Path, from: &Path, to: &Path, i: &Info, how: How, most: u64, far: &dyn Fn(u32)) -> Result<Option<u64>, String> {
    let side = how.side;
    // Never made bigger, both sides even as the format needs it, and square points.
    let scale = format!("scale=w='min({side},iw)':h='min({side},ih)':force_original_aspect_ratio=decrease,scale=trunc(iw/2)*2:trunc(ih/2)*2,setsar=1");
    let mut c = quiet(with);
    c.args(["-hide_banner", "-nostdin", "-y", "-i"]).arg(from).args(["-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn", "-map_metadata", "-1", "-vf", &scale]);
    if i.fps > FPS as f64 + 0.5 { c.args(["-r", &FPS.to_string()]); }
    c.args(["-c:v", "libx264", "-preset", "medium", "-profile:v", "high", "-pix_fmt", "yuv420p"]).args(&how.video);
    if i.sound { c.args(["-c:a", "aac", "-b:a", &format!("{}k", how.sound), "-ac", if how.sound >= 64 { "2" } else { "1" }]); } else { c.arg("-an"); }
    c.args(["-movflags", "+faststart", "-max_muxing_queue_size", "4096", "-progress", "pipe:1", "-nostats"]).arg(to);
    let mut c = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("That video could not be converted: {e}"))?;
    let lines = |r: Box<dyn Read + Send>| BufReader::new(r).split(b'\n').map_while(Result::ok).map(|l| String::from_utf8_lossy(&l).trim().to_string());
    let (out, err) = (c.stdout.take().expect("piped"), c.stderr.take().expect("piped"));
    // The last thing it said is what went wrong, if it did. Both are read at once: a full one would stop it.
    let last = thread::spawn(move || lines(Box::new(err)).filter(|l| !l.is_empty()).last());
    let mut shown = None;
    for l in lines(Box::new(out)) {
        if l.strip_prefix("total_size=").and_then(|n| n.parse::<u64>().ok()).is_some_and(|n| n > most) { let _ = c.kill(); let _ = c.wait(); return Ok(None) }
        let Some(at) = l.strip_prefix("out_time_us=").filter(|_| i.duration > 0.0) else { continue };
        let now = (how.part.0 + (how.part.1 - how.part.0) * (num(&at.into()) / 1e6 / i.duration).clamp(0.0, 1.0)) as u32;
        // It says N/A now and then: that is not the start again.
        if shown.is_none_or(|s| now > s) { shown = Some(now); far(now) }
    }
    let fine = c.wait().is_ok_and(|s| s.success());
    let last = last.join().ok().flatten();
    if fine { return fs::metadata(to).map(|m| Some(m.len()).filter(|n| *n <= most)).map_err(|e| e.to_string()) }
    Err(format!("That video could not be converted{}", last.map_or(".".into(), |l| format!(": {}", l.chars().take(200).collect::<String>()))))
}

/// A video as an MP4 that is no bigger than this many bytes: first at a quality that looks like the original, and when that is too
/// big at the rate that fits, smaller on the screen when that is low, tighter each time. How big it came out, and whether it
/// had to be made smaller. `far`: how far it is, in percent.
pub fn convert(p: &Paths, from: &Path, to: &Path, most: u64, far: &dyn Fn(u32)) -> Result<(u64, bool), String> {
    let (ffmpeg, _) = tools(p)?;
    let i = probe(p, from)?;
    let first = encode(&ffmpeg, from, to, &i, How { side: SIDE, video: vec!["-crf".into(), "23".into()], sound: 128, part: (0.0, if i.duration > 0.0 { 70.0 } else { 100.0 }) }, most, far)?;
    if let Some(size) = first { return Ok((size, false)) }
    if i.duration <= 0.0 { return Err("That video is too big to send, and its length could not be read to make it smaller.".into()) }
    // All it may take in a second: the sound first, and the picture gets the rest.
    let room = most as f64 * 8.0 / i.duration / 1000.0 * 0.92;
    let sound = if !i.sound { 0 } else if room > 700.0 { 96 } else if room > 300.0 { 64 } else { 40 };
    let mut rate = room - sound as f64;
    if rate < MUSH {
        let fits = most as f64 * 8.0 / ((MUSH + if i.sound { 40.0 } else { 0.0 }) * 1000.0);
        let (mb, long) = (most as f64 / 1_000_000.0 / 0.96, if fits >= 90.0 { format!("{:.0} minutes", fits / 60.0) } else { format!("{} seconds", (fits as u64).max(1)) });
        return Err(format!("Too long to send at {mb:.*} MB: about {long} fit. Trim it, or raise the largest video size in Settings.", if mb >= 10.0 { 0 } else { 1 }));
    }
    for n in 0..3 {
        let side = match rate { 1500.0.. => 1280, 800.0.. => 960, 450.0.. => 720, 250.0.. => 540, _ => 426 };
        let (v, at) = (rate as u32, 70.0 + n as f64 * 10.0);
        let video = ["-b:v".into(), format!("{v}k"), "-maxrate".into(), format!("{}k", (v as f64 * 1.4) as u32), "-bufsize".into(), format!("{}k", v * 2)].into();
        if let Some(size) = encode(&ffmpeg, from, to, &i, How { side, video, sound, part: (at, at + 10.0) }, most, far)? { return Ok((size, true)) }
        rate *= 0.82;
    }
    Err("That video could not be made small enough to send.".into())
}

// ── Seeing it ──

/// One frame, as a JPEG this wide.
pub fn frame(p: &Paths, path: &Path, at: f64, wide: u32) -> Result<Vec<u8>, String> {
    let (ffmpeg, _) = tools(p)?;
    for t in [at.max(0.0), 0.0] {
        let (t, scale) = (format!("{t:.3}"), format!("scale={wide}:-2"));
        let before = ["-hide_banner", "-nostdin", "-ss", &t, "-i"].map(OsStr::new);
        let after = ["-frames:v", "1", "-vf", &scale, "-q:v", "3", "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1"].map(OsStr::new);
        if let Some((true, out)) = run(&ffmpeg, before.into_iter().chain([path.as_os_str()]).chain(after), 60) && !out.is_empty() { return Ok(out) }
    }
    Err("No picture could be taken from that video.".into())
}

/// The still a video shows before it plays: a moment in, past a first frame that is often black.
pub fn poster(p: &Paths, path: &Path, to: &Path) -> Result<(), String> { still(p, path, to, 640) }
pub fn still(p: &Paths, path: &Path, to: &Path, wide: u32) -> Result<(), String> {
    let at = (probe(p, path)?.duration * 0.15).min(1.0);
    write_whole(to, frame(p, path, at, wide)?).map_err(|e| e.to_string())
}

/// The frames on one picture, the sound, and how many seconds it lasts.
pub type Shown = (Vec<u8>, Option<Vec<u8>>, f64);

/// What a model gets of a video: frames from all of it on one picture, and what can be heard in it. And how long it is. `most`: only
/// its first so many seconds.
pub fn shown(p: &Paths, path: &Path, most: f64, listen: bool) -> Result<Shown, String> {
    let i = probe(p, path)?;
    let long = i.duration.min(most);
    let times: Vec<f64> = if long <= 0.5 { vec![0.0] } else { (0..6).map(|n| long * (0.06 + 0.88 * n as f64 / 5.0)).collect() };
    let frames: Vec<RgbImage> = times.into_iter().filter_map(|t| Some(pictures::open(&frame(p, path, t, 480).ok()?, pictures::WHOLE).ok()?.into_rgb8())).collect();
    if frames.is_empty() { return Err("No picture could be taken from that video.".into()) }
    let sheet = pictures::jpeg(&board(&frames), 85)?;
    Ok((sheet, if listen && i.sound { sound(p, path, most.min(90.0) as u32) } else { None }, i.duration))
}

/// Frames of a video that was only seen on a page, as a model gets them: the first six, each made small.
pub fn frames(all: &[Vec<u8>]) -> Option<Vec<u8>> {
    let all: Vec<RgbImage> = all.iter().take(6).filter_map(|f| pictures::open(f, pictures::WHOLE).ok()).map(|p| {
        let p = DynamicImage::from(p.into_rgb8());
        let (w, h) = (p.width(), p.height());
        if w > 480 { pictures::shrink(&p, 480, (f64::from(h * 480) / f64::from(w)).round_ties_even().max(1.0) as u32) } else { p }.into_rgb8()
    }).collect();
    if all.is_empty() { return None }
    pictures::jpeg(&board(&all), 85).ok()
}

/// Pictures on one, from left to right and then down, each with its number in its corner: "first" and "last" mean something
/// then.
fn board(all: &[RgbImage]) -> RgbImage {
    const GAP: u32 = 8;
    /// 1 to 9, five points wide and seven high.
    const DIGITS: [[u8; 7]; 9] = [[4, 12, 4, 4, 4, 4, 14], [14, 17, 1, 2, 4, 8, 31], [31, 2, 4, 2, 1, 17, 14], [2, 6, 10, 18, 31, 2, 2], [31, 16, 30, 1, 1, 17, 14], [6, 8, 16, 30, 17, 17, 14], [31, 1, 2, 4, 8, 8, 8], [14, 17, 17, 14, 17, 17, 14], [14, 17, 17, 15, 1, 2, 12]];
    let across = match all.len() { 1 => 1, 2..=4 => 2, _ => 3 };
    let (w, h) = all.iter().fold((0, 0), |(w, h), p| (w.max(p.width()), h.max(p.height())));
    let down = (all.len() as u32).div_ceil(across);
    let mut out = RgbImage::from_pixel(across * (w + GAP) + GAP, down * (h + GAP) + GAP, Rgb([18, 18, 22]));
    for (i, p) in all.iter().enumerate() {
        let (x, y) = (GAP + i as u32 % across * (w + GAP), GAP + i as u32 / across * (h + GAP));
        imageops::replace(&mut out, p, x.into(), y.into());
        for by in 0..23 { for bx in 0..25 {
            let lit = DIGITS.get(i).is_some_and(|d| (7..17).contains(&bx) && (4..18).contains(&by) && d[(by - 4) as usize / 2] >> (4 - (bx - 7) / 2) & 1 == 1);
            if let Some(to) = out.get_pixel_mut_checked(x + 6 + bx, y + 6 + by) { *to = Rgb([if lit { 255 } else { 0 }; 3]) }
        } }
    }
    out
}

/// The first seconds of its sound, small enough to be written down.
pub fn sound(p: &Paths, path: &Path, secs: u32) -> Option<Vec<u8>> {
    let secs = secs.to_string();
    let args = ["-hide_banner", "-nostdin", "-i"].map(OsStr::new).into_iter().chain([path.as_os_str()]).chain(["-vn", "-t", &secs, "-ac", "1", "-ar", "16000", "-c:a", "libmp3lame", "-b:a", "48k", "-f", "mp3", "pipe:1"].map(OsStr::new));
    run(&tools(p).ok()?.0, args, 120).filter(|(fine, out)| *fine && out.len() > 2000).map(|(_, out)| out)
}

/// What was heard, when that is worth telling: words, not a note of music or one syllable, and short.
pub fn heard(said: &str) -> String {
    let said = crate::py::one_spaced(said);
    let (all, letters) = (said.chars().count(), said.chars().filter(|c| c.is_alphabetic()).count());
    if letters < 6 || letters * 2 < all { return String::new() }
    if all <= 300 { return said }
    let cut: String = said.chars().take(297).collect();
    format!("{}...", cut.rsplit_once(' ').map_or(&cut[..], |(a, _)| a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_its_name_or_its_first_bytes() {
        let head = |b: &[u8]| { let mut b = b.to_vec(); b.resize(64, 0); b };
        assert!(is_one("a/clip.MOV", b"") && is_one("x", &head(b"\0\0\0\x18ftypmp42")) && is_one("photo.jpg", &head(b"\x1aE\xdf\xa3")) && is_one("", &head(b"RIFF\0\0\0\0AVI ")));
        assert!(!is_one("x", &head(b"\0\0\0\x18ftypheic")) && !is_one("x", &head(b"RIFF\0\0\0\0WEBP")) && !is_one("mp4", &head(b"\x89PNG")) && !is_one("x", b"FLV"));
    }

    #[test]
    fn only_what_is_worth_telling() {
        assert_eq!(["", " Thank you. ", "you", "... 12 34 567 ab cdef", "Hello\n there,  you"].map(heard), ["", "Thank you.", "", "", "Hello there, you"]);
        let long = heard(&"many words ".repeat(40));
        assert!(long.len() <= 300 && long.ends_with("many words...") || long.ends_with("many..."), "{long}");
    }

    #[test]
    fn all_on_one() {
        let size = |n: usize| board(&vec![RgbImage::from_pixel(100, 60, Rgb([9, 9, 9])); n]).dimensions();
        assert_eq!([1, 2, 4, 6].map(size), [(116, 76), (224, 76), (224, 144), (332, 144)]);
        // The first has a 1 in its corner, and one that is hardly there has no room for it.
        assert_eq!(board(&[RgbImage::from_pixel(100, 60, Rgb([9, 9, 9]))])[(8 + 6 + 11, 8 + 6 + 5)], Rgb([255; 3]));
        board(&[RgbImage::new(2, 2)]);
    }
}
