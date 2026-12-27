//! On silent devices: tells voices apart, uses names, stops itself, keeps it short. Args: app folder.
use callbot::{audio, engine::{Engine, Kind, State}, settings::{Chatty, Settings}};
use sherpa_onnx::*;
use std::{path::PathBuf, thread::sleep, time::{Duration, Instant}};
fn ms(n: u64) -> Duration { Duration::from_millis(n) }
fn until(secs: u64, f: impl Fn() -> bool) -> bool { let t = Instant::now(); while t.elapsed().as_secs() < secs { if f() { return true } sleep(ms(20)) } false }
fn said(e: &Engine) -> Vec<String> { e.shared().events.iter().filter(|x| matches!(x.kind, Kind::Said { by_you: false, .. })).map(|x| x.text.clone()).collect() }
fn heard(e: &Engine) -> Vec<(String, String)> { e.shared().events.iter().filter_map(|x| if let Kind::Heard { who } = &x.kind { Some((who.clone(), x.text.clone())) } else { None }).collect() }
fn check(ok: bool, what: &str, more: String) { println!("{} {what}  {more}", if ok { "PASS" } else { "FAIL" }) }

fn main() {
    let home = PathBuf::from(std::env::args().nth(1).expect("app folder"));
    let free: Vec<String> = audio::outputs().into_iter().filter(|o| o.starts_with("Voicemeeter In ")).collect();
    let (ears, mouth) = (free.iter().find(|o| o.contains("In 3")).expect("In 3").clone(), free.iter().find(|o| o.contains("In 2")).expect("In 2").clone());
    let file = std::env::temp_dir().join("callbot-talks").join("settings.json");
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    let _ = std::fs::remove_file(file.with_file_name("people.json"));
    Settings { ears: ears.clone(), mouth, greet: false, chatty: Chatty::Normal, look: false, discord: "DiscordPTB".into(), ..Default::default() }.save(&file).unwrap();
    let e = Engine::new(&home, file.clone()).unwrap();
    let at = |p: String| Some(home.join(p).to_string_lossy().into_owned());
    let load = |v: &str| { let mut c = OfflineTtsConfig::default(); c.model.vits.model = at(format!("voices/{v}/model.onnx")); c.model.vits.tokens = at(format!("voices/{v}/tokens.txt")); c.model.vits.data_dir = at("speech".into()); OfflineTts::create(&c).expect("voice") };
    let (one, two) = (load("fr_FR-siwis-medium"), load("fr_FR-upmc-medium"));
    let friend = |who: u8, t: &str| {
        let g = GenerationConfig { speed: 1.0, sid: if who == 2 { 1 } else { 0 }, ..Default::default() };
        let a = if who == 0 { &one } else { &two }.generate_with_config(t, &g, None::<fn(&[f32], f32) -> bool>).unwrap();
        let p = audio::Player::start(a.samples(), a.sample_rate() as u32, Some(&ears), 0.4, |_| {}).unwrap();
        while !p.done() { sleep(ms(10)) }
    };
    e.start();
    check(until(40, || e.shared().state == State::On), "turns on", String::new());
    e.mute(true); // only listens first
    for (i, (who, t)) in [(0, "Salut les gars, vous avez vu le match hier soir ? C'était vraiment incroyable."), (2, "Non j'ai pas pu le voir, j'étais encore au travail jusqu'à dix heures du soir."), (0, "Dommage, ils ont marqué trois buts dans les cinq dernières minutes."), (2, "Ah ouais quand même, je regarderai le résumé demain matin."), (0, "Tu vas voir, c'est trop bien.")].iter().enumerate() { friend(*who, t); until(6, || heard(&e).len() > i); sleep(ms(300)); }
    let h = heard(&e);
    let names: Vec<&str> = h.iter().map(|x| x.0.as_str()).collect();
    check(names.len() == 5 && names[0] == names[2] && names[0] == names[4] && names[1] == names[3] && names[0] != names[1] && !names[0].is_empty() && !names[1].is_empty(), "tells two voices apart", format!("{names:?}"));
    let id = e.people().list.iter().find(|p| p.name() == names[0]).map(|p| p.id);
    if let Some(id) = id { e.people().rename(id, "Lucas") }
    e.mute(false);
    let n = said(&e).len();
    friend(0, "ChatGPT, dis-moi comment je m'appelle.");
    until(20, || said(&e).len() > n);
    check(said(&e).last().is_some_and(|t| t.contains("Lucas")), "knows who's asking", format!("{:?} -> {:?}", heard(&e).last(), said(&e).last()));
    until(4, || e.shared().talking); until(10, || !e.shared().talking);

    // stopping: the obvious way, then one only the model can understand
    let long = "Alors, laissez-moi vous raconter toute l'histoire depuis le début, parce qu'elle est vraiment très longue. Il était une fois un joueur qui ne savait pas sauter. Chaque jour il tombait dans le même trou, encore et encore. Un matin il a décidé de changer de jeu, mais il est retombé dans un autre trou. Et ça a duré comme ça pendant des années et des années.";
    for (line, what) in [("Ta gueule !", "obvious one: stops"), ("Non mais c'est bon, on a compris ton histoire, on s'en fiche.", "the AI decides to stop itself")] {
        e.say(long);
        until(8, || e.shared().talking); sleep(ms(700));
        friend(2, line);
        let t = Instant::now();
        let ok = until(9, || !e.shared().talking);
        let quiet = e.shared().events.iter().rev().take(3).map(|x| x.text.clone()).collect::<Vec<_>>();
        check(ok, what, format!("{:.1}s after they finished, last: {quiet:?}", t.elapsed().as_secs_f32()));
        e.hush(); sleep(ms(600));
    }
    e.say(long); until(8, || e.shared().talking); sleep(ms(500));
    friend(0, "Haha, j'adore cette histoire."); sleep(ms(5000));
    check(e.shared().talking, "keeps going when nobody minds", format!("{:?}", e.shared().events.back().map(|x| x.text.clone())));
    e.hush();

    let mut words = vec![];
    for q in ["ChatGPT, pourquoi le ciel est bleu ?", "ChatGPT, c'est quoi la différence entre la RAM et le stockage ?", "ChatGPT, on joue à quoi ce soir ?"] {
        let n = said(&e).len();
        e.ask(q); until(20, || said(&e).len() > n);
        let a = said(&e).last().cloned().unwrap_or_default();
        println!("     {q} -> {a}");
        words.push(a.split_whitespace().count()); e.hush();
    }
    check(words.iter().all(|w| *w <= 34 && *w > 0), "straight to the point", format!("words: {words:?}"));
    e.stop();
}
