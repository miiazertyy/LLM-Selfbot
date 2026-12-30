//! What a picture shows, in a line (app/utils/pictures.py). The bot reads it when it sends one, to react like someone who just
//! sent it: a caption is all that needs, and what a model answers is not always one.
use regex_lite::Regex;
use std::sync::LazyLock;

pub const PICTURE: &str = "Describe this photo like a short caption, in one or two sentences and under 40 words: who or what is in it, what they are doing or wearing, where, and any visible text. Plain words only, no markdown or lists, and do not begin with \"The image\" or \"This photo\".";
const FRAMES: &str = "These are frames from one short video, in order: left to right, then top to bottom. Describe the video like a short caption, in one or two sentences and under 40 words: who or what is in it, what happens, where, and any visible text. Plain words only, no markdown or lists, and do not begin with \"The video\", \"These frames\" or \"The frames\".";
/// What is on a post, one picture or several.
pub const PHOTOS: &str = "These are the photos of one post, in order: left to right, then top to bottom. Describe the post like a short caption, in one or two sentences and under 40 words: who or what is in the photos, where, and any visible text. Plain words only, no markdown or lists, and do not begin with \"The photos\" or \"These photos\".";
/// Room for the caption, and an end for one that would spend everything on thinking.
pub const ROOM: i64 = 400;
/// Longer than one has to be, in characters: the page offers to have these written again.
pub const LONG: usize = 320;
const WORDS: usize = 60;

pub fn video(said: &str) -> String { if said.is_empty() { FRAMES.into() } else { format!("{FRAMES} What is said in it: \"{said}\". Say briefly what that is about too.") } }

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(THINKS, r"(?i)<\s*(think|thinking|reasoning)\s*>");
re!(THOUGHT, r"(?i)<\s*/\s*(think|thinking|reasoning)\s*>");
re!(HEADING, r"(?m)^\s{0,3}#{1,6}\s*");
re!(BOLD, r"(?s)\*\*(.+?)\*\*");
re!(POINT, r"(?m)^\s*[-*+]\s+");
re!(NUMBER, r"(?m)^\s*\d+\.\s+");
re!(BEFORE, r"(?i)^(?:(?:the|this|these)\s+(?:image|photo|photograph|picture|selfie|shot|video|clip|footage|frames?)\s+(?:shows?|depicts?|features?|captures?|is of|are of|contains?)\s+|in\s+(?:the|this|these)\s+(?:image|photo|photograph|picture|selfie|shot|video|clip|footage|frames?)\s*,\s*)");

/// Without what it thought first. Thinking that never ends was cut off, and nothing after it is worth keeping.
fn unthought(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(from) = THINKS.captures(rest) {
        let m = from.get(0).expect("the whole of it");
        out += &rest[..m.start()];
        let after = &rest[m.end()..];
        match THOUGHT.captures_iter(after).find(|to| to[1].eq_ignore_ascii_case(&from[1])) { Some(to) => rest = &after[to.get(0).expect("the whole of it").end()..], None => return out }
    }
    out + rest
}

/// *A word* without its stars, and a star that isn't one of two left where it is.
fn upright(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let word = |i: usize| c.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_');
    let space = |i: usize| c.get(i).is_none_or(|c| c.is_whitespace());
    let (mut out, mut i) = (String::new(), 0);
    while i < c.len() {
        let begins = c[i] == '*' && (i == 0 || !word(i - 1)) && !space(i + 1);
        match (i + 2..c.len()).find(|&j| begins && c[j] == '*' && !space(j - 1) && !word(j + 1)) { Some(j) => { out.extend(&c[i + 1..j]); i = j + 1 } None => { out.push(c[i]); i += 1 } }
    }
    out
}

/// A model's answer as a caption: no thinking, no headings or stars, no "The image shows", in one go, and whole sentences up to
/// about 60 words when it went on for longer.
pub fn clean(said: &str) -> String {
    let mut text = unthought(said).trim().to_string();
    text = HEADING.replace_all(&text, "").into_owned();
    text = BOLD.replace_all(&text, "$1").into_owned();
    text = upright(&text);
    for list in [&POINT, &NUMBER] { text = list.replace_all(&text, "").into_owned() }
    // A line that ends without a stop gets one, so that they don't run together.
    let lines = text.replace('`', "").split('\n').map(crate::py::one_spaced).filter(|l| !l.is_empty()).map(|l| if l.ends_with(['.', '!', '?', ':', ';', ',']) { l } else { l + "." }).collect::<Vec<_>>();
    let mut text = lines.join(" ");
    if let Some(m) = BEFORE.find(&text).filter(|m| m.end() < text.len()) { text = crate::py::big_first(&text[m.end()..]) }
    if text.split(' ').count() <= WORDS { return text }
    let (mut kept, mut n, mut one) = (Vec::new(), 0, Vec::new());
    for w in text.split(' ') {
        one.push(w);
        if !w.ends_with(['.', '!', '?']) { continue }
        if n > 0 && n + one.len() > WORDS { one.clear(); break }
        n += one.len();
        kept.append(&mut one);
    }
    if n == 0 || n + one.len() <= WORDS { kept.append(&mut one) }
    kept.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_caption() {
        assert_eq!(clean("<think>a house</think>**The photo shows** a *red* house, `é`\n\n## Details\n- by the sea\n2. it says \"Open\"\n"), "A red house, é. Details. by the sea. it says \"Open\".");
        assert_eq!(clean("In this selfie, a girl waves"), "A girl waves.");
        assert_eq!(clean("The image shows"), "The image shows.");
        assert_eq!(clean("< Think >hm</THINK>ok < reasoning >and so on, <think>x</think>"), "ok.");
        assert_eq!(clean("2 * 3 * 4 = 24, a*b*c, *one* and *two words*, * no*"), "2 * 3 * 4 = 24, a*b*c, one and two words, * no*.");
        assert_eq!([clean(""), clean(" \n "), clean("<think>never done")], ["", "", ""]);
    }

    #[test]
    fn whole_sentences() {
        let ten = |end: &str, n: usize| vec![format!("one two three four five six seven eight nine ten{end}"); n].join(" ");
        assert_eq!(clean(&ten(".", 7)), ten(".", 6));
        // One that never stops is kept whole: half a sentence is worse.
        assert_eq!(clean(&ten("", 7)), format!("{}.", ten("", 7)));
        assert_eq!(clean(&format!("{} {}", ten("!", 1), ten("", 6))), ten("!", 1));
    }
}
