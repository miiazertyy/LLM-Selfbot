//! For tests/contract/bridge_check.py: one account of a platform (src/bridge/), whose chat events are lines out, and at the end
//! the log. A line in: somebody left it a command. The end of what comes in: it is stopped.
use llmselfbot::{accounts, ai::Ai, bridge::{Bridge, ours}, db, ipc, logs::Logs, online::Online, paths::Paths};
use std::{io::BufRead, process::ExitCode, sync::Arc};
use tokio::sync::oneshot;

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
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
