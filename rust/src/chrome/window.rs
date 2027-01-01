//! A browser's window, as the computer has it: in the taskbar or not, and what is left of one from before.
//!
//! Hiding it outright would stop it drawing, and a page that isn't drawn answers nothing. A tool window off the screen is still shown as
//! far as Windows goes, and is in neither the taskbar nor Alt+Tab.
use std::path::Path;

#[cfg(windows)]
mod win {
    use std::ptr::null;
    use windows_sys::Win32::{Foundation::{CloseHandle, HWND, LPARAM}, System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess}, UI::WindowsAndMessaging::*};

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
    fn read(f: impl FnOnce(*mut u16, i32) -> i32) -> String { let mut b = [0; 1024]; let n = f(b.as_mut_ptr(), b.len() as i32); String::from_utf16_lossy(&b[..n.max(0) as usize]) }
    fn of(h: HWND) -> u32 { let mut id = 0; unsafe { GetWindowThreadProcessId(h, &mut id) }; id }

    struct Ask { pid: u32, on: bool, seen: u32 }
    unsafe extern "system" fn each(h: HWND, p: LPARAM) -> i32 {
        let ask = unsafe { &mut *(p as *mut Ask) };
        // Its own windows, not the invisible helpers beside them.
        let its = of(h) == ask.pid && unsafe { IsWindowVisible(h) } != 0 && read(|b, n| unsafe { GetClassNameW(h, b, n) }).starts_with("Chrome_WidgetWin") && unsafe { GetWindowTextLengthW(h) } > 0;
        if !its { return 1 }
        ask.seen += 1;
        let was = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) };
        let (tool, app) = (WS_EX_TOOLWINDOW as isize, WS_EX_APPWINDOW as isize);
        let new = if ask.on { was & !tool | app } else { was & !app | tool };
        // The taskbar looks when a window is shown.
        if new != was { unsafe { ShowWindow(h, SW_HIDE); SetWindowLongPtrW(h, GWL_EXSTYLE, new); ShowWindow(h, SW_SHOWNA); } }
        1
    }
    pub fn taskbar(pid: u32, on: bool) -> bool { let mut ask = Ask { pid, on, seen: 0 }; unsafe { EnumWindows(Some(each), &raw mut ask as LPARAM) }; ask.seen > 0 }

    /// Chrome has a window nobody sees that is called like its profile, for the next one that is started on it.
    pub fn close_on(profile: &str) {
        let (plain, class) = (|s: &str| s.replace('/', "\\").trim_end_matches('\\').to_lowercase(), wide("Chrome_MessageWindow"));
        let (mut h, mut held) = (null::<u8>() as HWND, vec![]);
        loop {
            h = unsafe { FindWindowExW(HWND_MESSAGE, h, class.as_ptr(), null()) };
            if h.is_null() { break }
            if plain(&read(|b, n| unsafe { GetWindowTextW(h, b, n) })) == plain(profile) { held.push(of(h)) }
        }
        for pid in held {
            let p = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
            if !p.is_null() { unsafe { TerminateProcess(p, 1); CloseHandle(p); } }
        }
    }
}

/// Its windows taken out of the taskbar and Alt+Tab, or put back. Whether there was one; always true where there is nothing to do.
pub(super) async fn taskbar(pid: u32, on: bool) -> bool {
    #[cfg(windows)]
    return tokio::task::spawn_blocking(move || win::taskbar(pid, on)).await.unwrap_or(false);
    #[cfg(not(windows))]
    { let _ = (pid, on); true }
}

/// Ends the browser that is open on this profile, if there is one. Only that one: it says itself which profile it has.
pub(super) async fn close_on(profile: &Path) {
    let on = profile.to_string_lossy().into_owned();
    #[cfg(windows)]
    let _ = tokio::task::spawn_blocking(move || win::close_on(&on)).await;
    #[cfg(unix)]
    {
        // Its lock leads to "computer-number". The number may be another program's by now, so what it was started with has to fit.
        let held = std::fs::read_link(profile.join("SingletonLock")).ok().and_then(|l| l.to_str()?.rsplit_once('-')?.1.parse::<i32>().ok()).filter(|n| *n > 1);
        let Some(pid) = held else { return };
        let what = crate::local::machine::quiet(Path::new("ps")).args(["-p", &pid.to_string(), "-o", "args="]).output().await;
        if what.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("--user-data-dir={on}"))) { unsafe { libc::kill(pid, libc::SIGKILL) }; }
    }
}
