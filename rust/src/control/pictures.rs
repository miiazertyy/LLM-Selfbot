//! The pictures, from the control bot: looking through them, adding some, and an account's own picture and banner.
use super::{As, Control, Did, Msg, On, api::{File, buttons, parts}};
use crate::{db, gallery::{self, lock, names, stem}, personas, py};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::Arc, time::Duration};
use tokio::time::{sleep, timeout};

/// How long an album takes to come in: each of its pictures is a message of its own.
const ALBUM: Duration = Duration::from_millis(1200);
const KINDS: [&str; 5] = ["jpg", "jpeg", "png", "gif", "webp"];

/// The picture in a message: the biggest there is of it, or a file that is one.
fn picture(m: &Value) -> Option<(String, String)> {
    let id = |v: &Value| v["file_id"].as_str().map(String::from);
    if let Some(p) = m["photo"].as_array().and_then(|a| a.last()) { return Some((id(p)?, "upload.jpg".into())) }
    let (d, name) = (&m["document"], py::text_or_empty(&m["document"]["file_name"]));
    if !d["mime_type"].as_str().is_some_and(|k| k.starts_with("image/")) && !KINDS.contains(&&*gallery::ending(&name)) { return None }
    Some((id(d)?, if name.is_empty() { "upload.png".into() } else { name }))
}

/// One of them, with what is shown along with it: which it is of how many, and the buttons to the ones beside it.
struct Shown { name: String, text: String, keys: Value, data: Arc<Vec<u8>> }
impl Shown {
    fn film(&self) -> bool { gallery::is_video(&self.name) }
    fn file(&self, field: &'static str) -> Option<File> { Some((field, self.name.clone(), self.data.clone())) }
}

impl Control {
    async fn shown(&self, at: usize) -> Result<Shown, Option<usize>> {
        self.away(move |c| {
            let (who, folder) = (c.persona(), personas::pictures(&c.paths, &c.persona()));
            let all = names(&folder);
            let name = all.get(at).cloned().ok_or(Some(all.len()))?;
            let (said, path) = (db::pictures(&db::open(&c.paths), &who).remove(&name).map(|p| p.description).filter(|d| !d.is_empty()).unwrap_or("(no description)".into()), folder.join(&name));
            let mut text = format!("🖼 {name}, {}/{}\n\n{said}", at + 1, all.len());
            if text.chars().count() > 1024 { text = format!("{}…", py::cut(&text, 1021)) }
            let mut keys = Vec::new();
            if at > 0 { keys.push(("◀ Prev".into(), format!("imgls:{}", at - 1))) }
            if at + 1 < all.len() { keys.push(("Next ▶".into(), format!("imgls:{}", at + 1))) }
            keys.push(("🗑 Delete".into(), format!("imgdel:{at}")));
            let data = Arc::new(fs::read(&path).map_err(|_| None)?);
            Ok(Shown { name, text, keys: buttons(keys), data })
        }).await
    }

    pub(super) async fn browse(&self, m: &Msg) -> Did {
        match self.shown(0).await { Ok(s) => self.show(m, &s).await, Err(Some(_)) => self.tell(m, "No images saved yet.").await, Err(None) => self.tell(m, "❌ The picture could not be read.").await }
    }

    async fn show(&self, m: &Msg, s: &Shown) -> Did {
        let (method, field) = if s.film() { ("sendVideo", "video") } else { ("sendPhoto", "photo") };
        let got = self.sends(m, method, ("caption", s.text.clone()), As::Words, Some(s.keys.clone()), s.file(field)).await;
        // As a file, what Telegram doesn't take as a picture.
        if got.is_err() && !s.film() { return self.sends(m, "sendDocument", ("caption", s.text.clone()), As::Words, Some(s.keys.clone()), s.file("document")).await.map(|_| ()) }
        got.map(|_| ())
    }

    /// A button under one: to another, or away with it.
    pub(super) async fn turn(&self, m: &Msg, delete: bool, at: usize) -> Did {
        let says = async |text: String| self.bot.say("editMessageCaption", json!({ "chat_id": m.chat, "message_id": m.id, "caption": text }), None).await.map(|_| ());
        let s = match self.shown(at).await {
            Ok(s) => s,
            Err(_) if delete => return says("❌ Image not found (already deleted?)".into()).await,
            Err(_) => return says("No more images.".into()).await,
        };
        if delete {
            let name = s.name.clone();
            return match self.away(move |c| gallery::remove(&c.paths, &c.persona(), &[name])).await { Ok(_) => says(format!("🗑 Deleted {}.", s.name)).await, Err(e) => says(format!("❌ It could not be deleted: {}", py::os_error(&e))).await };
        }
        let media = json!({ "type": if s.film() { "video" } else { "photo" }, "media": "attach://file", "caption": s.text });
        let with = parts([("chat_id", m.chat.into()), ("message_id", m.id.into()), ("media", media), ("reply_markup", s.keys.clone())]);
        if self.bot.say("editMessageMedia", with, s.file("file").as_ref()).await.is_ok() { return Ok(()) }
        self.show(m, &s).await
    }

    pub(super) async fn download(&self, m: &Msg, which: Option<&str>) -> Did {
        let Some(which) = which.map(String::from) else { return self.tell(m, "Usage: /imagedownload <number>\nUse /imagels to see images.").await };
        let w = which.clone();
        let found = self.away(move |c| {
            let folder = personas::pictures(&c.paths, &c.persona());
            let all = names(&folder);
            if let Some(f) = all.iter().find(|f| w.bytes().all(|c| c.is_ascii_digit()) && stem(f).strip_prefix("IMG_") == Some(&w)) { return vec![folder.join(f)] }
            all.into_iter().filter(|f| f.to_lowercase().contains(&w.to_lowercase())).map(|f| folder.join(f)).collect()
        }).await;
        let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match &found[..] {
            [] => self.answer(m, format!("❌ Image `{which}` not found."), As::Markdown).await.map(|_| ()),
            [one] => self.hand_over(m, one.clone(), &name(one), &format!("🖼️ {}", name(one))).await,
            many => self.tell(m, format!("Multiple matches: {}. Be more specific.", many.iter().map(name).collect::<Vec<_>>().join(", "))).await,
        }
    }

    pub(super) async fn delete(&self, m: &Msg, on: On, label: &str, args: &[&str], rest: &str) -> Did {
        const SLOW: &str = "⚠️ LLMSelfbot did not respond in time.";
        if args.is_empty() { return self.tell(m, "Usage: /imagedelete <n> [n2 n3 ...]\nExamples: /imagedelete 3  |  /imagedelete 1 4 7\nUse /imagels to see image numbers.").await }
        let nums: Vec<&str> = rest.split([',', ' ']).filter(|n| !n.is_empty()).collect();
        if let Some(no) = nums.iter().find(|n| !n.bytes().all(|c| c.is_ascii_digit())) { return self.tell(m, format!("❌ Invalid number: {no}")).await }
        let why = |v: &Value| format!("❌ {}", v.get("reason").map_or("Unknown error".into(), py::text));
        if let [one] = nums[..] {
            let got = self.ask(on, "image_delete", json!({ "name": one }), 10).await;
            return self.tell(m, match got { Some(v) if v["ok"] == true => format!("{label}✅ Deleted image #{one}."), Some(v) => why(&v), None => format!("{label}{SLOW}") }).await;
        }
        let with_mark = |all: Vec<String>| all.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
        let words = |v: &Value| v.as_array().map(|a| a.iter().map(py::text).collect::<Vec<_>>());
        let id = self.answer(m, format!("{label}⏳ Deleting {} images: {}...", nums.len(), with_mark(nums.iter().map(|n| n.to_string()).collect())), As::Words).await?;
        let text = match self.ask(on, "image_delete_multi", json!({ "names": nums }), 15).await {
            Some(v) if v["ok"] == true => {
                let failed = words(&v["failed"]).unwrap_or_default();
                format!("{label}✅ Deleted {} image(s).{}", words(&v["deleted"]).map_or(nums.len(), |d| d.len()), if failed.is_empty() { String::new() } else { format!("\n⚠️ Not found: {}", with_mark(failed)) })
            }
            Some(v) => why(&v),
            None => format!("{label}{SLOW}"),
        };
        self.edit(m, id, text, As::Words, None).await
    }

    pub(super) async fn describe(&self, m: &Msg, on: On, label: &str, args: &[&str]) -> Did {
        if args.len() < 2 {
            return self.tell(m, "Usage: /imagedesc <n> <description>\nExample: /imagedesc 3 me at the beach in a blue hoodie, sunset in background\nUse /imagels to see image numbers. \
                This replaces any existing (auto-generated or manual) description for that image.").await;
        }
        let (n, text) = (args[0], args[1..].join(" "));
        if !n.bytes().all(|c| c.is_ascii_digit()) { return self.tell(m, format!("❌ Invalid number: {n}")).await }
        match self.ask(on, "image_setdesc", json!({ "name": n, "description": text }), 10).await {
            Some(v) if v["ok"] == true => {
                let said = v.get("description").map_or(text, py::text);
                let said = if said.chars().count() > 200 { format!("{}…", py::cut(&said, 197)) } else { said };
                self.tell(m, format!("{label}✅ Description set for image #{n}:\n{said}")).await
            }
            Some(v) => self.tell(m, format!("❌ {}", v.get("reason").map_or("Unknown error".into(), py::text))).await,
            None => self.tell(m, format!("{label}⚠️ LLMSelfbot did not respond in time.")).await,
        }
    }

    // ── What is sent to it ────────────────────────────────────────────────────────────────────
    /// A message that is no command: a file with new settings or a new text, or pictures.
    pub(super) async fn sent_something(self: Arc<Self>, m: Msg) -> Did {
        let name = py::text_or_empty(&m.v["document"]["file_name"]);
        let end = name.to_lowercase();
        if end.ends_with(".txt") || end.ends_with(".yaml") {
            if !self.owners(&m).await? { return Ok(()) }
            let on = self.on();
            let data = match self.bot.file(&py::text_or_empty(&m.v["document"]["file_id"])).await { Ok(d) => d, Err(e) => return self.tell(&m, format!("❌ Could not read file: {e}")).await };
            if end.ends_with(".yaml") { return self.configured(&m, on, data).await }
            return match String::from_utf8(data) { Ok(text) => self.instructed(&m, on, text, "✅ Instructions updated from file!").await, Err(_) => self.tell(&m, "❌ Could not read file: it isn't UTF-8 text.").await };
        }
        let photo = m.v["photo"].as_array().is_some_and(|p| !p.is_empty());
        if !photo && !m.v["document"]["mime_type"].as_str().is_some_and(|k| k.starts_with("image/")) { return Ok(()) }
        let caption = py::text_or_empty(&m.v["caption"]);
        let mut words = caption.split_whitespace();
        let first = words.next().unwrap_or("");
        if let Some(cmd) = ["pfp", "banner"].into_iter().find(|c| first.strip_prefix('/') == Some(c) && caption.starts_with('/')) {
            if !self.owners(&m).await? { return Ok(()) }
            let on = self.on();
            return self.face(&m, on, &self.label(on), cmd, words.next()).await;
        }
        if m.v["from"]["id"].as_i64() != Some(self.owner) { return Ok(()) }
        let Some(album) = m.v["media_group_id"].as_str().map(String::from) else { return self.upload(&m).await };
        let Some(one) = picture(&m.v) else { return Ok(()) };
        let first = { let mut all = lock(&self.albums); let of = all.entry(album.clone()).or_default(); of.push(one); of.len() == 1 };
        if first {
            let (me, on) = (self.clone(), self.on());
            lock(&self.jobs).spawn(async move {
                sleep(ALBUM).await;
                let all = lock(&me.albums).remove(&album).unwrap_or_default();
                if let Err(e) = me.keep(&m, on, all).await { me.log(&format!("An answer could not be sent: {}", e.why), Some("error")) }
            });
        }
        Ok(())
    }

    /// The one in the message, or in the one it answers.
    pub(super) async fn upload(&self, m: &Msg) -> Did {
        match picture(&m.v).or_else(|| picture(&m.v["reply_to_message"])) {
            Some(one) => self.keep(m, self.on(), vec![one]).await,
            None => self.tell(m, "📎 To upload image(s):\n• Send one or more photos directly (album supported)\n• Send image files as documents\n• Reply to an existing photo with /imageupload").await,
        }
    }

    /// Fetched and kept first, then each looked at. One message says how far it is.
    async fn keep(&self, m: &Msg, on: On, all: Vec<(String, String)>) -> Did {
        let (label, total) = (self.label(on), all.len());
        let s = if total > 1 { "s" } else { "" };
        let id = self.answer(m, format!("{label}⏳ Uploading {total} image{s}..."), As::Words).await?;
        let mut kept = Vec::new();
        for (i, (file, name)) in all.into_iter().enumerate() {
            if total > 1 { let _ = self.edit(m, id, format!("{label}⏳ Downloading image {}/{total}...", i + 1), As::Words, None).await; }
            let data = match self.bot.file(&file).await { Ok(d) => d, Err(e) => return self.edit(m, id, format!("❌ Failed to download image {}: {e}", i + 1), As::Words, None).await };
            let end = gallery::ending(&name);
            let end = if KINDS.contains(&&*end) { end } else { "jpg".into() };
            let e = end.clone();
            match self.away(move |c| { let folder = personas::pictures(&c.paths, &c.persona()); fs::create_dir_all(&folder)?; let name = format!("IMG_{}.{e}", gallery::next(&folder)); fs::write(folder.join(&name), data).map(|_| name) }).await {
                Ok(name) => kept.push((name, end)),
                Err(e) => return self.edit(m, id, format!("❌ Failed to save image {}: {}", i + 1, py::os_error(&e)), As::Words, None).await,
            }
        }
        let mut text = format!("{label}🖼️ *{total} image{s} uploaded & analysed*");
        for (i, (name, end)) in kept.iter().enumerate() {
            let doing = if total > 1 { format!("{label}⏳ Analysing image {}/{total}: {name}...", i + 1) } else { format!("{label}⏳ Saved as {name}, running AI vision analysis...") };
            let _ = self.edit(m, id, &doing, As::Words, None).await;
            let ask = self.ask(on, "image_analyse", json!({ "name": name, "b64": "", "ext": format!(".{end}") }), 90);
            tokio::pin!(ask);
            let mut left = 90;
            // Told now and then how long it may still take.
            let got = loop {
                match timeout(Duration::from_secs(15), &mut ask).await {
                    Ok(got) => break got,
                    Err(_) => { left -= 15; if left > 0 { let _ = self.edit(m, id, format!("{label}⏳ Analysing {}/{total}: {name}... (~{left}s left)", i + 1), As::Words, None).await; } }
                }
            };
            text += &match got {
                Some(v) if v["ok"] == true => {
                    let said: String = py::text_or_empty(&v["description"]).chars().filter(|c| !"*_`[]()~#>".contains(*c)).collect();
                    let said = py::one_spaced(&said);
                    let cut = if said.chars().count() > 64 { format!("{}…", py::cut(&said, 64)) } else { said };
                    format!("\n  ✅ `{name}`{}", if cut.is_empty() { cut } else { format!(", {cut}") })
                }
                Some(_) => format!("\n  ⚠️ `{name}`, analysis failed"),
                None => format!("\n  ⚠️ `{name}`, analysis timed out"),
            };
        }
        if text.chars().count() > 4000 { text = format!("{}…", py::cut(&text, 3997)) }
        self.edit(m, id, text, As::Markdown, None).await
    }

    /// An account's own picture or banner, from a link, the message, or the one it answers.
    pub(super) async fn face(&self, m: &Msg, on: On, label: &str, cmd: &str, url: Option<&str>) -> Did {
        let what = if cmd == "pfp" { "picture" } else { "banner" };
        if self.only_discord(m, on, &format!("Profile {what}")).await? { return Ok(()) }
        let mut data = None;
        if url.is_none() {
            let Some((file, _)) = picture(&m.v).or_else(|| picture(&m.v["reply_to_message"])) else {
                return self.tell(m, format!("Usage: /{cmd} <image_url>\nOr attach an image (as photo or document) and send /{cmd},\nor reply to an image with /{cmd}.")).await;
            };
            match self.bot.file(&file).await { Ok(d) => data = Some(STANDARD.encode(d)), Err(e) => return self.tell(m, format!("❌ Failed to download image: {e}")).await }
        }
        self.tell(m, format!("{label}⏳ Updating profile {what}...")).await?;
        let got = self.ask(on, if cmd == "pfp" { "set_pfp" } else { "set_banner" }, json!({ "url": url, "b64": data }), 20).await;
        if got.as_ref().is_some_and(|v| v["ok"] != true && v["reason"] == "rate_limited") {
            return self.tell(m, format!("{label}⏱️ You're being rate limited on {} changes. Try again later.", if cmd == "pfp" { "avatar" } else { "banner" })).await;
        }
        self.outcome(m, label, got, &format!("Profile {what} updated!")).await
    }
}
