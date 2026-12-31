//! For tests/contract/control_check.py: the control bot (src/control/), until what comes in ends. Then its log.
use llmselfbot::{control::Control, db, logs::Logs, paths::Paths};
use std::{io::BufRead, process::ExitCode, sync::Arc};
use tokio::sync::oneshot;

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let paths = Paths::find();
    db::stay_open();
    let logs = Arc::new(Logs::new(&paths.data));
    let (stop, stopped) = oneshot::channel::<()>();
    std::thread::spawn(move || { for _ in std::io::stdin().lock().lines() {} let _ = stop.send(()); });
    let code = match Control::new(paths, logs.clone()) { Some(bot) => bot.run(async { let _ = stopped.await; }).await, None => 0 };
    db::let_go();
    for l in logs.last(5000) { println!("\x1eLOG {l}") }
    ExitCode::from(code.rem_euclid(256) as u8)
}
