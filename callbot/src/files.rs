//! Windows' own windows for picking a file.
use std::path::PathBuf;
use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OPENFILENAMEW};

fn ask(title: &str, kinds: &str, name: &str, save: bool) -> Option<PathBuf> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (title, kinds, ext) = (wide(title), wide(kinds), wide("json")); // kinds end with two zeros: one of theirs, one from here
    let mut file: Vec<u16> = name.chars().filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c)).collect::<String>().encode_utf16().take(200).collect();
    file.resize(32_000, 0);
    let mut o: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    (o.lStructSize, o.lpstrTitle, o.lpstrFilter, o.lpstrFile, o.nMaxFile) = (size_of::<OPENFILENAMEW>() as u32, title.as_ptr(), kinds.as_ptr(), file.as_mut_ptr(), file.len() as u32);
    o.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR | if save { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST };
    if save { o.lpstrDefExt = ext.as_ptr() }
    let ok = unsafe { if save { GetSaveFileNameW(&mut o) } else { GetOpenFileNameW(&mut o) } } != 0;
    ok.then(|| String::from_utf16_lossy(&file[..file.iter().position(|c| *c == 0).unwrap_or(0)]).into())
}
pub fn open() -> Option<PathBuf> { ask("Open", "Voices, personalities and setups\0*.json;*.onnx\0", "", false) }
pub fn save(name: &str) -> Option<PathBuf> { ask("Save", "Call Bot files\0*.json\0", &format!("{name}.json"), true) }
