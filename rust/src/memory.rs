//! What is remembered about each person (app/utils/memory.py): every persona has its own, and someone linked to accounts
//! on other platforms is one person. The tables are made by the Python half as it starts.
use crate::db::{self, Db};
use rusqlite::params_from_iter;
use serde_json::{Map, Value};

/// How it talks to one person is kept among what it knows of them, under this name.
const TONE: &str = "__persona__";

/// Every id this person writes from, this one first.
fn ids(d: &Db, who: &str) -> Vec<String> {
    let linked = d.rows("SELECT user_id FROM person_links WHERE group_id = (SELECT group_id FROM person_links WHERE user_id = ?) ORDER BY linked_at, user_id", [who], |r| db::text(r, 0));
    std::iter::once(who.to_string()).chain(linked.into_iter().filter(|i| i != who)).collect()
}

/// What one persona knows about them, the newest where two of their accounts say different things.
pub fn facts(d: &Db, persona: &str, who: &str) -> Map<String, Value> {
    let ids = ids(d, who);
    let sql = format!("SELECT key, value FROM user_memory WHERE persona = ? AND user_id IN ({})", vec!["?"; ids.len()].join(","));
    let with = || params_from_iter(std::iter::once(persona).chain(ids.iter().map(String::as_str)));
    let row = |r: &rusqlite::Row| Ok((db::text(r, 0)?, db::value(r, 1)?));
    // A table from before the times were kept has none to go by.
    let all = d.try_rows(&format!("{sql} ORDER BY COALESCE(learned_at, 0)"), with(), row).unwrap_or_else(|_| d.rows(&sql, with(), row));
    all.into_iter().filter(|(k, _)| k != TONE).collect()
}

pub fn tone(d: &Db, persona: &str, who: &str) -> Value {
    d.rows("SELECT value FROM user_memory WHERE persona = ? AND user_id = ? AND key = ?", (persona, who, TONE), |r| db::value(r, 0)).pop().unwrap_or_default()
}
