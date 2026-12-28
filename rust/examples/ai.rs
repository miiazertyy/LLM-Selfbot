//! For tests/contract/ai_check.py: a JSON line in is something to do with a model, a line out is what came of it.
use base64::{Engine as _, prelude::BASE64_STANDARD};
use llmselfbot::{accounts, ai::{Ai, Fail, For}, engine::{self, Engine, Message, With}, logs::Logs, minecraft, paths::Paths, providers, py, sound::Sound, speech};
use serde_json::{Map, Value, json};
use std::{fs, io::{BufRead, Write}, process::ExitCode, sync::Arc};

const F: For = For { job: "replies", persona: "", account: "discord-1", chat: "", hurry: false, first: None, turn: 0 };

fn talk(v: &Value) -> Vec<Value> { v.as_array().cloned().unwrap_or_default() }
fn heard(s: &Sound) -> Value { json!([s.rate, BASE64_STANDARD.encode(&s.pcm)]) }
fn facts(v: &Value) -> Map<String, Value> { v.as_object().cloned().unwrap_or_default() }

/// A message to the persona, and everything that is different afterwards (engine.rs).
async fn message(e: &Arc<Engine>, a: &Value) -> Value {
    let (s, x) = (|k: &str| a[k].as_str().unwrap_or("").to_string(), &a["extra"]);
    let (t, on) = (|k: &str| x[k].as_str().unwrap_or("").to_string(), |k: &str| x[k] == true);
    let (who, channel) = (s("who"), s("channel"));
    let with = With {
        persona: x["instructions"].as_str().map(String::from), context: t("context"), language: t("language"), tapbacks: providers::strings(&x["tapbacks"]), effects: on("effects"), acts: on("can_act"),
        no_pictures: on("no_pictures"), no_memory: on("no_memory"), no_stats: on("no_stats"), hurry: false, account: x["account"].as_i64(),
    };
    let m = Message { on: accounts::platform(&s("on")).unwrap(), who: who.clone(), name: s("name"), channel: channel.clone(), text: s("text"), picture: a["picture"].as_str().map(String::from), private: a["private"] != false, waited: a["waited"].as_f64().unwrap_or(0.0), with };
    let out = e.answer(&m).await;
    e.settle().await;
    let sent = out.map(|r| json!([r.text, r.react, r.effect, r.picture.map(|p| p.file_name().unwrap().to_string_lossy().into_owned())]));
    json!([sent, e.talk(&who, &channel), e.waits(&who, &channel)])
}

async fn act(ai: &Arc<Ai>, what: &str, a: &Value) -> Result<Value, Fail> {
    let s = |k: &str| a[k].as_str().unwrap_or("");
    let list = if a["history"].is_array() { talk(&a["history"]) } else { vec![json!({ "role": "user", "content": a["prompt"] })] };
    Ok(match what {
        "reply" => ai.reply(&F, s("instructions"), &list, a["max_tokens"].as_i64()).await?.into(),
        "together" => {
            let all: Vec<_> = (0..a["n"].as_u64().unwrap_or(1)).map(|_| { let ai = ai.clone(); tokio::spawn(async move { ai.reply(&F, "be nice", &[json!({ "role": "user", "content": "hi" })], None).await }) }).collect();
            let mut said = Vec::new();
            for one in all { said.push(one.await.unwrap()?) }
            said.sort();
            said.into()
        }
        "remember" => ai.remember(&F, s("said"), s("answered"), &facts(&a["known"])).await.into(),
        "forget" => ai.forget(&F, s("said"), &facts(&a["known"])).await.into(),
        "language" => ai.language(&F, &list, s("now")).await.unwrap_or_default().into(),
        "shorten" => ai.shorten(&F, list, s("instructions")).await.into(),
        "summary" => {
            let lines: Vec<(String, String)> = talk(&a["lines"]).iter().map(|l| (py::text(&l[0]), py::text(&l[1]))).collect();
            ai.summary(&F, &lines, s("their"), s("length"), s("language")).await?.into()
        }
        "condense" => ai.condense(&F, s("prompt"), s("instructions"), a["max_tokens"].as_i64().unwrap_or(0)).await.into(),
        "nudge" => ai.nudge(&F, s("said"), a["days"].as_f64().unwrap_or(0.0), s("instructions")).await.into(),
        "web" => ai.look_up(&F, &talk(&a["messages"])).await?.into(),
        "hear" => ai.transcribe(&F, llmselfbot::pictures::unbase64(s("sound")).unwrap_or_default(), s("name")).await.into(),
        "picture" => { let (said, seen) = ai.reply_seeing(&F, s("instructions"), s("prompt"), s("url"), &talk(&a["history"])).await?; json!([said, seen.filter(|_| a["history"].is_array())]) },
        "look" => ai.answer_seeing(&F, s("instructions"), s("prompt"), s("url")).await?.into(),
        "nobody" => ai.nobody_now(&ai.known("").await?).unwrap_or_default().into(),
        "note" => ai.note(&F, s("text")).await.map(|all| all.iter().map(|w| heard(&Sound::from_wav(w).unwrap())).collect::<Value>()).unwrap_or_default(),
        "line" => {
            let (sound, why) = ai.line(&ai.known("").await?, &F, &a["calls"], s("text")).await?;
            let mut out = heard(&sound);
            let why = why.map_or(String::new(), |e| e.to_string());
            out.as_array_mut().unwrap().push(if why.contains(" answered ") { "the SDK's words".into() } else { why.into() });
            out
        }
        "voices" => speech::voices(&ai.known("").await?, s("provider"), s("model")).await,
        "wants" => talk(&a["all"]).iter().map(|t| speech::wants_a_voice(t.as_str().unwrap())).collect::<Vec<_>>().into(),
        "sound" => heard(&Sound::from_wav(&BASE64_STANDARD.decode(s("wav")).unwrap()).unwrap().at(a["to"].as_u64().unwrap() as u32)),
        "helpers" => llmselfbot::onboard::running().await.into(),
        "settle" => { ai.settle().await; Value::Null }
        "rested" => { ai.rested(); Value::Null }
        // Nothing to do with a model: a picture through a filter.
        "filter" => {
            let im = image::RgbImage::from_raw(a["w"].as_u64().unwrap() as u32, a["h"].as_u64().unwrap() as u32, BASE64_STANDARD.decode(s("rgb")).unwrap()).unwrap();
            BASE64_STANDARD.encode(llmselfbot::looks::apply(im.into(), s("look"), a["strength"].as_f64().unwrap()).into_rgb8().as_raw()).into()
        }
        // Or one made smaller, or bigger.
        "resize" => {
            let n = |k: &str| a[k].as_u64().unwrap() as u32;
            let im = image::RgbaImage::from_raw(n("w"), n("h"), BASE64_STANDARD.decode(s("rgba")).unwrap()).unwrap();
            let im = if a["clear"] == true { image::DynamicImage::from(im) } else { image::DynamicImage::from(im).into_rgb8().into() };
            BASE64_STANDARD.encode(llmselfbot::pictures::shrink(&im, n("to_w"), n("to_h")).into_rgba8().as_raw()).into()
        }
        _ => panic!("{what}"),
    })
}

fn main() -> ExitCode {
    // Started by itself, to hear or to speak, as the app does.
    #[cfg(feature = "voice")]
    if std::env::args().nth(1).as_deref() == Some("--voice") { return llmselfbot::voice::run() }
    let p = Paths::find();
    let mut ai = Arc::new(Ai::new(p.clone(), Arc::new(Logs::new(&p.data))));
    let mut engine = Arc::new(Engine::new(p.clone(), ai.clone(), "discord_1"));
    let run = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2).build().unwrap();
    for line in std::io::stdin().lock().lines() {
        let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let (what, a) = (v[0].as_str().unwrap(), &v[1]);
        let out = if what == "new" {
            fs::write(p.config("config.yaml"), llmselfbot::yaml::dump(&a["config"], false)).unwrap();
            fs::write(p.config(".env"), a["env"].as_object().unwrap().iter().map(|(k, v)| format!("{k}={}\n", py::text(v))).collect::<String>()).unwrap();
            providers::rested();
            speech::forget();
            ai = Arc::new(Ai::new(p.clone(), Arc::new(Logs::new(&p.data))));
            Value::Null
        } else if what == "as" {
            engine = Arc::new(Engine::new(p.clone(), ai.clone(), a["account"].as_str().unwrap()).lucky(a["luck"].as_array().unwrap().iter().filter_map(Value::as_f64).collect()));
            Value::Null
        } else if what == "message" {
            run.block_on(message(&engine, a))
        } else if what == "waiting" {
            engine.heard("w", "c", "hey");
            engine.heard("w", "c", a["text"].as_str().unwrap());
            json!([engine.waits("w", "c"), engine.waiting("w", "c"), engine.waits("w", "c"), engine.talk("w", "c")])
        } else if what == "refuses" {
            let cfg = llmselfbot::config::scoped(&p, "").unwrap_or_else(|_| panic!()).1;
            a["all"].as_array().unwrap().iter().map(|t| { let t = t.as_str().unwrap(); json!([engine::refuses(&cfg, t), engine::wants_picture(t), engine::wants_video(t), engine::effect(t), minecraft::taken(t)]) }).collect()
        } else {
            match run.block_on(act(&ai, what, a)) {
                Ok(v) => json!({ "ok": v }),
                Err(e @ Fail::TooLarge { .. }) => json!({ "no": format!("too large: {}", e.no_room()) }),
                Err(e) if e.limited() => json!({ "no": "limited" }),
                Err(Fail::WontLoad(why) | Fail::Nobody(why)) => json!({ "no": why }),
                Err(_) => json!({ "no": "failed" }),
            }
        };
        println!("{out}");
        std::io::stdout().flush().unwrap();
    }
    ExitCode::SUCCESS
}
