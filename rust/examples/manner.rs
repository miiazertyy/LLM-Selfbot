//! How it writes, asked by tests/contract/manner_check.py: a list of questions comes in, each with what chance comes up, and a list
//! of answers goes out.
use llmselfbot::{careful::{self, Careful}, dice::Dice, hours, manner::{self, Mood, Typing}};
use serde_json::{Value, json};

fn answer(q: &Value) -> Value {
    let mut dice = Dice::told(q[1].as_array().into_iter().flatten().filter_map(Value::as_f64).collect());
    let (d, a, b) = (&mut dice, &q[2], &q[3]);
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    match q[0].as_str().unwrap_or("") {
        "typing" => { let t = Typing::of(a); json!([t.takes(&s(b), false, d), t.takes(&s(b), true, d), t.think(d), t.bursts(q[4].as_f64().unwrap_or(0.0), false, d), t.bursts(q[4].as_f64().unwrap_or(0.0), true, d)]) }
        "wait" => manner::wait(a, d).into(),
        "emojis" => manner::emojis(a).into(),
        "reaction" => { let r = manner::reaction(&s(a), &manner::emojis(b)); json!([r.text, r.react, r.only]) }
        "slip" => manner::slip_fixed(&s(a), d).into(),
        "typo" => manner::typo(&s(a), 1.0, d).into(),
        "asides" => manner::no_asides(&s(a)).into(),
        "stage" => manner::no_stage(&s(a)).into(),
        "touched" => manner::touched_up(&s(a), 0.5, d).into(),
        "messages" => manner::messages(&s(a), b.as_u64().unwrap_or(1) as usize).into(),
        "pieces" => manner::pieces(&s(a), b.as_u64().unwrap_or(1) as usize).into(),
        "language" => manner::language(&s(a)).into(),
        "night" => hours::night(a, b.as_i64().unwrap_or(0)).map_or(json!([false, null]), |(night, left)| json!([night, left])),
        "there" => hours::there(&s(a), b.as_i64().unwrap_or(0)).to_string().into(),
        "mood" => { let mut m = Mood::default(); m.shift(a, d); json!([m.0, m.told(a), Mood::lasts(a, d)]) }
        "careful" => { let c = Careful::of(a); json!([c.on, c.rate(b.as_i64().unwrap_or(0)), c.pace(b.as_i64().unwrap_or(0), d), careful::varied(b.as_i64().unwrap_or(0), d), c.report(a)]) }
        other => format!("what is {other}?").into(),
    }
}

fn main() {
    let all: Vec<Value> = serde_json::from_reader(std::io::stdin().lock()).expect("a list of questions");
    println!("{}", Value::from(all.iter().map(answer).collect::<Vec<_>>()));
}
