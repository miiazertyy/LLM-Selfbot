#![windows_subsystem = "windows"] // no console behind the window
use callbot::{bridge, engine::{self, Engine}, ui};
use eframe::egui;
use std::{path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering}}};
use windows_sys::Win32::{Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM}, System::Threading::*, UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn oops(text: &str) { unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Call Bot").as_ptr(), MB_ICONERROR) }; }

/// Already open: bring that one to the front instead.
unsafe extern "system" fn raise(w: HWND, _: LPARAM) -> i32 {
    let mut b = [0u16; 200];
    let n = unsafe { GetWindowTextW(w, b.as_mut_ptr(), 200) };
    if !String::from_utf16_lossy(&b[..n.max(0) as usize]).ends_with("· Call Bot") { return 1 }
    unsafe { ShowWindow(w, SW_RESTORE); SetForegroundWindow(w) };
    0
}

/// Ctrl+Alt+M mutes from any window. Gives back whether it got that key.
fn mute_key(e: Arc<Engine>) -> Arc<AtomicBool> {
    let got = Arc::new(AtomicBool::new(false));
    let ok = got.clone();
    std::thread::spawn(move || unsafe {
        if RegisterHotKey(std::ptr::null_mut(), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'M' as u32) == 0 { return }
        ok.store(true, Ordering::Relaxed);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 { if m.message == WM_HOTKEY { e.toggle_mute() } }
    });
    got
}

/// No window: LLM-Selfbot started it, and has its own pages for it.
fn bridged(home: Option<PathBuf>, settings: Option<PathBuf>, test: bool) {
    let fail = |why: String| println!("{}", serde_json::json!({ "t": "error", "of": "start", "text": why }));
    let (Some(home), Some(settings)) = (home, settings) else { return fail("--bridge needs --home and --settings".into()) };
    unsafe {
        CreateMutexW(std::ptr::null(), 0, wide(if test { "CallBotTest" } else { "CallBot" }).as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS { return fail("Call Bot is already open in its own window. Close that one first.".into()) }
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    }
    match std::fs::create_dir_all(&home).and_then(|_| Engine::new(&home, settings)) { Ok(e) => { if !test { mute_key(e.clone()); } bridge::run(e) } Err(e) => fail(format!("It couldn't start: {e}")) }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    engine::try_voice(&args);
    let after = |what: &str| args.iter().position(|a| a == what).and_then(|i| args.get(i + 1)).map(PathBuf::from);
    if args.iter().any(|a| a == "--bridge") { return bridged(after("--home"), after("--settings"), args.iter().any(|a| a == "--test")) }
    let test = after("--settings");
    unsafe {
        CreateMutexW(std::ptr::null(), 0, wide(if test.is_some() { "CallBotTest" } else { "CallBot" }).as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS { EnumWindows(Some(raise), 0); return }
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS); // your game goes first
    }
    let testing = test.is_some(); // tests run off-screen, so they never jump in front of a game
    let home = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("CallBot");
    if let Err(e) = std::fs::create_dir_all(&home) { return oops(&format!("The app couldn't make its folder:\n\n{}\n{e}", home.display())) }
    let engine = match Engine::new(&home, test.unwrap_or_else(|| home.join("settings.json"))) { Ok(e) => e, Err(e) => return oops(&format!("The app couldn't start:\n\n{e}")) };

    let hotkey = mute_key(engine.clone());

    let mut view = egui::ViewportBuilder::default().with_title("Call Bot").with_inner_size([1200.0, 780.0]).with_min_inner_size([960.0, 640.0]);
    if testing { view = view.with_position([-4000.0, 200.0]).with_active(false).with_taskbar(false) }
    if let Ok(i) = eframe::icon_data::from_png_bytes(include_bytes!(concat!(env!("OUT_DIR"), "/icon.png"))) { view = view.with_icon(i) }
    let options = eframe::NativeOptions { viewport: view, centered: !testing, persist_window: false, ..Default::default() };
    if let Err(e) = eframe::run_native("Call Bot", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc, engine, hotkey))))) { oops(&format!("The window couldn't open:\n\n{e}")) }
}
