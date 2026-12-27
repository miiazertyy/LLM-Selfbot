//! Measures the natural voices: speed, pitch, and whether the hearing model understands them. Args: app folder, folder for the clips.
use callbot::engine::{lines_for, transcribe};
use sherpa_onnx::*;
use std::{path::PathBuf, time::Instant};

/// Middle pitch in Hz, by autocorrelation on loud frames.
fn pitch(x: &[f32], rate: usize) -> f32 {
    let (n, mut all) = (rate / 20, Vec::new());
    for f in x.chunks_exact(n).step_by(2) {
        let e: f32 = f.iter().map(|v| v * v).sum();
        if e / (n as f32) < 0.0004 { continue }
        let score = |lag: usize| f[lag..].iter().zip(f).map(|(a, b)| a * b).sum::<f32>() / e;
        let (best, s) = (rate / 400..rate / 65).map(|l| (l, score(l))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        if s > 0.45 { all.push(rate as f32 / best as f32) }
    }
    all.sort_by(f32::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(0.0)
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
    let t = Instant::now();
    let tts = OfflineTts::create(&c).expect("voice");
    println!("loaded in {:.1}s, {} speakers, {} Hz", t.elapsed().as_secs_f32(), tts.num_speakers(), tts.sample_rate());
    let mut r = OfflineRecognizerConfig::default();
    let p = &mut r.model_config;
    (p.transducer.encoder, p.transducer.decoder, p.transducer.joiner) = (at("models/parakeet/encoder.int8.onnx"), at("models/parakeet/decoder.int8.onnx"), at("models/parakeet/joiner.int8.onnx"));
    (p.tokens, p.model_type, p.num_threads) = (at("models/parakeet/tokens.txt"), Some("nemo_transducer".into()), 4);
    let ears = OfflineRecognizer::create(&r).expect("ears");
    let texts = [("fr", "Ouais frère, t'as vu comment il a raté son saut ? C'était trop drôle."), ("en", "Bro, did you see that? He missed the jump by like a mile.")];
    let say = |sid: i32, steps: i32, text: &str| {
        let (line, mut g) = lines_for(&format!("super#{sid}"), text, 1.0, tag_french(text));
        g.num_steps = steps;
        let t = Instant::now();
        let out = tts.generate_with_config(&line, &g, None::<fn(&[f32], f32) -> bool>).expect("speech");
        (t.elapsed().as_secs_f32(), out)
    };
    if a.get(2).is_some() { // how few steps still sound clean
        for steps in [2, 3, 4, 5, 6, 8] {
            for sid in [0, 5] { for (tag, text) in texts {
                let (took, out) = say(sid, steps, text);
                println!("steps {steps} V{sid} {tag}  {took:.2}s for {:.1}s  heard: {}", out.samples().len() as f32 / out.sample_rate() as f32, transcribe(&ears, out.sample_rate(), out.samples()));
                out.save(&a[1].join(format!("s{steps}-V{sid}-{tag}.wav")).to_string_lossy());
            } }
        }
        let (took, out) = say(0, 5, "Ouais, grave.");
        println!("short line, 5 steps: {took:.2}s for {:.1}s", out.samples().len() as f32 / out.sample_rate() as f32);
        return
    }
    for sid in 0..10 {
        for (tag, text) in texts {
            let (took, out) = say(sid, 5, text);
            let hz = pitch(out.samples(), out.sample_rate() as usize);
            println!("V{sid} {tag}  {took:.2}s for {:.1}s of speech  {hz:.0} Hz  heard: {}", out.samples().len() as f32 / out.sample_rate() as f32, transcribe(&ears, out.sample_rate(), out.samples()));
            out.save(&a[1].join(format!("V{sid}-{tag}.wav")).to_string_lossy());
        }
    }
}

fn tag_french(t: &str) -> bool { callbot::engine::is_french(t) }
