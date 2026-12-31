//! The database, the same file as the Python app's (app/utils/db.py). Opened for each question and closed after it, as there:
//! a backup being put back has to be able to replace the file.
use crate::{accounts::{PLATFORMS, Platform}, clock, paths::Paths};
use rusqlite::{Connection, OpenFlags, Params, Row, Transaction, TransactionBehavior, types::ValueRef};
use serde_json::Value;
use std::{collections::HashMap, sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};

pub struct Db(Option<Connection>);

/// No file, or one that can't be opened, reads as an empty one.
pub fn open(p: &Paths) -> Db {
    let c = Connection::open_with_flags(p.config("bot_data.db"), OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok();
    // An account may be writing: wait for it.
    if let Some(c) = &c { let _ = c.busy_timeout(Duration::from_secs(15)); let _ = c.execute_batch("PRAGMA synchronous=NORMAL"); }
    if c.is_some() && HOLDS.load(Relaxed) { hold(p) }
    Db(c)
}

/// The last one to close the database writes everything back into the file and waits for the disk. That was after every question, and
/// eleven times the work of the change itself. With one that stays open it is once in a while, and when the program ends.
static HOLDS: AtomicBool = AtomicBool::new(false);
static HELD: Mutex<Option<Connection>> = Mutex::new(None);

/// From now on one stays open. Only for the program that runs the accounts: a backup is put back before it starts.
pub fn stay_open() { HOLDS.store(true, Relaxed) }
pub fn let_go() { HOLDS.store(false, Relaxed); HELD.lock().unwrap_or_else(|e| e.into_inner()).take(); }
fn hold(p: &Paths) {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_some() { return }
    let Ok(c) = Connection::open_with_flags(p.config("bot_data.db"), OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX) else { return };
    // It counts as open once it has read something.
    if c.busy_timeout(Duration::from_secs(15)).and_then(|()| c.query_row("SELECT COUNT(*) FROM sqlite_master", (), |_| Ok(()))).is_ok() { *held = Some(c) }
}

impl Db {
    /// Every row, or nothing when a table or a column isn't there yet.
    pub fn rows<T>(&self, sql: &str, with: impl Params, f: impl FnMut(&Row) -> rusqlite::Result<T>) -> Vec<T> { self.try_rows(sql, with, f).unwrap_or_default() }

    pub fn try_rows<T>(&self, sql: &str, with: impl Params, f: impl FnMut(&Row) -> rusqlite::Result<T>) -> rusqlite::Result<Vec<T>> {
        let Some(c) = &self.0 else { return Ok(Vec::new()) };
        c.prepare(sql)?.query_map(with, f)?.collect()
    }

    /// The rows `which` gives the numbers of, one by one and for as long as it is told to go on: what is not needed is
    /// never read, and sorting numbers is much less work than sorting whole messages.
    pub fn each(&self, which: &str, with: impl Params, sql: &str, mut f: impl FnMut(&Row) -> rusqlite::Result<bool>) {
        let Some(c) = &self.0 else { return };
        let _ = (|| {
            let mut one = c.prepare(sql)?;
            for n in self.try_rows(which, with, |r| r.get::<_, i64>(0))? { if let Some(r) = one.query([n])?.next()? && !f(r)? { break } }
            Ok::<_, rusqlite::Error>(())
        })();
    }

    /// A change. One that can't be made is left: these are counts, and no reason to lose an answer over.
    pub fn run(&self, sql: &str, with: impl Params) { let _ = self.try_run(sql, with); }

    pub fn try_run(&self, sql: &str, with: impl Params) -> rusqlite::Result<usize> { self.0.as_ref().map_or(Ok(0), |c| c.execute(sql, with)) }

    /// Several changes, made together or not at all.
    pub fn together<T>(&self, f: impl FnOnce(&Self) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
        let Some(c) = &self.0 else { return Err(rusqlite::Error::InvalidQuery) };
        let t = Transaction::new_unchecked(c, TransactionBehavior::Immediate)?;
        let got = f(self)?;
        t.commit().map(|_| got)
    }

    /// One number: 0 when there is nothing to count.
    pub fn number(&self, sql: &str, with: impl Params) -> i64 { self.rows(sql, with, |r| r.get::<_, Option<i64>>(0)).first().copied().flatten().unwrap_or(0) }

    fn columns(&self, table: &str) -> Vec<String> { self.rows("SELECT name FROM pragma_table_info(?)", [table], |r| r.get(0)) }

    /// A column an older table doesn't have yet. Another process may add it at the same moment.
    fn add_column(&self, table: &str, name: &str, kind: &str) -> rusqlite::Result<()> {
        if self.columns(table).is_empty() || self.has_column(table, name) { return Ok(()) }
        match self.try_run(&format!("ALTER TABLE {table} ADD COLUMN {name} {kind}"), ()) { Err(e) if !e.to_string().to_lowercase().contains("duplicate column") => Err(e), _ => Ok(()) }
    }

    pub fn has_column(&self, table: &str, column: &str) -> bool { !self.rows("SELECT 1 FROM pragma_table_info(?) WHERE name = ?", (table, column), |_| Ok(())).is_empty() }
}

/// Whose key a persona became a part of, and what is in them.
const PERSONAL: [(&str, &str, &str); 3] = [
    ("pictures", "filename TEXT NOT NULL, description TEXT NOT NULL DEFAULT '', look TEXT NOT NULL DEFAULT '', strength REAL NOT NULL DEFAULT 0, original TEXT NOT NULL DEFAULT ''", "filename"),
    // A Discord id that comes as text still finds the number that was stored.
    ("user_memory", "user_id INTEGER, key TEXT, value TEXT, learned_at REAL NOT NULL DEFAULT 0", "user_id, key"),
    ("user_summaries", "user_key TEXT NOT NULL, summary TEXT NOT NULL, generated_at REAL NOT NULL, message_count INTEGER NOT NULL DEFAULT 0, settings_sig TEXT NOT NULL DEFAULT '', source TEXT NOT NULL DEFAULT '', recent TEXT NOT NULL DEFAULT ''", "user_key"),
];
fn personal(name: &str, (_, columns, key): (&str, &str, &str)) -> String { format!("CREATE TABLE IF NOT EXISTS {name} (persona TEXT NOT NULL DEFAULT 'default', {columns}, PRIMARY KEY (persona, {key}))") }

/// The database as this version wants it, made when there is none. What an older one has stays: columns are added, and a table whose
/// key changed is made anew with everything in it, after a copy of the whole file.
pub fn ready(p: &Paths, say: &dyn Fn(&str)) {
    let made = (|| {
        let c = Connection::open(p.config("bot_data.db"))?;
        c.busy_timeout(Duration::from_secs(30))?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL")?;
        let d = Db(Some(c));
        for sql in ["channels (id INTEGER PRIMARY KEY)", "user_profiles (user_id INTEGER PRIMARY KEY, bio TEXT, fetched_at REAL NOT NULL)",
            "unresponded_messages (user_id INTEGER NOT NULL, channel_id INTEGER NOT NULL, content TEXT NOT NULL, received_at REAL NOT NULL, nudge_sent INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (user_id, channel_id))"] {
            d.try_run(&format!("CREATE TABLE IF NOT EXISTS {sql}"), ())?;
        }
        for on in PLATFORMS { counts(&d, on.id == "discord", on.table)? }
        // Pictures had no persona and no look at first: the look's columns come first, to be carried along.
        for t in PERSONAL { if t.0 != "user_summaries" { d.try_run(&personal(t.0, t), ())?; } }
        for (column, kind) in [("look", "TEXT NOT NULL DEFAULT ''"), ("strength", "REAL NOT NULL DEFAULT 0"), ("original", "TEXT NOT NULL DEFAULT ''")] { d.add_column("pictures", column, kind)? }
        Ok::<_, rusqlite::Error>(d)
    })();
    let d = match made { Ok(d) => d, Err(e) => { say(&format!("[DB] {e}")); return } };
    let done = (|| {
        let old = |d: &Db| PERSONAL.into_iter().filter(|(t, ..)| !d.columns(t).is_empty() && !d.has_column(t, "persona")).collect::<Vec<_>>();
        if old(&d).is_empty() { return Ok(false) }
        let to = p.data.join("backups");
        let _ = std::fs::create_dir_all(&to);
        if let Some(c) = &d.0 { c.backup("main", to.join(format!("bot_data-before-personas-{}.db", clock::now() as i64)), None::<fn(rusqlite::backup::Progress)>)? }
        d.together(|d| {
            // Asked again with the file held: another one may just have done it.
            for t in old(d) {
                let (new, there) = (format!("{}__p", t.0), d.columns(t.0));
                d.try_run(&format!("DROP TABLE IF EXISTS {new}"), ())?;
                d.try_run(&personal(&new, t), ())?;
                let both = d.columns(&new).into_iter().filter(|c| c != "persona" && there.contains(c)).collect::<Vec<_>>().join(", ");
                d.try_run(&format!("INSERT OR IGNORE INTO {new} (persona, {both}) SELECT 'default', {both} FROM {}", t.0), ())?;
                d.try_run(&format!("DROP TABLE {}", t.0), ())?;
                d.try_run(&format!("ALTER TABLE {new} RENAME TO {}", t.0), ())?;
            }
            Ok(true)
        })
    })();
    match done {
        Ok(true) => say("[DB] Pictures, memory and summaries now belong to a persona; everything so far is Default's."),
        Err(e) => say(&format!("[DB] Could not give each persona its own pictures and memory yet: {e}")),
        _ => {}
    }
    if let Err(e) = d.add_column("user_memory", "learned_at", "REAL NOT NULL DEFAULT 0") { say(&format!("[DB] Could not note when facts are learned yet: {e}")) }
}

/// Whom a platform's accounts ignore, how much each person wrote, and when.
pub fn counts(d: &Db, discord: bool, t: &str) -> rusqlite::Result<()> {
    let (id, kind) = if discord { ("user_id", "INTEGER") } else { ("chat_id", "TEXT") };
    d.try_run(&format!("CREATE TABLE IF NOT EXISTS ignored_users{t} (id {kind} PRIMARY KEY)"), ())?;
    d.try_run(&format!("CREATE TABLE IF NOT EXISTS user_stats{t} ({id} {kind} PRIMARY KEY, username TEXT NOT NULL DEFAULT '', message_count INTEGER NOT NULL DEFAULT 0, first_seen REAL NOT NULL)"), ())?;
    d.try_run(&format!("CREATE TABLE IF NOT EXISTS message_log{t} (id INTEGER PRIMARY KEY AUTOINCREMENT, {id} {kind} NOT NULL, username TEXT NOT NULL, ts REAL NOT NULL, account INTEGER)"), ())?;
    let (by, when) = if discord { ("user_ts", "ts") } else { ("ts", "tsonly") };
    d.try_run(&format!("CREATE INDEX IF NOT EXISTS idx_message_log{t}_{by} ON message_log{t} ({id}, ts)"), ())?;
    d.try_run(&format!("CREATE INDEX IF NOT EXISTS idx_message_log{t}_{when} ON message_log{t} (ts)"), ())?;
    d.try_run(&format!("CREATE INDEX IF NOT EXISTS idx_user_stats{t}_count ON user_stats{t} (message_count DESC)"), ())?;
    // Which account it came in on wasn't written down at first.
    d.add_column(&format!("message_log{t}"), "account", "INTEGER")
}

/// Forgets every profile that was looked up, and says how many there were.
pub fn forget_profiles(p: &Paths) -> rusqlite::Result<usize> { open(p).0.map_or(Ok(0), |c| c.execute("DELETE FROM user_profiles", ())) }

/// What a persona has in here, given to a copy of it.
pub fn copy_persona(p: &Paths, from: &str, to: &str, memory: bool) -> rusqlite::Result<()> {
    let d = open(p);
    for (table, columns) in [("pictures", "filename, description, look, strength, original"), ("user_memory", "user_id, key, value, learned_at"), ("user_summaries", "user_key, summary, generated_at, message_count, settings_sig, source, recent")] {
        if table != "pictures" && !memory || !d.has_column(table, "persona") { continue }
        // Those an older table doesn't have yet are left out.
        let columns = columns.split(", ").filter(|c| d.has_column(table, c)).collect::<Vec<_>>().join(", ");
        d.try_run(&format!("INSERT OR REPLACE INTO {table} (persona, {columns}) SELECT ?, {columns} FROM {table} WHERE persona = ?"), (to, from))?;
    }
    Ok(())
}

pub fn forget_persona(p: &Paths, id: &str) { let d = open(p); for t in ["pictures", "user_memory", "user_summaries"] { d.run(&format!("DELETE FROM {t} WHERE persona = ?"), [id]) } }

/// The originals the personas' pictures were made from, or nothing when that can't be told: then none may be thrown away.
pub fn originals(p: &Paths) -> Option<Vec<String>> {
    let d = open(p);
    if !d.has_column("pictures", "original") { return None }
    d.try_rows("SELECT DISTINCT original FROM pictures WHERE original != ''", (), |r| r.get(0)).ok()
}

/// What is written down about a picture.
#[derive(Clone, Default)]
pub struct Picture { pub description: String, pub look: String, pub strength: f64, pub original: String }

/// Counts a message of theirs that got an answer, and which of the platform's accounts it came in on.
pub fn answered(p: &Paths, on: &Platform, who: &str, name: &str, account: Option<i64>) {
    let (t, id) = (on.table, if on.id == "discord" { "user_id" } else { "chat_id" });
    let who: rusqlite::types::Value = if on.id == "discord" { let Ok(n) = who.trim().parse::<i64>() else { return }; n.into() } else { who.to_string().into() };
    let _ = open(p).together(|d| {
        d.try_run(&format!("INSERT INTO user_stats{t} ({id}, username, message_count, first_seen) VALUES (?, ?, 1, ?) ON CONFLICT({id}) DO UPDATE SET message_count = message_count + 1, username = excluded.username"), (&who, name, clock::now()))?;
        d.try_run(&format!("INSERT INTO message_log{t} ({id}, username, ts, account) VALUES (?, ?, ?, ?)"), (&who, name, clock::now(), account))
    });
}

/// Those of a persona, by their names.
pub fn pictures(d: &Db, who: &str) -> HashMap<String, Picture> {
    d.rows("SELECT filename, description, look, strength, original FROM pictures WHERE persona = ?", [who], |r| {
        Ok((r.get(0)?, Picture { description: text(r, 1)?, look: text(r, 2)?, strength: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0), original: text(r, 4)? }))
    }).into_iter().collect()
}

/// Only what it shows: the look on it stays.
pub fn describe_picture(p: &Paths, who: &str, name: &str, said: &str) -> rusqlite::Result<()> {
    open(p).try_run("INSERT INTO pictures (persona, filename, description) VALUES (?, ?, ?) ON CONFLICT(persona, filename) DO UPDATE SET description = excluded.description", (who, name, said)).map(|_| ())
}

/// A picture has this look on it now, and maybe another name. What it shows stays the same.
pub fn picture_dressed(p: &Paths, who: &str, name: &str, new: &str, (look, strength, original): (&str, f64, &str)) -> rusqlite::Result<()> {
    let Some(mut c) = open(p).0 else { return Ok(()) };
    let t = c.transaction()?;
    if new != name { t.execute("UPDATE OR REPLACE pictures SET filename = ? WHERE persona = ? AND filename = ?", (new, who, name))?; }
    t.execute("INSERT INTO pictures (persona, filename, description, look, strength, original) VALUES (?, ?, '', ?, ?, ?) ON CONFLICT(persona, filename) DO UPDATE SET look = excluded.look, strength = excluded.strength, original = excluded.original", (who, new, look, strength, original))?;
    t.commit()
}

/// Some pictures went, and the ones after them have other names now.
pub fn pictures_moved(p: &Paths, who: &str, gone: &[String], moved: &[(String, String)]) -> rusqlite::Result<()> {
    let Some(mut c) = open(p).0 else { return Ok(()) };
    let t = c.transaction()?;
    for name in gone { t.execute("DELETE FROM pictures WHERE persona = ? AND filename = ?", (who, name))?; }
    for (old, new) in moved { t.execute("UPDATE OR REPLACE pictures SET filename = ? WHERE persona = ? AND filename = ?", (new, who, old))?; }
    t.commit()
}

/// Replies stay with the account that sent them when one is taken out and the ones after it move up a number. Its own are
/// nobody's from then on: in the totals, on no card.
pub fn account_gone(p: &Paths, table: &str, gone: u32) {
    let Some(mut c) = open(p).0 else { return };
    let _ = (|| {
        let t = c.transaction()?;
        t.execute(&format!("UPDATE message_log{table} SET account = 0 WHERE account = ?"), [gone])?;
        t.execute(&format!("UPDATE message_log{table} SET account = account - 1 WHERE account > ?"), [gone])?;
        t.commit()
    })();
}

/// A value the way Python hands it to a page.
pub fn value(r: &Row, i: usize) -> rusqlite::Result<Value> {
    Ok(match r.get_ref(i)? { ValueRef::Integer(n) => n.into(), ValueRef::Real(f) => f.into(), ValueRef::Text(t) => String::from_utf8_lossy(t).into(), _ => Value::Null })
}

/// A person's id as text: Discord's are numbers in the database, and too long for a number in a page.
pub fn text(r: &Row, i: usize) -> rusqlite::Result<String> {
    Ok(match r.get_ref(i)? { ValueRef::Integer(n) => n.to_string(), ValueRef::Real(f) => f.to_string(), ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(), _ => String::new() })
}
