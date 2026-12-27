//! Looks at the real Discord the way the app does. Only looks, unless told to: look.exe [open|close] [who] [picture file]
use callbot::screen::{self, Eyes};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let eyes = Eyes::new().expect("Windows accessibility");
    if let Some(w) = a.first().filter(|w| *w == "open" || *w == "close") { println!("{w}: {}", eyes.watch("Discord", &a[1], w == "open")); std::thread::sleep(std::time::Duration::from_secs(2)) }
    let t = Instant::now();
    let f = eyes.look("Discord");
    println!("open {} minimised {} in call {}, {} ms", f.open, f.minimised, f.in_call, t.elapsed().as_millis());
    for s in &f.streams { println!("  {s:?}") }
    if let (Some(s), Some(file)) = (f.streams.iter().find(|s| s.watched), a.get(2)) {
        let t = Instant::now();
        match screen::picture(s) { Some(p) => { println!("picture: {} KB in {} ms", p.jpeg.len() / 1024, t.elapsed().as_millis()); std::fs::write(file, p.jpeg).unwrap() } None => println!("no picture (black or loading)") }
    }
}
