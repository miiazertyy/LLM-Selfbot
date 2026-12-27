//! Which sounds the voice can make, how lively each girl voice is, and whether shouting and whispering still get understood.
use callbot::{acting::{self, Mood}, audio::rms, engine::{lines_for, transcribe}, settings::VOICES};
use sherpa_onnx::*;
use std::path::PathBuf;
fn pitches(x: &[f32], rate: usize) -> Vec<f32> {
    let n = rate / 20;
    x.chunks_exact(n).step_by(1).filter_map(|f| {
        let e: f32 = f.iter().map(|v| v * v).sum();
        if e / (n as f32) < 0.0004 { return None }
        let (l, s) = (rate / 500..rate / 70).step_by(2).map(|l| (l, f[l..].iter().zip(f).map(|(a, b)| a * b).sum::<f32>() / e)).max_by(|a, b| a.1.total_cmp(&b.1))?;
        (s > 0.45).then_some(12.0 * (rate as f32 / l as f32 / 100.0).log2())
    }).collect()
}
fn main() {
    let a: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let at = |p: &str| Some(a[0].join(p).to_string_lossy().into_owned());
    let mut c = OfflineTtsConfig::default();
    let m = &mut c.model.supertonic;
    let f = |n: &str| at(&format!("voices/supertonic3/{n}"));
    (m.duration_predictor, m.text_encoder, m.vector_estimator, m.vocoder) = (f("duration_predictor.int8.onnx"), f("text_encoder.int8.onnx"), f("vector_estimator.int8.onnx"), f("vocoder.int8.onnx"));
    (m.tts_json, m.unicode_indexer, m.voice_style) = (f("tts.json"), f("unicode_indexer.bin"), f("voice.bin"));
    c.model.num_threads = 4;
    let tts = OfflineTts::create(&c).expect("voice");
    let mut r = OfflineRecognizerConfig::default();
    let p = &mut r.model_config;
    (p.transducer.encoder, p.transducer.decoder, p.transducer.joiner) = (at("models/parakeet/encoder.int8.onnx"), at("models/parakeet/decoder.int8.onnx"), at("models/parakeet/joiner.int8.onnx"));
    (p.tokens, p.model_type, p.num_threads) = (at("models/parakeet/tokens.txt"), Some("nemo_transducer".into()), 4);
    let ears = OfflineRecognizer::create(&r).expect("ears");
    let say = |sid: usize, t: &str| { let (l, g) = lines_for(&VOICES[sid], t, 1.0, true); let x = tts.generate_with_config(&l, &g, None::<fn(&[f32], f32) -> bool>).unwrap(); (x.samples().to_vec(), x.sample_rate()) };
    if let Some(list) = a.get(3) { // voice|steps|lang|text, one per line
        for (n, l) in std::fs::read_to_string(list).unwrap().lines().enumerate() {
            let v: Vec<&str> = l.splitn(4, '|').collect();
            let g = GenerationConfig { sid: v[0].parse().unwrap(), num_steps: v[1].parse().unwrap(), speed: 1.05, extra: Some([("lang".to_string(), serde_json::json!(v[2]))].into()), ..Default::default() };
            let x = tts.generate_with_config(v[3], &g, None::<fn(&[f32], f32) -> bool>).unwrap();
            println!("{n:2} {:.2}s  {l}  -> {}", x.samples().len() as f32 / x.sample_rate() as f32, transcribe(&ears, x.sample_rate(), x.samples()));
            wave(&a[1].join(format!("try{n}.wav")), x.samples(), x.sample_rate());
        }
        return
    }
    if a.len() < 3 {
        let plain = say(0, "C'est vraiment trop drôle.").0.len();
        for t in ["laugh", "sigh", "breath", "throatclear", "cough", "gasp", "sniff", "yawn", "groan", "scream", "cry", "chuckle", "hum", "banana"] {
            let (x, rate) = say(0, &format!("C'est vraiment <{t}> trop drôle."));
            println!("<{t}>  {:+.2}s  heard: {}", (x.len() as f32 - plain as f32) / rate as f32, transcribe(&ears, rate, &x));
            if t.len() < 7 { wave(&a[1].join(format!("tag-{t}.wav")), &x, rate) }
        }
        return
    }
    let lines = ["Oh mon dieu, mais t'es sérieux là ? J'y crois pas !", "Non mais arrête, c'est trop drôle, je suis morte !", "Bon, on y va ou on attend encore trois heures ?"];
    for sid in 0..5 {
        let mut all: Vec<f32> = lines.iter().flat_map(|l| { let (x, r) = say(sid, l); pitches(&x, r as usize) }).collect();
        all.sort_by(f32::total_cmp);
        let q = |p: usize| all[all.len() * p / 100];
        println!("girl voice {sid}: middle {:.0} Hz, moves over {:.1} semitones", 100.0 * 2f32.powf(q(50) / 12.0), q(90) - q(10));
    }
    let (x, rate) = say(0, "Mais non, il a encore raté son saut, j'en peux plus !");
    for m in [Mood::Normal, Mood::Quiet, Mood::Loud, Mood::Shout, Mood::Whisper] {
        let y: Vec<f32> = acting::act(x.clone(), rate as u32, m).into_iter().map(|v| v * acting::gain(m)).collect();
        println!("{m:?}: {:+.1} dB, voiced {:.0}%, heard: {}", 20.0 * (rms(&y) / rms(&x)).log10(), 100.0 * pitches(&y, rate as usize).len() as f32 / (y.len() as f32 / rate as f32 * 20.0), transcribe(&ears, rate, &y));
        wave(&a[1].join(format!("{m:?}.wav")), &y, rate);
    }
}
fn wave(p: &std::path::Path, x: &[f32], rate: i32) {
    let d: Vec<u8> = x.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let mut o = b"RIFF".to_vec();
    o.extend((36 + d.len() as u32).to_le_bytes()); o.extend(b"WAVEfmt "); o.extend(16u32.to_le_bytes()); o.extend(1u16.to_le_bytes()); o.extend(1u16.to_le_bytes());
    o.extend((rate as u32).to_le_bytes()); o.extend((rate as u32 * 2).to_le_bytes()); o.extend(2u16.to_le_bytes()); o.extend(16u16.to_le_bytes()); o.extend(b"data"); o.extend((d.len() as u32).to_le_bytes()); o.extend(d);
    std::fs::write(p, o).unwrap();
}
