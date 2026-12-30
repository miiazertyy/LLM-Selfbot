//! What the dashboard and the account cards count (app/web/routes/stats_routes.py). Every question is a few passes over the
//! reply logs, each on an index.
use crate::{accounts::{self, PLATFORMS, Platform}, clock, config, db::{self, Db, text}, paths::Paths, people, reply::Answer};
use rusqlite::params_from_iter;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const DAY: f64 = 86400.0;

/// The ones with a reply log that is counted, in the order they are counted.
fn counted() -> impl Iterator<Item = &'static Platform> { PLATFORMS.iter().filter(|p| p.id != "telegram") }
/// The same without Discord, whose people have numbers and not names.
fn web() -> impl Iterator<Item = &'static Platform> { counted().filter(|p| p.id != "discord") }
fn who(p: &Platform) -> &'static str { if p.id == "discord" { "user_id" } else { "chat_id" } }
fn log(p: &Platform) -> String { format!("message_log{}", p.table) }

type By = HashMap<i64, i64>;

/// How many since then, by whatever `what` says.
fn by(d: &Db, p: &Platform, since: f64, what: &str) -> By {
    d.rows(&format!("SELECT {what} AS b, COUNT(*) FROM {} WHERE ts >= ? GROUP BY b", log(p)), [since], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get(1)?))).into_iter().filter_map(|(b, n)| Some((b?, n))).collect()
}

/// By day, the days with nothing left out.
fn days(d: &Db, p: &Platform, since: f64) -> Value {
    let mut all: Vec<_> = by(d, p, since, "CAST(ts/86400 AS INT)").into_iter().collect();
    all.sort_unstable();
    all.into_iter().map(|(d, n)| json!({ "day": d, "count": n })).collect()
}

/// The name someone goes by, or their id.
fn called(name: Option<String>, id: &str) -> String { name.filter(|n| !n.is_empty()).unwrap_or(id.into()) }

struct Person { id: String, name: String, count: i64, on: &'static Platform }

fn most(d: &Db, p: &'static Platform, since: f64, limit: usize) -> Vec<Person> {
    let (t, w) = (log(p), who(p));
    d.rows(&format!("SELECT {w}, username, COUNT(*) AS n FROM {t} WHERE ts >= ? GROUP BY {w} ORDER BY n DESC LIMIT {limit}"), [since], |r| {
        let id = text(r, 0)?;
        Ok(Person { name: called(r.get(1)?, &id), id, count: r.get(2)?, on: p })
    })
}

/// Pictures of people on Discord, from what is kept of their profiles.
fn faces<'a>(d: &Db, ids: impl Iterator<Item = &'a str>) -> HashMap<String, String> {
    let ids: Vec<i64> = ids.filter_map(|i| i.parse().ok()).collect();
    if ids.is_empty() { return HashMap::new() }
    let marks = vec!["?"; ids.len()].join(",");
    d.rows(&format!("SELECT user_id, avatar FROM user_profiles WHERE user_id IN ({marks})"), params_from_iter(ids), |r| Ok((text(r, 0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default()))).into_iter().collect()
}

pub fn overview(p: &Paths) -> Answer {
    let (d, now, on) = (db::open(p), clock::now(), config::socials_on(p));
    let discord = &PLATFORMS[0];
    let shown = |p: &Platform| on.contains(&p.id);
    // One switched off keeps its fields, as nothing, so the page's sums still add up.
    let total = |p: &Platform| if shown(p) { d.number(&format!("SELECT COUNT(*) FROM {}", log(p)), ()) } else { 0 };
    let mut out = Map::new();
    out.insert("total".into(), total(discord).into());
    out.insert("total_snapchat".into(), total(&PLATFORMS[1]).into());
    let sum = |since: f64| if shown(discord) { d.number("SELECT COUNT(*) FROM message_log WHERE ts >= ?", [since]) } else { 0 };
    out.insert("windows".into(), json!({ "today": sum(now - DAY), "7d": sum(now - 7.0 * DAY), "30d": sum(now - 30.0 * DAY) }));
    out.insert("series".into(), if shown(discord) { days(&d, discord, now - 14.0 * DAY) } else { json!([]) });
    for p in web().skip(1) { out.insert(format!("total_{}", p.id), total(p).into()); }
    let hours = if shown(discord) { by(&d, discord, now - DAY, "CAST(ts/3600 AS INT)") } else { By::new() };
    let first = ((now - DAY) / 3600.0) as i64;
    out.insert("hourly".into(), (first..=first + 24).map(|h| json!({ "hour": h, "count": hours.get(&h).unwrap_or(&0) })).collect());
    let week = now - 7.0 * DAY;
    let top = if shown(discord) { most(&d, discord, week, 5) } else { Vec::new() };
    out.insert("top".into(), top.into_iter().map(|t| json!({ "user_id": t.id, "username": t.name, "count": t.count })).collect());
    out.insert("people".into(), if shown(discord) { d.number("SELECT COUNT(DISTINCT user_id) FROM message_log", ()) } else { 0 }.into());
    out.insert("people_7d".into(), if shown(discord) { d.number("SELECT COUNT(DISTINCT user_id) FROM message_log WHERE ts >= ?", [week]) } else { 0 }.into());
    for p in web() {
        let name = if p.id == "snapchat" { "snap" } else { p.id };
        out.insert(format!("{name}_series"), if shown(p) { days(&d, p, now - 14.0 * DAY) } else { json!([]) });
    }
    Ok(Value::Object(out).into())
}

/// The people who wrote the most, ever or in the last "7d", "12h", "2w", "1m".
pub fn leaderboard(p: &Paths, filter: &str) -> Answer {
    let d = db::open(p);
    let row = |r: &rusqlite::Row| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?));
    // The date by this computer's clock.
    let day = |at: &str| format!("strftime('%d %m %Y', {at}, 'unixepoch', 'localtime')");
    let (rows, label) = match window(filter) {
        None => (d.rows(&format!("SELECT username, message_count, {} FROM user_stats ORDER BY message_count DESC LIMIT 50", day("first_seen")), (), row), "all time".to_string()),
        Some((secs, label)) => (d.rows(&format!("SELECT ml.username, COUNT(*) AS n, {} FROM message_log ml LEFT JOIN user_stats us ON us.user_id = ml.user_id WHERE ml.ts >= ? GROUP BY ml.user_id ORDER BY n DESC LIMIT 50", day("COALESCE(us.first_seen, MIN(ml.ts))")), [clock::now() - secs], row), label),
    };
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let named = |d: String| match d.get(3..5).and_then(|m| m.parse::<usize>().ok()) { Some(m @ 1..=12) => format!("{}{}{}", &d[..3], MONTHS[m - 1], &d[5..]), _ => d };
    Ok(json!({ "rows": rows.into_iter().map(|(name, n, seen)| json!({ "username": name, "message_count": n, "first_seen_fmt": named(seen) })).collect::<Vec<_>>(), "filter_label": label }).into())
}

/// The same of one platform that isn't Discord, for whoever asks an account of it.
pub fn leaders(p: &Paths, on: &Platform, filter: &str, most: i64) -> Value {
    let (d, t, now) = (db::open(p), on.table, clock::now());
    let row = |r: &rusqlite::Row| Ok((db::text(r, 0)?, r.get::<_, i64>(1)?, r.get::<_, Option<f64>>(2)?.unwrap_or(now)));
    let (rows, label) = match window(filter) {
        None => (d.rows(&format!("SELECT username, message_count, first_seen FROM user_stats{t} ORDER BY message_count DESC LIMIT ?"), [most], row), "all time".to_string()),
        Some((secs, label)) => (d.rows(&format!("SELECT ml.username, COUNT(*) AS n, COALESCE(us.first_seen, MIN(ml.ts)) FROM message_log{t} ml LEFT JOIN user_stats{t} us ON us.chat_id = ml.chat_id WHERE ml.ts >= ? GROUP BY ml.chat_id ORDER BY n DESC LIMIT ?"), (now - secs, most), row), label),
    };
    json!({ "rows": rows.into_iter().map(|(name, n, seen)| json!({ "username": name, "message_count": n, "first_seen_fmt": clock::local(seen as i64).format("%d %b %Y").to_string() })).collect::<Vec<_>>(), "filter_label": label })
}

fn window(filter: &str) -> Option<(f64, String)> {
    let f = filter.trim().to_lowercase();
    let unit = f.chars().next_back()?;
    let n = f[..f.len() - unit.len_utf8()].trim_end();
    let (whole, part) = n.split_once('.').unwrap_or((n, "0"));
    if [whole, part].iter().any(|x| x.is_empty() || !x.bytes().all(|c| c.is_ascii_digit())) { return None }
    let n: f64 = n.parse().ok()?;
    let (secs, name) = match unit { 'h' => (3600.0, "hour"), 'd' => (DAY, "day"), 'w' => (7.0 * DAY, "week"), 'm' => (30.0 * DAY, "month"), _ => return None };
    Some((n * secs, format!("last {n} {name}{}", if n == 1.0 { "" } else { "s" })))
}

/// Each account's last days, for its card. A reply from before accounts were written down is the only account's, where
/// there is only one, and nobody's otherwise.
pub fn activity(p: &Paths, want: i64) -> Answer {
    let n = if want == 0 { 7 } else { want.clamp(7, 90) } as usize;
    let (d, now) = (db::open(p), clock::now());
    // Days are this computer's calendar days: "today" has to be the one its clock shows.
    let first = |back: usize| d.rows("SELECT strftime('%s', ?1, 'unixepoch', 'localtime', 'start of day', ?2, 'utc')", (now, format!("-{back} days")), |r| r.get::<_, String>(0)).first().and_then(|s| s.parse().ok()).unwrap_or(now);
    let mut dates = d.rows("WITH RECURSIVE back(n) AS (SELECT ?2 UNION ALL SELECT n - 1 FROM back WHERE n > 0) SELECT date(?1, 'unixepoch', 'localtime', '-' || n || ' days') FROM back", (now, n as i64 - 1), |r| r.get::<_, String>(0));
    dates.truncate(n);
    let (since, week) = (first(n - 1), first(6));
    let at: HashMap<&str, usize> = dates.iter().enumerate().map(|(i, d)| (d.as_str(), i)).collect();

    #[derive(Clone, Default)]
    struct Card { series: Vec<i64>, people: i64, top: Vec<(String, String, i64)>, last: Option<(String, String, f64)> }
    let on = config::socials_on(p);
    let mut out = Map::new();
    for (platform, accounts) in accounts::all(p) {
        if accounts == 0 || !on.contains(&platform.id) { continue }
        let mut cards = vec![Card { series: vec![0; n], ..Default::default() }; accounts as usize];
        let (t, w) = (log(platform), who(platform));
        if platform.id != "telegram" {
            let alone = if accounts == 1 { 1 } else { -1 };
            let acct = if d.has_column(&t, "account") { "COALESCE(account, ?1)" } else { "?1" };
            let card = |cards: &mut Vec<Card>, a: i64, f: &mut dyn FnMut(&mut Card)| if let Some(c) = usize::try_from(a - 1).ok().and_then(|a| cards.get_mut(a)) { f(c) };
            for (a, day, n) in d.rows(&format!("SELECT {acct} AS a, strftime('%Y-%m-%d', ts, 'unixepoch', 'localtime') AS d, COUNT(*) FROM {t} WHERE ts >= ?2 GROUP BY a, d"), (alone, since), |r| Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?))) {
                if let Some(i) = at.get(day.as_str()) { card(&mut cards, a, &mut |c| c.series[*i] = n) }
            }
            for (a, n) in d.rows(&format!("SELECT {acct} AS a, COUNT(DISTINCT {w}) FROM {t} WHERE ts >= ?2 GROUP BY a"), (alone, week), |r| Ok((r.get(0)?, r.get(1)?))) { card(&mut cards, a, &mut |c| c.people = n) }
            for (a, id, name, n) in d.rows(&format!("SELECT {acct} AS a, {w}, username, COUNT(*) AS n FROM {t} WHERE ts >= ?2 GROUP BY a, {w} ORDER BY a, n DESC"), (alone, week), |r| Ok((r.get(0)?, text(r, 1)?, r.get(2)?, r.get(3)?))) {
                card(&mut cards, a, &mut |c| if c.top.len() < 4 { c.top.push((id.clone(), called(Option::clone(&name), &id), n)) });
            }
            // SQLite takes the other columns from the row that has the newest ts: the last reply.
            for (a, id, name, ts) in d.rows(&format!("SELECT {acct} AS a, {w}, username, MAX(ts) FROM {t} WHERE ts >= ?2 GROUP BY a"), (alone, now - 90.0 * DAY), |r| Ok((r.get(0)?, text(r, 1)?, r.get(2)?, r.get(3)?))) {
                card(&mut cards, a, &mut |c| c.last = Some((id.clone(), called(Option::clone(&name), &id), ts)));
            }
        }
        let pics = if platform.id == "discord" { faces(&d, cards.iter().flat_map(|c| &c.top).map(|t| t.0.as_str())) } else { HashMap::new() };
        for (i, c) in cards.into_iter().enumerate() {
            let a = i as u32 + 1;
            let face = |id: &str| if platform.id == "discord" { pics.get(id).cloned().unwrap_or_default() } else { people::picture(p, platform, a, id) };
            out.insert(format!("{}_{a}", platform.id), json!({
                "today": c.series[n - 1], "week": c.series[n - 7..].iter().sum::<i64>(), "people_week": c.people, "series": c.series,
                "top": c.top.iter().map(|(id, name, n)| json!({ "id": id, "name": name, "count": n, "avatar": face(id) })).collect::<Vec<_>>(),
                "last": c.last.map(|(id, name, ts)| json!({ "id": id, "name": name, "ts": ts })),
            }));
        }
    }
    Ok(json!({ "days": n, "dates": dates, "generated_at": now, "accounts": out }).into())
}

/// Everything behind one figure of the dashboard, against the same time before it.
pub fn detail(p: &Paths, want: i64) -> Answer {
    let n = if want == 0 { 30 } else { want.clamp(1, 365) };
    let (d, now, on) = (db::open(p), clock::now(), config::socials_on(p));
    let (since, before) = (now - n as f64 * DAY, now - 2.0 * n as f64 * DAY);
    let logs: Vec<_> = counted().filter(|p| on.contains(&p.id)).collect();
    let each = |f: &dyn Fn(&'static Platform) -> i64| logs.iter().map(|p| f(p)).sum::<i64>();

    let mine: HashMap<&str, i64> = logs.iter().map(|p| (p.id, d.number(&format!("SELECT COUNT(*) FROM {} WHERE ts >= ?", log(p)), [since]))).collect();
    let daily: HashMap<&str, By> = logs.iter().map(|p| (p.id, by(&d, p, since, "CAST(ts/86400 AS INT)"))).collect();
    let first = (since / DAY) as i64;
    let on_day = |day: i64, p: &Platform| daily.get(p.id).and_then(|b| b.get(&day)).copied().unwrap_or(0);
    let series: Vec<Value> = (first..=first + n).map(|day| {
        let mut m = Map::from_iter([("day".to_string(), day.into())]);
        m.extend(counted().map(|p| (p.id.to_string(), on_day(day, p).into())));
        m.into()
    }).collect();
    let shape = |what: &str, n: i64| -> Vec<i64> {
        let all: Vec<By> = logs.iter().map(|p| by(&d, p, since, &format!("CAST(strftime('{what}', ts, 'unixepoch', 'localtime') AS INT)"))).collect();
        (0..n).map(|i| all.iter().filter_map(|b| b.get(&i)).sum()).collect()
    };
    let (hourly, weekday) = (shape("%H", 24), shape("%w", 7));

    let mut top: Vec<Person> = logs.iter().flat_map(|p| most(&d, p, since, 12)).collect();
    top.sort_by_key(|t| std::cmp::Reverse(t.count));
    top.truncate(12);
    let pics = faces(&d, top.iter().filter(|t| t.on.id == "discord").map(|t| t.id.as_str()));
    let accounts: HashMap<&str, u32> = accounts::all(p).into_iter().map(|(p, n)| (p.id, n.max(1))).collect();
    let face = |t: &Person| if t.on.id == "discord" { pics.get(&t.id).cloned().unwrap_or_default() }
        else { (1..=accounts[t.on.id]).map(|a| people::picture(p, t.on, a, &t.id)).find(|u| !u.is_empty()).unwrap_or_default() };

    // The first of the best, when several are.
    let best = |v: &mut dyn Iterator<Item = (i64, i64)>| v.fold(None, |b: Option<(i64, i64)>, x| if b.is_some_and(|b| b.1 >= x.1) { b } else { Some(x) }).unwrap_or((0, 0));
    let hour = best(&mut (0..).zip(hourly.iter().copied()));
    let day = best(&mut (first..=first + n).map(|day| (day, counted().map(|p| on_day(day, p)).sum())));
    let at = |v: &[i64], k: &str| -> Value { v.iter().enumerate().map(|(i, n)| { let mut m = Map::new(); m.insert(k.into(), i.into()); m.insert("count".into(), (*n).into()); Value::from(m) }).collect() };
    Ok(json!({
        "days": n, "generated_at": now, "total": mine.values().sum::<i64>(),
        "previous": each(&|p| d.number(&format!("SELECT COUNT(*) FROM {} WHERE ts >= ? AND ts < ?", log(p)), [before, since])),
        "platform": counted().map(|p| (p.id.to_string(), mine.get(p.id).copied().unwrap_or(0).into())).collect::<Map<_, _>>(),
        "series": series, "hourly": at(&hourly, "hour"), "weekday": at(&weekday, "day"),
        "top": top.iter().map(|t| json!({ "id": t.id, "name": t.name, "count": t.count, "platform": t.on.id, "avatar": face(t) })).collect::<Vec<_>>(),
        "people": {
            "window": each(&|p| d.number(&format!("SELECT COUNT(DISTINCT {}) FROM {} WHERE ts >= ?", who(p), log(p)), [since])),
            "previous": each(&|p| d.number(&format!("SELECT COUNT(DISTINCT {}) FROM {} WHERE ts >= ? AND ts < ?", who(p), log(p)), [before, since])),
            "all_time": each(&|p| d.number(&format!("SELECT COUNT(DISTINCT {}) FROM {}", who(p), log(p)), ())),
            // Someone's row is made with their first message.
            "new": each(&|p| d.number(&format!("SELECT COUNT(*) FROM user_stats{} WHERE first_seen >= ?", p.table), [since])),
        },
        "busiest": { "hour": (hour.1 > 0).then_some(hour.0), "hour_count": hour.1, "day": day.0, "day_count": day.1 },
    }).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_window_in_words() {
        let w = |f: &str| window(f).map(|(s, l)| (s / DAY, l)).unwrap_or_default();
        assert_eq!(w(" 7D "), (7.0, "last 7 days".into()));
        assert_eq!(w("1 w"), (7.0, "last 1 week".into()));
        assert_eq!(w("1.5d"), (1.5, "last 1.5 days".into()));
        assert_eq!(w("2.0m"), (60.0, "last 2 months".into()));
        for no in ["", "d", "7", "7y", ".5d", "5.d", "-1d", "1e3d", "7é", "inf d"] { assert!(window(no).is_none(), "{no}") }
    }
    #[test]
    fn no_database_counts_nothing() {
        let p = Paths { data: std::env::temp_dir().join("no-such-folder-of-this-app") };
        for a in [overview(&p), leaderboard(&p, ""), detail(&p, 30)] { assert!(a.is_ok()) }
        assert!(!p.data.exists());
    }
}
