use llmselfbot::{adding::Adding, ai::Ai, chats::{Chats, page::Page}, clock, community::Community, db, from_chats::FromChats, link, local::{Here, machine}, logs::Logs, mcp, online::Online, paths::Paths, practice::Practice, proxy::Backend, web::{App, Own, serve}, workers::{How, Workers}};
use std::{io::Write, net::IpAddr, process::ExitCode, sync::Arc};
use tokio::sync::Notify;

const HELP: &str = "llmselfbot --backend http://127.0.0.1:PORT [--port 8787] [--bind 127.0.0.1] [--with-parent]

The Rust part of LLM-Selfbot, in front of the Python app at --backend. The data folder is the Python app's:
LLMSELFBOT_DATA_DIR, a folder called portable beside the program, or LLMSelfbot in AppData.
--with-parent: started by the app, which it talks to over its input and output (link.rs), and which it never outlives. The
accounts and the log are then its to look after.

llmselfbot --mcp: lets an AI app use the app's tools, over its input and output. The app has to be open.";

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
    // Started by itself, to hear or to speak.
    #[cfg(feature = "voice")]
    if std::env::args().nth(1).as_deref() == Some("--voice") { return llmselfbot::voice::run() }
    // Started by an AI app, which talks to it over its input and output.
    if std::env::args().skip(1).any(|a| a == "--mcp") { return mcp::run() }
    machine::keep_our_pipes();
    let a = match args() { Ok(a) => a, Err(e) => { eprintln!("{e}"); return ExitCode::FAILURE } };
    // What the two halves know each other by, in the environment: a command line is there for every program to read.
    let backend = match Backend::new(&a.backend, std::env::var("LLMSELFBOT_FRONT").ok()) { Ok(b) => b, Err(e) => { eprintln!("{e}"); return ExitCode::FAILURE } };
    // Two threads are plenty: nothing on them ever waits for a disk or computes for long.
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(8).enable_all().build().expect("a runtime");
    let (paths, began, backend) = (Paths::find(), clock::now(), Arc::new(backend));
    rt.block_on(async {
        let over = Arc::new(Notify::new());
        let own = a.with_parent.then(|| {
            db::stay_open();
            let logs = Arc::new(Logs::new(&paths.data));
            // How the app starts itself as one of its accounts: said by the Python half, which is what it starts.
            let argv = std::env::var("LLMSELFBOT_ARGV").ok().and_then(|a| serde_json::from_str(&a).ok()).filter(|a: &Vec<String>| !a.is_empty()).unwrap_or_else(|| vec!["llmselfbot".into()]);
            let how = How { argv, cwd: std::env::current_dir().unwrap_or_default() };
            let chats = Arc::new(Chats::new(logs.clone()));
            let workers = Arc::new(Workers::new(paths.clone(), logs.clone(), chats.clone(), how));
            let local = Arc::new(Here::new(paths.clone(), logs.clone(), backend.clone()));
            link::listen(logs.clone(), workers.clone(), local.clone(), over.clone());
            let ai = Arc::new(Ai::new(paths.clone(), logs.clone()));
            let adding = Arc::new(Adding::new(paths.clone(), logs.clone(), ai.clone()));
            let from_chats = Arc::new(FromChats::new(paths.clone(), ai.clone()));
            let online = Arc::new(Online::new(ai.clone()));
            let _ = workers.online.set(online.clone());
            tokio::spawn(online.clone().free_time(workers.clone()));
            let practice = Arc::new(Practice::new(online.clone()));
            let community = Arc::new(Community::new(paths.clone(), logs.clone()));
            let chats = Arc::new(Page { paths: paths.clone(), chats, workers: workers.clone(), local: local.clone() });
            // Not in the tests, which count what an account is asked.
            if std::env::var_os("LLMSELFBOT_PATIENCE").is_none() { tokio::spawn(chats.clone().warm()); }
            Own { logs, workers, chats, ai, adding, from_chats, asked: Arc::default(), local, online, telegram: Arc::default(), whatsapp: Arc::default(), sign_ins: Arc::default(), health: Default::default(), practice, community, control: Default::default() }
        });
        let ours = own.as_ref().map(|o| (o.workers.clone(), o.online.clone()));
        let app = App { paths, backend, port: a.port, began, own };
        let served = tokio::select! {
            r = serve(app, a.bind, a.port, || { let mut out = std::io::stdout().lock(); let _ = writeln!(out, "ready").and_then(|_| out.flush()); }) => r,
            // Its input closed: who started it is gone. The port is let go of first, then the accounts are.
            _ = over.notified() => Ok(()),
        };
        // Whoever starts next may have a backup to put back.
        db::let_go();
        if let Some((workers, online)) = ours { tokio::join!(workers.stop_all(), online.ends()); }
        match served { Ok(()) => ExitCode::SUCCESS, Err(e) => { eprintln!("{e}"); ExitCode::FAILURE } }
    })
}
