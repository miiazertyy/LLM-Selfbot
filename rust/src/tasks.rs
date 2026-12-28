//! The small jobs a model does behind the scenes: what to remember of someone, what language they write in, a long talk made
//! short, a word to somebody who was left without an answer. The words are the Python app's (app/utils/ai.py).
use crate::{ai::{Ai, Fail, For}, py};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(FENCE, r"^```[a-zA-Z]*\s*|\s*```$");
re!(PREAMBLE, r"(?i)^(here'?s|here is|summary)\b[^:\n]{0,40}:$");
re!(BULLET, r"^[*•]\s+");

fn says(who: &Value) -> &str { who["content"].as_str().unwrap_or("") }
fn listed(m: &Map<String, Value>, before: &str) -> String { m.iter().map(|(k, v)| format!("{before}{k}: {}", py::text(v))).collect::<Vec<_>>().join("\n") }

/// JSON a model wrote, in a fence or not.
fn json_in(text: &str) -> Value { serde_json::from_str(text.replace("```json", "").replace("```", "").trim()).unwrap_or_default() }

/// How many points a summary has under its headline, and room enough to write them.
fn size(length: &str) -> (&'static str, i64) { match length { "short" => ("two points", 200), "detailed" => ("five or six points", 600), _ => ("three or four points", 380) } }

impl Ai {
    pub(crate) async fn small(&self, f: &For<'_>, system: &str, ask: &str, most: i64, temperature: f64) -> Result<String, Fail> {
        let m = [json!({ "role": "system", "content": system }), json!({ "role": "user", "content": ask })];
        Ok(self.chat(&For { job: "small", ..*f }, &m, Some(most), Map::from_iter([("temperature".into(), temperature.into())])).await?.text)
    }

    /// Like small, where nothing at all is a fine answer: a line in the log when it failed for more than a limit.
    async fn quietly(&self, f: &For<'_>, what: &str, system: &str, ask: &str, most: i64, temperature: f64) -> String {
        self.small(f, system, ask, most, temperature).await.unwrap_or_else(|e| { if !e.limited() { self.say(f, &format!("{what}: {e}")) } String::new() })
    }

    /// What somebody said about themselves that is worth knowing the next time.
    pub async fn remember(&self, f: &For<'_>, said: &str, answered: &str, known: &Map<String, Value>) -> Map<String, Value> {
        let known = if known.is_empty() { String::new() } else { format!("\nAlready stored facts (do NOT re-extract these unless the value changed):\n{}\n", listed(known, "  ")) };
        let ask = format!("User message: \"{said}\"\nAssistant reply: \"{answered}\"\n{known}\n\
            Extract anything the USER said about themselves that would be useful to know in a later conversation.\n\
            WORTH REMEMBERING (examples, not a fixed list):\n\
            - who they are: name, age, where they live, language, job, school\n\
            - what they like and dislike: games, music, films, food, teams\n\
            - their life: pets, family, partner, friends they mention by name\n\
            - what they do: hobbies, sports, what they are studying or working on\n\
            - plans and events they mention, and anything they ask you to remember\n\
            RULES:\n\
            - Only extract from the USER message. Ignore the assistant reply.\n\
            - Ignore Discord @mentions. They are not the user's name.\n\
            - Ignore passing moods: tired, bored, sad, happy, busy right now.\n\
            - Ignore empty values: yes, no, maybe, idk.\n\
            - Ignore questions. A question tells you nothing about them.\n\
            - Keys are short lowercase snake_case, like name, city, favourite_game, pet_name.\n\
            - Prefer recording something over recording nothing, as long as the user actually said it about themselves.\n\
            If there is genuinely nothing, return exactly: {{}}\n\
            Return ONLY the JSON object. No explanation, no markdown, no extra text.");
        let got = self.quietly(f, "Memory Extract Error", "You are a JSON-only memory extractor. Output nothing except a valid JSON object.", &ask, 200, 0.1).await;
        json_in(&got).as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()).filter_map(|(k, v)| {
            let v = match v { Value::Array(all) => all.iter().map(py::text).collect::<Vec<_>>().join(", "), v => py::text(v) };
            let (k, v) = (k.to_lowercase().replace([' ', '-'], "_").chars().take(40).collect::<String>(), v.trim().to_string());
            (!k.is_empty() && v.chars().count() >= 2).then(|| (k, v.into()))
        }).collect()
    }

    /// Which of the things known about somebody they just took back.
    pub async fn forget(&self, f: &For<'_>, said: &str, known: &Map<String, Value>) -> Vec<String> {
        if known.is_empty() { return Vec::new() }
        let ask = format!("Stored facts about the user:\n{}\n\nNew user message: \"{said}\"\n\n\
            Does the user's message indicate that any stored fact is WRONG, was a JOKE, should be FORGOTTEN, or is being CORRECTED? This includes:\n\
            - Explicit corrections: 'I'm not actually 22', 'my name isn't Jake', 'I lied about my job'\n\
            - Jokes/retractions: 'lol I was kidding', 'that was a joke', 'I made that up'\n\
            - Forget requests: 'forget what I said about my age', 'don't remember that', 'ignore that'\n\
            - Contradictions: if they previously said location=Paris and now say 'I live in Tokyo'\n\n\
            Return ONLY a JSON array of key names that should be DELETED from memory. Example: [\"age\", \"location\"]\n\
            If nothing should be deleted, return exactly: []\n\
            Return ONLY the JSON array. No explanation, no markdown, no extra text.", listed(known, "- "));
        let got = self.quietly(f, "Memory Deletion Detect Error", "You are a JSON-only memory auditor. You output nothing except valid JSON arrays of strings.", &ask, 100, 0.1).await;
        crate::providers::strings(&json_in(&got))
    }

    /// The language somebody writes in, like "fr". None: it couldn't be told, and what it was before still goes.
    pub async fn language(&self, f: &For<'_>, talk: &[Value], now: &str) -> Option<String> {
        let mut theirs: Vec<&str> = talk[talk.len().saturating_sub(8)..].iter().filter(|m| m["role"] == "user").map(says).collect();
        if theirs.last() != Some(&now) { theirs.push(now) }
        let ask = format!("Identify the single most likely language the user is writing in based on these recent messages.\n\nMessages:\n{}\n\n\
            Reply with ONLY the BCP-47 language tag (e.g. 'en', 'fr', 'es', 'ar', 'de', 'pt', 'it', 'nl', 'ru', 'ja', 'zh').\nNo explanation, no punctuation, no extra text.",
            theirs[theirs.len().saturating_sub(5)..].iter().map(|m| format!("- {m}")).collect::<Vec<_>>().join("\n"));
        let got = self.small(f, "You are a language detector. Output only a BCP-47 language tag.", &ask, 8, 0.0).await.ok()?.trim().to_lowercase();
        let tag = got.split('-').next().unwrap_or("");
        (!tag.is_empty() && tag.chars().count() <= 5 && tag.chars().all(char::is_alphabetic)).then(|| tag.into())
    }

    /// A long talk as a few words about its beginning, and the last of it as it was.
    pub async fn shorten(&self, f: &For<'_>, talk: Vec<Value>, instructions: &str) -> Vec<Value> {
        const LAST: usize = 6;
        if talk.len() <= LAST + 2 { return talk }
        let (old, new) = talk.split_at(talk.len() - LAST);
        let lines: Vec<String> = old.iter().map(|m| format!("{}: {}", if m["role"] == "user" { "User" } else { "You" }, says(m))).collect();
        let ask = format!("Here is a conversation transcript:\n\n{}\n\nWrite a brief summary of this conversation in 2-3 sentences from your perspective. \
            Focus on key facts, topics discussed, and the emotional tone. Write in first person as if you are remembering what was discussed.", lines.join("\n"));
        let Ok(got) = self.small(f, instructions, &ask, 200, 0.3).await else { return talk };
        std::iter::once(json!({ "role": "assistant", "content": format!("[Earlier in this conversation: {}]", got.trim()) })).chain(new.iter().cloned()).collect()
    }

    /// A conversation as the Memory page shows it, for whoever has the account: who said what, oldest first.
    pub async fn summary(&self, f: &For<'_>, lines: &[(String, String)], their: &str, length: &str, language: &str) -> Result<String, Fail> {
        if lines.is_empty() { return Ok(String::new()) }
        let talk = lines.iter().map(|(who, said)| format!("{who}: {said}")).collect::<Vec<_>>().join("\n");
        Ok(tidy(&self.small(f, &about(their, length, language), &format!("The conversation, oldest first:\n\n{talk}"), size(length).1, 0.3).await?))
    }

    /// Something longer than a chat line, with no thinking or fences around it. Empty when nobody could write it.
    pub async fn condense(&self, f: &For<'_>, ask: &str, instructions: &str, most: i64) -> String { tidy(&self.small(f, instructions, ask, most, 0.3).await.unwrap_or_default()) }

    /// A word to somebody who never got an answer. How long ago that was makes how it sounds.
    pub async fn nudge(&self, f: &For<'_>, said: &str, days: f64, instructions: &str) -> String {
        let tone = if days < 1.5 {
            "You only just noticed you missed their message. Give a very brief, casual acknowledgement of missing it, one short phrase max, then respond to what they actually said. \
             Examples of the acknowledgement part: 'omg just saw this', 'wait I missed this lol', 'my bad just seeing this'. Keep the whole message short and natural."
        } else if days < 3.0 {
            "A couple of days have passed since their message. You may or may not acknowledge the gap, do what feels most natural. If you do acknowledge it, keep it very brief and casual. \
             Either way, respond to what they actually said. Don't overthink it."
        } else {
            "Several days have passed. Don't acknowledge the gap at all, just resume the conversation naturally as if you're picking up where you left off. Real people do this all the time."
        };
        let ask = format!("The person sent you this message {days:.1} day(s) ago and you never replied:\n\"{said}\"\n\n{tone}\n\nWrite your reply now. Stay completely in character. No bullet points, no formal structure.");
        let most = match self.known(f.persona).await { Ok(k) => k.most_tokens(), Err(_) => return String::new() };
        let m = [json!({ "role": "system", "content": instructions }), json!({ "role": "user", "content": ask })];
        match self.chat(&For { job: "replies", ..*f }, &m, Some(most), Map::new()).await {
            Ok(s) => s.text.trim().into(),
            Err(e) => { if !e.limited() { self.say(f, &format!("Nudge Generate Error: {e}")) } String::new() }
        }
    }
}

/// What a summary has to look like: a headline and a few short points, which is what webui/src/lib/summarymd.ts draws. It
/// describes the conversation to the account's owner, so the persona has no part in it.
fn about(their: &str, length: &str, language: &str) -> String {
    let names = [("en", "English"), ("fr", "French"), ("es", "Spanish"), ("de", "German"), ("pt", "Portuguese"), ("it", "Italian"), ("ar", "Arabic"), ("nl", "Dutch")];
    let lang = match language {
        "" | "auto" => "Write it in the language the conversation is mostly in, labels included.".into(),
        l => format!("Write it in {}, labels included.", names.iter().find(|n| n.0 == l).map_or(l, |n| n.1)),
    };
    format!("You summarise a chat conversation for the person who owns the account. Lines marked 'Me' were sent by that account; the others are from {their}. \
        Reply with exactly this shape and nothing else:\n\
        **<what the conversation is mainly about, at most 10 words>**\n\
        - **<Label>:** <one short line, at most 14 words>\n\
        Under the headline, write {}, one per line, each starting with '- '. A label is one to three words, like Topics, Vibe, Plans, Mood, Inside jokes or Waiting on. \
        Use Waiting on for anything left open: a question {their} is still waiting on, a plan, a promise. Say each thing once, in plain words. \
        No other headings, no intro, no closing line, no quotes of whole messages. Refer to them by name and to the account as 'you'. \
        Stick to what the messages actually say; do not guess at anything else. {lang}", size(length).0)
}

/// Without a fence around it, a "Here is the summary:" before it, or empty lines in it.
fn tidy(text: &str) -> String {
    let text = FENCE.replace_all(text.trim(), "");
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) { if !out.is_empty() || !PREAMBLE.is_match(line) { out.push(BULLET.replace(line, "- ").into_owned()) } }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tidied() {
        assert_eq!(tidy("```markdown\nHere's the summary:\n**Hi**\n\n* **A:** b\n• c\n```"), "**Hi**\n- **A:** b\n- c");
        assert_eq!(json_in("```json\n{\"a\": 1}\n```"), json!({ "a": 1 }));
        assert_eq!(json_in("no {"), Value::Null);
    }
}
