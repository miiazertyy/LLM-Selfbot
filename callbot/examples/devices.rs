//! For GitHub's Windows: picks two different virtual speakers for the call tests, and prints them as settings.
fn main() {
    let all = callbot::audio::outputs();
    eprintln!("speakers: {all:?}\nthe app would pick: {:?}", callbot::audio::pick(&all));
    let mut cables = all.iter().filter(|o| o.starts_with("CABLE Input"));
    let one = cables.next().expect("a virtual cable");
    let two = cables.next().or_else(|| all.iter().find(|o| o.starts_with("CABLE In 16"))).expect("a second one");
    println!("CALLBOT_EARS={one}\nCALLBOT_MOUTH={two}");
}
