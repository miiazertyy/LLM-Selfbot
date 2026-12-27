//! How well can voices be told apart? Args: model file, folder of 16 kHz clips named <person>_<n>.wav
use sherpa_onnx::*;
use std::{collections::BTreeMap, path::PathBuf, time::Instant};
fn dot(a: &[f32], b: &[f32]) -> f32 { a.iter().zip(b).map(|(x, y)| x * y).sum() }
fn unit(mut v: Vec<f32>) -> Vec<f32> { let n = dot(&v, &v).sqrt().max(1e-9); v.iter_mut().for_each(|x| *x /= n); v }
fn main() {
    let a: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let x = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig { model: Some(a[0].to_string_lossy().into()), num_threads: 2, ..Default::default() }).expect("model");
    let mut clips: BTreeMap<String, Vec<Vec<f32>>> = BTreeMap::new();
    for f in std::fs::read_dir(&a[1]).unwrap().flatten() {
        let w = Wave::read(&f.path().to_string_lossy()).expect("wav");
        let s: Vec<f32> = w.samples().iter().copied().skip_while(|v| v.abs() < 0.02).collect();
        clips.entry(f.file_name().to_string_lossy().split('_').next().unwrap().into()).or_default().push(s);
    }
    let embed = |s: &[f32]| { let st = x.create_stream().unwrap(); st.accept_waveform(16000, s); st.input_finished(); unit(x.compute(&st).unwrap()) };
    println!("{}  size {}", a[0].file_name().unwrap().to_string_lossy(), x.dim());
    let cut = |s: &Vec<f32>, secs: f32| s[..s.len().min((secs * 16000.0) as usize)].to_vec();
    // what the app keeps per person: the average of 3 phrases of ~3 s
    let known: BTreeMap<&String, Vec<f32>> = clips.iter().map(|(k, l)| { let mut m = vec![0.0; x.dim() as usize]; for s in &l[..3] { for (a, b) in m.iter_mut().zip(embed(&cut(s, 3.0))) { *a += b } } (k, unit(m)) }).collect();
    for secs in [0.7, 1.0, 1.5, 2.5, 4.0] {
        let (mut same, mut other, mut right, mut n, mut ms) = (vec![], vec![], 0, 0, 0.0);
        for (k, l) in &clips { for s in &l[3..] {
            let t = Instant::now();
            let e = embed(&cut(s, secs));
            ms += t.elapsed().as_secs_f32() * 1000.0;
            let mut best = (-1.0, k);
            for (p, m) in &known { let d = dot(&e, m); if *p == k { same.push(d) } else { other.push(d) } if d > best.0 { best = (d, *p) } }
            n += 1; right += (best.1 == k) as usize;
        } }
        same.sort_by(f32::total_cmp); other.sort_by(f32::total_cmp);
        let (eer, at) = (0..100).map(|i| i as f32 / 100.0).map(|t| { let miss = same.iter().filter(|v| **v < t).count() as f32 / same.len() as f32; let wrong = other.iter().filter(|v| **v >= t).count() as f32 / other.len() as f32; (miss.max(wrong), t) }).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        println!("  {secs}s: right person {right}/{n}, same {:.2} (worst 10% {:.2}), others {:.2} (top 1% {:.2}), errors {:.1}% at {at:.2}, {:.0} ms", same[same.len() / 2], same[same.len() / 10], other[other.len() / 2], other[other.len() * 99 / 100], eer * 100.0, ms / n as f32);
    }
}
