//! Puts the built interface (webui/dist) in the program, already compressed: a request is then only a copy of bytes.
use std::{env, fs, io::Write, path::{Path, PathBuf}};

fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(list) = fs::read_dir(dir) else { return };
    for e in list.flatten() {
        if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
    }
}

const INTER: &str = "../resources/fonts/Inter-Variable.ttf";

fn main() {
    let dist = Path::new("../webui/dist");
    println!("cargo:rerun-if-changed={}", dist.display());
    println!("cargo:rerun-if-changed=../resources/example.env");
    println!("cargo:rerun-if-changed={INTER}");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut files = Vec::new();
    walk(dist, &mut files);
    files.sort();
    if files.is_empty() { println!("cargo:warning=webui/dist is not there: run npm run build in webui first. This build has no interface.") }
    // Each file on a thread: the best compression is slow, and a release has to have it.
    let quality = if env::var("PROFILE").as_deref() == Ok("release") { 11 } else { 5 };
    let done: Vec<(String, usize, bool)> = std::thread::scope(|s| {
        // The letters that are written on a picture (src/touches.rs).
        s.spawn(|| {
            let mut small = Vec::new();
            brotli::CompressorWriter::new(&mut small, 1 << 16, quality, 22).write_all(&fs::read(INTER).unwrap()).unwrap();
            fs::write(out.join("inter"), small).unwrap();
        });
        let jobs: Vec<_> = files.iter().enumerate().map(|(i, f)| {
            let (f, out) = (f.clone(), out.join(format!("ui{i}")));
            s.spawn(move || {
                let raw = fs::read(&f).unwrap();
                let mut small = Vec::new();
                brotli::CompressorWriter::new(&mut small, 1 << 16, quality, 22).write_all(&raw).unwrap();
                // Pictures and fonts are compressed already.
                let packed = small.len() < raw.len() * 9 / 10;
                fs::write(out, if packed { &small } else { &raw }).unwrap();
                (f.strip_prefix(dist).unwrap().to_string_lossy().replace('\\', "/"), raw.len(), packed)
            })
        }).collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    let mut rs = String::from("pub static FILES: &[File] = &[\n");
    for (i, (name, len, packed)) in done.iter().enumerate() {
        rs += &format!("    File {{ name: {name:?}, mime: {:?}, len: {len}, packed: {packed}, bytes: include_bytes!(concat!(env!(\"OUT_DIR\"), \"/ui{i}\")) }},\n", mime(name));
    }
    fs::write(out.join("ui.rs"), rs + "];\n").unwrap();
}
