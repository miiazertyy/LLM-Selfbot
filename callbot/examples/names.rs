//! How do different voices saying its name come out, and does it notice? Args: app folder.
use callbot::{engine::{Engine, transcribe}, settings::Settings};
use sherpa_onnx::*;
fn main() {
    let home = std::env::args().nth(1).unwrap();
    let at = |p: String| Some(format!("{home}/{p}"));
    let e = Engine::new(home.as_ref(), std::env::temp_dir().join("callbot-names.json")).unwrap();
    let f = "fr_FR-upmc-medium";
    if !e.has_voice(f) { // the app's own downloader
        let t = std::time::Instant::now();
        e.get_voice(f);
        while e.shared().downloads.contains_key(f) && !matches!(e.shared().downloads.get(f), Some(Err(_))) { std::thread::sleep(std::time::Duration::from_millis(50)) }
        println!("download: {} in {:.0}s {:?}", e.has_voice(f), t.elapsed().as_secs_f32(), e.shared().downloads);
    }
    let mut r = OfflineRecognizerConfig::default();
    let m = "models/parakeet";
    r.model_config.transducer.encoder = at(format!("{m}/encoder.int8.onnx"));
    r.model_config.transducer.decoder = at(format!("{m}/decoder.int8.onnx"));
    r.model_config.transducer.joiner = at(format!("{m}/joiner.int8.onnx"));
    r.model_config.tokens = at(format!("{m}/tokens.txt"));
    r.model_config.model_type = Some("nemo_transducer".into());
    r.model_config.num_threads = 4;
    let ears = OfflineRecognizer::create(&r).unwrap();
    let (s, mut hit, mut all) = (Settings::default(), 0, 0);
    for (v, sid) in [("fr_FR-siwis-medium", 0), ("fr_FR-upmc-medium", 0), ("fr_FR-upmc-medium", 1)] {
        let mut c = OfflineTtsConfig::default();
        c.model.vits.model = at(format!("voices/{v}/model.onnx"));
        c.model.vits.tokens = at(format!("voices/{v}/tokens.txt"));
        c.model.vits.data_dir = at("speech".into());
        let Some(t) = OfflineTts::create(&c) else { println!("no {v}"); continue };
        for n in ["ChatGPT", "Chat GPT", "Chat G P T", "Tchat G.P.T.", "Tchatte gé pé té", "Tchat jépété"] {
            let a = t.generate_with_config(&format!("Salut, c'est {n}. J'entends l'appel."), &GenerationConfig { sid, ..Default::default() }, None::<fn(&[f32], f32) -> bool>).unwrap();
            println!("  says {n:?} -> {}", transcribe(&ears, a.sample_rate(), a.samples()));
        }
        for line in ["Tchatte gé pé té, t'en penses quoi ?", "Eh tchatte gé pé té, raconte une blague.", "Demande à tchate gé pé té.", "ChatGPT, tu m'entends ?", "Attends, tchatte gépété, tais-toi deux secondes.", "Claude, t'es là ?"] {
            for speed in [1.0, 1.35] {
                let a = t.generate_with_config(line, &GenerationConfig { sid, speed, ..Default::default() }, None::<fn(&[f32], f32) -> bool>).unwrap();
                let h = transcribe(&ears, a.sample_rate(), a.samples());
                let ok = s.named(&h);
                all += 1; hit += ok as i32;
                println!("{} {h}", if ok { "ok  " } else { "MISS" });
            }
        }
    }
    println!("noticed {hit} of {all}");
}
