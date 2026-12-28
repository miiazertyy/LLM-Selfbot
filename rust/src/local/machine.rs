//! What this computer has room for: its memory, its graphics card's, and its disk.
//!
//! A model answers at speed only while all of it sits in memory. The memory is not all its own: Windows, a browser and whatever
//! else is open take about half. Past that the computer pages the model to the disk as it answers, and a reply takes minutes.
use crate::clock;
use std::{env, fs, path::{Path, PathBuf}, process::Stdio, sync::LazyLock, time::Duration};
use tokio::{process::Command, sync::Mutex, time::{sleep, timeout}};

pub const GB: i64 = 1 << 30;

/// tests/contract's made-up computer: its memory, its graphics card's and the room on its disk, in GB. What waits between two
/// looks waits a tenth of it there.
static MADE_UP: LazyLock<Option<Machine>> = LazyLock::new(|| {
    let said = std::env::var("LLMSELFBOT_MACHINE").ok()?;
    let mut n = said.split(',').map(|x| x.trim().parse::<f64>().ok().map(|x| (x * GB as f64) as i64));
    Some(Machine { ram: n.next()??, vram: n.next()??, free: n.next()?? })
});

pub fn made_up() -> bool { MADE_UP.is_some() }
pub async fn nap(secs: f64) { sleep(Duration::from_secs_f64(if made_up() { secs / 10.0 } else { secs })).await }

/// In bytes. Nothing at all is not known.
#[derive(Clone, Copy, Debug)]
pub struct Machine { pub ram: i64, pub vram: i64, pub free: i64 }

impl Machine {
    /// How it is now, with the disk this folder is on.
    pub async fn now(folder: &Path) -> Self { let (ram, vram) = memory().await; Machine { ram, vram, free: free(folder).unwrap_or(0) } }

    /// The memory a model can run in here: most of the graphics card's and about half of the rest.
    pub fn budget(&self) -> i64 { if self.ram == 0 { 0 } else { (self.vram as f64 * 0.85 + self.ram as f64 * 0.5) as i64 } }

    pub fn runs(&self, size: i64) -> bool { let room = self.budget(); room == 0 || need(size) <= room }
}

/// What a model file takes to run: itself, and the room for the conversation and the work.
pub fn need(size: i64) -> i64 { (size as f64 * 1.1 + 1.5 * GB as f64) as i64 }

pub fn gb(n: i64) -> String { format!("{:.1} GB", n as f64 / GB as f64) }

/// This computer's memory and its graphics card's. The card is asked once in ten minutes: it does not change, and asking it
/// takes over a second.
pub async fn memory() -> (i64, i64) {
    if let Some(m) = &*MADE_UP { return (m.ram, m.vram) }
    static CARD: Mutex<Option<(f64, i64)>> = Mutex::const_new(None);
    let mut card = CARD.lock().await;
    let held = card.filter(|(at, _)| clock::now() - at < 600.0);
    let vram = match held { Some((_, n)) => n, None => { let n = nvidia().await; *card = Some((clock::now(), n)); n } };
    (ram(), vram)
}

/// The biggest NVIDIA card's. None: a model runs from the rest of the memory.
async fn nvidia() -> i64 {
    let said = said("nvidia-smi", &["--query-gpu=memory.total", "--format=csv,noheader,nounits"], Duration::from_secs(5)).await.map(|o| o.out).unwrap_or_default();
    said.split_whitespace().filter_map(|x| x.parse::<f64>().ok()).fold(0.0, f64::max) as i64 * (1 << 20)
}

pub struct Said { pub ok: bool, pub code: i32, pub out: String, pub err: String }

/// What a program says, with no window of its own. None: it isn't there, or it took too long and was ended.
pub async fn said(program: impl AsRef<std::ffi::OsStr>, args: &[&str], wait: Duration) -> Option<Said> { run(quiet(program).args(args), wait).await.ok() }

pub async fn run(cmd: &mut Command, wait: Duration) -> std::io::Result<Said> {
    let o = timeout(wait, cmd.stdin(Stdio::null()).kill_on_drop(true).output()).await.map_err(|_| std::io::Error::other("it took too long"))??;
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
    Ok(Said { ok: o.status.success(), code: o.status.code().unwrap_or(-1), out: text(&o.stdout), err: text(&o.stderr) })
}

/// A file, and on Windows one of the Store's own too: opening those says the system can't.
pub fn is_file(p: &Path) -> bool { p.is_file() || cfg!(windows) && fs::symlink_metadata(p).is_ok_and(|m| m.is_file()) }

#[cfg(unix)]
pub fn startable(p: &Path) -> bool { use std::os::unix::fs::PermissionsExt; p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) }
#[cfg(not(unix))]
pub fn startable(p: &Path) -> bool { is_file(p) }

/// A program by its name, where the system looks for one.
pub fn which(name: &str) -> Option<PathBuf> {
    let ends: Vec<String> = if cfg!(windows) { env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()).split(';').filter(|e| !e.is_empty()).map(String::from).collect() } else { vec![String::new()] };
    env::split_paths(&env::var_os("PATH")?).filter(|d| d.is_absolute()).flat_map(|d| ends.iter().map(move |e| d.join(format!("{name}{e}"))).collect::<Vec<_>>()).find(|p| startable(p))
}

pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // no console window
    c
}

#[cfg(unix)]
fn ram() -> i64 { let of = |what| unsafe { libc::sysconf(what) as i64 }.max(0); of(libc::_SC_PAGESIZE) * of(libc::_SC_PHYS_PAGES) }

#[cfg(windows)]
fn ram() -> i64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut s = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut s) } != 0 { s.ullTotalPhys as i64 } else { 0 }
}

/// The room left on the disk this is on.
pub fn free(at: &Path) -> Option<i64> { if let Some(m) = &*MADE_UP { return Some(m.free) } left(at) }

#[cfg(unix)]
fn left(at: &Path) -> Option<i64> {
    use std::os::unix::ffi::OsStrExt;
    let at = std::ffi::CString::new(at.as_os_str().as_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // How wide these numbers are is up to the system.
    #[allow(clippy::unnecessary_cast)]
    unsafe { (libc::statvfs(at.as_ptr(), s.as_mut_ptr()) == 0).then(|| { let s = s.assume_init(); (s.f_bavail as u64).saturating_mul(s.f_frsize as u64) as i64 }) }
}

#[cfg(windows)]
fn left(at: &Path) -> Option<i64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let at: Vec<u16> = at.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    (unsafe { GetDiskFreeSpaceExW(at.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), &mut free) } != 0).then_some(free as i64)
}

/// What a big job took goes back to the computer. Linux's own keeps it, for a next one that may never come.
pub fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe { libc::malloc_trim(0); }
}

/// A server that is started here outlives the app. It must not hold on to the pipe the app reads this program from, which
/// would never close then.
pub fn keep_our_pipes() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation}, System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE}};
        for h in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] { unsafe { SetHandleInformation(GetStdHandle(h), HANDLE_FLAG_INHERIT, 0); } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn this_one() {
        let here = left(&std::env::temp_dir()).unwrap();
        assert!(ram() > GB / 4 && here > 0, "{} {here}", ram());
        assert_eq!(left(Path::new("/nowhere/at/all")), None);
    }
    #[test]
    fn room_for_a_model() {
        let m = Machine { ram: 16 * GB, vram: 0, free: 0 };
        // 14.4 GB on 16 GB of memory: every reply gave up waiting.
        assert!(!m.runs((14.4 * GB as f64) as i64) && m.runs(5 * GB) && Machine { ram: 0, ..m }.runs(99 * GB));
        assert_eq!((m.budget(), Machine { vram: 10 * GB, ..m }.budget(), need(GB)), (8 * GB, (16.5 * GB as f64) as i64, 2_791_728_742));
    }
}
