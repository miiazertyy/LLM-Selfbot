//! Sees screen shares on the bot's Discord. Discord tells Windows (for screen readers) where each stream is,
//! so only the stream itself gets captured: never messages, names or servers.
use std::ffi::c_void;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, RECT},
        Graphics::Gdi::*,
        Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
        System::{Com::*, Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW}},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
    core::{BOOL, Interface, PWSTR},
};

const TILE: &str = "Call tile, stream, ";
const PERSON: &str = "Call tile, ";
const FULL_CONTENT: u32 = 2; // also draws windows that are behind other ones
/// What the button to pick up can be called, and the one next to it that has to be there too.
const PICK_UP: [&str; 7] = ["Join Call", "Answer", "Answer Call", "Accept", "Accept Call", "Accept Voice Call", "Join Voice Call"];
const REFUSE: [&str; 6] = ["Dismiss", "Decline", "Decline Call", "Ignore", "Reject", "Dismiss Call"];

#[derive(Clone, PartialEq, Debug)]
pub struct Stream { pub who: String, pub watched: bool, window: isize, left: i32, top: i32, width: i32, height: i32 }

impl Stream { /// For the window test, which must not show anyone's real screen.
    pub fn demo(who: &str, watched: bool) -> Self { Self { who: who.into(), watched, window: 0, left: 0, top: 0, width: 0, height: 0 } }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Found { pub open: bool, pub minimised: bool, pub in_call: bool, pub streams: Vec<Stream>, pub people: Vec<Tile> }

/// Someone's place in the call, where Discord draws a green ring while they talk.
#[derive(Clone, PartialEq, Debug)]
pub struct Tile { pub who: String, window: isize, x: i32, y: i32, w: i32, h: i32, size: (i32, i32) }

/// A finished picture: the file for the model, and small pixels for the window.
pub struct Picture { pub who: String, pub jpeg: Vec<u8>, pub width: usize, pub height: usize, pub rgba: Vec<u8> }

pub struct Eyes { ui: IUIAutomation, buttons: IUIAutomationCondition, words: IUIAutomationCondition, cache: IUIAutomationCacheRequest }

struct Button { name: String, r: RECT, el: IUIAutomationElement }

impl Eyes {
    /// Has to be used on the thread that made it.
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let buttons = ui.CreatePropertyCondition(UIA_ControlTypePropertyId, &UIA_ButtonControlTypeId.0.into())?;
            let words = ui.CreatePropertyCondition(UIA_ControlTypePropertyId, &UIA_TextControlTypeId.0.into())?;
            let cache = ui.CreateCacheRequest()?;
            cache.AddProperty(UIA_NamePropertyId)?;
            cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
            Ok(Self { ui, buttons, words, cache })
        }
    }

    fn list(&self, w: HWND) -> Vec<Button> { self.find(w, &self.buttons) }
    fn find(&self, w: HWND, what: &IUIAutomationCondition) -> Vec<Button> {
        let mut out = Vec::new();
        unsafe {
            let Ok(all) = self.ui.ElementFromHandle(w).and_then(|root| root.FindAllBuildCache(TreeScope_Descendants, what, &self.cache)) else { return out };
            for i in 0..all.Length().unwrap_or(0) {
                let Ok(el) = all.GetElement(i) else { continue };
                if let (Ok(name), Ok(r)) = (el.CachedName(), el.CachedBoundingRectangle()) { out.push(Button { name: name.to_string(), r, el }) }
            }
        }
        out
    }

    /// Who's sharing, and whether the bot's account is watching.
    pub fn look(&self, app: &str) -> Found {
        let mut f = Found::default();
        for w in windows_of(app) {
            f.open = true;
            if unsafe { IsIconic(w) }.as_bool() { f.minimised = true; continue }
            let mut at = RECT::default();
            if unsafe { GetWindowRect(w, &mut at) }.is_err() { continue }
            let all = self.list(w);
            f.in_call |= all.iter().any(|b| b.name == "Disconnect" || b.name == "Stop Watching");
            for t in all.iter().filter(|b| b.name.starts_with(PERSON) && !b.name.starts_with(TILE)) {
                let who = t.name[PERSON.len()..].trim().to_string();
                let (w2, h) = (t.r.right - t.r.left, t.r.bottom - t.r.top);
                if w2 > 60 && h > 40 && !f.people.iter().any(|p| p.who == who) { f.people.push(Tile { who, window: w.0 as isize, x: t.r.left - at.left, y: t.r.top - at.top, w: w2, h, size: (at.right - at.left, at.bottom - at.top) }) }
            }
            for t in all.iter().filter(|b| b.name.starts_with(TILE)) {
                let closed = all.iter().any(|b| b.name == "Watch Stream" && inside(&t.r, &b.r));
                let (width, height) = (t.r.right - t.r.left, t.r.bottom - t.r.top);
                if width < 40 || height < 40 { continue }
                let s = Stream { who: t.name[TILE.len()..].trim().into(), watched: !closed, window: w.0 as isize, left: t.r.left - at.left, top: t.r.top - at.top, width, height };
                if !f.streams.iter().any(|o| o.who == s.who && o.watched) { f.streams.retain(|o| o.who != s.who); f.streams.push(s) }
            }
        }
        if !f.streams.is_empty() { f.minimised = false }
        f
    }

    /// Presses “Watch Stream” or “Stop Watching”. Doesn't bring Discord to the front.
    pub fn watch(&self, app: &str, who: &str, on: bool) -> bool {
        windows_of(app).into_iter().any(|w| {
            let all = self.list(w);
            let Some(tile) = all.iter().find(|b| b.name.strip_prefix(TILE).is_some_and(|n| n.trim() == who)) else { return false };
            let hit = all.iter().find(|b| if on { b.name == "Watch Stream" && inside(&tile.r, &b.r) } else { b.name == "Stop Watching" });
            hit.is_some_and(press)
        })
    }

    /// Someone's calling the bot: what's written around the button to pick up, closest first. Their name is in there.
    pub fn ringing(&self, app: &str) -> Option<Vec<String>> {
        windows_of(app).into_iter().find_map(|w| {
            let all = self.list(w);
            let b = pick_up_button(&all)?;
            let mut words: Vec<(i32, String)> = self.find(w, &self.words).into_iter().filter(|t| !t.name.trim().is_empty()).map(|t| (far(&t.r, &b.r), t.name.trim().to_string())).filter(|t| t.0 < 500).collect();
            words.sort_by_key(|t| t.0);
            Some(words.into_iter().map(|t| t.1).filter(|t| !t.to_lowercase().contains("incoming")).take(8).collect())
        })
    }
    pub fn pick_up(&self, app: &str) -> bool { windows_of(app).into_iter().any(|w| pick_up_button(&self.list(w)).is_some_and(press)) }
    pub fn hang_up(&self, app: &str) -> bool { windows_of(app).into_iter().any(|w| self.list(w).iter().find(|b| b.name == "Disconnect").is_some_and(press)) }
    /// Every button's name, to find out what a new one is called.
    pub fn names(&self, app: &str) -> Vec<String> { windows_of(app).into_iter().flat_map(|w| self.list(w)).map(|b| b.name).filter(|n| !n.trim().is_empty()).collect() }
}

fn press(b: &Button) -> bool { unsafe { b.el.GetCurrentPattern(UIA_InvokePatternId).and_then(|p| p.cast::<IUIAutomationInvokePattern>()).and_then(|p| p.Invoke()).is_ok() } }
fn far(a: &RECT, b: &RECT) -> i32 { ((a.left + a.right - b.left - b.right) / 2).abs().max(((a.top + a.bottom - b.top - b.bottom) / 2).abs()) }
/// "Join Call" alone can also be a call that's already going on, so the button to refuse has to be right next to it.
fn pick_up_button(all: &[Button]) -> Option<&Button> { all.iter().filter(|b| PICK_UP.contains(&b.name.trim())).find(|b| all.iter().any(|r| REFUSE.contains(&r.name.trim()) && far(&r.r, &b.r) < 400)) }

fn inside(a: &RECT, b: &RECT) -> bool {
    let (x, y) = ((b.left + b.right) / 2, (b.top + b.bottom) / 2);
    x >= a.left && x <= a.right && y >= a.top && y <= a.bottom
}

/// Open windows of one Discord: “Discord”, “DiscordCanary” or “DiscordPTB”.
fn windows_of(app: &str) -> Vec<HWND> {
    unsafe extern "system" fn add(w: HWND, l: LPARAM) -> BOOL {
        if unsafe { IsWindowVisible(w) }.as_bool() { unsafe { (*(l.0 as *mut Vec<HWND>)).push(w) } }
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut all as isize)) };
    let want = format!("\\{app}.exe").to_lowercase();
    all.retain(|w| exe_of(*w).to_lowercase().ends_with(&want));
    all
}

fn exe_of(w: HWND) -> String {
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(w, Some(&mut id));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) else { return String::new() };
        let (mut b, mut n) = ([0u16; 600], 600);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if ok { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() }
    }
}

/// A picture of the stream only. None while it's black or still loading.
pub fn picture(s: &Stream) -> Option<Picture> {
    let (w, h, bgra) = grab(s)?;
    let mean = bgra.chunks_exact(4).step_by(97).map(|p| (p[0] as u32 + p[1] as u32 + p[2] as u32) / 3).collect::<Vec<_>>();
    let (low, high) = (*mean.iter().min()?, *mean.iter().max()?);
    if high - low < 6 { return None }
    let rgb = image::RgbImage::from_fn(w as u32, h as u32, |x, y| { let i = (y as usize * w + x as usize) * 4; image::Rgb([bgra[i + 2], bgra[i + 1], bgra[i]]) });
    let big = if w > 1280 { image::imageops::resize(&rgb, 1280, (h * 1280 / w).max(1) as u32, image::imageops::FilterType::Triangle) } else { rgb };
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 78).encode_image(&big).ok()?;
    let k = (640.0 / big.width() as f32).min(1.0);
    let small = image::imageops::thumbnail(&big, ((big.width() as f32 * k) as u32).max(1), ((big.height() as f32 * k) as u32).max(1));
    let rgba = small.pixels().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    Some(Picture { who: s.who.clone(), jpeg, width: small.width() as usize, height: small.height() as usize, rgba })
}

/// Whose ring is lit right now. None if the tiles can't be seen.
pub fn talking(tiles: &[Tile]) -> Option<Vec<String>> {
    let first = tiles.first()?;
    shoot(first.window, |fw, fh, all| {
        if (fw, fh) != first.size { return None } // the window was resized, so the tiles moved
        let green = |x: i32, y: i32| {
            if x < 0 || y < 0 || x >= fw || y >= fh { return false }
            let i = ((y * fw + x) * 4) as usize;
            let (b, g, r) = (all[i] as f32, all[i + 1] as f32, all[i + 2] as f32);
            g > 110.0 && g > r * 1.5 && g > b * 1.25
        };
        let lit = |t: &&Tile| [3, 5, 7].iter().map(|k| t.x + t.w * k / 10).flat_map(|x| [t.y, t.y + t.h].map(|y| (-2..3).any(|d| green(x, y + d)))).filter(|g| *g).count() >= 4;
        Some(tiles.iter().filter(lit).map(|t| t.who.clone()).collect())
    })?
}

fn grab(s: &Stream) -> Option<(usize, usize, Vec<u8>)> {
    shoot(s.window, |fw, fh, all| {
        let (x, y) = (s.left.clamp(0, fw), s.top.clamp(0, fh));
        let (cw, ch) = (s.width.min(fw - x), s.height.min(fh - y));
        if cw < 40 || ch < 40 { return None }
        let mut v = Vec::with_capacity((cw * ch * 4) as usize);
        for row in y..y + ch { let a = ((row * fw + x) * 4) as usize; v.extend_from_slice(&all[a..a + cw as usize * 4]) }
        Some((cw as usize, ch as usize, v))
    })?
}

/// Draws a window into memory, even if it's behind others, and hands over the pixels.
fn shoot<R>(window: isize, read: impl FnOnce(i32, i32, &[u8]) -> R) -> Option<R> {
    unsafe {
        let w = HWND(window as *mut c_void);
        let mut at = RECT::default();
        GetWindowRect(w, &mut at).ok()?;
        let (fw, fh) = (at.right - at.left, at.bottom - at.top);
        if fw < 40 || fh < 40 || IsIconic(w).as_bool() { return None }
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: fw, biHeight: -fh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(screen), &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(None, screen);
        let mut out = None;
        if let Ok(bmp) = bmp {
            let old = SelectObject(dc, bmp.into());
            if PrintWindow(w, dc, PRINT_WINDOW_FLAGS(FULL_CONTENT)).as_bool() && !bits.is_null() {
                let _ = GdiFlush();
                out = Some(read(fw, fh, std::slice::from_raw_parts(bits.cast::<u8>(), (fw * fh * 4) as usize)));
            }
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(dc);
        out
    }
}
