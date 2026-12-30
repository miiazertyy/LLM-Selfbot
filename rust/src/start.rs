//! What happens before anything else when the app starts (app/utils/paths.py, app/cli.py): one copy of it at a time, a backup that
//! was chosen put back, the folders and files a new one needs, and the database as it has to be.
use crate::{config, db, paths::{Paths, write_whole}, yaml};
use std::{env, fs::{self, File, TryLockError}, io, path::{Path, PathBuf}, thread::sleep, time::{Duration, Instant, SystemTime}};

const FOLDERS: [&str; 6] = ["config/pictures", "config/temp", "ipc", "logs", "backups", "snapchat"];
/// What a new data folder is given.
const CONFIG: &[u8] = include_bytes!("../../resources/config.yaml");
const INSTRUCTIONS: &[u8] = include_bytes!("../../resources/instructions.txt");
const ENV: &[u8] = include_bytes!("../../resources/example.env");
/// A backup being put back is written here first (kept.rs), and moved in before any account opens a file: Windows doesn't let go of a
/// database that is in use.
pub const PENDING: &str = "restore-pending";
/// Settings of what is gone. A settings file is only ever made once, so they would stay in it for good.
const GONE: [(&str, &str); 1] = [("bot", "captcha")];

/// Everything, in order. Lines for the log come out of `say`.
pub fn begin(p: &Paths, say: &dyn Fn(&str)) -> io::Result<()> {
    restore(p, say);
    seed(p)?;
    db::ready(p, say);
    Ok(())
}

/// Held for as long as the app runs.
pub struct Alone(#[allow(dead_code)] File);

/// Only one copy at a time, the Python app included. One that starts in place of another waits for that to end.
pub fn alone(replaces: bool) -> Option<Alone> { only(&temp().join("llmselfbot.lock"), if replaces { 20 } else { 0 }) }

fn only(at: &Path, secs: u64) -> Option<Alone> {
    let until = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Ok(f) = File::options().read(true).append(true).create(true).open(at) {
            match f.try_lock() {
                Ok(()) => return Some(Alone(f)),
                // A disk that can't lock doesn't keep the app from starting.
                Err(TryLockError::Error(e)) if e.kind() == io::ErrorKind::Unsupported => return Some(Alone(f)),
                Err(_) => {}
            }
        }
        if Instant::now() >= until { return None }
        sleep(Duration::from_millis(250));
    }
}

/// The folder for what is only there for a while, picked as Python picks it: both have to find the same one.
pub fn temp() -> PathBuf { ["TMPDIR", "TEMP", "TMP"].iter().filter_map(env::var_os).map(PathBuf::from).find(|d| d.is_dir()).unwrap_or_else(env::temp_dir) }

/// Moves a backup that waits into its place. One file that can't be is said, and the rest go on.
pub fn restore(p: &Paths, say: &dyn Fn(&str)) -> usize {
    let from = p.data.join(PENDING);
    let mut all = Vec::new();
    files(&from, &mut all);
    all.sort();
    let mut moved = 0;
    for f in &all {
        let Ok(rel) = f.strip_prefix(&from) else { continue };
        let to = p.data.join(rel);
        let done = (|| {
            if let Some(d) = to.parent() { fs::create_dir_all(d)? }
            if to.extension().is_some_and(|e| e == "db") {
                // What the old database hadn't written down yet would be put into the new one, and break it.
                for more in ["-wal", "-shm"] {
                    let mut name = to.as_os_str().to_owned();
                    name.push(more);
                    match fs::remove_file(name) { Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e), _ => {} }
                }
            }
            fs::rename(f, &to)
        })();
        match done { Ok(()) => moved += 1, Err(e) => say(&format!("could not restore {}: {e}", rel.display())) }
    }
    let _ = fs::remove_dir_all(&from);
    if moved > 0 { say(&format!("Restored {moved} files from the backup.")) }
    moved
}

fn files(dir: &Path, all: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.file_type() { Ok(t) if t.is_dir() => files(&e.path(), all), Ok(t) if t.is_file() => all.push(e.path()), _ => {} }
    }
}

/// The folders, and the files a new one begins with. What is there stays as it is.
pub fn seed(p: &Paths) -> io::Result<()> {
    for d in FOLDERS { fs::create_dir_all(p.data.join(d))? }
    for (name, what) in [("config.yaml", CONFIG), ("instructions.txt", INSTRUCTIONS), (".env", ENV)] { if !p.config(name).exists() { write_whole(&p.config(name), what)? } }
    // Empty is how the first versions came: nobody wrote that.
    if fs::read(p.config("instructions.txt")).is_ok_and(|t| String::from_utf8_lossy(&t).trim().is_empty()) { let _ = write_whole(&p.config("instructions.txt"), INSTRUCTIONS); }
    // Only to be read by people, and always this version's.
    if fs::read(p.config("example.env")).ok().as_deref() != Some(ENV) { let _ = write_whole(&p.config("example.env"), ENV); }
    let _one = config::hold();
    if let Some(Ok(v)) = yaml::read(&p.config("config.yaml")) {
        let mut v = (*v).clone();
        let gone = GONE.iter().filter(|(section, key)| v.get_mut(*section).and_then(|s| s.as_object_mut()).is_some_and(|s| s.shift_remove(*key).is_some())).count();
        if gone > 0 { let _ = yaml::write(&p.config("config.yaml"), &v, false); }
    }
    Ok(())
}

/// The Python app's single .exe unpacks itself (110 MB) each time it starts, and one that was ended rather than closed leaves that
/// behind. A folder in use is never touched: Windows doesn't delete a DLL that a program has loaded, and that is tried first.
pub fn sweep() -> usize { if cfg!(windows) { clear(&temp(), SystemTime::now()) } else { 0 } }

fn clear(temp: &Path, now: SystemTime) -> usize {
    let ours = |d: &Path| d.join("resources").join("config.yaml").is_file() && d.join("webui").is_dir();
    let old = |e: &fs::DirEntry| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).is_ok_and(|ago| ago.as_secs() >= 600));
    fs::read_dir(temp).into_iter().flatten().flatten().filter(|e| {
        let name = e.file_name();
        let hex = name.to_str().and_then(|n| n.strip_prefix("_MEI")).is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_hexdigit()));
        hex && e.file_type().is_ok_and(|t| t.is_dir()) && old(e) && ours(&e.path()) && {
            let mut dlls: Vec<_> = fs::read_dir(e.path()).into_iter().flatten().flatten().map(|f| f.path()).filter(|f| f.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("python3") && n.ends_with(".dll"))).collect();
            // python312.dll before python3.dll: only the first is loaded by every copy that runs.
            dlls.sort_by_key(|f| std::cmp::Reverse(f.as_os_str().len()));
            dlls.iter().all(|f| fs::remove_file(f).is_ok()) && { let _ = fs::remove_dir_all(e.path()); true }
        }
    }).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(name: &str) -> PathBuf { let d = env::temp_dir().join(format!("start-{name}-{}", std::process::id())); let _ = fs::remove_dir_all(&d); fs::create_dir_all(&d).unwrap(); d }

    #[test]
    fn only_one_at_a_time() {
        let d = folder("lock");
        let one = only(&d.join("x.lock"), 0);
        assert!(one.is_some() && only(&d.join("x.lock"), 0).is_none());
        // The one in its place gets it as soon as it is free.
        let at = d.join("x.lock");
        let next = std::thread::spawn(move || only(&at, 5).is_some());
        sleep(Duration::from_millis(100));
        drop(one);
        assert!(next.join().unwrap());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn old_folders_of_the_exe() {
        let d = folder("mei");
        let make = |name: &str, ours: bool| { let f = d.join(name); fs::create_dir_all(f.join("webui")).unwrap(); if ours { fs::create_dir_all(f.join("resources")).unwrap(); fs::write(f.join("resources/config.yaml"), "").unwrap() } fs::write(f.join("python312.dll"), "").unwrap() };
        make("_MEI000034dc2", true);
        make("_MEI11", false);
        make("_MEIxyz", true);
        // A copy may be unpacking itself there now.
        assert_eq!(clear(&d, SystemTime::now()), 0);
        assert_eq!(clear(&d, SystemTime::now() + Duration::from_secs(700)), 1);
        assert!(!d.join("_MEI000034dc2").exists() && d.join("_MEI11/python312.dll").exists() && d.join("_MEIxyz/python312.dll").exists());
        fs::remove_dir_all(d).unwrap();
    }
}
