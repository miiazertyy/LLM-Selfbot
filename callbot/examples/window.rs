//! Opens the real window off-screen, clicks through it and saves pictures. Args: app folder, picture folder.
mod help;
use callbot::{engine::{Engine, Kind, State, Trial}, screen::{Found, Picture}, settings::Settings, ui};
use eframe::egui::{self, Event, Pos2};
use std::{path::PathBuf, sync::{Arc, atomic::AtomicBool}, time::{Duration, Instant}};

#[derive(Clone)]
enum Do { Click(&'static str), Hover(&'static str), Size(f32, f32), Type(&'static str), Key(egui::Key), Wait(u64), Scroll(f32), Until(fn(&Engine) -> bool), Call(fn(&Arc<Engine>)), Shot(&'static str), Check(&'static str, fn(&Engine) -> bool) }
struct Drive { app: ui::App, e: Arc<Engine>, dir: PathBuf, steps: Vec<Do>, at: usize, since: Instant, up: Option<Pos2>, asked: bool, frames: u32, t0: Instant }

impl eframe::App for Drive {
    fn ui(&mut self, ui: &mut egui::Ui, f: &mut eframe::Frame) { self.frames += 1; self.app.ui(ui, f) }
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        ctx.request_repaint_after(Duration::from_millis(15));
        raw.focused = true;
        raw.events.retain(|e| !matches!(e, Event::PointerGone | Event::PointerMoved(_) | Event::WindowFocused(false)));
        if let Some(p) = self.up.take() { raw.events.push(Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }); return }
        let waited = self.since.elapsed();
        if waited < Duration::from_millis(60) { return }
        let Some(step) = self.steps.get(self.at).cloned() else { println!("frames drawn: {} in {:.0}s", self.frames, self.t0.elapsed().as_secs_f32()); ctx.send_viewport_cmd(egui::ViewportCommand::Close); return };
        match step {
            Do::Click(n) => { let Some(p) = ui::find_spot(ctx, n).map(|r| r.center()) else { help::check(false, "no button called", n); self.at += 1; return }; raw.events.push(Event::PointerMoved(p)); raw.events.push(Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }); self.up = Some(p) }
            Do::Hover(n) => if let Some(r) = ui::find_spot(ctx, n) { raw.events.push(Event::PointerMoved(r.center())) },
            Do::Type(t) => raw.events.push(Event::Text(t.into())),
            Do::Key(k) => for pressed in [true, false] { raw.events.push(Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Default::default() }) },
            Do::Scroll(y) => { raw.events.push(Event::PointerMoved(ctx.content_rect().center())); raw.events.push(Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, y), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() }) },
            Do::Wait(ms) => if waited < Duration::from_millis(ms) { return },
            Do::Until(f) => if !f(&self.e) { if waited > Duration::from_secs(45) { help::check(false, "never happened: step", self.at); } else { return } },
            Do::Call(f) => f(&self.e),
            Do::Size(w, h) => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h))),
            Do::Check(what, f) => { help::check(f(&self.e), what, ""); },
            Do::Shot(n) => {
                let file = self.dir.join(format!("{n}.png"));
                if !self.asked {
                    self.asked = true;
                    let _ = std::fs::remove_file(&file);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
                        let icon = egui::IconData { width: image.width() as u32, height: image.height() as u32, rgba: image.as_raw().to_vec() };
                        std::fs::write(file, eframe::icon_data::IconDataExt::to_png_bytes(&icon).unwrap()).unwrap();
                    })));
                    return
                }
                if !file.exists() { if waited < Duration::from_secs(25) { return } help::check(false, "no picture", n); }
                self.asked = false;
            }
        }
        self.at += 1;
        self.since = Instant::now();
    }
}

fn main() {
    let a: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let ((_, file), (ears, mouth)) = (help::folders("window"), help::devices());
    std::fs::create_dir_all(&a[1]).unwrap();
    Settings { ears, mouth, autostart: false, greet: true, look: true, open_streams: false, discord: "DiscordPTB".into(), ..Default::default() }.save(&file).unwrap();
    let e = Engine::new(&a[0], file).unwrap();
    // Stands in for someone's stream, so the pictures never show anyone's real screen.
    fn fake(e: &Arc<Engine>) {
        let (w, h) = (640, 360);
        let rgba = (0..w * h).flat_map(|i| { let (x, y) = (i % w, i / w); let g = y > 250; let box_ = (x as i32 - 300).abs() < 40 && (170..250).contains(&y); if box_ { [240, 140, 70, 255] } else if g { [70, 130, 80, 255] } else { [110, 170, (200 + y / 8) as u8, 255] } }).collect();
        let mut s = e.shared();
        s.screen = Found { open: true, in_call: true, streams: vec![callbot::screen::Stream::demo("lucas", true)], ..Default::default() };
        s.preview = Some(Arc::new(Picture { who: "lucas".into(), jpeg: vec![], width: w, height: h, rgba }));
    }
    let steps = vec![
        Do::Call(|e| { let mut p = e.people(); let v = |n: usize| { let mut x = vec![0.05f32; 192]; x[n] = 1.0; callbot::people::unit(&mut x); x }; for (n, who) in ["lucas", "sam", "max_01"].iter().enumerate() { for _ in 0..3 { p.hear(Some((who, true)), Some(&v(n)), 3.0); } } p.hear(None, Some(&v(9)), 3.0); p.hear(None, Some(&v(9)), 3.0); }),
        Do::Until(|e| e.shared().models.is_some()), Do::Wait(400), Do::Shot("1-off"),
        Do::Click("power"), Do::Until(|e| e.shared().state == State::On), Do::Check("Turn on", |e| e.shared().state == State::On),
        Do::Until(|e| { let s = e.shared(); s.events.iter().any(|x| matches!(x.kind, Kind::Said { .. })) && !s.talking && s.saying.is_empty() }), // it says hi first
        Do::Call(|e| e.heard(Some("lucas".into()), "Bon, on fait une partie ou pas ? Lucas il est encore en retard.".into())),
        Do::Call(|e| e.heard(Some("sam".into()), "ChatGPT, t'es là ? Raconte une blague sur les gens en retard.".into())),
        Do::Until(|e| e.shared().events.iter().filter(|x| matches!(x.kind, Kind::Said { .. })).count() >= 2), Do::Until(|e| e.shared().talking), Do::Wait(1300), Do::Call(fake), Do::Shot("2-talking"),
        Do::Click("Shut up"), Do::Wait(400), Do::Check("Shut up", |e| !e.shared().talking),
        Do::Click("mute"), Do::Wait(200), Do::Check("Mute", |e| e.shared().muted), Do::Hover("mute"), Do::Wait(900), Do::Shot("3-muted"),
        Do::Click("mute"), Do::Wait(200), Do::Check("Unmute", |e| !e.shared().muted),
        Do::Click("composer"), Do::Type("<b>Salut</b> tout le monde"), Do::Key(egui::Key::Enter), Do::Wait(500), Do::Check("typing and Enter makes it talk, without the tags", |e| e.shared().events.iter().any(|x| x.text == "Salut tout le monde")),
        Do::Click("If called"), Do::Wait(200), Do::Check("How much it talks", |e| e.settings().chatty == callbot::settings::Chatty::Named), Do::Click("Normal"),
        Do::Click("composer"), Do::Type("/"), Do::Wait(300), Do::Shot("3c-commands"),
        Do::Type("voi"), Do::Wait(100), Do::Key(egui::Key::Tab), Do::Wait(100), Do::Type("vic"), Do::Wait(100), Do::Key(egui::Key::Enter), Do::Wait(300), Do::Check("/voi, Tab, vic, Enter: picks Victor", |e| e.settings().voice == "super#9"),
        Do::Type("/volume 37"), Do::Key(egui::Key::Enter), Do::Wait(200), Do::Check("/volume 37", |e| e.settings().volume == 37),
        Do::Type("/mu"), Do::Key(egui::Key::Enter), Do::Wait(200), Do::Check("/mu, Enter: mutes", |e| e.shared().muted), Do::Type("/unmute"), Do::Key(egui::Key::Enter), Do::Wait(200), Do::Check("/unmute", |e| !e.shared().muted),
        Do::Type("/"), Do::Wait(60), Do::Key(egui::Key::ArrowDown), Do::Wait(60), Do::Key(egui::Key::ArrowDown), Do::Wait(60), Do::Key(egui::Key::Enter), Do::Wait(100), Do::Type("tu fais quoi ?"), Do::Key(egui::Key::Enter), Do::Wait(200), Do::Check("arrows pick /ask, then it asks", |e| e.shared().events.iter().any(|x| x.kind == Kind::Asked && x.text == "tu fais quoi ?")),
        Do::Type("/call lucas = Lulu"), Do::Key(egui::Key::Enter), Do::Wait(200), Do::Check("/call lucas = Lulu", |e| e.people().list.iter().any(|p| p.discord == "lucas" && p.name() == "Lulu")),
        Do::Type("/effort hi"), Do::Key(egui::Key::Enter), Do::Wait(200), Do::Check("/effort hi picks high", |e| { let s = e.settings(); s.effort_of(&s.model) == "high" }), Do::Type("/effort auto"), Do::Key(egui::Key::Enter), Do::Wait(200),
        Do::Type("/nope"), Do::Key(egui::Key::Enter), Do::Wait(200), Do::Check("unknown command says so", |e| e.shared().events.back().is_some_and(|x| x.text.contains("There's no /nope"))),
        Do::Type("/model lun"), Do::Wait(300), Do::Shot("3d-model-command"), Do::Wait(100), Do::Type("zzzz"), Do::Key(egui::Key::Enter), Do::Wait(200), Do::Check("/model with nothing like it", |e| e.shared().events.back().is_some_and(|x| x.text.contains("No model like"))),
        Do::Call(|e| e.hush()), Do::Wait(200),
        Do::Click("People"), Do::Wait(300), Do::Click("nick max_01"), Do::Type("Max"), Do::Wait(300), Do::Check("Rename someone", |e| e.people().list.iter().any(|p| p.discord == "max_01" && p.name() == "Max")), Do::Shot("3b-people"),
        Do::Call(|e| e.say("Je commence une phrase vraiment très longue pour que quelqu'un ait le temps de me dire d'arrêter de parler.")), Do::Until(|e| e.shared().talking), Do::Call(|e| e.heard(Some("sam".into()), "Ta gueule !".into())), Do::Wait(150), Do::Check("told to shut up: stops at once", |e| !e.shared().talking && e.shared().saying.is_empty()),
        Do::Click("Model"), Do::Wait(400), Do::Shot("4-model"),
        Do::Click("reload"), Do::Wait(150), Do::Check("Reload starts and keeps the list", |e| { let s = e.shared(); s.reloading && matches!(&s.models, Some(Ok(l)) if !l.is_empty()) }), Do::Until(|e| !e.shared().reloading), Do::Check("Reload finishes", |e| { let s = e.shared(); println!("     {}", s.reloaded); s.reloaded.contains("models") && !s.reloaded.starts_with("Couldn't") }), Do::Wait(200), Do::Shot("4c-reloaded"),
        Do::Click("Low"), Do::Wait(300), Do::Check("Effort: Low", |e| { let s = e.settings(); s.effort_of(&s.model) == "low" }),
        Do::Click("Auto"), Do::Wait(300), Do::Check("Effort: Auto", |e| { let s = e.settings(); s.effort_of(&s.model).is_empty() }),
        Do::Click("Can see screens"), Do::Wait(300), Do::Shot("4b-seers"), Do::Click("Can see screens"),
        Do::Click("Personality"), Do::Wait(300), Do::Shot("5-personality"),
        Do::Call(|e| e.update(|s| s.persona = "You talk like a pirate.".into())), Do::Wait(300), Do::Click("act name"), Do::Wait(100), Do::Type("Pirate"), Do::Wait(200), Do::Shot("5b-keep-it"), Do::Click("keep act"), Do::Wait(300), Do::Check("Keep a personality", |e| e.settings().acts.iter().any(|a| a.name == "Pirate")),
        Do::Click("Chill"), Do::Wait(300), Do::Click("Pirate"), Do::Wait(300), Do::Check("Pick your own again", |e| e.settings().persona == "You talk like a pirate."),
        Do::Scroll(-2000.0), Do::Wait(900), Do::Click("Add a word"), Do::Wait(300), Do::Scroll(-2000.0), Do::Wait(900), Do::Click("word 0 GPT"), Do::Wait(100), Do::Type("banane"), Do::Click("word 0 gé pé té"), Do::Wait(100), Do::Type("tomate"), Do::Wait(1500), Do::Check("Add a word", |e| e.settings().words == [("banane".to_string(), "tomate".to_string())]), Do::Shot("5c-words"),
        Do::Click("Remove"), Do::Wait(300), Do::Check("Remove a word", |e| e.settings().words.is_empty()),
        Do::Click("Voice"), Do::Wait(300), Do::Shot("6-voice"), Do::Click("super#3"), Do::Wait(300), Do::Check("Pick a voice", |e| e.settings().voice == "super#3"), Do::Click("play super#1"), Do::Wait(300),
        Do::Click("Robot"), Do::Wait(1500), Do::Check("Pick an effect", |e| e.settings().tune_of("super#3").fx == callbot::acting::Fx::Robot), Do::Click("Back to its own sound"), Do::Wait(300), Do::Check("Back to its own sound", |e| e.settings().tune.is_empty()),
        Do::Click("mix"), Do::Wait(400), Do::Check("Mix two voices", |e| { let s = e.settings(); s.voices.len() == 1 && s.voice == s.voices[0].id && s.voices[0].name == "Zoé + Jade" }), Do::Click("mix share"), Do::Wait(1500), Do::Click("play it"), Do::Wait(300), Do::Shot("6b-mix"),
        Do::Call(|e| e.shared().brought = Some(Err("That file isn't one the app can read".into()))), Do::Wait(300), Do::Shot("6c-told"),
        Do::Click("Remove it"), Do::Wait(300), Do::Check("Remove a voice", |e| { let s = e.settings(); s.voices.is_empty() && s.voice == "super#1" }),
        Do::Click("Screen"), Do::Wait(300), Do::Call(fake), Do::Shot("7-screen"),
        Do::Click("Comment on the stream when nobody's talking"), Do::Wait(300), Do::Check("Comment on the stream", |e| e.settings().react),
        Do::Click("Setup"), Do::Wait(300), Do::Shot("8-setup"), Do::Scroll(-4000.0), Do::Wait(900), Do::Shot("8c-setup-end"), Do::Click("About"), Do::Wait(300), Do::Shot("8b-about"),
        Do::Size(960.0, 640.0), Do::Wait(500), Do::Click("Call"), Do::Wait(300), Do::Call(fake), Do::Shot("9-small-call"),
        Do::Call(|e| e.try_model("openai/nope".into())), Do::Until(|e| !e.shared().trials.values().any(|t| matches!(t, Trial::Trying(_)))), Do::Click("Model"), Do::Wait(300), Do::Shot("10-small-model"),
        Do::Click("Voice"), Do::Wait(300), Do::Shot("11-small-voice"),
        Do::Click("power"), Do::Wait(500), Do::Check("Turn off", |e| e.shared().state == State::Off),
    ];
    let view = egui::ViewportBuilder::default().with_inner_size([1200.0, 780.0]).with_position([-4000.0, 200.0]).with_active(false).with_taskbar(false);
    let o = eframe::NativeOptions { viewport: view, persist_window: false, ..Default::default() };
    let dir = a[1].clone();
    eframe::run_native("callbot test", o, Box::new(move |cc| Ok(Box::new(Drive { app: ui::App::new(cc, e.clone(), Arc::new(AtomicBool::new(true))), e, dir, steps, at: 0, since: Instant::now(), up: None, asked: false, frames: 0, t0: Instant::now() })))).unwrap();
    help::done()
}
