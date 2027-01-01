//! The keys of a keyboard, as a page is told of them.

/// What a key is called, which one it is on the keyboard, its old number, and what it writes.
pub(super) struct Key { pub key: String, pub code: String, pub number: u32, pub text: String }

/// The key that writes this, on an American keyboard. None: no key does, and it is put in as it is.
pub(super) fn writes(c: char) -> Option<Key> {
    const SHIFTED: &str = ")!@#$%^&*(";
    const MARKS: [(&str, &str, u32); 11] = [(";:", "Semicolon", 186), ("=+", "Equal", 187), (",<", "Comma", 188), ("-_", "Minus", 189), (".>", "Period", 190), ("/?", "Slash", 191), ("`~", "Backquote", 192), ("[{", "BracketLeft", 219), ("\\|", "Backslash", 220), ("]}", "BracketRight", 221), ("'\"", "Quote", 222)];
    let (code, number) = match c {
        'a'..='z' | 'A'..='Z' => (format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as u32),
        '0'..='9' => (format!("Digit{c}"), c as u32),
        ' ' => ("Space".into(), 32),
        _ => match SHIFTED.find(c) { Some(n) => (format!("Digit{n}"), 48 + n as u32), None => { let (_, code, number) = MARKS.iter().find(|(k, ..)| k.contains(c))?; (code.to_string(), *number) } },
    };
    Some(Key { key: c.into(), code, number, text: c.into() })
}

/// A key by its name.
pub(super) fn named(name: &str) -> Option<Key> {
    let (key, code, number, text) = match name {
        "Enter" => ("Enter", "Enter", 13, "\r"), "Tab" => ("Tab", "Tab", 9, ""), "Escape" => ("Escape", "Escape", 27, ""), "Backspace" => ("Backspace", "Backspace", 8, ""), "Delete" => ("Delete", "Delete", 46, ""),
        "Shift" => ("Shift", "ShiftLeft", 16, ""), "Control" => ("Control", "ControlLeft", 17, ""), "Home" => ("Home", "Home", 36, ""), "End" => ("End", "End", 35, ""), "PageUp" => ("PageUp", "PageUp", 33, ""), "PageDown" => ("PageDown", "PageDown", 34, ""),
        "ArrowLeft" => ("ArrowLeft", "ArrowLeft", 37, ""), "ArrowUp" => ("ArrowUp", "ArrowUp", 38, ""), "ArrowRight" => ("ArrowRight", "ArrowRight", 39, ""), "ArrowDown" => ("ArrowDown", "ArrowDown", 40, ""),
        _ => { let mut c = name.chars(); return c.next().filter(|_| c.next().is_none()).and_then(writes) }
    };
    Some(Key { key: key.into(), code: code.into(), number, text: text.into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn which_key_it_is() {
        let of = |k: Option<Key>| k.map(|k| (k.code, k.number, k.text));
        assert_eq!(of(writes('a')), Some(("KeyA".into(), 65, "a".into())));
        assert_eq!(of(writes('Z')), Some(("KeyZ".into(), 90, "Z".into())));
        assert_eq!(of(writes(')')), Some(("Digit0".into(), 48, ")".into())));
        assert_eq!(of(writes('(')), Some(("Digit9".into(), 57, "(".into())));
        assert_eq!(of(writes('7')), Some(("Digit7".into(), 55, "7".into())));
        assert_eq!(of(writes('"')), Some(("Quote".into(), 222, "\"".into())));
        assert!(writes('é').is_none() && writes('😀').is_none() && writes('\n').is_none());
        assert_eq!(of(named("Enter")), Some(("Enter".into(), 13, "\r".into())));
        assert_eq!(of(named("x")), Some(("KeyX".into(), 88, "x".into())));
        assert!(named("Nothing").is_none() && named("").is_none());
    }
}
