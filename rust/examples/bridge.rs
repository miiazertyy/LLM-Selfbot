//! For tests/contract/bridge_check.py: one account of a platform (src/bridge/), whose chat events are lines out, and at the end
//! the log. A line in: somebody left it a command. The end of what comes in: it is stopped. `link`: a WhatsApp account is linked first,
//! with the made-up WhatsApp of whatsapp_there.rs, whose phone reads the codes said here.
use llmselfbot::{accounts, ai::Ai, bridge::{Bridge, ours}, chats::Chats, db, ipc, logs::Logs, online::Online, paths::Paths, whatsapp::link::Linking, workers::{How, Workers}};
use serde_json::json;
use std::{io::BufRead, process::ExitCode, sync::Arc, time::Duration};
use tokio::{sync::oneshot, time::sleep};

async fn link(p: Paths) -> ExitCode {
    let (logs, me) = (Arc::new(Logs::new(&p.data)), Arc::new(Linking::default()));
    let w = Arc::new(Workers::new(p.clone(), logs.clone(), Arc::new(Chats::new(logs)), How { argv: vec![], cwd: p.data.clone() }));
    let mut said = String::new();
    let _ = me.start(&p, &w, &json!({ "way": "qr" })).await;
    loop {
        let Ok(now) = me.how(&p) else { return ExitCode::FAILURE };
        if let Some(qr) = now.0["qr"].as_str().filter(|q| !q.is_empty() && *q != said) { said = qr.into(); println!("{qr}") }
        match now.0["state"].as_str() { Some("linked") => return ExitCode::SUCCESS, Some("failed") => { eprintln!("{}", now.0["reason"]); return ExitCode::FAILURE } _ => sleep(Duration::from_millis(20)).await }
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "link" { return link(Paths::find()).await }
    let (kind, n, rolls) = (ours(&args[1]).expect("one of ours"), args[2].parse().unwrap(), serde_json::from_str(&args[3]).unwrap());
    let paths = Paths::find();
    db::stay_open();
    let logs = Arc::new(Logs::new(&paths.data));
    let online = Arc::new(Online::new(Arc::new(Ai::new(paths, logs.clone()))));
    let b = Bridge::new(kind, n, online, logs.clone(), Box::new(|v| println!("\x1eCHAT {v}")));
    b.lucky(rolls);
    let (stop, stopped) = oneshot::channel::<()>();
    let target = accounts::platform(kind.id).unwrap().target(n);
    std::thread::spawn(move || { for _ in std::io::stdin().lock().lines() { ipc::look(&target) } let _ = stop.send(()); });
    let code = b.run(async { let _ = stopped.await; }).await;
    db::let_go();
    for l in logs.last(5000) { println!("\x1eLOG {l}") }
    ExitCode::from(code.rem_euclid(256) as u8)
}
