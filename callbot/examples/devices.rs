//! For GitHub's Windows: finds the two virtual speakers of the call tests, and prints them as settings.
use callbot::audio;
fn main() {
    let t = std::time::Instant::now();
    let (all, found) = loop { // the second one takes a moment to show up
        let all = audio::outputs();
        let find = |name: &str| all.iter().find(|o| o.ends_with(name)).cloned();
        let found = find("(VB-Audio Virtual Cable)").zip(find("(Scream (WDM))"));
        if found.is_some() || t.elapsed().as_secs() > 20 { break (all, found) }
        std::thread::sleep(std::time::Duration::from_millis(250));
    };
    eprintln!("speakers: {all:?}\nthe app would pick: {:?}", audio::pick(&all));
    let (ears, mouth) = found.expect("two virtual speakers");
    println!("CALLBOT_EARS={ears}\nCALLBOT_MOUTH={mouth}");
}
