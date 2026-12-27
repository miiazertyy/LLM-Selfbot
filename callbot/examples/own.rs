//! Your own voices, words and files, through the app's engine and heard back. Args: app folder.
mod help;
use callbot::{acting::Fx, engine::{State, transcribe, try_voice}, own::{Made, Own}, settings::{SUPER, Settings, Tune}};
use help::*;
use std::{fs, thread::sleep, time::Instant};

const LINE: &str = "Salut tout le monde, j'espère que vous allez bien ce soir, on commence dans cinq minutes.";
fn main() {
    try_voice(&std::env::args().collect::<Vec<_>>()); // the engine starts this same program to try a voice
    let (home, file) = folders("own");
    let e = engine(&home, file, Settings { greet: false, look: false, people: false, ..Default::default() });
    let (tape, ears) = (tape(), listener(&home));
    let say = |text: &str| {
        tape.sound.lock().unwrap().clear();
        e.say(text);
        let t = Instant::now();
        until(20, || e.shared().talking);
        let wait = t.elapsed();
        until(20, || !e.shared().talking);
        sleep(ms(400));
        let x = tape.sound.lock().unwrap().clone();
        (transcribe(&ears, tape.rate as i32, &x).to_lowercase(), pitch(&x, tape.rate as usize), wait)
    };
    // how many of the line's words came back
    let clear = |heard: &str| { let w: Vec<&str> = LINE.split(|c: char| !c.is_alphabetic()).filter(|w| w.len() > 3).collect(); w.iter().filter(|w| heard.contains(&w.to_lowercase())).count() * 100 / w.len() };
    let good = |what: &str| { let (h, hz, t) = say(LINE); check(clear(&h) >= 75, what, format!("{hz:.0} Hz, {}% of the words, began after {:.1}s: {h}", clear(&h), t.as_secs_f32())); hz };

    let jade = good("Jade");
    let mix = |id: &str, share| Own { id: id.into(), name: id.into(), about: String::new(), kind: Made::Mix { a: 1, b: 9, share } };
    e.update(|s| { s.voices = vec![mix("own-half", 0.5), mix("own-most", 0.85)]; s.voice = "own-half".into() });
    let half = good("half Jade, half Victor");
    e.update(|s| s.voice = "own-most".into());
    let most = good("mostly Victor");
    check(jade > half && half > most, "a mix sounds in between", format!("{jade:.0} > {half:.0} > {most:.0} Hz"));
    e.update(|s| { s.voice = "super#1".into(); s.tune.insert("super#1".into(), Tune { pitch: -5.0, fx: Fx::None }); });
    let low = good("Jade, 5 lower");
    check((0.62..0.9).contains(&(low / jade)), "a lower pitch is lower", format!("{:.2} of it", low / jade));
    for (fx, name) in [(Fx::Phone, "on the phone"), (Fx::Robot, "as a robot"), (Fx::Cave, "in a cave")] { e.update(|s| { s.tune.insert("super#1".into(), Tune { pitch: 0.0, fx }); }); good(name); }
    e.update(|s| { s.tune.clear(); s.words = vec![("banane".into(), "tomate".into())]; });
    let (h, ..) = say("Dans mon panier, il y a une grosse Banane et du fromage.");
    check(h.contains("tomate") && !h.contains("banane"), "says a word your way", h);

    // a voice file, out and back in
    let dir = std::env::temp_dir().join("callbot-own/files");
    fs::create_dir_all(&dir).unwrap();
    let json = dir.join("Ma voix.json");
    fs::write(&json, e.voice_file("own-half").unwrap()).unwrap();
    let r = e.bring(&json);
    check(r.is_ok(), "brings a natural voice", format!("{r:?}, {}", e.settings().voice));
    let same = good("the voice from a file");
    check((same / half - 1.0).abs() < 0.15, "it's still the same voice", format!("{same:.0} and {half:.0} Hz"));

    // Piper: one of the app's own, as if it came from elsewhere
    let (onnx, about) = (dir.join("fr_FR-élodie-medium.onnx"), dir.join("fr_FR-élodie-medium.onnx.json"));
    let from = home.join("voices/fr_FR-siwis-medium");
    fs::copy(from.join("voice.json"), &about).unwrap();
    let voices = || fs::read_dir(home.join("voices")).unwrap().count();
    let had = voices();
    for (what, bytes) in [("nonsense", b"not a voice at all".to_vec()), ("half a voice", fs::read(from.join("model.onnx")).unwrap()[..3_000_000].to_vec())] {
        fs::write(&onnx, bytes).unwrap();
        let r = e.bring(&onnx);
        check(r.is_err() && voices() == had, &format!("turns down {what}, and leaves nothing behind"), format!("{r:?}"));
    }
    fs::copy(from.join("model.onnx"), &onnx).unwrap();
    let t = Instant::now();
    let r = e.bring(&about); // either of its two files will do
    check(r.is_ok(), "brings a Piper voice", format!("{r:?} in {:.1}s", t.elapsed().as_secs_f32()));
    good("the Piper voice");

    // the whole setup, to a PC that has nothing of it
    let setup = dir.join("setup.json");
    e.update(|s| { s.voice = "own-most".into(); s.never = "Tokyo".into(); s.name = "Gigi".into(); });
    fs::write(&setup, e.setup_file()).unwrap();
    for o in e.settings().voices { e.forget_voice(&o.id) }
    check(voices() == had && fs::read_dir(home.join("voices/mine")).map_or(0, |d| d.count()) == 0 && e.settings().voice == "super#1", "forgets your voices and their files", e.settings().voice);
    e.update(|s| *s = Settings { ears: s.ears.clone(), mouth: s.mouth.clone(), greet: false, look: false, people: false, ..Default::default() });
    let r = e.bring(&setup);
    let s = e.settings();
    check(r.is_ok() && s.voice == "own-most" && s.voices.len() == 3 && s.name == "Gigi" && s.words.len() == 1, "opens a setup", format!("{r:?}, {} voices", s.voices.len()));
    e.put_back();
    check(e.settings().name == "ChatGPT" && e.settings().voices.len() == 3, "puts back what you had", e.settings().name);
    e.bring(&setup).unwrap();
    let again = good("the voice from the setup");
    check((again / most - 1.0).abs() < 0.15, "it's the one it was", format!("{again:.0} and {most:.0} Hz"));
    turn_on(&e);
    e.ask("C'est quoi la capitale du Japon ?");
    until(20, || !said(&e).is_empty());
    check(said(&e).last().is_some_and(|t| t.contains("bip") && !t.contains("Tokyo")), "keeps to itself what it never says", format!("{:?}", said(&e)));
    e.stop();
    check(e.shared().state == State::Off && e.has_voice(SUPER), "all still there", "");
    done()
}
