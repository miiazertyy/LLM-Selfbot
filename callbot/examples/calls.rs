//! Someone calls the bot's account on a stand-in for Discord: picks up when it may, knows who talks, hangs up. Args: app folder.
mod help;
use callbot::{calls::{Answer, Rules}, settings::{Chatty, Settings}};
use help::*;
use std::thread::sleep;

fn main() {
    let (home, file) = folders("calls");
    let ears = devices().0;
    let rules = Rules { answer: Answer::Known, ring_seconds: [0.5, 1.0], max_minutes: 5, ..Default::default() };
    let e = engine(&home, file, Settings { greet: true, greeting: "Salut, c'est {name}. J'entends l'appel, parlez-moi.".into(), chatty: Chatty::Normal, look: false, discord: "DiscordPTB".into(), calls: rules.clone(), ..Default::default() });
    let cast = Cast::new(&e, &home);
    let mut discord = Fake::open();
    turn_on(&e);
    let_it_talk(&e); // it says hi when it turns on
    check(until(8, || e.shared().screen.open) && !e.shared().screen.in_call, "sees Discord, not in a call", "");

    discord.tell("ring Lucas");
    play(&ears, &ring_tone(4.0), 24000);
    sleep(ms(1500));
    check(!discord.was_pressed("Join Call") && notes(&e).iter().any(|t| t.contains("Lucas is calling")), "lets it ring for someone it doesn't know", format!("{:?}", notes(&e)));
    let n = notes(&e).iter().filter(|t| t.contains("is calling")).count();
    check(n == 1, "says so once", n);

    e.update(|s| s.calls = Rules { answer: Answer::Anyone, ..rules });
    let n = said(&e).len();
    play(&ears, &ring_tone(6.0), 24000);
    check(until(8, || discord.was_pressed("Join Call")), "picks up", format!("{:?}", notes(&e).last()));
    check(until(8, || said(&e).len() > n), "says hi", format!("{:?}", said(&e).last()));
    let_it_talk(&e);
    check(until(12, || e.shared().screen.in_call), "knows it's in the call", format!("{:?}", e.shared().screen.people.iter().map(|p| p.who.clone()).collect::<Vec<_>>()));

    discord.tell("talk Lucas");
    let n = heard(&e).len();
    cast.say(2, "Salut, est-ce que tu m'entends bien, ou est-ce qu'il y a encore un problème avec le son ?");
    until(8, || heard(&e).len() > n);
    discord.tell("talk");
    check(heard(&e).last().is_some_and(|h| h.0 == "Lucas"), "the green ring says who's talking", format!("{:?}", heard(&e).last()));
    let left: Vec<&str> = e.steps().iter().filter(|s| !s.ok).map(|s| s.name).collect();
    check(left == ["The AI is ready"] || left.is_empty(), "the first-start list ticks itself", format!("{left:?}"));

    discord.tell("call the bot"); // everyone left
    check(until(50, || discord.was_pressed("Disconnect")), "hangs up when it's alone", format!("{:?}", notes(&e).last()));

    until(12, || !e.shared().screen.in_call);
    discord.tell("ring? Lucas");
    play(&ears, &ring_tone(5.0), 24000);
    check(until(8, || e.shared().rang.iter().any(|n| n == "Pick up the call")), "shows the names of buttons it doesn't know", format!("{:?}", e.shared().rang));
    e.stop();
    done()
}
