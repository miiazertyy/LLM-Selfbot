//! What it costs: processor and memory, in a quiet call, while people talk, while it answers, and when it's left alone.
//! Processor is a share of the whole PC, like Task Manager shows it. Args: app folder, then "engine" or "window".
mod help;
use callbot::settings::{Chatty, Settings};
use help::*;
use std::{os::windows::io::AsRawHandle, thread::sleep, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::{FILETIME, HANDLE}, System::{ProcessStatus::*, Threading::*}};

fn cpu(p: HANDLE) -> f64 {
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [a, b, k, u] = &mut t;
    unsafe { GetProcessTimes(p, a, b, k, u) };
    [t[2], t[3]].iter().map(|t| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7).sum()
}
/// What it holds for itself, in MB.
fn memory(p: HANDLE) -> f64 {
    let mut m: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    m.cb = size_of_val(&m) as u32;
    unsafe { K32GetProcessMemoryInfo(p, (&raw mut m).cast(), m.cb) };
    m.PrivateUsage as f64 / 1048576.0
}
fn row(p: HANDLE, what: &str, during: impl FnOnce()) -> (f64, f64) {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let (t, c) = (Instant::now(), cpu(p));
    during();
    let (secs, used) = (t.elapsed().as_secs_f64(), cpu(p) - c);
    let (share, mb) = (100.0 * used / secs / cores, memory(p));
    println!("| {what} | {share:.2}% | {used:.2} s in {secs:.0} s | {mb:.0} MB |");
    (share, mb)
}
fn wait(n: u64) { sleep(Duration::from_secs(n)) }

fn main() {
    let (home, file) = folders("cost");
    println!("| | Processor | Processor time | Memory |\n| --- | --- | --- | --- |");
    let me = unsafe { GetCurrentProcess() };
    if std::env::args().nth(2).as_deref() == Some("window") {
        let (ears, mouth) = devices();
        Settings { ears, mouth, autostart: false, look: false, ..Default::default() }.save(&file).unwrap();
        let exe = std::env::current_exe().unwrap().with_file_name("callbot.exe");
        let mut app = std::process::Command::new(exe).arg("--settings").arg(&file).spawn().unwrap();
        let p = app.as_raw_handle() as HANDLE;
        wait(12);
        let (idle, _) = row(p, "Window open, turned off", || wait(20));
        let gone = app.try_wait().unwrap().is_some();
        let _ = app.kill();
        check(!gone, "the window stays open", "");
        check(idle < 0.5, "costs next to nothing when nothing happens", format!("{idle:.2}%"));
        done()
    }
    let e = engine(&home, file, Settings { greet: false, chatty: Chatty::Named, look: false, discord: "DiscordPTB".into(), ..Default::default() });
    let lines: Vec<_> = { let c = Cast::new(&e, &home); [(0, "Salut les gars, vous avez vu le match hier soir ? C'était vraiment incroyable."), (2, "Non j'ai pas pu le voir, j'étais encore au travail jusqu'à dix heures du soir."), (0, "Dommage, ils ont marqué trois buts dans les cinq dernières minutes."), (2, "Ah ouais quand même, je regarderai le résumé demain matin.")].map(|(w, t)| c.make(w, t)).into() };
    let ears = devices().0;
    wait(3);
    let off = row(me, "Turned off", || wait(15));
    turn_on(&e);
    wait(6);
    let quiet = row(me, "On, quiet call", || wait(20));
    let n = heard(&e).len();
    row(me, "On, people talk without a break", || for _ in 0..2 { for (x, rate) in &lines { play(&ears, x, *rate); sleep(ms(500)) } });
    check(heard(&e).len() >= n + 6, "heard them", heard(&e).len() - n);
    row(me, "It answers three times", || for q in ["un", "deux", "trois"] { let n = said(&e).len(); e.ask(q); until(15, || said(&e).len() > n); let_it_talk(&e) });
    e.nap_after.store(3000, std::sync::atomic::Ordering::SeqCst);
    wait(6);
    let nap = row(me, "On, nobody said anything for 5 minutes", || wait(15));
    let n = heard(&e).len();
    let t = Instant::now();
    play(&ears, &lines[0].0, lines[0].1);
    check(until(15, || heard(&e).len() > n), "wakes up when someone talks", format!("{:.1}s, {:?}", t.elapsed().as_secs_f32(), heard(&e).last()));
    e.stop();
    wait(4);
    let after = row(me, "Turned off again", || wait(5));
    check(off.0 < 0.2 && quiet.0 < 0.5 && nap.0 < 0.5, "next to no processor when nothing happens", "");
    check(nap.1 < 350.0 && after.1 < 350.0, "gives its memory back", "");
    done()
}
