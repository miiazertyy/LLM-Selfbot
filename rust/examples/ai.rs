//! For tests/contract/ai_check.py: a JSON line in is something to do with a model, a line out is what came of it.
use base64::{Engine as _, prelude::BASE64_STANDARD};
use llmselfbot::{accounts, ai::{Ai, Fail, For}, community::rules, engine::{self, Engine, Message, With}, logs::Logs, minecraft, online::{self, Online, agent, guard, journal, links, lookup, page}, paths::Paths, providers, py, sound::Sound, speech, touches};
use serde_json::{Map, Value, json};
use std::{fs, io::{BufRead, Write}, process::ExitCode, sync::{Arc, Mutex}};

const F: For = For { job: "replies", persona: "", account: "discord-1", chat: "", hurry: false, first: None, turn: 0 };

fn talk(v: &Value) -> Vec<Value> { v.as_array().cloned().unwrap_or_default() }
fn heard(s: &Sound) -> Value { json!([s.rate, BASE64_STANDARD.encode(&s.pcm)]) }
fn facts(v: &Value) -> Map<String, Value> { v.as_object().cloned().unwrap_or_default() }

/// A message to the persona, and everything that is different afterwards (engine.rs).
async fn message(e: &Arc<Engine>, a: &Value) -> Value {
    let (s, x) = (|k: &str| a[k].as_str().unwrap_or("").to_string(), &a["extra"]);
    let (t, on) = (|k: &str| x[k].as_str().unwrap_or("").to_string(), |k: &str| x[k] == true);
    let (who, channel) = (s("who"), s("channel"));
    let looked = Arc::new(Mutex::new(Vec::<String>::new()));
    let hears = looked.clone();
    let with = With { by: None,
        persona: x["instructions"].as_str().map(String::from), context: t("context"), language: t("language"), tapbacks: providers::strings(&x["tapbacks"]), effects: on("effects"), acts: on("can_act"),
        no_pictures: on("no_pictures"), no_memory: on("no_memory"), no_stats: on("no_stats"), hurry: on("hurry"), cover: on("cover"), no_web: x["no_web"] != false, looking: Some(Arc::new(move |t: &str| hears.lock().unwrap().push(t.to_string()))), account: x["account"].as_i64(),
    };
    let m = Message { on: accounts::platform(&s("on")).unwrap(), who: who.clone(), name: s("name"), channel: channel.clone(), text: s("text"), picture: a["picture"].as_str().map(String::from), private: a["private"] != false, waited: a["waited"].as_f64().unwrap_or(0.0), with };
    let out = e.answer(&m).await;
    e.settle().await;
    let sent = out.map(|r| json!([r.text, r.react, r.effect, r.picture.map(|p| p.file_name().unwrap().to_string_lossy().into_owned())]));
    json!([sent, e.talk(&who, &channel), e.waits(&who, &channel), *looked.lock().unwrap()])
}

fn as_page(p: page::Page) -> Value { json!([p.url, p.title, p.site, p.about, p.text, p.links.iter().map(|l| json!({ "text": l.text, "url": l.url })).collect::<Value>(), p.error, p.blocked]) }
fn from(s: &agent::Source) -> Value { json!({ "title": s.title, "url": s.url, "site": s.site }) }

/// The web (online/). None: it is something else that is asked.
async fn look(o: &Arc<Online>, what: &str, a: &Value) -> Result<Option<Value>, Fail> {
    let s = |k: &str| a[k].as_str().unwrap_or("");
    let texts = || a["all"].as_array().unwrap().iter().map(|t| t.as_str().unwrap());
    // Without settings (tests/contract/looks_check.py has none) it is as it comes.
    let set = online::set(&llmselfbot::config::scoped(&o.ai.paths, s("persona")).map_or(json!({}), |c| (*c.1).clone()));
    let quiet = |_: &str| {};
    Ok(Some(match what {
        "goes" => { let mut out = Vec::new(); for t in texts() { out.push(guard::check(t).await.err()) } json!(out) }
        "page" => as_page(page::fetch(s("url")).await),
        "read" => texts().map(|t| as_page(page::read(t, s("url")))).collect(),
        "actions" => texts().map(agent::action).collect(),
        "marks" => texts().map(|t| json!([lookup::wanted(t), lookup::without(t), links::in_text(t)])).collect(),
        "enrich" => if set.links { o.read_links(&F, s("text")).await } else { s("text").into() }.into(),
        "free" => {
            let kept = o.browse(s("persona")).await;
            let now = o.now().unwrap_or_else(|_| panic!()).0;
            let kept = match kept { Ok(saw) => saw.iter().map(|(s, note)| { let mut v = from(s); v["note"] = note.as_str().into(); v }).collect(), Err(why) => Value::from(why) };
            json!([kept, now["steps"], now["busy"], journal::all(&o.ai.paths, s("persona")).into_iter().map(|mut e| { e["ts"] = 0.into(); e }).collect::<Value>()])
        }
        "answer" => {
            let looked = Mutex::new(Vec::new());
            let looking = |t: &str| looked.lock().unwrap().push(t.to_string());
            let ask = |more: String| Box::pin(async move { o.ai.reply(&F, &format!("be nice{more}"), &[json!({ "role": "user", "content": s("about") })], None).await }) as _;
            let said = o.reply(&F, &set, lookup::Whom { name: s("who"), talk: s("talk"), about: s("about"), looking: &looking }, &ask).await?;
            json!([said, *looked.lock().unwrap()])
        }
        // One tab of its own browser, and all that is done in it.
        "browse" => {
            let Some(tab) = o.browser_tab().await else { return Ok(Some(json!("no browser"))) };
            let shown = |p: page::Page| json!({ "url": p.url, "title": p.title, "about": p.about, "text": p.text, "links": p.links.iter().map(|l| json!([l.text, l.url])).collect::<Value>(), "error": p.error, "blocked": p.blocked });
            let mut all = vec![];
            for d in a["do"].as_array().unwrap() {
                let to = d[1].as_str().unwrap_or("");
                all.push(match d[0].as_str().unwrap() {
                    "open" => shown(tab.open(to).await),
                    "find" => shown(tab.find(to).await),
                    "google" => match tab.google(to, 6).await { Ok(all) => all.iter().map(|r| json!([r.title, r.url, r.about])).collect(), Err(robot) => json!({ "robot": robot }) },
                    "shot" => tab.shot().await.into(),
                    _ => { tokio::time::sleep(std::time::Duration::from_secs_f64(d[1].as_f64().unwrap())).await; Value::Null }
                });
            }
            tab.close().await;
            all.into()
        }
        "status" => o.journal(String::new()).await.map_or(Value::Null, |d| d.0["browser"].clone()),
        "search" | "research" | "wander" => {
            let tab = o.browser_tab().await;
            let out = match what {
                "search" => {
                    let (all, who) = o.search(a["with"].as_str().unwrap_or(&set.with), s("q"), a["n"].as_u64().unwrap_or(6) as usize, tab.as_ref()).await;
                    json!([all.iter().map(|r| json!([r.title, r.url, r.about])).collect::<Value>(), who])
                }
                "research" => { let f = o.research(&F, &set.with, s("task"), s("about"), tab.as_ref(), &quiet).await; json!([f.answer, f.sources.iter().map(from).collect::<Value>(), f.steps]) }
                _ => {
                    let f = o.wander(&F, &set.with, agent::Who { name: s("name"), text: s("text"), lately: &providers::strings(&a["lately"]) }, tab.as_ref(), &quiet).await;
                    json!([f.saw.iter().map(|(s, note)| { let mut v = from(s); v["note"] = note.as_str().into(); v }).collect::<Value>(), f.steps, f.sources.iter().map(from).collect::<Value>()])
                }
            };
            if let Some(t) = tab { t.close().await }
            out
        }
        _ => return Ok(None),
    }))
}

/// What was said since the last time, by the lines on the Logs page.
fn said(p: &Paths, from: &mut usize) -> Value {
    let all = fs::read_to_string(p.data.join("logs").join("app.jsonl")).unwrap_or_default();
    let lines: Vec<_> = all.lines().map(|l| py::text(&serde_json::from_str::<Value>(l).unwrap()["text"])).collect();
    // How the models did is said in another way.
    let new = lines[(*from).min(lines.len())..].iter().filter(|l| !l.contains("AI error: ") && !l.contains("Model fallback: ")).map(|l| if l.starts_with('\u{2699}') || l.starts_with("Thinking") { l.clone() } else { format!("\u{2699} {l}") }).collect();
    *from = lines.len();
    new
}

async fn act(o: &Arc<Online>, what: &str, a: &Value) -> Result<Value, Fail> {
    if let Some(out) = look(o, what, a).await? { return Ok(out) }
    let ai = &o.ai;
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
        // What a model wants on one, kept to what can be drawn, and that drawn.
        "touch" => {
            let what = touches::clean(a["said"].as_object().unwrap(), &touches::KINDS, &json!({}));
            let im = image::RgbImage::from_raw(a["w"].as_u64().unwrap() as u32, a["h"].as_u64().unwrap() as u32, BASE64_STANDARD.decode(s("rgb")).unwrap()).unwrap();
            let files = touches::Files::new(&what, touches::drawn(&ai.paths, &what).await);
            let now = chrono::DateTime::from_timestamp(a["now"].as_i64().unwrap(), 0).unwrap().naive_utc();
            json!({ "what": what, "told": touches::told(&what), "rgb": BASE64_STANDARD.encode(touches::draw(im.into(), &what, &files, s("language"), now, || a["askew"].as_f64().unwrap()).into_rgb8().as_raw()) })
        }
        // Or one made smaller, or bigger.
        "resize" => {
            let n = |k: &str| a[k].as_u64().unwrap() as u32;
            let im = image::RgbaImage::from_raw(n("w"), n("h"), BASE64_STANDARD.decode(s("rgba")).unwrap()).unwrap();
            let im = if a["clear"] == true { image::DynamicImage::from(im) } else { image::DynamicImage::from(im).into_rgb8().into() };
            BASE64_STANDARD.encode(llmselfbot::pictures::shrink(&im, n("to_w"), n("to_h")).into_rgba8().as_raw()).into()
        }
        // What a community profile may hold, for rules_check.py.
        "rules" => {
            let (v, text) = (&a["v"], s("text"));
            let zip = |r: Result<Vec<u8>, String>| r.map_or_else(|e| json!([Value::Null, e]), |z| json!([BASE64_STANDARD.encode(z), ""]));
            match s("do") {
                "scan" => rules::scan(&talk(v).iter().map(|f| (f[0].as_str().unwrap().into(), f[1].as_str().unwrap().into())).collect::<Vec<_>>(), &providers::strings(&a["yours"])).into_iter()
                    .map(|f| json!([f.kind, f.field, f.what, f.from, f.to])).collect(),
                "words" => json!([rules::plain(text), rules::line(text, 0), rules::line(text, 12), rules::slug_from(text), rules::words(text), rules::app_version(text), rules::inert(text, 120), rules::fence(text), rules::slug(text), rules::status(text)]),
                "text" => { let (t, wrong) = rules::check_text(text); json!([t, wrong, rules::pieces(&t, &rules::scan(&[("text".into(), t.clone())], &[]))]) }
                "meta" => { let (m, wrong) = rules::check_meta(v, &providers::strings(&a["tags"])); json!([m, wrong]) }
                "settings" => { let (m, wrong) = rules::check_settings(v.as_object().unwrap()); json!([rules::json_kept(&m.clone().into()), wrong, rules::text_values(&m)]) }
                "request" => rules::request(v, &BASE64_STANDARD.decode(text).unwrap(), s("summary")).into(),
                "zip" => { let files: Vec<_> = facts(v).into_iter().map(|(k, d)| (k, BASE64_STANDARD.decode(d.as_str().unwrap()).unwrap())).collect(); zip(rules::build_zip(&files.iter().map(|(k, d)| (&**k, &**d)).collect::<Vec<_>>())) }
                "unzip" => rules::read_zip(&BASE64_STANDARD.decode(text).unwrap()).map_or_else(|e| json!([Value::Null, e]), |f| json!([f.into_iter().map(|(k, d)| (k, BASE64_STANDARD.encode(d).into())).collect::<Map<_, _>>(), ""])),
                "parts" => json!(rules::parts("m01.mp4", &BASE64_STANDARD.decode(text).unwrap())),
                "never" => json!([rules::allowed(text), rules::never(text), rules::field_word(text)]),
                "lists" => { let kinds = ["invite", "link", "email", "money", "secret", "phone", "id", "handle", "yours"].map(|k| json!([rules::words_for(k), rules::warns(k)])); json!([rules::limits(), rules::TAGS, rules::keys().collect::<Vec<_>>(), rules::NEVER, rules::BRANCH, rules::RELEASE, rules::label("x"), rules::asset("mix-v2", 3), kinds]) }
                what => panic!("{what}"),
            }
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
    let mut online = Arc::new(Online::new(ai.clone()));
    let mut engine = Arc::new(Engine::new(online.clone(), "discord_1"));
    let mut read = 0;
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
            online = Arc::new(Online::new(ai.clone()));
            said(&p, &mut read);
            Value::Null
        } else if what == "said" {
            json!({ "ok": said(&p, &mut read) })
        } else if what == "as" {
            engine = Arc::new(Engine::new(online.clone(), a["account"].as_str().unwrap()).lucky(a["luck"].as_array().unwrap().iter().filter_map(Value::as_f64).collect()));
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
            match run.block_on(act(&online, what, a)) {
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
