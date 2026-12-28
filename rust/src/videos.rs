//! The videos among the pictures (app/utils/videos.py). ffmpeg and ffprobe do the work.
use crate::{health::program, paths::{Paths, write_whole}};
use serde_json::Value;
use std::{ffi::OsStr, io::Read, path::{Path, PathBuf}, process::{Command, Stdio}, sync::mpsc, thread, time::Duration};

pub struct Info { pub duration: f64 }

pub fn tools(p: &Paths) -> Result<(PathBuf, PathBuf), String> {
    program(p, "ffmpeg").zip(program(p, "ffprobe")).ok_or_else(|| "Videos need ffmpeg. Get it on the System page, then add the video again.".into())
}

/// What a program wrote, and whether it was happy: nothing when it took too long.
fn run<A: AsRef<OsStr>>(with: &Path, args: impl IntoIterator<Item = A>, limit: u64) -> Option<(bool, Vec<u8>)> {
    let mut c = Command::new(with);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000 | 0x4000); // no console window, below normal
    let mut c = c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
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
    let video = said["streams"].as_array().into_iter().flatten().find(|s| s["codec_type"] == "video" && num(&s["disposition"]["attached_pic"]) == 0.0).ok_or("There is no picture in that file: it is sound only, or not a video.")?;
    Ok(Info { duration: [&said["format"]["duration"], &video["duration"]].map(num).into_iter().find(|n| *n != 0.0).unwrap_or(0.0) })
}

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
pub fn poster(p: &Paths, path: &Path, to: &Path) -> Result<(), String> {
    let at = (probe(p, path)?.duration * 0.15).min(1.0);
    write_whole(to, frame(p, path, at, 640)?).map_err(|e| e.to_string())
}
