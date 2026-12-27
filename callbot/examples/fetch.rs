//! Downloads everything the call tests need, with the app's own downloader. Args: app folder.
mod help;
use callbot::{engine::{Engine, State}, people, settings::{SUPER, Settings}};
use help::*;
use std::time::Instant;
fn main() {
    let (home, file) = folders("fetch");
    Settings { greet: false, look: false, people: false, ..Default::default() }.save(&file).unwrap();
    let e = Engine::new(&home, file).unwrap();
    let t = Instant::now();
    e.start(); // gets its ears, then its voice, then stops because there's no speaker here
    until(900, || matches!(e.shared().state, State::Error | State::On));
    check(home.join("models/parakeet/tokens.txt").exists() && e.has_voice(SUPER), "ears and voice", format!("{:.0}s, {:?}", t.elapsed().as_secs_f32(), notes(&e).last()));
    e.stop();
    for v in ["fr_FR-siwis-medium", "fr_FR-upmc-medium", "en_US-norman-medium", people::MODEL] {
        let t = Instant::now();
        if !e.has_voice(v) { e.get_voice(v); until(300, || !matches!(e.shared().downloads.get(v), Some(Ok(_)))); }
        check(e.has_voice(v), v, format!("{:.0}s {:?}", t.elapsed().as_secs_f32(), e.shared().downloads.get(v)));
    }
    done()
}
