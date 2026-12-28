//! This computer's own voice: hearing and speaking with no server and no key (app/voice/onboard.py), through sherpa-onnx. The same
//! program, started with --voice when it is needed and ended when it has not been for a while (onboard.rs): a model holds a few
//! hundred MB, and all of it goes with it. What breaks in there ends that program, and not everyone's accounts.
//!
//! It is asked in frames on its input and answers on its output: how long the JSON is, how long the sound after it is, then both.
use serde_json::{Value, json};
use sherpa_onnx::{GenerationConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineTts, OfflineTtsConfig};
use std::{fs, io::{self, Read, Write}, path::Path, process::ExitCode};

enum Loaded { Ears(OfflineRecognizer), Mouth(OfflineTts) }

pub fn run() -> ExitCode {
    lower();
    let (mut ask, mut say) = (io::stdin().lock(), io::stdout().lock());
    let mut loaded: Option<(String, Loaded)> = None;
    while let Some((q, sound)) = frame(&mut ask) {
        let (head, sound) = answer(&mut loaded, &q, &sound).unwrap_or_else(|e| (json!({ "error": e }), Vec::new()));
        let head = head.to_string();
        let sizes = [head.len() as u32, sound.len() as u32].map(u32::to_le_bytes).concat();
        if [&sizes, head.as_bytes(), &sound].iter().try_for_each(|b| say.write_all(b)).and_then(|()| say.flush()).is_err() { break }
    }
    ExitCode::SUCCESS
}

fn frame(from: &mut impl Read) -> Option<(Value, Vec<u8>)> {
    let mut sizes = [0; 8];
    from.read_exact(&mut sizes).ok()?;
    let long = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap()) as usize;
    let (mut head, mut sound) = (vec![0; long(&sizes[..4])], vec![0; long(&sizes[4..])]);
    from.read_exact(&mut head).ok()?;
    from.read_exact(&mut sound).ok()?;
    Some((serde_json::from_slice(&head).ok()?, sound))
}

fn answer(loaded: &mut Option<(String, Loaded)>, q: &Value, sound: &[u8]) -> Result<(Value, Vec<u8>), String> {
    let s = |k: &str| q[k].as_str().unwrap_or("");
    let folder = s("folder");
    if loaded.as_ref().is_none_or(|(at, _)| at != folder) {
        // The one before goes first: both at once can be more than there is room for.
        *loaded = None;
        let threads = q["threads"].as_i64().unwrap_or(2) as i32;
        let new = if q["job"] == "stt" { ears(Path::new(folder), threads).map(Loaded::Ears) } else { mouth(Path::new(folder), threads).map(Loaded::Mouth) };
        *loaded = Some((folder.into(), new.ok_or("its files look damaged. Remove it under Settings > Calls and get it again.")?));
    }
    match &loaded.as_ref().unwrap().1 {
        Loaded::Ears(e) => {
            let heard: Vec<f32> = sound.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
            let stream = e.create_stream();
            stream.accept_waveform(q["rate"].as_i64().unwrap_or(16000) as i32, &heard);
            e.decode(&stream);
            Ok((json!({ "text": stream.get_result().map(|r| r.text).unwrap_or_default() }), Vec::new()))
        }
        Loaded::Mouth(m) => {
            let mut c = GenerationConfig { sid: q["sid"].as_i64().unwrap_or(0) as i32, speed: 1.0, ..Default::default() };
            if s("lang") != "en" { c.extra = Some([("lang".to_string(), json!(s("lang")))].into()); }
            let a = m.generate_with_config(&s("text").replace('\0', ""), &c, None::<fn(&[f32], f32) -> bool>).ok_or("it said nothing.")?;
            let pcm = a.samples().iter().flat_map(|v| ((v * 32767.0) as i16).to_le_bytes()).collect();
            Ok((json!({ "rate": a.sample_rate() }), pcm))
        }
    }
}

fn ears(at: &Path, threads: i32) -> Option<OfflineRecognizer> {
    // "tiny-encoder.int8.onnx": each size has its own name in front.
    let names: Vec<String> = fs::read_dir(at).ok()?.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    let find = |end: &str| names.iter().find(|n| n.ends_with(end)).map(|n| at.join(n).to_string_lossy().into_owned());
    let mut c = OfflineRecognizerConfig::default();
    (c.model_config.whisper.encoder, c.model_config.whisper.decoder) = (Some(find("encoder.int8.onnx")?), Some(find("decoder.int8.onnx")?));
    c.model_config.whisper.task = Some("transcribe".into());
    (c.model_config.tokens, c.model_config.num_threads) = (Some(find("tokens.txt")?), threads);
    OfflineRecognizer::create(&c)
}

fn mouth(at: &Path, threads: i32) -> Option<OfflineTts> {
    // It ends the whole program over a file that isn't there.
    let f = |n: &str| Some(at.join(n)).filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned());
    let mut c = OfflineTtsConfig::default();
    let m = &mut c.model.supertonic;
    (m.duration_predictor, m.text_encoder) = (Some(f("duration_predictor.int8.onnx")?), Some(f("text_encoder.int8.onnx")?));
    (m.vector_estimator, m.vocoder) = (Some(f("vector_estimator.int8.onnx")?), Some(f("vocoder.int8.onnx")?));
    (m.tts_json, m.unicode_indexer, m.voice_style) = (Some(f("tts.json")?), Some(f("unicode_indexer.bin")?), Some(f("voice.bin")?));
    (c.model.num_threads, c.max_num_sentences) = (threads, 1);
    OfflineTts::create(&c)
}

/// A game goes first.
fn lower() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass};
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    }
    #[cfg(unix)]
    unsafe { libc::nice(5); }
}
