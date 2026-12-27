//! A stand-in for Discord's window: real Windows buttons with the names Discord gives them, and its green ring.
//! Told what to do line by line: "ring Lucas", "ring? Lucas" (buttons with names nobody knows), "call lucas,sam", "talk lucas", "talk", "idle".
use std::sync::Mutex;
use windows::{Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*}, core::{HSTRING, PCWSTR, w}};

struct Thing { w: isize, name: String, at: [i32; 4] }
static ALL: Mutex<Vec<Thing>> = Mutex::new(vec![]);
static TALKS: Mutex<String> = Mutex::new(String::new());
const TOLD: u32 = WM_APP + 1;

fn add(to: HWND, class: PCWSTR, name: &str, at: [i32; 4]) {
    let w = unsafe { CreateWindowExW(Default::default(), class, &HSTRING::from(name), WS_CHILD | WS_VISIBLE, at[0], at[1], at[2], at[3], Some(to), None, None, None) }.expect("child");
    ALL.lock().unwrap().push(Thing { w: w.0 as isize, name: name.into(), at });
}
fn set(win: HWND, line: &str) {
    let (what, who) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    *TALKS.lock().unwrap() = if what == "talk" { who.into() } else { String::new() };
    if what != "talk" {
        for t in std::mem::take(&mut *ALL.lock().unwrap()) { let _ = unsafe { DestroyWindow(HWND(t.w as _)) }; }
        add(win, w!("BUTTON"), "User Settings", [10, 640, 120, 30]);
        match what {
            "ring" => { add(win, w!("STATIC"), who, [420, 200, 160, 24]); add(win, w!("STATIC"), "Incoming Call...", [420, 230, 160, 24]); add(win, w!("BUTTON"), "Dismiss", [420, 270, 70, 30]); add(win, w!("BUTTON"), "Join Call", [510, 270, 70, 30]) }
            "ring?" => { add(win, w!("STATIC"), who, [420, 200, 160, 24]); add(win, w!("BUTTON"), "Pick up the call", [510, 270, 120, 30]) }
            "call" => {
                for (i, p) in who.split(',').enumerate() { add(win, w!("BUTTON"), &format!("Call tile, {p}"), [60 + 300 * i as i32, 80, 260, 160]) }
                add(win, w!("BUTTON"), "Disconnect", [440, 600, 100, 34]);
            }
            _ => {}
        }
    }
    let _ = unsafe { RedrawWindow(Some(win), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW) };
}
unsafe extern "system" fn proc(win: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    match m {
        TOLD => { let line = unsafe { Box::from_raw(b.0 as *mut String) }; set(win, &line) }
        WM_COMMAND => {
            let name = ALL.lock().unwrap().iter().find(|t| t.w == b.0).map(|t| t.name.clone());
            if let Some(n) = name { println!("{n}"); match n.as_str() { "Join Call" => set(win, "call the bot,Lucas"), "Disconnect" | "Dismiss" => set(win, "idle"), _ => {} } }
        }
        WM_PAINT => unsafe {
            let mut p = PAINTSTRUCT::default();
            let dc = BeginPaint(win, &mut p);
            let green = CreateSolidBrush(COLORREF(60 | 158 << 8 | 97 << 16));
            let who = TALKS.lock().unwrap().clone();
            for t in ALL.lock().unwrap().iter().filter(|t| !who.is_empty() && t.name.strip_prefix("Call tile, ").is_some_and(|n| who.split(',').any(|w| w == n))) {
                let [x, y, w, h] = t.at;
                FillRect(dc, &RECT { left: x - 4, top: y - 4, right: x + w + 4, bottom: y + h + 4 }, green);
            }
            let _ = DeleteObject(green.into());
            let _ = EndPaint(win, &p);
        },
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(win, m, a, b) },
    }
    LRESULT(0)
}
fn main() -> windows::core::Result<()> {
    unsafe {
        let class = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: w!("Zed::Window"), hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), ..Default::default() };
        RegisterClassW(&class);
        let win = CreateWindowExW(Default::default(), class.lpszClassName, w!("Discord PTB"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE, 20, 20, 1000, 720, None, None, None, None)?;
        set(win, "idle");
        let at = win.0 as isize;
        std::thread::spawn(move || { for l in std::io::stdin().lines().map_while(Result::ok) { let _ = PostMessageW(Some(HWND(at as _)), TOLD, WPARAM(0), LPARAM(Box::into_raw(Box::new(l)) as isize)); } std::process::exit(0) });
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
    }
    Ok(())
}
