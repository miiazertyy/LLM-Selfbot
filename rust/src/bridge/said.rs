//! What was said in a chat, as its runner reads it off the platform, kept in the chat log and told to the page.
use super::{Bridge, reactions};
use crate::{chats::keep::{self, New}, clock, gallery::lock, py};
use chrono::NaiveDate;
use serde_json::{Map, Value, json};

/// What of a message is kept.
fn body(m: &Value) -> Map<String, Value> {
    let (kind, text) = (py::text_or_empty(&m["kind"]), py::text_or_empty(&m["text"]));
    let text = if !text.is_empty() { py::cut(&text, 2000).to_string() } else if kind.is_empty() { text } else { format!("[{}]", if kind == "clip" { "video" } else { &kind }) };
    let mut out = Map::from_iter([("text".into(), text.into()), ("kind".into(), kind.clone().into())]);
    let title = |v: &Value, or: &str| Value::from(py::cut(&Some(py::text_or_empty(v)).filter(|t| !t.is_empty()).unwrap_or(or.into()), 140));
    let mut links: Vec<Value> = m["links"].as_array().into_iter().flatten().filter(|l| py::text_or_empty(&l["url"]).starts_with("http")).map(|l| json!({ "url": py::text(&l["url"]), "title": title(&l["title"], "") })).collect();
    let cover = py::text_or_empty(&m["media"]["cover"]);
    if kind == "video" && cover.starts_with("https://") { links.insert(0, json!({ "title": title(&m["title"], "A TikTok"), "image": cover, "provider": "TikTok" })) }
    links.truncate(3);
    if !links.is_empty() { out.insert("embeds".into(), links.into()); }
    if py::truthy(&m["quote"]) { out.insert("reply_to".into(), json!({ "text": py::cut(&py::text(&m["quote"]), 200) })); }
    if let Some(by) = m["author"]["name"].as_str() { out.insert("author".into(), json!({ "name": by })); }
    if py::truthy(&m["reactions"]) { out.insert("reactions".into(), keep::as_known(&reactions(&m["reactions"]), &Value::Null)); }
    out
}

/// When a day began on this computer's clock.
fn day_start(day: &str) -> f64 {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").ok().and_then(|d| clock::from_local(d.and_hms_opt(0, 0, 0)?)).map_or_else(|| clock::now() - 86400.0, |t| t as f64)
}

impl Bridge {
    /// Keeps what isn't kept yet, each at the time it was sent or as near as can be told, and gives back what is new to a chat
    /// that was known already.
    pub(super) fn store(&self, chat: &str, name: &str, messages: &Value) -> Vec<Value> {
        let all: Vec<(String, &Value)> = messages.as_array().into_iter().flatten().filter(|m| py::truthy(&m["key"])).map(|m| (py::text(&m["key"]), m)).collect();
        if chat.is_empty() || all.is_empty() { return Vec::new() }
        if !name.is_empty() { lock(&self.now).names.entry(chat.into()).or_insert_with(|| name.into()); }
        // Two can hear of the same one at once: what it sent, and that it did.
        let (log, _one) = (self.chat(chat), lock(&self.keeps));
        let known = log.known(all.iter().map(|(k, _)| &**k));
        let (tracked, now) = (log.count() > 0, clock::now());
        let today = clock::local(now as i64).format("%Y-%m-%d").to_string();
        let (mut rows, mut fresh, mut reacted, mut prev) = (Vec::new(), Vec::new(), Vec::new(), 0f64);
        for (i, (key, m)) in all.iter().enumerate() {
            if let Some(at) = known.get(key) {
                prev = prev.max(*at);
                if m.get("reactions").is_some() { reacted.push((key.clone(), reactions(&m["reactions"]))) }
                continue
            }
            let later = all[i + 1..].iter().find_map(|(k, _)| known.get(k).copied());
            // Somebody who never wrote before has, which the page that read it knows.
            let (mut b, tracked) = (body(m), tracked || py::truthy(&m["new"]));
            let sent = py::float(&m["at"]).unwrap_or(0.0) / 1000.0;
            let ts = if sent > 0.0 { sent.max(prev + 0.001) } else {
                let newer = all[i + 1..].iter().filter(|(k, _)| !known.contains_key(k)).count() as f64;
                let day = Some(py::text_or_empty(&m["day"])).filter(|d| !d.is_empty()).unwrap_or(today.clone());
                let start = day_start(&day);
                let (ts, about) = match later {
                    Some(l) => (if l > prev { prev + (l - prev) / 2.0 } else { prev + 0.001 }, true),
                    None if day >= today => (now - newer, !tracked),
                    None => (start + 12.0 * 3600.0 + i as f64, true),
                };
                if about { b.insert("approx".into(), true.into()); }
                ts.max(prev + 0.001).max(start)
            };
            prev = ts;
            let mine = py::truthy(&m["mine"]);
            if (tracked || sent > 0.0 && now - sent < 300.0) && later.is_none() {
                let mut one = Map::from_iter([("mid".into(), key.clone().into()), ("mine".into(), mine.into()), ("ts".into(), ts.into())]);
                one.extend(b.clone());
                fresh.push(one.into());
            }
            rows.push(New { mid: key.clone(), mine, ts, body: b });
        }
        log.keep(&rows);
        for (mid, now) in keep::reactions_of(&self.paths, self.log, &reacted) { self.tell(json!({ "t": "reactions", "uid": chat, "mid": mid, "reactions": now })) }
        fresh
    }

    /// One message as it is said, by either side. `tell`: the page too, where a chat somebody only reads isn't one that waits.
    pub(super) fn live(&self, chat: &str, name: &str, m: &Value, tell: bool) {
        let (mid, log, one_at_once) = (py::text_or_empty(&m["key"]), self.chat(chat), lock(&self.keeps));
        if !name.is_empty() { lock(&self.now).names.insert(chat.into(), name.into()); }
        if mid.is_empty() || log.known([&*mid].into_iter()).contains_key(&mid) { return }
        // The platform knows the second. In the same one they stay in order.
        let (at, last) = (py::float(&m["at"]).unwrap_or(0.0) / 1000.0, log.last(1).last().and_then(|l| py::float(&l["ts"])).unwrap_or(0.0));
        let (ts, mine, b) = (if last >= at && last - at < 2.0 { last + 0.001 } else { at }, py::truthy(&m["mine"]), body(m));
        let mut one = Map::from_iter([("mid".into(), mid.clone().into()), ("mine".into(), mine.into()), ("ts".into(), ts.into())]);
        one.extend(b.clone());
        log.keep(&[New { mid, mine, ts, body: b }]);
        drop(one_at_once);
        if tell { self.announce(chat, name, vec![one.into()]) }
    }

    /// Tells the page what was said. When its own word was the last, the chat is answered.
    pub(super) fn announce(&self, chat: &str, name: &str, new: Vec<Value>) {
        let Some(last) = new.last() else { return };
        let (answered, face) = (last["mine"] == true, self.face(chat));
        let name = if name.is_empty() { Some(self.name_now(chat)).filter(|n| !n.is_empty()).unwrap_or(chat.into()) } else { name.into() };
        for m in &new {
            let words = m["text"].as_str().unwrap_or("");
            if m["mine"] == true { self.tell(json!({ "t": "sent", "uid": chat, "mid": m["mid"], "ts": m["ts"], "text": words })); continue }
            let ignored = lock(&self.now).ignored.contains(chat);
            self.tell(json!({ "t": "msg", "uid": chat, "mid": m["mid"], "ts": m["ts"], "text": words, "snippet": py::cut(words, 60), "name": name, "avatar": face, "ignored": ignored }));
        }
        if answered {
            lock(&self.now).replies.shift_remove(chat);
            self.no_longer_waits(chat);
            self.tell(json!({ "t": "done", "uid": chat }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_is_kept_of_a_message() {
        let b = |v: Value| Value::from(body(&v));
        assert_eq!(b(json!({ "text": "hi", "kind": null })), json!({ "text": "hi", "kind": "" }));
        assert_eq!(b(json!({ "kind": "clip" })), json!({ "text": "[video]", "kind": "clip" }));
        assert_eq!(b(json!({ "kind": "video", "media": { "cover": "https://a/b.jpg" }, "links": [{ "url": "https://x", "title": "y" }, { "url": "ftp://no" }] })),
            json!({ "text": "[video]", "kind": "video", "embeds": [{ "title": "A TikTok", "image": "https://a/b.jpg", "provider": "TikTok" }, { "url": "https://x", "title": "y" }] }));
        assert_eq!(b(json!({ "text": "a", "quote": "b", "reactions": [{ "name": "👍", "count": 200, "mine": 1 }, { "url": "http://no" }, 5] })),
            json!({ "text": "a", "kind": "", "reply_to": { "text": "b" }, "reactions": [{ "name": "👍", "count": 99, "mine": true }] }));
    }
}
