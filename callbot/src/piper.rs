//! Piper's own voice files, made readable for sherpa-onnx: it wants a list of sounds, and a few facts inside the model.
use serde_json::Value;
use std::{fs, io::Write, path::Path};

/// Where a voice is in Piper's collection: "fr_FR-siwis-medium" is in fr/fr_FR/siwis/medium.
pub fn url(file: &str) -> Option<String> {
    let mut p = file.split('-');
    let (lang, name, quality) = (p.next()?, p.next()?, p.next()?);
    Some(format!("https://huggingface.co/rhasspy/piper-voices/resolve/main/{}/{lang}/{name}/{quality}/{file}", lang.split('_').next()?))
}

/// Turns raw.onnx and raw.json into model.onnx, tokens.txt and voice.json. The last one says it's complete.
pub fn settle(dir: &Path) -> Result<(), String> {
    let text = fs::read_to_string(dir.join("raw.json")).map_err(|e| e.to_string())?;
    let j: Value = serde_json::from_str(&text).map_err(|_| "that voice came with something odd in it")?;
    fs::write(dir.join("tokens.txt"), sounds(&j).ok_or("that voice came without its sounds")?).map_err(|e| e.to_string())?;
    let mut f = fs::OpenOptions::new().append(true).open(dir.join("raw.onnx")).map_err(|e| e.to_string())?;
    f.write_all(&facts(&j)).map_err(|e| e.to_string())?;
    drop(f);
    fs::rename(dir.join("raw.onnx"), dir.join("model.onnx")).and_then(|_| fs::rename(dir.join("raw.json"), dir.join("voice.json"))).map_err(|e| e.to_string())
}

/// What a voice file says about itself.
#[derive(Debug, PartialEq)]
pub struct Facts { pub name: String, pub about: String, pub french: bool, pub speakers: i32 }
impl Facts {
    /// `stem` is the file's name, often "fr_FR-siwis-medium".
    pub fn read(text: &str, stem: &str) -> Result<Self, String> {
        let j: Value = serde_json::from_str(text).map_err(|_| "Its .onnx.json isn't one from Piper")?;
        let speaks = j["espeak"]["voice"].as_str().or(j["language"]["code"].as_str()).unwrap_or("");
        if !j["phoneme_id_map"].is_object() || speaks.is_empty() { return Err("Its .onnx.json isn't one from Piper".into()) }
        let french = speaks.starts_with("fr");
        if !french && !speaks.starts_with("en") { return Err(format!("That voice speaks {}. The app only knows how French and English words sound.", j["language"]["name_english"].as_str().unwrap_or("another language"))) }
        if j["phoneme_type"].as_str().is_some_and(|t| t != "espeak") { return Err("That voice reads its words in a way the app doesn't know".into()) }
        let part = stem.split('-').nth(1).unwrap_or(stem).replace('_', " ");
        let name = part.chars().next().map(|c| c.to_uppercase().collect::<String>() + &part[c.len_utf8()..]).unwrap_or_default();
        let speakers = j["num_speakers"].as_i64().unwrap_or(1).clamp(1, 2000) as i32;
        Ok(Self { name, about: if speakers > 1 { format!("{speakers} voices in one") } else { "brought".into() }, french, speakers })
    }
}

/// How much it varies its voice, as its makers set it.
pub fn feel(dir: &Path) -> Option<(f32, f32)> {
    let j: Value = serde_json::from_str(&fs::read_to_string(dir.join("voice.json")).ok()?).ok()?;
    Some((j["inference"]["noise_scale"].as_f64()? as f32, j["inference"]["noise_w"].as_f64()? as f32))
}

/// One sound per line with its number. Sounds of two letters are English vowels sherpa can't look up, so they're left out.
fn sounds(j: &Value) -> Option<String> {
    Some(j["phoneme_id_map"].as_object()?.iter().filter(|(k, _)| k.chars().count() == 1 && *k != "\n").filter_map(|(k, v)| Some(format!("{k} {}\n", v[0].as_u64()?))).collect())
}

/// Facts as an ONNX file keeps them. They can be added at its end: that's how the format works.
fn facts(j: &Value) -> Vec<u8> {
    let say = |v: &Value| v.as_str().map_or_else(|| v.to_string(), String::from);
    let list = [("model_type", "vits".into()), ("comment", "piper".into()), ("language", say(&j["language"]["name_english"])), ("voice", say(&j["espeak"]["voice"])),
        ("has_espeak", "1".into()), ("n_speakers", say(&j["num_speakers"])), ("sample_rate", say(&j["audio"]["sample_rate"]))];
    list.iter().flat_map(|(k, v)| field(14, &[field(1, k.as_bytes()), field(2, v.as_bytes())].concat())).collect()
}
fn field(n: u8, x: &[u8]) -> Vec<u8> {
    let (mut out, mut len) = (vec![n << 3 | 2], x.len());
    while len > 127 { out.push(len as u8 | 128); len >>= 7 }
    out.push(len as u8);
    out.extend(x);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn makes_a_voice_readable() {
        assert_eq!(url("fr_FR-siwis-medium").unwrap(), "https://huggingface.co/rhasspy/piper-voices/resolve/main/fr/fr_FR/siwis/medium/fr_FR-siwis-medium");
        let dir = std::env::temp_dir().join("callbot-piper-test");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("raw.onnx"), b"model").unwrap();
        fs::write(dir.join("raw.json"), r#"{"phoneme_id_map":{"a":[14],"\n":[3],"aɪ":[161]," ":[3]},"num_speakers":2,"audio":{"sample_rate":22050},"espeak":{"voice":"fr"},"language":{"name_english":"French"},"inference":{"noise_scale":0.5,"noise_w":0.333}}"#).unwrap();
        settle(&dir).unwrap();
        let mut lines: Vec<String> = fs::read_to_string(dir.join("tokens.txt")).unwrap().lines().map(String::from).collect();
        lines.sort();
        assert_eq!(lines, ["  3", "a 14"]);
        let model = fs::read(dir.join("model.onnx")).unwrap();
        assert!(model.starts_with(b"modelr\x12\x0a\x0amodel_type\x12\x04vits") && model.windows(5).any(|w| w == b"22050"));
        assert_eq!(feel(&dir), Some((0.5, 0.333)));
        let facts = |lang: &str, stem: &str| Facts::read(&format!(r#"{{"phoneme_id_map":{{}},"num_speakers":2,"espeak":{{"voice":"{lang}"}},"language":{{"name_english":"German"}}}}"#), stem);
        assert_eq!(facts("fr-fr", "fr_FR-élo_x-medium").unwrap(), Facts { name: "Élo x".into(), about: "2 voices in one".into(), french: true, speakers: 2 });
        assert_eq!(facts("en-us", "amy").unwrap().name, "Amy");
        assert!(facts("de", "x").unwrap_err().contains("German") && Facts::read("{}", "x").is_err());
        for f in ["model.onnx", "tokens.txt", "voice.json"] { let _ = fs::remove_file(dir.join(f)); }
        let _ = fs::remove_dir(dir);
    }
}
