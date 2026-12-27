use llmselfbot::{paths::Paths, proxy::Backend, web::{App, serve}};
use std::{io::{Read, Write}, net::IpAddr, process::ExitCode};

const HELP: &str = "llmselfbot --backend http://127.0.0.1:PORT [--port 8787] [--bind 127.0.0.1] [--with-parent]

The Rust part of LLM-Selfbot, in front of the Python app at --backend. The data folder is the Python app's:
LLMSELFBOT_DATA_DIR, a folder called portable beside the program, or LLMSelfbot in AppData.
--with-parent: it says ready once it answers, and ends when its input closes, so it never outlives who started it.";

struct Args { port: u16, bind: IpAddr, backend: String, with_parent: bool }

fn args() -> Result<Args, String> {
    let mut a = Args { port: 8787, bind: [127, 0, 0, 1].into(), backend: String::new(), with_parent: false };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        if k == "--help" { return Err(HELP.into()) }
        if k == "--with-parent" { a.with_parent = true; continue }
        let v = it.next().ok_or_else(|| format!("{k} needs a value"))?;
        match k.as_str() {
            "--port" => a.port = v.parse().map_err(|_| format!("{v} is not a port"))?,
            "--bind" => a.bind = v.replace("localhost", "127.0.0.1").parse().map_err(|_| format!("{v} is not an address"))?,
            "--backend" => a.backend = v,
            _ => return Err(format!("{k} is not an option\n\n{HELP}")),
        }
    }
    if a.backend.is_empty() { return Err(HELP.into()) }
    Ok(a)
}

fn main() -> ExitCode {
    let a = match args() { Ok(a) => a, Err(e) => { eprintln!("{e}"); return ExitCode::FAILURE } };
    // What the two halves know each other by, in the environment: a command line is there for every program to read.
    let backend = match Backend::new(&a.backend, std::env::var("LLMSELFBOT_FRONT").ok()) { Ok(b) => b, Err(e) => { eprintln!("{e}"); return ExitCode::FAILURE } };
    if a.with_parent {
        std::thread::spawn(|| {
            let mut skip = [0; 64];
            while std::io::stdin().read(&mut skip).is_ok_and(|n| n > 0) {}
            std::process::exit(0)
        });
    }
    // Two threads are plenty: nothing on them ever waits for a disk or computes for long.
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(8).enable_all().build().expect("a runtime");
    match rt.block_on(serve(App { paths: Paths::find(), backend }, a.bind, a.port, || { let mut out = std::io::stdout(); let _ = writeln!(out, "ready").and_then(|_| out.flush()); })) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("{e}"); ExitCode::FAILURE }
    }
}
