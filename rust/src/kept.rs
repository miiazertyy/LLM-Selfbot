//! Backups: the quick one, everything to take along to another computer, putting one back, and how much there is
//! (app/web/routes/system_routes.py). One that is put back is only unpacked here: it goes in place as the app starts, before
//! anything has the files open (app/utils/paths.py).
use crate::{appearance, clock, device::{self, TABLES}, logs::Logs, paths::Paths, py, reply::{Answer, No, Part, answer, file, no}, videos::Aside, start::PENDING};
use axum::{extract::Request, http::{HeaderValue, header}, response::Response};
use chrono::{Datelike, Timelike};
use rusqlite::{Connection, OpenFlags, backup::{Backup, StepResult}};
use serde_json::{Value, json};
use std::{fs::{self, File}, io::{self, BufReader, BufWriter, Read, Write}, path::{Path, PathBuf}, thread::sleep, time::{Duration, Instant, SystemTime}};
use tokio::io::AsyncWriteExt;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MARK: &str = "selfbot-export.json";
/// Packed as they are: doing it again takes long and saves next to nothing.
const PACKED: [&str; 21] = ["7z", "avif", "br", "gguf", "gif", "gz", "heic", "jpeg", "jpg", "m4a", "mkv", "mov", "mp3", "mp4", "ogg", "opus", "png", "webm", "webp", "xz", "zip"];

fn listed(what: &str, name: &str) -> bool { TABLES["left_out"][what].as_array().into_iter().flatten().any(|n| n == name) }
fn now() -> chrono::DateTime<chrono::FixedOffset> { clock::local(clock::secs() as i64) }

struct One { at: PathBuf, name: String, size: u64 }

/// Everything worth keeping. What is left out is never even looked into: a folder of Node's packages alone has thousands.
fn all(p: &Paths) -> Vec<One> {
    fn look(dir: &Path, on: &str, out: &mut Vec<One>) {
        let mut here: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e)).collect();
        here.sort_by(|a, b| a.0.cmp(&b.0));
        for (own, e) in here {
            let name = format!("{on}{own}");
            // What can be fetched again, and the sign-in at GitHub, which is this computer's alone.
            if listed("folders", &own) || matches!(&*name, "cache" | "config/github_auth.json") { continue }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                // A browser that was fetched: 500 MB, and nothing of anyone's.
                if !matches!(&*name, "snapchat/chrome" | "snapchat/chrome-headless-shell") { look(&e.path(), &format!("{name}/"), out) }
                continue;
            }
            if e.path().extension().is_some_and(|x| listed("endings", &x.to_string_lossy().to_lowercase())) { continue }
            let Ok(m) = (if kind.is_symlink() { fs::metadata(e.path()) } else { e.metadata() }) else { continue };
            if m.is_file() { out.push(One { at: e.path(), name, size: m.len() }) }
        }
    }
    let mut out = Vec::new();
    look(&p.data, "", &mut out);
    out
}

pub fn storage(p: &Paths) -> Answer {
    let all = all(p);
    Ok(json!({ "data_dir": p.data.to_string_lossy(), "portable": device::TOLD["portable"], "portable_hint": Path::new(&device::told("beside")).join("portable").to_string_lossy(), "files": all.len(), "size": all.iter().map(|o| o.size).sum::<u64>() }).into())
}

/// A database as it is at one moment, with what is still in its log, while the accounts go on writing to it. Nothing when it is
/// none, or a broken one: it is taken as it is then.
fn snapshot(p: &Paths, of: &Path) -> Option<Aside> {
    let to = Aside::new(p, "db").ok()?;
    let from = Connection::open_with_flags(of, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    from.busy_timeout(Duration::from_secs(10)).ok()?;
    let mut copy = Connection::open(&to.0).ok()?;
    {
        let (b, until) = (Backup::new(&from, &mut copy).ok()?, Instant::now() + Duration::from_secs(30));
        loop {
            match b.step(-1).ok()? { StepResult::Done => break, _ if Instant::now() > until => return None, _ => sleep(Duration::from_millis(100)) }
        }
    }
    drop(copy);
    Some(to)
}

/// What can go wrong with pouring one thing into another: the one it comes from, or the one it goes to.
enum Pour { From(io::Error), To(io::Error) }

fn pour(from: &mut impl Read, to: &mut impl Write) -> Result<(), Pour> {
    let mut b = vec![0; 256 << 10];
    loop {
        match from.read(&mut b) {
            Ok(0) => return Ok(()),
            Ok(n) => to.write_all(&b[..n]).map_err(Pour::To)?,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Pour::From(e)),
        }
    }
}

/// A file's time, for a zip: by this computer's clock, and never before 1980.
fn when(at: io::Result<SystemTime>) -> DateTime {
    let t = clock::local(at.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs() as i64));
    DateTime::from_date_and_time(t.year().clamp(0, 9999) as u16, t.month() as u8, t.day() as u8, t.hour() as u8, t.minute() as u8, t.second() as u8).unwrap_or_default()
}

/// Packs them all, but for the ones that can't be read: a program that has one open must not cost the whole backup.
fn pack(p: &Paths, to: &Path, first: Option<Value>, all: Vec<One>) -> io::Result<Vec<String>> {
    if let Some(dir) = to.parent() { fs::create_dir_all(dir)? }
    let mut z = ZipWriter::new(BufWriter::with_capacity(1 << 20, File::create(to)?));
    let mut skipped = Vec::new();
    let made = (|| -> io::Result<()> {
        if let Some(v) = first { z.start_file(MARK, SimpleFileOptions::default())?; z.write_all(serde_json::to_string_pretty(&v)?.as_bytes())? }
        for One { at, name, .. } in all {
            let ending = at.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let copy = if ending == "db" { snapshot(p, &at) } else { None };
            let mut no = |e: io::Error| skipped.push(format!("{name} ({})", match e.kind() { io::ErrorKind::PermissionDenied => "PermissionError", io::ErrorKind::NotFound => "FileNotFoundError", _ => "OSError" }));
            let (mut f, m) = match File::open(copy.as_ref().map_or(&at, |c| &c.0)).and_then(|f| { let m = f.metadata()?; Ok((f, m)) }) { Ok(x) => x, Err(e) => { no(e); continue } };
            let how = SimpleFileOptions::default().compression_method(if PACKED.contains(&&*ending) { CompressionMethod::Stored } else { CompressionMethod::Deflated })
                .large_file(m.len() > 0xf000_0000).last_modified_time(when(fs::metadata(&at).and_then(|m| m.modified())));
            z.start_file(&name, how)?;
            match pour(&mut f, &mut z) { Ok(()) => {}, Err(Pour::To(e)) => return Err(e), Err(Pour::From(e)) => { z.abort_file()?; no(e) } }
        }
        Ok(())
    })();
    // Half of one, on a full disk, looks like a backup and is none.
    match made.and_then(|_| z.finish()?.flush()) { Ok(()) => Ok(skipped), Err(e) => { let _ = fs::remove_file(to); Err(e) } }
}

/// What the system said, without its number.
fn plainly(e: &io::Error) -> String { let said = py::os_error(e); said.split_once("] ").map_or(said.clone(), |(_, s)| s.into()) }

pub fn export(p: &Paths, logs: &Logs, body: &Value) -> Answer {
    let folder = py::text_or_empty(&body["folder"]);
    let to = if folder.is_empty() { p.data.join("backups") } else { Path::new(&folder).components().collect() };
    if !folder.is_empty() && !to.is_dir() { return no(400, "that folder does not exist") }
    let (to, all) = (to.join(format!("selfbot-export-{}.zip", now().format("%Y%m%d-%H%M%S"))), all(p));
    let many = all.len();
    let first = json!({ "version": *crate::VERSION, "created": now().format("%Y-%m-%d %H:%M:%S").to_string(), "portable": device::TOLD["portable"] });
    let (skipped, size) = match pack(p, &to, Some(first), all).and_then(|s| Ok((s, fs::metadata(&to)?.len()))) {
        Ok(x) => x,
        // Nearly always the folder itself: one that can't be written to, or that Windows guards.
        Err(e) => return no(500, format!("Could not write to that folder ({}). Pick another one, like Documents or Desktop.", plainly(&e))),
    };
    let (files, left, path) = (many - skipped.len(), skipped.len(), to.to_string_lossy());
    logs.add("system", &format!("Exported {files} files to {path}{}", if left > 0 { format!(", skipped {left} in use") } else { String::new() }), None);
    Ok(json!({ "ok": true, "path": path, "files": files, "skipped": skipped.iter().take(20).collect::<Vec<_>>(), "skipped_count": left, "size": size }).into())
}

/// The quick one: settings, keys, memory, pictures and personas.
fn quick(p: &Paths) -> io::Result<PathBuf> {
    let (cfg, mut out) = (p.data.join("config"), Vec::new());
    let mut add = |at: PathBuf, name: String| if at.is_file() { out.push(One { at, name, size: 0 }) };
    for name in ["config.yaml", "instructions.txt", ".env", "bot_data.db", "personas.json"] { add(cfg.join(name), format!("config/{name}")) }
    // What the filters were put on, so that one can still be taken off afterwards.
    for on in ["pictures", "pictures_originals"] { for e in fs::read_dir(cfg.join(on)).into_iter().flatten().flatten() { add(e.path(), format!("config/{on}/{}", e.file_name().to_string_lossy())) } }
    let mut on = vec![(cfg.join("personas"), "config/personas".to_string())];
    while let Some((dir, called)) = on.pop() {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let (own, top) = (e.file_name().to_string_lossy().into_owned(), called == "config/personas");
            if top && own.starts_with('.') { continue }
            let name = format!("{called}/{own}");
            if e.file_type().is_ok_and(|t| t.is_dir()) { on.push((e.path(), name)) } else if !own.ends_with(".part") && !own.ends_with(".tmp") { add(e.path(), name) }
        }
    }
    let to = p.data.join("backups").join(format!("backup-{}.zip", now().format("%Y%m%d-%H%M%S")));
    pack(p, &to, None, out).map(|_| to)
}

pub async fn backup(p: Paths, part: Part) -> Response {
    let to = match tokio::task::spawn_blocking(move || quick(&p)).await {
        Ok(Ok(to)) => to,
        Ok(Err(e)) => return answer(no(500, format!("The backup could not be written ({}).", plainly(&e))), false),
        Err(_) => return answer(no(500, "The backup could not be written."), false),
    };
    let called = format!("attachment; filename=\"{}\"", to.file_name().unwrap_or_default().to_string_lossy());
    let mut r = file(to, part, "no-store").await;
    if let Ok(v) = HeaderValue::from_str(&called) { r.headers_mut().insert(header::CONTENT_DISPOSITION, v); }
    r
}

/// Where one of an archive's files goes: nothing for a folder. Never trusted: one called ../../Windows must not be written
/// where it asks.
fn inside(name: &str) -> Result<Option<String>, No> {
    let slashed = name.replace('\\', "/");
    if slashed.starts_with('/') { return no(400, format!("unsafe path in the archive: {name}")) }
    if slashed.ends_with('/') { return Ok(None) }
    let parts: Vec<&str> = slashed.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    if parts.contains(&"..") || parts.first().is_some_and(|f| f.contains(':')) { return no(400, format!("unsafe path in the archive: {name}")) }
    Ok((!parts.is_empty()).then(|| parts.join("/")))
}

/// Looks an archive over and unpacks it to where the next start finds it. `not` is what to say of one that is none.
fn unpack(p: &Paths, from: &Path, not: &str) -> Result<usize, No> {
    let broken = |_| No(400.try_into().expect("a status"), not.into());
    let mut z = File::open(from).ok().and_then(|f| ZipArchive::new(BufReader::with_capacity(256 << 10, f)).ok()).ok_or(()).map_err(broken)?;
    let names: Vec<String> = (0..z.len()).map(|i| z.name_for_index(i).and_then(Result::ok).unwrap_or_default().into_owned()).collect();
    let mut all = Vec::new();
    for (i, name) in names.iter().enumerate() { if let Some(to) = inside(name)? { all.push((i, to)) } }
    if !names.iter().any(|n| n == MARK) && !all.iter().any(|(_, to)| to.split('/').next() == Some("config")) { return no(400, "that does not look like a LLMSelfbot backup") }
    // Under another name until all of it is there: half a backup must not be put in place.
    let (part, whole) = (p.data.join(format!("{PENDING}.part")), p.data.join(PENDING));
    let _ = fs::remove_dir_all(&part);
    let made = (|| {
        let mut n = 0;
        for (i, to) in all.iter().filter(|(_, to)| to != MARK && !listed("folders", to.split('/').next().unwrap_or(""))) {
            let to = part.join(to);
            let mut f = to.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| File::create(&to)).map_err(Pour::To)?;
            pour(&mut z.by_index(*i).map_err(|e| Pour::From(e.into()))?, &mut f)?;
            n += 1;
        }
        let _ = fs::remove_dir_all(&whole);
        // Windows says no for a moment while a virus scanner is still looking at what was just written.
        let mut tries = 0;
        while n > 0 && let Err(e) = fs::rename(&part, &whole) { tries += 1; if tries > 40 { return Err(Pour::To(e)) } sleep(Duration::from_millis(50)) }
        Ok(n)
    })();
    if made.is_err() { let _ = fs::remove_dir_all(&part); }
    match made { Ok(n) => Ok(n), Err(Pour::From(_)) => no(400, not), Err(Pour::To(e)) => no(500, format!("Could not unpack it ({}).", plainly(&e))) }
}

fn ready(p: &Paths, logs: &Logs, from: &Path, not: &str) -> Result<Value, No> {
    let n = unpack(p, from, not)?;
    logs.add("system", &format!("Backup ready: {n} files. Restart the app to finish restoring."), Some("warn"));
    Ok(json!({ "ok": true, "files": n, "restart": true }))
}

/// One the page sends, kept on the disk while it comes in: they can be bigger than the memory.
pub async fn receive(p: &Paths, r: Request) -> Result<Aside, No> {
    let (_, mut f, _form) = appearance::field(r).await?;
    let full = |e: io::Error| No(500.try_into().expect("a status"), format!("Could not write it: {}", py::os_error(&e)).into());
    let to = Aside::new(p, "zip").map_err(full)?;
    let mut out = tokio::io::BufWriter::with_capacity(1 << 20, tokio::fs::File::create(&to.0).await.map_err(full)?);
    while let Some(piece) = f.chunk().await.map_err(|_| No(400.try_into().expect("a status"), "There was an error parsing the body".into()))? { out.write_all(&piece).await.map_err(full)? }
    out.flush().await.map_err(full)?;
    Ok(to)
}
pub fn restore(p: &Paths, logs: &Logs, sent: Aside) -> Answer { Ok(ready(p, logs, &sent.0, "not a zip file")?.into()) }

pub fn import(p: &Paths, logs: &Logs, body: &Value) -> Answer {
    let path = py::text_or_empty(&body["path"]);
    if path.is_empty() { return no(400, "no file chosen") }
    if !Path::new(&path).is_file() { return no(400, "that file does not exist") }
    let mut v = ready(p, logs, Path::new(&path), "that is not a zip file")?;
    v["note"] = "Restart the app to finish: the files are put in place before anything opens them.".into();
    Ok(v.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn data(name: &str, files: &[(&str, &str)]) -> Paths {
        let p = Paths { data: std::env::temp_dir().join(format!("{name}-{}", std::process::id())) };
        let _ = fs::remove_dir_all(&p.data);
        for (name, text) in files { let to = p.data.join(name); fs::create_dir_all(to.parent().unwrap()).unwrap(); fs::write(to, text).unwrap(); }
        p
    }
    fn zip(at: &Path, files: &[(&str, &str)]) { let mut z = ZipWriter::new(File::create(at).unwrap()); for (n, t) in files { z.start_file(*n, SimpleFileOptions::default()).unwrap(); z.write_all(t.as_bytes()).unwrap(); } z.finish().unwrap(); }

    #[test]
    fn what_is_worth_keeping() {
        let p = data("kept", &[("config/config.yaml", "a"), ("config/.env", "b"), ("config/github_auth.json", ""), ("config/bot_data.db-wal", ""), ("config/x.LOG", ""), ("config/whatsapp-1-auth/keys.db", ""), ("config/whatsapp-1-auth/keys.db-shm", ""), ("logs/app.jsonl", ""), ("cache/a/b", ""), ("snapchat/chrome/v/chrome", ""),
            ("snapchat/a/chrome/b", "c"), ("snapchat/node_modules/x/index.js", ""), ("config/ipc/x", ""), ("webview/x", ""), ("voice/cache/x", "dd"), ("restore-pending/config/config.yaml", "")]);
        assert_eq!(all(&p).iter().map(|o| (&*o.name, o.size)).collect::<Vec<_>>(), [("config/.env", 1), ("config/config.yaml", 1), ("config/whatsapp-1-auth/keys.db", 0), ("snapchat/a/chrome/b", 1), ("voice/cache/x", 2)]);
        fs::remove_dir_all(&p.data).unwrap();
    }
    #[test]
    fn out_and_back() {
        let p = data("back", &[("config/config.yaml", "a: 1"), ("config/pictures/IMG_1.jpg", "a made-up picture"), ("config/not.db", "no database")]);
        let live = Connection::open(p.config("bot_data.db")).unwrap();
        live.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE t (v); INSERT INTO t VALUES ('in the log')").unwrap();
        let to = p.data.join("backups").join("x.zip");
        assert!(pack(&p, &to, Some(json!({ "version": "1" })), all(&p)).unwrap().is_empty());
        assert_eq!(unpack(&p, &to, "no").ok(), Some(4));
        let there = p.data.join(PENDING);
        assert_eq!(["config/config.yaml", "config/pictures/IMG_1.jpg", "config/not.db"].map(|f| fs::read_to_string(there.join(f)).unwrap()), ["a: 1", "a made-up picture", "no database"]);
        assert_eq!(Connection::open(there.join("config/bot_data.db")).unwrap().query_row("SELECT v FROM t", (), |r| r.get::<_, String>(0)).unwrap(), "in the log");
        // Cut short, or damaged in the middle: said, and what was there before is there still.
        let mut raw = fs::read(&to).unwrap();
        let at = raw.windows(9).position(|w| w == b"a made-up").unwrap();
        raw[at] = b'A';
        fs::write(&to, &raw).unwrap();
        assert_eq!(unpack(&p, &to, "no").err().map(|e| e.1), Some("no".into()));
        assert!(there.join("config/config.yaml").is_file() && !p.data.join("restore-pending.part").exists());
        drop(live);
        fs::remove_dir_all(&p.data).unwrap();
    }
    #[test]
    fn nothing_outside() {
        let p = data("outside", &[("x", "")]);
        let at = p.data.join("bad.zip");
        for bad in ["../out", "config/../../out", "/etc/out", "\\out", "C:\\out", "config\\..\\..\\out"] {
            zip(&at, &[(MARK, "{}"), (bad, "x")]);
            assert_eq!(unpack(&p, &at, "no").err().map(|e| e.1), Some(format!("unsafe path in the archive: {bad}").into()));
        }
        zip(&at, &[("notes.txt", "x")]);
        assert_eq!(unpack(&p, &at, "no").err().map(|e| e.1), Some("that does not look like a LLMSelfbot backup".into()));
        zip(&at, &[("config\\", ""), ("config\\a.txt", "1"), ("./config//b.txt", "2"), ("logs/x", "3"), (MARK, "{}")]);
        assert_eq!(unpack(&p, &at, "no").ok(), Some(2));
        assert_eq!(fs::read_to_string(p.data.join(PENDING).join("config").join("b.txt")).unwrap(), "2");
        fs::remove_dir_all(&p.data).unwrap();
    }
}
