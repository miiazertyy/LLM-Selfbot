//! The code a social emails when somebody signs in, read from the owner's own mailbox (app/utils/mailcodes.py). A mailbox is an
//! address and its password in .env, with the server it is on. Only what the social itself sent since it asked is read, in the
//! inbox or where spam goes. The mailbox is opened to read only, so nothing in it changes, and the code is never written down.
use crate::{ai::{Ai, For}, clock, env, html, http, paths::{Paths, write_whole}, py};
use chrono::DateTime;
use mailparse::{MailHeaderMap, ParsedMail};
use regex_lite::Regex;
use rustls::{ClientConfig, ClientConnection, StreamOwned, pki_types::ServerName};
use rustls_platform_verifier::ConfigVerifierExt;
use serde_json::{Value, json};
use std::{collections::HashSet, fs, io::{self, BufRead, BufReader, Read, Write}, net::{TcpStream, ToSocketAddrs}, path::PathBuf, sync::{Arc, LazyLock, Mutex, MutexGuard}, time::Duration};

/// How long a code is looked for, and how often.
pub const WAIT: f64 = 240.0;
pub const EVERY: f64 = 6.0;
/// So much older than the question still counts: clocks differ, and a code can come a moment before the page that asks for it.
const EARLY: f64 = 120.0;
/// How many of the newest are read in a folder, and how much of one.
const MOST: usize = 6;
const LONGEST: usize = 2_000_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Mailbox { pub n: u32, pub address: String, pub password: String, pub server: String }

#[derive(Debug)]
pub struct Mail { pub subject: String, pub text: String, pub at: f64 }

/// Whose mail a social's codes come in.
fn senders(on: &str) -> &'static [&'static str] {
    match on {
        "instagram" => &["instagram.com", "facebookmail.com"],
        "x" => &["x.com", "twitter.com"],
        "reddit" => &["reddit.com", "redditmail.com"],
        _ => &[],
    }
}

/// Is that the social itself? The end of the address says it: netflix.com has an x.com in it too, and a name can be anything.
fn from_them(on: &str, from: &str) -> bool {
    let from = from.rsplit('<').next().unwrap_or("");
    let site = from.rsplit('@').next().unwrap_or("").trim_matches(|c: char| c == '>' || c == '"' || c.is_whitespace()).to_lowercase();
    from.contains('@') && senders(on).iter().any(|s| site.strip_suffix(s).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')))
}

/// The mailboxes in .env, read each time: one put in while an account runs is used at once.
pub fn boxes(p: &Paths) -> Vec<Mailbox> {
    let env = env::read(p);
    let of = |k: &str, n: &str| env.get(&format!("{k}_{n}")).cloned().unwrap_or_default();
    let mut all: Vec<_> = env.iter().filter_map(|(k, address)| {
        let n = k.strip_prefix("MAIL_").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?;
        Some(Mailbox { n: n.parse().ok()?, address: address.trim().into(), password: of("MAIL_PASSWORD", n), server: of("MAIL_SERVER", n) }).filter(|b| !b.address.is_empty())
    }).collect();
    all.sort_by_key(|b| b.n);
    all
}

/// The ones that can be opened.
pub fn open_ones(p: &Paths) -> Vec<Mailbox> { boxes(p).into_iter().filter(|b| !b.server.is_empty() && !b.password.is_empty()).collect() }

// The connection

type Line = Vec<u8>;
pub struct Imap { to: BufReader<StreamOwned<ClientConnection, TcpStream>>, n: u32 }

fn broke(why: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why) }

impl Imap {
    /// Signs in. Why not, in words.
    pub fn open(b: &Mailbox) -> Result<Imap, String> {
        let (host, port) = b.server.split_once(':').unwrap_or((&b.server, "993"));
        let port = port.parse().unwrap_or(993);
        let far = |_| format!("Could not reach {host}.");
        http::secure();
        let config = Arc::new(ClientConfig::with_platform_verifier().map_err(|_| "This computer's certificates could not be read.".to_string())?);
        let name = ServerName::try_from(host.to_string()).map_err(|_| format!("Could not reach {host}."))?;
        // IPv4 first: on some connections IPv6 hangs where IPv4 answers at once.
        let mut all: Vec<_> = (host, port).to_socket_addrs().map_err(far)?.collect();
        all.sort_by_key(|a| a.is_ipv6());
        let secs = Duration::from_secs(20);
        let tcp = all.iter().find_map(|a| TcpStream::connect_timeout(a, secs).ok()).ok_or_else(|| format!("Could not reach {host}."))?;
        tcp.set_read_timeout(Some(secs)).and_then(|()| tcp.set_write_timeout(Some(secs))).map_err(far)?;
        let mut tls = StreamOwned::new(ClientConnection::new(config, name).map_err(|_| format!("Could not reach {host}."))?, tcp);
        while tls.conn.is_handshaking() {
            tls.conn.complete_io(&mut tls.sock).map_err(|e| if e.kind() == io::ErrorKind::InvalidData { format!("{host} answered, but its certificate could not be checked.") } else { far(e) })?;
        }
        let mut me = Imap { to: BufReader::new(tls), n: 0 };
        let hello = me.line().map_err(far)?;
        if hello.starts_with(b"* PREAUTH") { return Ok(me) }
        if !hello.starts_with(b"* OK") { return Err(format!("Could not reach {host}.")) }
        match me.ask(&[b"LOGIN ", &quoted(&b.address), b" ", &quoted(&b.password)]) {
            Ok((true, ..)) => Ok(me),
            Ok((_, _, said)) => Err(format!("The password was refused ({}).", py::cut(said.trim(), 120))),
            Err(e) => Err(far(e)),
        }
    }

    /// One line, with what is sent whole inside it: `{12}` at an end says that the next 12 bytes belong to it.
    fn line(&mut self) -> io::Result<Line> {
        let mut line = Line::new();
        loop {
            if self.to.by_ref().take(1 << 20).read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") { return Err(broke("cut short")) }
            while line.ends_with(b"\n") || line.ends_with(b"\r") { line.pop(); }
            let Some(more) = counted(&line) else { return Ok(line) };
            if more > 2 * LONGEST { return Err(broke("too long")) }
            line.push(b'\n');
            let from = line.len();
            line.resize(from + more, 0);
            self.to.read_exact(&mut line[from..])?;
        }
    }

    /// Asks for something: did it work, the lines that came, and what was said at the end. A part that isn't plain text is sent
    /// whole, once the server says to go on.
    fn ask(&mut self, parts: &[&[u8]]) -> io::Result<(bool, Vec<Line>, String)> {
        self.n += 1;
        let tag = format!("A{}", self.n);
        let mut out = format!("{tag} ").into_bytes();
        for part in parts {
            if part.starts_with(b"{") && let Some(end) = part.iter().position(|b| *b == b'\n') {
                out.extend(&part[..=end]);
                self.send(&out)?;
                out = part[end + 1..].to_vec();
                let said = self.line()?;
                if !said.starts_with(b"+") { return Ok((false, vec![], String::from_utf8_lossy(&said).into())) }
            } else { out.extend(*part) }
        }
        out.extend(b"\r\n");
        self.send(&out)?;
        let mut came = vec![];
        loop {
            let line = self.line()?;
            let Some(end) = line.strip_prefix(tag.as_bytes()).and_then(|l| l.strip_prefix(b" ")) else { came.push(line); continue };
            let end = String::from_utf8_lossy(end);
            let (how, said) = end.split_once(' ').unwrap_or((&end, ""));
            return Ok((how.eq_ignore_ascii_case("OK"), came, said.into()));
        }
    }
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> { let to = self.to.get_mut(); to.write_all(bytes)?; to.flush() }

    pub fn inbox(&mut self) -> bool { self.ask(&[b"EXAMINE INBOX"]).is_ok_and(|r| r.0) }
    pub fn close(mut self) { let _ = self.ask(&[b"LOGOUT"]); }

    /// The inbox, and wherever this one puts spam: the first code to a new account often lands there.
    fn folders(&mut self) -> Vec<Line> {
        static ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\* LIST \(([^)]*)\)\s+(?:"[^"]*"|NIL)\s+(.+)$"#).unwrap());
        static SPAM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)spam|junk|bulk|ind(?:.|&AOk-)sirable|no deseado|indesiderat").unwrap());
        let mut all = vec![b"INBOX".to_vec()];
        let rows = self.ask(&[br#"LIST "" "*""#]).map(|r| r.1).unwrap_or_default();
        for row in rows.iter().filter_map(|r| std::str::from_utf8(r).ok()).filter_map(|r| ROW.captures(r)) {
            let name = row[2].trim();
            if row[1].contains("\\Junk") || SPAM.is_match(name.trim_matches('"')) { all.push(if name.starts_with('"') { name.into() } else { format!("\"{name}\"").into() }) }
        }
        all
    }

    /// What the social sent since then, the newest first.
    pub fn mail(&mut self, on: &str, since: f64) -> Vec<Mail> {
        let (day, mut out) = (day(since - 86400.0), vec![]);
        for folder in self.folders() {
            if !self.ask(&[b"EXAMINE ", &folder]).is_ok_and(|r| r.0) { continue }
            let mut found = HashSet::new();
            for sender in senders(on) {
                let Ok((true, rows, _)) = self.ask(&[format!("UID SEARCH SINCE {day} FROM \"{sender}\"").as_bytes()]) else { continue };
                found.extend(rows.iter().filter_map(|r| std::str::from_utf8(r).ok()?.strip_prefix("* SEARCH")).flat_map(str::split_whitespace).filter_map(|n| n.parse::<u64>().ok()));
            }
            let mut found: Vec<_> = found.into_iter().collect();
            found.sort_by(|a, b| b.cmp(a));
            for uid in found.into_iter().take(MOST) {
                // PEEK: it stays as unread as it was.
                let Ok((true, rows, _)) = self.ask(&[format!("UID FETCH {uid} (INTERNALDATE BODY.PEEK[]<0.{LONGEST}>)").as_bytes()]) else { continue };
                let Some((at, raw)) = rows.iter().find_map(|r| whole(r)) else { continue };
                if at > 0.0 && at < since - EARLY { continue }
                let Ok(mail) = mailparse::parse_mail(raw) else { continue };
                if !from_them(on, &mail.headers.get_first_value("From").unwrap_or_default()) { continue }
                out.push(Mail { subject: mail.headers.get_first_value("Subject").unwrap_or_default(), text: py::cut(&words(&mail), 20000).into(), at });
            }
        }
        out.sort_by(|a, b| b.at.total_cmp(&a.at));
        out
    }
}

/// How it is written for a server: in quotes, or whole when it isn't plain text.
fn quoted(s: &str) -> Vec<u8> {
    if s.bytes().all(|b| (b' '..=b'~').contains(&b)) { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")).into() } else { [format!("{{{}}}\r\n", s.len()).as_bytes(), s.as_bytes()].concat() }
}

fn day(at: f64) -> String { DateTime::from_timestamp(at as i64, 0).unwrap_or_default().format("%d-%b-%Y").to_string() }

/// `… {12}`: 12.
fn counted(line: &[u8]) -> Option<usize> {
    let from = line.strip_suffix(b"}")?.iter().rposition(|b| *b == b'{')?;
    std::str::from_utf8(&line[from + 1..line.len() - 1]).ok()?.parse().ok()
}

/// When a message came, and all of it.
fn whole(row: &[u8]) -> Option<(f64, &[u8])> {
    let end = row.iter().position(|b| *b == b'\n')?;
    let (head, much) = (String::from_utf8_lossy(&row[..end]), counted(&row[..end])?);
    if !head.contains("FETCH") { return None }
    let at = head.split_once("INTERNALDATE \"").and_then(|(_, d)| d.split_once('"')).and_then(|(d, _)| DateTime::parse_from_str(d.trim(), "%d-%b-%Y %H:%M:%S %z").ok()).map(|d| d.timestamp() as f64);
    Some((at.unwrap_or(0.0), row.get(end + 1..end + 1 + much)?))
}

/// What a message says: its plain text, or its page with the markup taken out.
fn words(mail: &ParsedMail) -> String {
    static HIDDEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<script\b.*?</script>|<style\b.*?</style>").unwrap());
    static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</(?:p|div|tr|td|h[0-9]|li)>").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    let (mut plain, mut rich) = (vec![], vec![]);
    for part in mail.parts() {
        let kind = &part.ctype;
        let to = match &*kind.mimetype { "text/plain" => &mut plain, "text/html" => &mut rich, _ => continue };
        if kind.params.contains_key("name") || part.get_content_disposition().params.contains_key("filename") { continue }
        let Ok(raw) = part.get_body_raw() else { continue };
        // Where it says nothing it is UTF-8 these days.
        let written = kind.params.get("charset").and_then(|c| encoding_rs::Encoding::for_label(c.as_bytes())).unwrap_or(encoding_rs::UTF_8);
        to.push(written.decode(&raw).0.into_owned());
    }
    if !plain.is_empty() { return plain.join("\n") }
    let page = rich.join("\n");
    html::plain(&TAG.replace_all(&BREAK.replace_all(&HIDDEN.replace_all(&page, " "), "\n"), " "), false).into_owned()
}

// The code

/// Is a code spoken of there?
fn speaks_of_one(text: &str) -> bool {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"code|c.digo|codice|kod|код|confirm|verif|security|s.curit|bestätig|best.tig|pin\b").unwrap());
    WORD.is_match(&text.to_lowercase())
}

/// Everything that could be the code, and how much each looks like it. Digits, or X's: letters and digits together.
fn candidates(subject: &str, text: &str) -> Vec<(String, u32)> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").unwrap());
    let mut all: Vec<(String, u32)> = vec![];
    for (place, more) in [(subject, 5), (&*LINK.replace_all(text, " "), 0)] {
        let s: Vec<char> = place.chars().collect();
        let of_word = |c: char| c.is_alphanumeric() || c == '_';
        let mut i = 0;
        while i < s.len() {
            if !of_word(s[i]) { i += 1; continue }
            let from = i;
            while i < s.len() && of_word(s[i]) { i += 1 }
            let word = &s[from..i];
            // A part of a link, a date or a number.
            if from > 0 && "#/.:-".contains(s[from - 1]) || s.get(i).is_some_and(|c| "/-".contains(*c)) { continue }
            let (digits, small) = (word.iter().filter(|c| c.is_ascii_digit()).count(), word.iter().filter(|c| c.is_ascii_lowercase()).count());
            let number = digits == word.len() && (4..=8).contains(&digits);
            if !number && !(digits > 0 && small > 0 && digits + small == word.len() && (6..=10).contains(&word.len())) { continue }
            let code: String = word.iter().collect();
            if number && digits == 4 && ("1990"..="2040").contains(&&*code) { continue }
            let mut looks = more + u32::from(number);
            if speaks_of_one(&s[from.saturating_sub(60)..(i + 40).min(s.len())].iter().collect::<String>()) { looks += 4 }
            let alone = s[..from].iter().rev().take_while(|c| **c != '\n').chain(s[i..].iter().take_while(|c| **c != '\n')).all(|c| c.is_whitespace());
            if alone { looks += 3 }
            match all.iter_mut().find(|(c, _)| *c == code) { Some(had) => had.1 = had.1.max(looks), None => all.push((code, looks)) }
        }
    }
    all.sort_by_key(|(_, looks)| std::cmp::Reverse(*looks));
    all
}

/// The code in it, or nothing when it isn't clear which one that is.
pub fn code_in(subject: &str, text: &str) -> Option<String> {
    let all = candidates(subject, text);
    let (code, looks) = all.first()?;
    (*looks >= 5 && all.get(1).is_none_or(|(_, other)| other < looks)).then(|| code.clone())
}

/// Where the words alone don't say: a model is shown this one message, once. What it answers has to be in there, or it isn't taken.
async fn ask(ai: &Ai, f: &For<'_>, name: &str, m: &Mail) -> Option<String> {
    let whole = (f.account.to_string(), format!("{}\n{}", m.subject, m.text));
    if lock(&SHOWN).contains(&whole) || !speaks_of_one(&whole.1) { return None }
    let how = format!("This is an email from {name}. Reply with only the sign-in or verification code it gives, exactly as written, or NONE if there is none.");
    let said = ai.condense(f, &format!("Subject: {}\n\n{}", m.subject, py::cut(&m.text, 4000)), &how, 60).await;
    if !said.is_empty() { lock(&SHOWN).insert(whole); }
    let code = said.trim().trim_matches('.').split_whitespace().next()?;
    ((4..=10).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric()) && !code.eq_ignore_ascii_case("none") && (m.subject.contains(code) || m.text.contains(code))).then(|| code.into())
}

type Done = LazyLock<Mutex<HashSet<(String, String)>>>;
/// Which account typed which code already: none is typed twice.
static USED: Done = LazyLock::new(Mutex::default);
/// And which messages a model was shown for it.
static SHOWN: Done = LazyLock::new(Mutex::default);
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// One look in every mailbox: the newest code sent since then, and in which one.
pub async fn look(ai: &Ai, f: &For<'_>, on: &'static str, name: &str, since: f64) -> Option<(String, String)> {
    let p = ai.paths.clone();
    for b in tokio::task::spawn_blocking(move || open_ones(&p)).await.ok()? {
        let address = b.address.clone();
        let came = tokio::task::spawn_blocking(move || Imap::open(&b).map(|mut c| { let all = c.mail(on, since); c.close(); all })).await.ok()?.unwrap_or_default();
        for m in came {
            let code = match code_in(&m.subject, &m.text) { Some(c) => Some(c), None => ask(ai, f, name, &m).await };
            let Some(code) = code.filter(|c| lock(&USED).insert((f.account.into(), c.clone()))) else { continue };
            gave(&ai.paths, &address, on);
            return Some((code, address));
        }
    }
    None
}

fn kept(p: &Paths) -> PathBuf { p.data.join("cache").join("mail_codes.json") }

/// When each mailbox last gave a code, for the Settings page. Never the code.
pub fn last(p: &Paths) -> Value { fs::read(kept(p)).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({})) }
fn gave(p: &Paths, address: &str, on: &str) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    let mut all = last(p);
    all[address.to_lowercase()] = json!({ "platform": on, "ts": clock::now() });
    let _ = fs::create_dir_all(p.data.join("cache"));
    let _ = write_whole(&kept(p), all.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(raw: &str) -> String { words(&mailparse::parse_mail(raw.as_bytes()).unwrap()) }

    #[test]
    fn the_code() {
        let code = |s: &str, t: &str| code_in(s, t).unwrap_or_default();
        assert_eq!(code("123456 is your Instagram code", "Hi,\nSomeone tried to log in.\n\n123456\n\nIf this was you, enter this code."), "123456");
        assert_eq!(code("Your X confirmation code is 4hdk2pqx", "Please enter this verification code to get started on X: 4hdk2pqx\nX Corp. 1355 Market Street"), "4hdk2pqx");
        assert_eq!(code("Your Reddit verification code", "Here is your verification code: 482913\nThis code expires in 10 minutes. Reddit Inc, 2025"), "482913");
        assert_eq!(code("", "Enter 5821 to confirm."), "5821");
        assert_eq!(code("", "Ваш КОД: 582143"), "582143");
        for (s, t) in [("Verify your email", "Click https://reddit.com/verify?t=12345678 to verify. Copyright 2024"), ("Welcome", "Thanks for joining in 2026. Your code is coming soon."), ("Codes", "Code: 111111 or code: 222222"),
                       ("", "the code is in order #482913, 48-291300 and 482913/7"), ("", "a number: 482913"), ("", "")] { assert_eq!(code(s, t), "", "{s} {t}") }
    }

    #[test]
    fn who_sent_it() {
        for from in ["X <info@x.com>", "info@X.com", "\"a <b\" <verify@mail.x.com>", "X\r\n <verify@twitter.com>"] { assert!(from_them("x", from), "{from}") }
        for from in ["Netflix <info@netflix.com>", "x.com <a@b.c>", "verify@x.com <a@evil.example>", "verify@x.com.evil.example", "x.com", ""] { assert!(!from_them("x", from), "{from}") }
        assert!(!from_them("whatsapp", "a@b.c") && from_them("reddit", "noreply@redditmail.com"));
    }

    #[test]
    fn what_it_says() {
        assert_eq!(text("Content-Type: text/html\r\n\r\n<style>p { a: 1 }</style><p>Verification&nbsp;code</p><P style='x'>739104</P>a<br/>b &amp; c"), "  Verification\u{a0}code\n 739104\na\nb & c");
        assert_eq!(text("Subject: x\r\n\r\ncaf\u{e9} 12"), "caf\u{e9} 12");
        let both = "Content-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\ncaf=E9\r\n--b\r\nContent-Type: text/html\r\n\r\n<b>no</b>\r\n--b\r\nContent-Type: text/plain; name=a.txt\r\n\r\nno\r\n--b--\r\n";
        assert_eq!(text(both).trim(), "caf\u{e9}");
    }

    #[test]
    fn what_a_server_says() {
        assert_eq!((counted(b"* 1 FETCH (BODY[] {12}"), counted(b"* {12} a"), counted(b"{}")), (Some(12), None, None));
        let row = b"* 11 FETCH (UID 11 INTERNALDATE \" 5-Dec-2026 14:00:00 +0100\" BODY[]<0> {4}\nabcd)";
        assert_eq!(whole(row), Some((1796475600.0, &b"abcd"[..])));
        assert_eq!(quoted("a\"b\\"), b"\"a\\\"b\\\\\"");
        assert_eq!(quoted("é"), "{2}\r\né".as_bytes());
    }
}
