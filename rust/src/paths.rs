//! Where everything is kept: the same folder as the Python app (app/utils/paths.py), found the same way.
use std::{env, fs, io, path::{Path, PathBuf}, sync::atomic::{AtomicU32, Ordering::Relaxed}};

#[derive(Clone, Debug)]
pub struct Paths { pub data: PathBuf }

impl Paths {
    pub fn find() -> Self {
        let exe = env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
        Paths { data: pick(&exe, env::var("LLMSELFBOT_DATA_DIR").ok(), env::var_os("APPDATA").map(PathBuf::from), env::home_dir()) }
    }
    pub fn config(&self, name: &str) -> PathBuf { self.data.join("config").join(name) }
}

fn pick(exe: &Path, given: Option<String>, appdata: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    if let Some(d) = given.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()) { return d.into() }
    let portable = exe.join("portable");
    if portable.is_dir() { return portable }
    if exe.join("portable.txt").exists() { return exe.join("data") }
    appdata.filter(|p| !p.as_os_str().is_empty()).or(home).unwrap_or_default().join("LLMSelfbot")
}

/// Written beside it and then put in its place: a crash or a full disk leaves the old file whole.
pub fn write_whole(path: &Path, text: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(dir) = path.parent() { fs::create_dir_all(dir)? }
    // Two at once each have their own.
    static ONE: AtomicU32 = AtomicU32::new(0);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}-{}.tmp", std::process::id(), ONE.fetch_add(1, Relaxed)));
    let new = path.with_file_name(name);
    fs::write(&new, text)?;
    // Windows says no while someone else is reading the old one; they are done in a moment.
    let mut tries = 0;
    loop {
        match fs::rename(&new, path) {
            Ok(()) => return Ok(()),
            Err(e) if tries == 20 => { let _ = fs::remove_file(&new); return Err(e) }
            Err(_) => { tries += 1; std::thread::sleep(std::time::Duration::from_millis(15)) }
        }
    }
}

/// Windows holds on to a file a moment longer than the one who had it open, so what it won't do is tried again for three seconds.
pub fn patiently(mut does: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..10 { if does().is_ok() { return Ok(()) } std::thread::sleep(std::time::Duration::from_millis(300)); }
    does()
}
/// A folder, with all that is in it. One that isn't there is fine.
pub fn gone(dir: &Path) -> io::Result<()> { match fs::remove_dir_all(dir) { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e), _ => Ok(()) } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_same_folder_as_before() {
        let box_ = env::temp_dir().join(format!("paths-{}", std::process::id()));
        fs::create_dir_all(&box_).unwrap();
        let (app, home) = (Some(PathBuf::from("/a")), Some(PathBuf::from("/h")));
        assert_eq!(pick(&box_, Some(" /given ".into()), app.clone(), home.clone()), Path::new("/given"));
        assert_eq!(pick(&box_, Some(" ".into()), app.clone(), home.clone()), Path::new("/a/LLMSelfbot"));
        assert_eq!(pick(&box_, None, None, home.clone()), Path::new("/h/LLMSelfbot"));
        fs::write(box_.join("portable.txt"), "").unwrap();
        assert_eq!(pick(&box_, None, app.clone(), home.clone()), box_.join("data"));
        fs::create_dir(box_.join("portable")).unwrap();
        assert_eq!(pick(&box_, None, app, home), box_.join("portable"));
        fs::remove_dir_all(box_).unwrap();
    }
    #[test]
    fn a_file_is_replaced_whole() {
        let f = env::temp_dir().join(format!("whole-{}", std::process::id())).join("a").join("b.txt");
        write_whole(&f, "one").unwrap();
        write_whole(&f, "two").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "two");
        assert_eq!(fs::read_dir(f.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(f.parent().unwrap().parent().unwrap()).unwrap();
    }
}
