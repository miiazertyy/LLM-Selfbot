//! In a call: tells voices apart, uses names, stops itself, keeps it short. Args: app folder, then which part:
//! voices, stop, goes-on or short. "short" is about the real model's answers, so it needs your OpenCode login.
mod help;
use callbot::settings::{Chatty, Settings};
use help::*;
use std::{thread::sleep, time::Instant};

const LONG: &str = "Alors, laissez-moi vous raconter toute l'histoire depuis le début, parce qu'elle est vraiment très longue. Il était une fois un joueur qui ne savait pas sauter. Chaque jour il tombait dans le même trou, encore et encore. Un matin il a décidé de changer de jeu, mais il est retombé dans un autre trou. Et ça a duré comme ça pendant des années et des années.";

fn main() {
    let part = std::env::args().nth(2).expect("which part");
    let (home, file) = folders(&format!("talks-{part}"));
    let e = engine(&home, file, Settings { greet: false, chatty: Chatty::Normal, look: false, discord: "DiscordPTB".into(), ..Default::default() });
    let cast = Cast::new(&e, &home);
    turn_on(&e);
    // starts a long story, and gives back once it's a bit into it
    let story = || { e.say(LONG); check(until(12, || e.shared().talking), "starts its story", ""); sleep(ms(600)) };
    match part.as_str() {
        "voices" => {
            e.mute(true); // only listens first
            for (i, (who, t)) in [(0, "Salut les gars, vous avez vu le match hier soir ? C'était vraiment incroyable."), (2, "Non j'ai pas pu le voir, j'étais encore au travail jusqu'à dix heures du soir."), (0, "Dommage, ils ont marqué trois buts dans les cinq dernières minutes."), (2, "Ah ouais quand même, je regarderai le résumé demain matin."), (0, "Tu vas voir, c'est trop bien.")].iter().enumerate() { cast.say(*who, t); until(8, || heard(&e).len() > i); sleep(ms(300)); }
            let h = heard(&e);
            let names: Vec<&str> = h.iter().map(|x| x.0.as_str()).collect();
            check(names.len() == 5 && names[0] == names[2] && names[0] == names[4] && names[1] == names[3] && names[0] != names[1] && !names[0].is_empty() && !names[1].is_empty(), "tells two voices apart", format!("{h:?}"));
            let id = names.first().and_then(|n| e.people().list.iter().find(|p| p.name() == *n).map(|p| p.id));
            if let Some(id) = id { e.people().rename(id, "Lucas") }
            e.mute(false);
            let n = said(&e).len();
            cast.say(0, "ChatGPT, dis-moi comment je m'appelle.");
            until(20, || said(&e).len() > n);
            check(said(&e).last().is_some_and(|t| t.contains("Lucas")), "knows who's asking", format!("{:?} -> {:?}", heard(&e).last(), said(&e).last()));
        }
        // the obvious way, then one only the model can understand
        "stop" => for (line, what) in [("Ta gueule !", "obvious one: stops"), ("Non mais c'est bon, on a compris ton histoire, on s'en fiche.", "the AI decides to stop itself")] {
            story();
            cast.say(2, line);
            let t = Instant::now();
            let ok = until(9, || !e.shared().talking);
            check(ok, what, format!("{:.1}s after they finished. heard {:?}, notes {:?}", t.elapsed().as_secs_f32(), heard(&e).last(), notes(&e).last()));
            e.hush(); sleep(ms(600));
        },
        "goes-on" => {
            story();
            let n = heard(&e).len();
            cast.say(0, "Haha, j'adore cette histoire.");
            until(6, || heard(&e).len() > n);
            until(8, || notes(&e).last().is_some_and(|x| x == "Nothing to add"));
            sleep(ms(1000));
            let still = e.shared().talking; // by itself: the line below asks for the same thing again
            check(still, "keeps going when nobody minds", format!("heard {:?}, notes {:?}", heard(&e).last(), notes(&e).last()));
        }
        "short" => {
            let mut words = vec![];
            for q in ["ChatGPT, pourquoi le ciel est bleu ?", "ChatGPT, c'est quoi la différence entre la RAM et le stockage ?", "ChatGPT, on joue à quoi ce soir ?"] {
                let n = said(&e).len();
                e.ask(q); until(40, || said(&e).len() > n);
                let a = said(&e).last().cloned().unwrap_or_default();
                println!("     {q} -> {a}");
                words.push(a.split_whitespace().count()); e.hush();
            }
            check(words.iter().all(|w| *w <= 34 && *w > 0), "straight to the point", format!("words: {words:?}"));
        }
        p => panic!("no part called {p}"),
    }
    e.hush();
    e.stop();
    done()
}
