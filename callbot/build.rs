use std::{env, fs, path::{Path, PathBuf}};

/// Lists every pronunciation file so they end up inside the .exe.
fn walk(dir: &Path, root: &Path, out: &mut String) {
    let mut all: Vec<PathBuf> = fs::read_dir(dir).expect("speech folder").map(|e| e.expect("file").path()).collect();
    all.sort();
    for p in all {
        if p.is_dir() { walk(&p, root, out) } else {
            let rel = p.strip_prefix(root).expect("inside").to_string_lossy().replace('\\', "/");
            out.push_str(&format!("({rel:?}, include_bytes!({:?}) as &[u8]),\n", p.to_string_lossy()));
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=speech");
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("dir")).join("speech");
    let mut out = String::from("pub const SPEECH: &[(&str, &[u8])] = &[\n");
    walk(&root, &root, &mut out);
    out.push_str("];\n");
    fs::write(PathBuf::from(env::var("OUT_DIR").expect("out")).join("speech.rs"), out).expect("write");
    println!("cargo:rerun-if-changed=icon.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("icon.ico").set("ProductName", "Call Bot").set("FileDescription", "Call Bot");
    r.compile().expect("icon");
}
