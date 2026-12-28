//! A web page taken apart into its tags and what is written between them, the way browsers do it: nothing in it is ever wrong,
//! only odd. What Python's html.parser makes of a page, for app/utils/web.
use std::borrow::Cow;

/// What a name stands for (scripts/entities.py), a line each and in order.
static NAMES: &str = include_str!("entities.txt");

pub type With = Vec<(String, String)>;
pub enum Bit { Open(String, With), Close(String), Words(String) }

/// One of a tag's own words: `""` when it has none by that name.
pub fn of<'a>(with: &'a With, name: &str) -> &'a str { with.iter().rfind(|(k, _)| k == name).map_or("", |(_, v)| v) }

fn space(c: u8) -> bool { matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c') }

fn named(name: &str) -> Option<&'static str> {
    let (mut from, mut to) = (0, NAMES.len());
    while from < to {
        let mid = (from + to) / 2;
        let at = NAMES.as_bytes()[..mid].iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
        let end = at + NAMES.as_bytes()[at..].iter().position(|c| *c == b'\n')?;
        // Git on Windows ends its lines with two characters.
        let line = NAMES.get(at..end)?;
        let (key, what) = line.strip_suffix('\r').unwrap_or(line).split_once('\t')?;
        match key.cmp(name) { std::cmp::Ordering::Equal => return Some(what), std::cmp::Ordering::Less => from = end + 1, _ => to = at }
    }
    None
}

/// `&#233;` and `&#xe9;`, from after the `#`: what it is, and how long it is written.
fn numbered(t: &str) -> Option<(Option<char>, usize)> {
    let (hex, digits) = match t.strip_prefix(['x', 'X']) { Some(d) => (1, d), None => (0, t) };
    let n = digits.bytes().take_while(|c| if hex == 1 { c.is_ascii_hexdigit() } else { c.is_ascii_digit() }).count();
    if n == 0 { return None }
    let code = u32::from_str_radix(&digits[..n], if hex == 1 { 16 } else { 10 }).unwrap_or(u32::MAX);
    // What a page from an old Windows meant by these.
    const OLD: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    let c = match code {
        0x80..=0x9f => OLD.chars().nth(code as usize - 0x80),
        0 => Some('\u{fffd}'),
        1..=8 | 0xe..=0x1f | 0x7f | 0xb | 0xfdd0..=0xfdef => None,
        c if c & 0xfffe == 0xfffe && c <= 0x10ffff => None,
        c => Some(char::from_u32(c).unwrap_or('\u{fffd}')),
    };
    Some((c, hex + n + digits[n..].starts_with(';') as usize))
}

/// `&amp;` and all the others as what they stand for. `inside` a tag a name has to be whole, or the address of a link breaks.
pub fn plain(t: &str, inside: bool) -> Cow<'_, str> {
    if !t.contains('&') { return t.into() }
    let (mut out, mut rest) = (String::with_capacity(t.len()), t);
    while let Some(i) = rest.find('&') {
        out += &rest[..i];
        rest = &rest[i + 1..];
        if let Some((c, n)) = rest.strip_prefix('#').and_then(numbered) { out.extend(c); rest = &rest[1 + n..]; continue }
        let mut n = rest.char_indices().take(32).find(|(_, c)| if inside { !c.is_ascii_alphanumeric() } else { matches!(c, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';') }).map_or_else(|| rest.char_indices().nth(32).map_or(rest.len(), |(i, _)| i), |(i, _)| i);
        let ends = rest[n..].starts_with(';');
        let what = if inside && !ends && rest[n..].starts_with('=') { None } else {
            named(&rest[..n + ends as usize]).map(|w| (w, n + ends as usize)).or_else(|| {
                if inside { return None }
                // "&notit" is "¬it".
                while n > 1 { n -= 1; if rest.is_char_boundary(n) && let Some(w) = named(&rest[..n]) { return Some((w, n)) } }
                None
            })
        };
        match what { Some((w, n)) => { out += w; rest = &rest[n..]; } None => out.push('&') }
    }
    out += rest;
    out.into()
}

/// A tag from after its `<` or `</`: its name, what it is with, whether it closes itself, and where it ends. None: it never does.
fn tag(s: &str, from: usize) -> Option<(String, With, bool, usize)> {
    let (b, mut i, mut with) = (s.as_bytes(), from, With::new());
    while i < b.len() && !space(b[i]) && !matches!(b[i], b'/' | b'>') { i += 1 }
    let name = s[from..i].to_lowercase();
    loop {
        let mut slash = false;
        while i < b.len() && (space(b[i]) || b[i] == b'/') { slash = b[i] == b'/'; i += 1 }
        if *b.get(i)? == b'>' { return Some((name, with, slash, i + 1)) }
        let key = i;
        i += 1;
        while i < b.len() && !space(b[i]) && !matches!(b[i], b'/' | b'=' | b'>') { i += 1 }
        let (key, mut j) = (s[key..i].to_lowercase(), i);
        while j < b.len() && space(b[j]) { j += 1 }
        let mut value = "";
        if b.get(j) == Some(&b'=') {
            j += 1;
            while j < b.len() && space(b[j]) { j += 1 }
            match *b.get(j)? {
                q @ (b'"' | b'\'') => { let n = b[j + 1..].iter().position(|c| *c == q)?; value = &s[j + 1..j + 1 + n]; i = j + n + 2; }
                _ => { i = j; while i < b.len() && !space(b[i]) && b[i] != b'>' { i += 1 } value = &s[j..i]; }
            }
        }
        with.push((key, plain(value, true).into_owned()));
    }
}

pub fn read(s: &str, mut f: impl FnMut(Bit)) {
    let (b, mut i) = (s.as_bytes(), 0);
    // Inside a script or a title there are no tags but the one that ends it.
    let mut only: Option<(String, bool)> = None;
    while i < b.len() {
        let next = match &only {
            None => s[i..].find('<').map(|n| i + n),
            Some((name, _)) => (i..b.len()).find(|&j| b[j] == b'<' && b.get(j + 1) == Some(&b'/') && b.get(j + 2..j + 2 + name.len()).is_some_and(|t| t.eq_ignore_ascii_case(name.as_bytes())) && b.get(j + 2 + name.len()).is_some_and(|c| space(*c) || matches!(c, b'/' | b'>'))),
        };
        let words = &s[i..next.unwrap_or(b.len())];
        if !words.is_empty() { f(Bit::Words(if only.as_ref().is_none_or(|(_, plain)| *plain) { plain(words, false).into_owned() } else { words.into() })) }
        let Some(at) = next else { return };
        let (rest, after) = (&s[at..], |c: &str, n: usize| s[at + n..].find(c).map(|j| at + n + j + c.len()));
        let letter = |n: usize| b.get(at + n).is_some_and(u8::is_ascii_alphabetic);
        i = if letter(1) {
            let Some((name, with, closed, end)) = tag(s, at + 1) else { return };
            if !closed { only = match name.as_str() { "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext" => Some((name.clone(), false)), "textarea" | "title" => Some((name.clone(), true)), _ => None } }
            f(Bit::Open(name.clone(), with));
            if closed { f(Bit::Close(name)) }
            end
        } else if rest.starts_with("</") {
            only = None;
            if letter(2) { let Some((name, _, _, end)) = tag(s, at + 2) else { return }; f(Bit::Close(name)); end } else if rest.len() == 2 { f(Bit::Words("</".into())); return } else { let Some(end) = after(">", 2) else { return }; end }
        } else if let Some(note) = rest.strip_prefix("<!--") {
            let end = if note.starts_with('>') { Some(at + 5) } else if note.starts_with("->") { Some(at + 6) } else { [after("-->", 4), after("--!>", 4)].into_iter().flatten().min() };
            let Some(end) = end else { return };
            end
        } else if rest.starts_with("<![CDATA[") { let Some(end) = after("]]>", 9) else { return }; end }
        else if rest.starts_with("<?") || rest.starts_with("<!") { let Some(end) = after(">", 2) else { return }; end }
        else { f(Bit::Words("<".into())); at + 1 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn all(s: &str) -> String {
        let mut out = String::new();
        read(s, |b| out += &match b { Bit::Open(t, w) => format!("<{t}{}>", w.iter().map(|(k, v)| format!(" {k}={v}")).collect::<String>()), Bit::Close(t) => format!("</{t}>"), Bit::Words(w) => format!("[{w}]") });
        out
    }
    #[test]
    fn odd_pages() {
        assert_eq!(all("<P Class='a b' id=x hidden>1 &lt; 2 &eacute;&#8364;&#x80;&notit; &nope; &</p>"), "<p class=a b id=x hidden=>[1 < 2 é€€¬it; &nope; &]</p>");
        assert_eq!(all("<a href=\"?a=1&copy=2&amp;b&lt;\">x</a><br/><img src=a/>"), "<a href=?a=1&copy=2&b<>[x]</a><br></br><img src=a/>");
        assert_eq!(all("a < b <3 <!-- <b> --> c <!doctype html><?x?><![CDATA[ > ]]>d</>e</ x>"), "[a ][<][ b ][<][3 ][ c ][d][e]");
        assert_eq!(all("<script>if (a<b) '</p>' &amp;</SCRIPT ><title>a &amp; <b></title>"), "<script>[if (a<b) '</p>' &amp;]</script><title>[a & <b>]</title>");
        for (s, want) in [("x<a href='", "[x]"), ("x<a href=y", "[x]"), ("x</", "[x][</]"), ("<title>x", "<title>[x]"), ("x<!-- y", "[x]"), ("é<é", "[é][<][é]"), ("", "")] { assert_eq!(all(s), want, "{s}") }
    }
    #[test]
    fn every_name() {
        for l in NAMES.lines() { let (k, v) = l.split_once('\t').unwrap(); assert_eq!(named(k), Some(v), "{k}") }
        assert!(["", "a", "zzzz", "AMP;x", "\t"].iter().all(|n| named(n).is_none()));
    }
}
