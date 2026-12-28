//! A reply that needs the web (app/utils/web/lookup.py). The model that writes it is told it can look things up, by answering with
//! only "LOOKUP: <what to find out>". A message that needs nothing costs nothing more. One that does: it is looked up, and the
//! model is asked again with what was found. A LOOKUP line is never sent to anyone.
use super::{Online, Set, agent};
use crate::{ai::{Fail, For}, clock, py};
use regex_lite::Regex;
use std::{collections::{HashMap, HashSet, VecDeque}, pin::Pin, sync::{LazyLock, Mutex}};

static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?im)^[\s*_`>"'\[(]*LOOKUP\s*[:\u{ff1a}][\s*_`"']*(.+?)[\s*_`"'\])]*$"#).unwrap());

pub const RULE: &str = "\n\n[LOOKING THINGS UP: You can check things online, like anyone with a phone. When a good reply needs something you do not know or that may have changed (news, scores, results, prices, release dates, opening hours, a place, a product, \
    someone in the news, what a link is about), reply with only this one line and nothing else: LOOKUP: <what to find out>. Only when it really matters for the reply: never for small talk, feelings, opinions, or anything about yourself. Otherwise just reply.]";
const COULD_NOT: &str = "\n\n[You tried to look it up online just now and could not find it. Reply as you would without checking. Do not write LOOKUP.]";
const NOT_NOW: &str = "\n\n[You cannot check anything online right now. Reply as you would without checking. Do not write LOOKUP.]";

/// What it wants to find out: "" when it just replied.
pub fn wanted(text: &str) -> String { LINE.captures(text).map_or(String::new(), |c| py::cut(&py::one_spaced(&c[1]), 200).into()) }
/// The reply without any such line in it.
pub fn without(text: &str) -> String { LINE.replace_all(text, "").trim().into() }

fn found(f: &agent::Found, share: bool) -> String {
    let from = f.sources.iter().take(3).map(|s| format!("{} ({})", if s.title.is_empty() { &s.site } else { &s.title }, s.url)).collect::<Vec<_>>().join("; ");
    format!("\n\n[WHAT YOU FOUND ONLINE (you just checked): {}{} Text it the way you would to a friend, in your own words, only what matters to them. Never cite a source or say in brackets where it came from. {} Do not write LOOKUP again.]",
        f.answer, if from.is_empty() { from } else { format!(" Sources: {from}.") },
        if share { "Paste a link only when they ask for one or showing them is the whole point, and then just the bare link." } else { "Do not paste links." })
}

/// How often each account looked something up in the last hour, and for whom it is doing so now.
#[derive(Default)]
pub struct Asked(Mutex<HashMap<String, Hour>>);
#[derive(Default)]
struct Hour { when: VecDeque<f64>, busy: HashSet<String> }

/// One more for as long as this lasts.
struct Busy<'a>(&'a Asked, &'a str, &'a str);
impl Drop for Busy<'_> { fn drop(&mut self) { if let Some(h) = self.0.0.lock().unwrap_or_else(|e| e.into_inner()).get_mut(self.1) { h.busy.remove(self.2); } } }

impl Asked {
    fn take<'a>(&'a self, account: &'a str, talk: &'a str, most: usize) -> Option<Busy<'a>> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Hour { when, busy } = all.entry(account.into()).or_default();
        let now = clock::now();
        while when.front().is_some_and(|t| now - t > 3600.0) { when.pop_front(); }
        if when.len() >= most || !busy.insert(talk.into()) { return None }
        when.push_back(now);
        Some(Busy(self, account, talk))
    }
}

/// The reply, asked of the model with this at the end of its instructions.
pub type Ask<'a> = &'a (dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<String, Fail>> + Send + 'a>> + Send + Sync);

/// Who it is looked up for. `looking` hears what is being looked for as it begins, and "" when that is over.
pub struct Whom<'a> { pub name: &'a str, pub talk: &'a str, pub about: &'a str, pub looking: agent::Told<'a> }

impl Online {
    pub async fn reply(&self, f: &For<'_>, s: &Set, to: Whom<'_>, ask: Ask<'_>) -> Result<String, Fail> {
        // A LIVE never waits for a search.
        if f.hurry || !s.enabled || s.per_hour == 0 { return ask(String::new()).await }
        let first = tried(ask(RULE.into()).await)?;
        let task = wanted(&first);
        if task.is_empty() { return Ok(first) }
        let say = |t: &str| self.ai.say(f, t);
        let Some(busy) = self.asked.take(f.account, to.talk, s.per_hour) else {
            say(&format!("Wanted to look up \"{task}\" for {}, but not now: {} lookup{} an hour at most", to.name, s.per_hour, if s.per_hour == 1 { "" } else { "s" }));
            return clean(ask, NOT_NOW).await
        };
        (to.looking)(&task);
        say(&format!("Looking it up for {}: {task}", to.name));
        let tab = self.browser.tab().await;
        let got = self.research(f, &s.with, &task, to.about, tab.as_ref(), &say).await;
        if let Some(t) = tab { t.close().await }
        drop(busy);
        (to.looking)("");
        if got.answer.is_empty() { say(&format!("Found nothing for {}: {task}", to.name)); return clean(ask, COULD_NOT).await }
        say(&format!("Found it for {} in {:.0}s: {}", to.name, got.took.as_secs_f64(), py::cut(&got.answer, 160)));
        // On the Logs page, folded like what a model thought: what was found, where, and how.
        let mut all = vec![format!("Looked up: {}", got.task), String::new(), got.answer.clone()];
        if !got.sources.is_empty() { all.extend([String::new(), "Sources:".into()]); all.extend(got.sources.iter().map(|s| format!("- {}: {}", s.title, s.url))) }
        if !got.steps.is_empty() { all.extend([String::new(), "How:".into()]); all.extend(got.steps.iter().map(|s| format!("- {s}"))) }
        self.ai.logs().add(f.account, &format!("Thinking (Web)\n{}", py::cut(&all.join("\n"), 12000)), Some("think"));
        clean(ask, &found(&got, s.share)).await
    }
}

/// Some reach for the browser they were trained with instead of writing LOOKUP, and are refused it: that is the same.
fn tried(got: Result<String, Fail>) -> Result<String, Fail> {
    got.or_else(|e| match e.tool_tried().and_then(|t| agent::action(&t)) { Some(a) if a["do"] == "search" && py::truthy(&a["q"]) => Ok(format!("LOOKUP: {}", py::text(&a["q"]))), _ => Err(e) })
}

async fn clean(ask: Ask<'_>, more: &str) -> Result<String, Fail> {
    let text = tried(ask(more.into()).await)?;
    if wanted(&text).is_empty() { return Ok(text) }
    let rest = without(&text);
    if !rest.is_empty() { return Ok(rest) }
    // Told not to and it did again: once more, plainly.
    Ok(without(&tried(ask(format!("{more}{NOT_NOW}")).await)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_it_wants_to_know() {
        for (t, want) in [("LOOKUP: who won", "who won"), ("**LOOKUP: \"who  won\"**", "who won"), ("hm\n> lookup : it [now]", "it [now"), ("LOOKUP\u{ff1a} x", "x"), ("look it up", ""), ("I'd LOOKUP: x", ""), ("LOOKUP:", ""), ("LOOKUP:\nnext", "next")] { assert_eq!(wanted(t), want, "{t}") }
        assert_eq!((without("yo\nLOOKUP: x\nok"), without("LOOKUP: x")), ("yo\n\nok".into(), String::new()));
    }
    #[test]
    fn so_many_an_hour() {
        let a = Asked::default();
        let one = a.take("x", "c", 2);
        assert!(one.is_some() && a.take("x", "c", 2).is_none());
        drop(one);
        assert!(a.take("x", "c", 2).is_some() && a.take("x", "d", 2).is_none() && a.take("y", "c", 2).is_some());
    }
}
