//! What the exports and the persona made from them come to, for tests/contract/exports_check.py: a list of questions comes in,
//! a list of answers goes out.
use llmselfbot::{exports::{self, Known, Message}, from_chats::{Line, assemble, clean, measure, parse, sample, settings}};
use serde_json::{Value, json};
use std::path::Path;

fn said(m: &Message) -> Value { json!([m.ts, m.text, m.chat]) }

fn answer(q: &Value) -> Value {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    match q[0].as_str().unwrap_or("") {
        "read" => {
            let known: Known = ["instagram", "telegram"].into_iter().map(|on| (on, list(&q[3][on]).iter().map(s).collect())).collect();
            match exports::read(Path::new(&s(&q[1])), &s(&q[2]), &known) {
                Ok(all) => all.iter().map(|f| json!({ "platform": f.platform, "label": f.label, "owner": f.owner, "messages": f.messages.iter().map(said).collect::<Vec<_>>(),
                    "senders": f.senders.as_ref().map(|s| s.iter().map(|(who, all)| json!([who, all.iter().map(said).collect::<Vec<_>>()])).collect::<Vec<_>>()) })).collect(),
                Err(why) => why.into(),
            }
        }
        "count" => {
            let all = clean(list(&q[1]).iter().map(|m| Line { from: m[3].as_u64().unwrap_or(0) as usize, said: Message { ts: m[0].as_f64().unwrap_or(0.0), text: s(&m[1]), chat: s(&m[2]) } }).collect());
            let c = measure(&all);
            json!([c.messages, c.length, c.lowercase, c.stops, c.with_emoji, c.emojis, c.laughs, c.burst, sample(&all, 25).iter().map(|l| said(&l.said)).collect::<Vec<_>>(),
                settings(&c, &s(&q[2]), &list(&q[3])).into_iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()])
        }
        _ => { let p = parse(&s(&q[1])); json!([p.name, p.style, p.examples, assemble(&p.identity, &p.style, &s(&q[2]))]) }
    }
}

fn main() {
    let all: Vec<Value> = serde_json::from_reader(std::io::stdin().lock()).expect("a list of questions");
    println!("{}", Value::from(all.iter().map(answer).collect::<Vec<_>>()));
}
