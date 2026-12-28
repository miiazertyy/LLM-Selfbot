//! What this copy of the app is running on (app/utils/device.py), and what doesn't work there, in a sentence each
//! (app/utils/compat.py). Most answers are found out on the spot, not read off a table of systems: a Raspberry Pi with Chromium
//! on it is not told that Snapchat is impossible.
use crate::{accounts, health::program, local::machine::which, paths::Paths, py};
use serde_json::{Map, Value, json};
use std::{env, path::{Path, PathBuf}, sync::LazyLock};

/// Every device there is, its file on a release, and what the page can warn about (scripts/shared_tables.py).
pub static TABLES: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("devices.json")).expect("devices.json"));

/// What only the Python half knows of this copy, said as it starts this one (`told` in system_routes.py). Without it the pages
/// that show it are Python's still.
pub static TOLD: LazyLock<Value> = LazyLock::new(|| env::var("LLMSELFBOT_TOLD").ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default());
pub fn known() -> bool { TOLD.is_object() }

pub struct Device { pub name: &'static str, pub label: &'static str, pub family: &'static str, pub phone: bool, pretend: bool, install: &'static str }

fn given(name: &str) -> String { env::var(name).unwrap_or_default().trim().to_lowercase() }

/// Whether the accounts have to run inside this program: a phone lets no app start another.
pub fn alone() -> bool { given("LLMSELFBOT_INPROCESS") == "1" || matches!(&*given("LLMSELFBOT_SHELL"), "android" | "ios") || cfg!(target_os = "ios") }

/// A program for the other kind of processor runs on Windows on ARM without noticing: the system says what is under it.
#[cfg(windows)]
fn arm() -> bool {
    use windows_sys::Win32::System::{SystemInformation::IMAGE_FILE_MACHINE_ARM64, Threading::{GetCurrentProcess, IsWow64Process2}};
    let (mut own, mut under) = (0, 0);
    unsafe { IsWow64Process2(GetCurrentProcess(), &mut own, &mut under) != 0 && under == IMAGE_FILE_MACHINE_ARM64 }
}
#[cfg(not(windows))]
fn arm() -> bool { cfg!(target_arch = "aarch64") }

fn detect() -> &'static str {
    if cfg!(target_os = "android") { "android" } else if cfg!(target_os = "ios") { "ios" }
    else if cfg!(windows) { if arm() { "windows-arm64" } else { "windows-x64" } }
    else if cfg!(target_os = "macos") { if arm() { "macos-arm64" } else { "macos-x64" } }
    else if arm() { "linux-arm64" } else if cfg!(target_arch = "arm") { "linux-arm" } else { "linux-x64" }
}

/// A program Linux has a browser under. Chrome itself has no build for ARM there.
fn chromium() -> bool {
    env::var("PUPPETEER_EXECUTABLE_PATH").is_ok_and(|p| Path::new(p.trim()).is_file())
        || ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "microsoft-edge"].into_iter().any(|b| which(b).is_some())
}

/// Call Bot: beside the app, or where cargo puts it (app/voice/discordapp.py).
fn call_bot() -> bool {
    let set = env::var("LLMSELFBOT_CALLBOT").unwrap_or_default();
    let here = env::current_dir().unwrap_or_default().join("callbot");
    if set.trim().is_empty() { [here.join("callbot.exe"), here.join("target").join("release").join("callbot.exe")].iter().any(|p| p.is_file()) } else { PathBuf::from(set.trim()).is_file() }
}

/// Why something doesn't work here, two or three words for where that doesn't fit, and what to do about it.
type Trouble = (String, &'static str, Value);

impl Device {
    pub fn here() -> Device {
        let (set, shell) = (given("LLMSELFBOT_DEVICE"), given("LLMSELFBOT_SHELL"));
        let all = TABLES["devices"].as_object().expect("the devices");
        let named = |n: &str| all.get_key_value(n);
        let (name, d) = named(&set).or_else(|| named(&shell).filter(|(_, d)| d["phone"] == true)).or_else(|| named(detect())).expect("a device");
        let text = |k: &str| d[k].as_str().unwrap_or("");
        Device { name, label: text("label"), family: text("family"), phone: d["phone"] == true, pretend: all.contains_key(&set), install: TOLD["install"].as_str().unwrap_or("source") }
    }

    /// What its file on a release has been called, the newest name first.
    pub fn files(&self) -> Vec<&'static str> {
        let key = if self.family != "windows" { self.name } else if self.install == "portable" { "windows-portable" } else { "windows-installer" };
        TABLES["assets"][key].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
    }

    /// How a new version is put in place: "git", "installer", "replace", "download", "sideload" or "none" (app/core/update.py).
    pub fn update(&self) -> &'static str {
        match self.install { "source" => "git", _ if self.files().is_empty() => "none", "installer" => "installer", "portable" | "binary" => "replace", "apk" => "download", "ipa" => "sideload", _ => "none" }
    }

    fn json(&self) -> Value {
        json!({ "name": self.name, "label": self.label, "family": self.family, "phone": self.phone, "install": self.install, "single_process": alone(), "asset": self.files().first(), "update": self.update(), "pretend": self.pretend })
    }

    pub fn trouble(&self, p: &Paths, what: &str) -> Option<Trouble> {
        let (label, real, linux) = (self.label, !self.pretend, self.family == "linux");
        let has = |m: &str| TOLD["has"].as_array().into_iter().flatten().any(|h| h == m);
        let said = |why: &str, tag| Some((why.to_string(), tag, Value::Null));
        let by_command = |why: &str, tag, how: &str| Some((why.to_string(), tag, json!({ "command": how })));
        let on_phone = |why: &str| if self.phone { said(why, "") } else { None };
        match what {
            "discord" if self.name == "ios" && !(real && has("curl_cffi")) => said("Discord doesn't run on iPhone yet.", ""),
            "discord" if real && !(has("discord") && has("curl_cffi")) => said("Discord isn't in this build.", "Not in this build"),
            "discord_many" if self.phone || alone() => said(&format!("One Discord account runs at a time on {}{label}.", if self.name == "ios" { "an " } else { "" }), "One at a time"),
            "browser_login" => on_phone("Needs a computer. Paste a token instead."),
            "whatsapp" => on_phone("WhatsApp needs a computer to run on."),
            "imessage" => on_phone("iMessage needs a computer to run on, and a Mac running BlueBubbles."),
            "minecraft" | "snapchat" | "tiktok" | "instagram" | "x" | "reddit" if self.phone => said(&format!("{} needs a computer.", accounts::platform(what)?.name), ""),
            "snapchat" | "tiktok" | "instagram" | "x" | "reddit" if matches!(self.name, "linux-arm64" | "linux-arm") && !(real && chromium()) =>
                by_command("Needs Chromium. Chrome has no ARM Linux build.", "Needs Chromium", "sudo apt install chromium"),
            "local_start" => on_phone("Phones can't run AI servers. Use one on your network."),
            "voice_messages" if self.phone => said("Needs ffmpeg, which phones don't have.", ""),
            "voice_messages" if real && program(p, "ffmpeg").is_none() => match self.family {
                "windows" => Some(("Needs ffmpeg.".into(), "Needs ffmpeg", json!({ "route": "system", "label": "Get it on System" }))),
                _ => by_command("Needs ffmpeg.", "Needs ffmpeg", &self.get("ffmpeg")),
            },
            "voice_calls" | "local_voice" if self.phone => said("Needs a computer.", ""),
            "voice_calls" if real && !(has("davey") && has("nacl")) => by_command("Needs davey and PyNaCl.", "Needs davey", "pip install davey pynacl"),
            "discord_app" if self.family != "windows" => said("Needs Windows, with the Discord app.", "Windows only"),
            "discord_app" if real && !call_bot() => said("This copy came without its call program.", ""),
            // An iPhone makes JPEGs of its photos as they are picked.
            "heic" if self.name != "ios" && if self.pretend { self.phone } else { !has("pillow_heif") } => said("HEIC photos can't be opened here. Save them as JPEG.", "No HEIC"),
            "files_save" => on_phone(&format!("Can't save files in the {label} app.")),
            // Its web view does nothing unless the app gives it a picker, which it says it has when it does.
            "files_pick" if self.name == "android" && env::var("LLMSELFBOT_FILE_PICKER").unwrap_or_default().is_empty() => said("Can't pick files in the Android app yet. Use a computer.", ""),
            "folders" if self.phone => said("No file manager to open it in.", ""),
            "folders" if linux && real && which("xdg-open").is_none() => said("No file manager to open it in.", "No file manager"),
            "update" => match self.update() {
                "sideload" => said("iPhone apps can't update themselves. Reinstall the new IPA with AltStore or SideStore.", ""),
                "none" => said(&format!("No build for {label} is published, so it can't update itself."), "No build"),
                _ => None,
            },
            "background" => match self.name {
                "ios" => said("iOS pauses apps in the background. Keep it open.", "Keep it open"),
                "android" => said("Android may stop it in the background. Keep it open or turn off battery saving for it.", "Keep it open"),
                _ => None,
            },
            _ => None,
        }
    }

    /// The command that gets a program from the system.
    pub fn get(&self, package: &str) -> String { format!("{} install {package}", if self.family == "macos" { "brew" } else { "sudo apt" }) }

    /// This device, and all that doesn't work on it.
    pub fn report(&self, p: &Paths) -> Value {
        let mut missing = Map::new();
        for (what, title) in TABLES["features"].as_object().into_iter().flatten() {
            let Some((why, tag, fix)) = self.trouble(p, what) else { continue };
            let mut v = json!({ "label": title, "tag": if tag.is_empty() { format!("Not on {}", self.label) } else { tag.into() }, "why": why });
            if !fix.is_null() { v["fix"] = fix }
            missing.insert(what.clone(), v);
        }
        json!({ "device": self.json(), "missing": missing })
    }
}

/// A word of what the Python half said.
pub fn told(k: &str) -> String { py::text_or_empty(&TOLD[k]) }

#[cfg(test)]
mod tests {
    use super::*;
    fn one(name: &'static str, install: &'static str) -> Device {
        let d = &TABLES["devices"][name];
        Device { name, label: d["label"].as_str().unwrap(), family: d["family"].as_str().unwrap(), phone: d["phone"] == true, pretend: true, install }
    }
    #[test]
    fn how_each_is_updated() {
        let of = |n, how| { let d = one(n, how); (d.files().first().copied().unwrap_or(""), d.update()) };
        assert_eq!([of("windows-x64", "installer"), of("windows-arm64", "portable"), of("linux-arm64", "binary")], [("LLMSelfbotSetup.exe", "installer"), ("LLMSelfbot-portable.exe", "replace"), ("LLMSelfbot-linux-aarch64", "replace")]);
        assert_eq!([of("macos-x64", "binary"), of("macos-x64", "source"), of("android", "apk"), of("ios", "ipa")], [("", "none"), ("", "git"), ("LLMSelfbot-android.apk", "download"), ("LLMSelfbot-ios.ipa", "sideload")]);
        assert!(TABLES["devices"].get(detect()).is_some());
    }
    #[test]
    fn what_a_phone_lacks() {
        let p = Paths { data: env::temp_dir() };
        let missing = |d: Device| d.report(&p)["missing"].as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
        assert_eq!(missing(one("linux-x64", "source")), "discord_app");
        assert_eq!(missing(one("windows-x64", "installer")), "");
        assert_eq!(missing(one("ios", "ipa")), "discord discord_many browser_login snapchat tiktok instagram x reddit whatsapp minecraft imessage local_start voice_messages voice_calls discord_app local_voice files_save folders update background");
    }
}
