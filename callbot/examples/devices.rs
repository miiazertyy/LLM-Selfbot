//! For GitHub's Windows: picks two different virtual speakers for the call tests, and prints them as settings.
fn main() {
    let all = callbot::audio::outputs();
    eprintln!("speakers: {all:?}\nthe app would pick: {:?}", callbot::audio::pick(&all));
    // One cable has two ways in, and Windows mixes each by itself, so what goes into one isn't heard on the other.
    let mut cables = all.iter().filter(|o| o.ends_with("(VB-Audio Virtual Cable)"));
    let (one, two) = (cables.next().expect("a virtual cable"), cables.next().expect("its second way in"));
    println!("CALLBOT_EARS={one}\nCALLBOT_MOUTH={two}");
}
