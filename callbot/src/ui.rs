//! The window: a face that shows what the bot is up to, a menu, and one page per thing you can change.
//! Blue is always the people in the call, orange is always the bot.
use crate::{acting::FX, audio, brain::Model, calls::Answer, commands::{self, Around}, credits::{self, CREDITS}, engine::{Engine, Event, Fix, Kind, State, Tab, Trial}, own::{self, Act, Made, Own}, people::{self, Person}, screen::Picture, settings::{Chatty, DISCORDS, SUPER, Settings, Tune, VOICES, Voice}};
use eframe::egui::{self, Align, Align2, Button, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Frame, Id, Label, Layout, Margin, Painter, Panel, Pos2, Rect, Response, RichText, ScrollArea, Sense, Slider, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2};
use std::{collections::VecDeque, path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};

const fn c(h: u32) -> Color32 { Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8) }
const BG: Color32 = c(0x18121c);
const RAIL: Color32 = c(0x211927);
const CARD: Color32 = c(0x241c2b);
const RAISE: Color32 = c(0x33283d);
const LINE: Color32 = c(0x443750);
const INK: Color32 = c(0xf6eee9);
const DIM: Color32 = c(0xbbadbe);
const BOT: Color32 = c(0xffa566);
const BOT_BUBBLE: Color32 = c(0x57371f);
const CALL: Color32 = c(0xa3d4e6);
const CALL_BUBBLE: Color32 = c(0x2b3a47);
const LIVE: Color32 = c(0x84dca6);
const BAD: Color32 = c(0xff9186);

// Segoe Fluent Icons, part of Windows
const CHAT: &str = "\u{e8bd}";
const BRAIN: &str = "\u{ea80}";
const SMILE: &str = "\u{e76e}";
const MIC: &str = "\u{e720}";
const PEOPLE: &str = "\u{e716}";
const TV: &str = "\u{e7f4}";
const GEAR: &str = "\u{e713}";
const EYE: &str = "\u{e7b3}";
const SOUND: &str = "\u{e767}";
const PLAY: &str = "\u{e768}";
const CHECK: &str = "\u{e73e}";
const INFO: &str = "\u{e946}";

fn head(size: f32) -> FontId { FontId::new(size, FontFamily::Name("head".into())) }
fn icon(size: f32) -> FontId { FontId::new(size, FontFamily::Name("icon".into())) }
fn body(size: f32) -> FontId { FontId::proportional(size) }
fn txt(t: impl Into<String>, f: FontId, col: Color32) -> RichText { RichText::new(t).font(f).color(col) }

pub fn setup(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    let mut add = |key: &str, files: &[&str], weight: Option<f32>, family: FontFamily| {
        let fallback = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        let bytes = files.iter().find_map(|n| std::fs::read(format!("C:/Windows/Fonts/{n}")).ok());
        let list = f.families.entry(family.clone()).or_default();
        if let Some(b) = bytes {
            let mut d = egui::FontData::from_owned(b);
            if let Some(w) = weight { d.tweak.coords.push(b"wght", w); d.tweak.y_offset_factor = 0.1 } // sits level with the body text
            f.font_data.insert(key.into(), Arc::new(d));
            list.insert(0, key.into());
        }
        if family != FontFamily::Proportional { list.extend(fallback) }
    };
    add("segoe", &["segoeui.ttf"], None, FontFamily::Proportional);
    add("bahn", &["bahnschrift.ttf", "segoeuib.ttf"], Some(600.0), FontFamily::Name("head".into()));
    add("icons", &["SegoeIcons.ttf", "segmdl2.ttf"], None, FontFamily::Name("icon".into()));
    ctx.set_fonts(f);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        for (k, v) in s.text_styles.iter_mut() { *v = if *k == egui::TextStyle::Small { body(12.5) } else { body(14.5) } }
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(13.0, 7.0);
        s.spacing.interact_size.y = 34.0;
        s.spacing.icon_width = 18.0;
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        (v.panel_fill, v.window_fill, v.extreme_bg_color, v.weak_text_color) = (BG, RAISE, BG, Some(DIM));
        (v.selection.bg_fill, v.selection.stroke, v.window_stroke) = (c(0x7a4a2a), Stroke::new(1.0, INK), Stroke::new(1.0, LINE));
        v.slider_trailing_fill = true;
        for (w, bg, edge, fg) in [(&mut v.widgets.noninteractive, CARD, LINE, INK), (&mut v.widgets.inactive, RAISE, LINE, INK), (&mut v.widgets.hovered, RAISE, DIM, INK), (&mut v.widgets.active, LINE, INK, INK), (&mut v.widgets.open, RAISE, DIM, INK)] {
            (w.bg_fill, w.weak_bg_fill, w.bg_stroke, w.fg_stroke, w.corner_radius, w.expansion) = (bg, bg, Stroke::new(1.0, edge), Stroke::new(1.0, fg), CornerRadius::same(9), 0.0);
        }
    });
}

// ---------- small pieces ----------
/// Remembers where a button is, so the tests can press it by name.
fn spot(ui: &Ui, r: Response, name: &str) -> Response { ui.ctx().data_mut(|d| d.insert_temp(Id::unique(("spot", name)), r.rect)); r }
pub fn find_spot(ctx: &egui::Context, name: &str) -> Option<Rect> { ctx.data(|d| d.get_temp(Id::unique(("spot", name)))) }

fn link(ui: &mut Ui, t: &str) -> Response {
    let r = ui.add(Label::new(txt(t, body(13.0), DIM).underline()).sense(Sense::click()).selectable(false)).on_hover_cursor(CursorIcon::PointingHand);
    spot(ui, r, t)
}
fn web(ui: &mut Ui, t: &str, url: &str) {
    if !link(ui, t).clicked() { return }
    let wide: Vec<u16> = url.encode_utf16().chain([0]).collect();
    unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), wide.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
}
fn btn(t: &str) -> Button<'static> { Button::new(txt(t, head(14.0), INK)) }
fn press(ui: &mut Ui, b: Button<'static>, name: &str, enabled: bool) -> Response { let r = ui.add_enabled(enabled, b); spot(ui, r, name) }
fn help(ui: &mut Ui, t: &str) { ui.label(txt(t, body(13.0), DIM)); }
fn label(ui: &mut Ui, t: &str) { ui.label(txt(t, head(14.0), INK)); }
fn title(ui: &mut Ui, t: &str, about: &str) {
    ui.label(txt(t, head(26.0), INK));
    if !about.is_empty() { ui.label(txt(about, body(14.0), DIM)); }
    ui.add_space(10.0);
}
fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new().fill(CARD).corner_radius(12).inner_margin(16).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}
fn tick(ui: &mut Ui, v: &mut bool, t: &str) -> Response {
    let r = ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets.inactive;
        (w.bg_fill, w.bg_stroke) = (BG, Stroke::new(1.0, DIM));
        ui.checkbox(v, txt(t, body(14.5), INK))
    }).inner;
    spot(ui, r, t)
}
/// French spacing: keeps « », ? and ! on the same line as their word.
fn tidy(t: &str) -> String { t.replace("« ", "«\u{a0}").replace(" »", "\u{a0}»").replace(" ?", "\u{a0}?").replace(" !", "\u{a0}!").replace(" :", "\u{a0}:") }

/// A row of choices. Returns the one you clicked.
fn choice<T: PartialEq + Copy>(ui: &mut Ui, now: T, wide: bool, options: &[(T, &str)]) -> Option<T> {
    let mut hit = None;
    Frame::new().fill(BG).corner_radius(10).inner_margin(3).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding.x = if wide { 2.0 } else { 13.0 };
        ui.horizontal(|ui| {
            let w = if wide { (ui.available_width() - 2.0 * (options.len() - 1) as f32) / options.len() as f32 } else { 0.0 };
            for (v, name) in options {
                let on = *v == now;
                let b = Button::new(txt(*name, head(13.5), if on { BG } else { DIM })).fill(if on { INK } else { BG }).stroke(Stroke::NONE).corner_radius(7).min_size(vec2(w, 30.0)).selected(on);
                if press(ui, b, name, true).clicked() { hit = Some(*v) }
            }
        });
    });
    hit
}

fn chip(ui: &mut Ui, t: &str, on: bool) -> bool {
    let b = Button::new(txt(t, body(13.5), if on { BG } else { INK })).fill(if on { INK } else { RAISE }).corner_radius(16).min_size(vec2(0.0, 31.0)).selected(on);
    press(ui, b, t, true).clicked()
}

fn slider<N: egui::emath::Numeric>(ui: &mut Ui, v: &mut N, range: std::ops::RangeInclusive<N>, width: f32) -> Response {
    ui.scope(|ui| {
        let vis = ui.visuals_mut();
        vis.selection.bg_fill = BOT;
        vis.widgets.inactive.bg_fill = LINE;
        for w in [&mut vis.widgets.inactive, &mut vis.widgets.hovered, &mut vis.widgets.active] { w.fg_stroke = Stroke::new(1.0, BOT) }
        ui.spacing_mut().interact_size.y = 20.0;
        ui.spacing_mut().slider_width = width;
        ui.add(Slider::new(v, range).show_value(false))
    }).inner
}

fn brand(p: &str) -> &str { match p { "openai" => "OpenAI", "deepseek" => "DeepSeek", "groq" => "Groq", "nvidia" => "NVIDIA", "opencode" => "OpenCode", "claude-agent" => "Claude", "anthropic" => "Anthropic", "refuseless" => "Refuseless", p => p } }
/// Everyone keeps their own colour. All cool ones, so nobody looks like the bot.
fn person_colour(list: &[Person], who: &str) -> Color32 {
    const C: [Color32; 6] = [c(0xa3d4e6), c(0xc8b8f7), c(0x9fe0c8), c(0xf2aed2), c(0xd5dc93), c(0x92b7f7)];
    list.iter().position(|p| p.name() == who).map_or(DIM, |i| C[i % C.len()])
}
fn effort_name(e: &str) -> String { match e { "" => "Auto".into(), "xhigh" => "Very high".into(), e => e[..1].to_uppercase() + &e[1..] } }

/// The bot's face. Eyes shut when it's off, looking up when it thinks, mouth moving with its real voice.
struct Face { on: bool, thinking: bool, talking: bool, muted: bool, bad: bool, call: f32, bot: f32, time: f32 }
fn face(p: &Painter, m: Pos2, r: f32, f: &Face) {
    let ring = if f.bad || f.muted { BAD } else if f.talking || f.thinking { BOT } else if f.call > 0.004 { CALL } else if f.on { LIVE } else { LINE };
    let loud = (f.call.max(f.bot).sqrt() * 2.0).min(1.0);
    if f.on && loud > 0.05 { p.circle_filled(m, r + 3.0 + loud * 9.0, ring.gamma_multiply(0.18)); }
    p.circle(m, r, RAISE, Stroke::new(2.5, ring));
    let ink = if f.on { INK } else { DIM };
    let look = if f.thinking { vec2((f.time * 2.2).sin() * 5.0, -7.0) } else { vec2(0.0, 0.0) };
    for side in [-1.0, 1.0] {
        let e = m + vec2(side * r * 0.36, -r * 0.14) + look;
        if f.on { p.rect_filled(Rect::from_center_size(e, vec2(r * 0.17, r * 0.4)), r * 0.09, ink); }
        else { p.line_segment([e + vec2(-r * 0.13, r * 0.08), e + vec2(r * 0.13, r * 0.08)], Stroke::new(3.0, ink)); }
    }
    let mouth = m + vec2(0.0, r * 0.42);
    if f.talking {
        let open = 3.0 + (f.bot.sqrt() * 2.2).min(1.0) * r * 0.3;
        p.rect_filled(Rect::from_center_size(mouth, vec2(r * 0.46, open)), open.min(r * 0.2) / 2.0, BOT);
    } else if f.on && !f.muted && !f.thinking {
        let pts = (0..=10).map(|i| { let t = i as f32 / 5.0 - 1.0; mouth + vec2(t * r * 0.22, (1.0 - t * t) * r * 0.11 - r * 0.05) }).collect();
        p.add(egui::Shape::line(pts, Stroke::new(3.0, ink)));
    } else { p.line_segment([mouth - vec2(r * 0.14, 0.0), mouth + vec2(r * 0.14, 0.0)], Stroke::new(3.0, ink)); }
}

// ---------- the app ----------
pub struct App {
    e: Arc<Engine>,
    draft: Settings, // what the fields show, saved a moment after you stop typing
    dirty: Option<Instant>,
    saved: Option<Instant>,
    undo: Option<String>,
    naming: String, // the name you're giving to a way to act
    told: Option<(Instant, Result<String, String>)>, // how opening or saving a file went
    page: Tab,
    ask: bool,
    line: String,
    pick: Option<usize>, // the suggestion you moved to with the arrows
    search: String,
    seers: bool,
    scanned: Instant, // last time it looked for speakers
    bars: VecDeque<(f32, f32)>,
    last_bar: Instant,
    title: String,
    hotkey: Arc<AtomicBool>,
    shown: Option<(Arc<Picture>, egui::TextureHandle)>,
    born: Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, e: Arc<Engine>, hotkey: Arc<AtomicBool>) -> Self {
        setup(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        e.on_change(move || ctx.request_repaint());
        e.load_models(false);
        if e.settings().autostart { e.start() }
        Self { draft: e.settings(), dirty: None, saved: None, undo: None, naming: String::new(), told: None, page: Tab::Call, ask: false, line: String::new(), pick: None, search: String::new(), seers: false, scanned: Instant::now(), bars: VecDeque::new(), last_bar: Instant::now(), title: String::new(), hotkey, shown: None, born: Instant::now(), e }
    }

    fn save(&mut self) {
        self.dirty = None;
        let d = self.draft.clone();
        self.e.update(|s| { let (m, l) = (s.model.clone(), s.latency.clone()); *s = d; s.model = m; s.latency = l });
        self.draft = self.e.settings();
        self.saved = Some(Instant::now());
    }
    fn typed(&mut self) { self.dirty = Some(Instant::now()) }

    // ---------- left side ----------
    fn rail(&mut self, ui: &mut Ui) {
        let (state, detail, muted, thinking, talking, live) = { let s = self.e.shared(); (s.state, s.detail.clone(), s.muted, s.thinking, s.talking, s.screen.streams.iter().any(|x| x.watched)) };
        let on = matches!(state, State::On | State::Loading);
        let someone = self.e.quiet_for() < 500;
        let (word, col) = if talking { ("Talking".into(), BOT) } else if thinking { ("Thinking".into(), BOT) } else { match state {
            State::Loading => (detail, DIM),
            State::Off => ("Off".into(), DIM),
            State::Error => ("Can't hear the call".into(), BAD),
            State::On if muted => ("Muted, still hearing".into(), BAD),
            State::On if someone => (match self.e.talking_now().as_slice() { [] => "Someone's talking".into(), [a] => format!("{a} is talking"), l => format!("{} are talking", l.join(" and ")) }, CALL),
            State::On => ("Listening".into(), LIVE),
        } };
        let small = ui.available_height() < 690.0;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), if small { 92.0 } else { 124.0 }), Sense::hover());
        let (call, bot) = self.bars.back().copied().unwrap_or_default();
        face(ui.painter(), r.center(), if small { 36.0 } else { 46.0 }, &Face { on: state == State::On, thinking, talking, muted, bad: state == State::Error, call, bot, time: self.born.elapsed().as_secs_f32() });
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.add(Label::new(txt(&self.draft.name, head(22.0), INK)).truncate());
            ui.add(Label::new(txt(word, body(13.5), col)).truncate());
        });
        ui.add_space(if small { 8.0 } else { 14.0 });
        ui.spacing_mut().item_spacing.y = 3.0;
        for (t, i, name) in [(Tab::Call, CHAT, "Call"), (Tab::People, PEOPLE, "People"), (Tab::Model, BRAIN, "Model"), (Tab::Personality, SMILE, "Personality"), (Tab::Voice, MIC, "Voice"), (Tab::Screen, TV, "Screen"), (Tab::Setup, GEAR, "Setup"), (Tab::About, INFO, "About")] {
            let here = self.page == t;
            let (r, a) = ui.allocate_exact_size(vec2(ui.available_width(), if small { 31.0 } else { 37.0 }), Sense::click());
            a.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, here, name));
            if here || a.hovered() { ui.painter().rect_filled(r, 9, if here { RAISE } else { RAISE.gamma_multiply(0.5) }); }
            if a.has_focus() { ui.painter().rect_stroke(r, 9, Stroke::new(1.0, INK), egui::StrokeKind::Inside); }
            let col = if here { INK } else { DIM };
            ui.painter().text(r.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, i, icon(16.0), if here { BOT } else { DIM });
            ui.painter().text(r.left_center() + vec2(42.0, 0.0), Align2::LEFT_CENTER, name, head(15.0), col);
            let dot = match t { Tab::Screen if live => Some(LIVE), Tab::Setup if state == State::Error => Some(BAD), _ => None };
            if let Some(d) = dot { ui.painter().circle_filled(r.right_center() - vec2(16.0, 0.0), 4.0, d); }
            if spot(ui, a.on_hover_cursor(CursorIcon::PointingHand), name).clicked() { self.page = t; if t == Tab::Setup { self.scan() } }
        }
        ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let full = vec2(ui.available_width(), 42.0);
            let b = Button::new(txt(if on { "Turn off" } else { "Turn on" }, head(15.0), if on { INK } else { BG })).min_size(full);
            if press(ui, if on { b } else { b.fill(LIVE) }, "power", true).clicked() { if on { self.e.stop() } else { self.e.start() } }
            ui.horizontal(|ui| {
                let half = vec2((full.x - 8.0) / 2.0, 36.0);
                let tip = if self.hotkey.load(Ordering::Relaxed) { "Stops it from answering. It still hears.\nCtrl+Alt+M does this from inside a game." } else { "Stops it from answering. It still hears." };
                let b = Button::new(txt(if muted { "Unmute" } else { "Mute" }, head(14.0), if muted { BG } else { INK })).min_size(half);
                if press(ui, if muted { b.fill(BAD) } else { b }, "mute", true).on_hover_text(tip).clicked() { self.e.toggle_mute() }
                if press(ui, btn("Shut up").min_size(half), "Shut up", talking || thinking).on_hover_text("Cuts off what it's saying right now").clicked() { self.e.hush() }
            });
            ui.horizontal(|ui| {
                ui.label(txt(SOUND, icon(15.0), DIM)).on_hover_text("How loud it is in the call");
                let w = ui.available_width() - 34.0;
                let r = slider(ui, &mut self.draft.volume, 0..=100, w);
                ui.label(txt(self.draft.volume.to_string(), body(13.0), DIM));
                if r.changed() { self.typed() }
                if r.drag_stopped() { self.save() }
            });
        });
    }

    // ---------- Call ----------
    fn strip(&self, ui: &mut Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::hover());
        let p = ui.painter_at(r);
        p.rect_filled(r, 12, CARD);
        let area = Rect::from_min_max(r.min + vec2(92.0, 0.0), r.max - vec2(12.0, 0.0));
        let (mid, step) = (r.center().y, 6.0);
        let mut name: String = self.draft.name.chars().take(9).collect();
        if self.draft.name.chars().count() > 9 { name.push('…') }
        p.text(pos2(r.min.x + 14.0, mid - 14.0), Align2::LEFT_CENTER, "The call", head(13.0), CALL);
        p.text(pos2(r.min.x + 14.0, mid + 14.0), Align2::LEFT_CENTER, name, head(13.0), BOT);
        p.hline(area.x_range(), mid, Stroke::new(1.0, LINE));
        let size = |v: f32| (v.sqrt() * 2.1).min(1.0) * (r.height() / 2.0 - 7.0);
        let fit = (area.width() / step) as usize;
        for (i, (up, down)) in self.bars.iter().rev().take(fit).enumerate() {
            let x = area.max.x - (i + 1) as f32 * step;
            if *up > 0.004 { p.rect_filled(Rect::from_min_max(pos2(x, mid - 2.0 - size(*up)), pos2(x + 3.0, mid - 2.0)), 0, CALL); }
            if *down > 0.004 { p.rect_filled(Rect::from_min_max(pos2(x, mid + 2.0), pos2(x + 3.0, mid + 2.0 + size(*down))), 0, BOT); }
        }
    }

    fn call_page(&mut self, ui: &mut Ui, on: bool) {
        if ui.available_width() > 700.0 {
            Panel::right("now").exact_size(290.0).resizable(false).show_separator_line(false).frame(Frame::new().inner_margin(Margin { left: 18, right: 0, top: 0, bottom: 18 })).show(ui, |ui| {
                ScrollArea::vertical().id_salt("now").auto_shrink(false).show(ui, |ui| self.now(ui));
            });
        }
        Panel::bottom("composer").resizable(false).show_separator_line(false).frame(Frame::new().inner_margin(Margin { left: 0, right: 0, top: 10, bottom: 18 })).show(ui, |ui| self.composer(ui));
        ui.horizontal(|ui| {
            ui.label(txt("The call", head(26.0), INK));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if link(ui, "Clear").clicked() { self.e.clear() } help(ui, "Never saved") });
        });
        self.strip(ui);
        ui.add_space(4.0);
        self.feed(ui, on);
    }

    fn feed(&mut self, ui: &mut Ui, on: bool) {
        let events: Vec<Event> = self.e.shared().events.iter().cloned().collect();
        let people = self.e.people().list.clone();
        let e = self.e.clone();
        ScrollArea::vertical().id_salt("feed").auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            if events.is_empty() && !self.draft.ready {
                ui.add_space(10.0);
                card(ui, |ui| self.steps(ui));
            } else if events.is_empty() {
                ui.add_space(36.0);
                ui.vertical_centered(|ui| {
                    ui.label(txt(if on { "Listening to the call" } else { "It's off" }, head(20.0), INK));
                    ui.label(txt(if on { "What they say shows up here, with its answers." } else { "Turn it on once the bot's Discord is in the call." }, body(14.5), DIM));
                });
            }
            ui.spacing_mut().item_spacing.y = 4.0;
            let wide = ui.available_width() - 8.0;
            let mut last = String::new();
            for ev in &events {
                let (by, bot) = match &ev.kind {
                    Kind::Heard { who } => (if who.is_empty() { "Someone".to_string() } else { who.clone() }, false),
                    Kind::Asked => ("You asked".into(), false),
                    Kind::Said { by_you: true, .. } => (format!("{}, from you", self.draft.name), true),
                    Kind::Said { secs, saw, .. } => {
                        let mut t = self.draft.name.clone();
                        if *secs > 0.0 { t += &format!(", {secs:.1}s") }
                        if let Some(w) = saw { t += &format!(", looked at {w}'s screen") }
                        (t, true)
                    }
                    Kind::Quiet => { ui.vertical_centered(|ui| ui.label(txt(&ev.text, body(12.5), DIM))); last.clear(); continue }
                    Kind::Note { go } => {
                        ui.add_space(6.0);
                        ui.vertical_centered(|ui| {
                            ui.label(txt(&ev.text, body(14.0), BAD));
                            if let Some(t) = go && link(ui, match t { Tab::Model => "Pick another model", Tab::Voice => "Open Voice", _ => "Open Setup" }).clicked() { self.page = *t }
                        });
                        last.clear();
                        continue
                    }
                };
                if by != last {
                    ui.add_space(8.0);
                    let (r, _) = ui.allocate_exact_size(vec2(wide, 18.0), Sense::hover());
                    let (at, side) = if bot { (r.right_center() - vec2(4.0, 0.0), Align2::RIGHT_CENTER) } else { (r.left_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER) };
                    let t = if bot { format!("{}   {by}", ev.time) } else { format!("{by}   {}", ev.time) };
                    ui.painter().text(at, side, t, head(12.5), if bot { BOT } else { person_colour(&people, &by) });
                    last = by;
                }
                let g = ui.painter().layout(tidy(&ev.text), body(15.5), INK, (wide * 0.74).min(560.0));
                let size = g.size() + vec2(26.0, 16.0);
                let (row, _) = ui.allocate_exact_size(vec2(wide, size.y), Sense::hover());
                let b = Rect::from_min_size(if bot { row.right_top() - vec2(size.x, 0.0) } else { row.min }, size);
                let (near, far) = (4, 14);
                ui.painter().rect_filled(b, if bot { CornerRadius { nw: far, ne: far, sw: far, se: near } } else { CornerRadius { nw: far, ne: far, sw: near, se: far } }, if bot { BOT_BUBBLE } else if ev.kind == Kind::Asked { RAISE } else { CALL_BUBBLE });
                ui.new_child(UiBuilder::new().id_salt(ev.id).max_rect(b.shrink2(vec2(12.0, 8.0)).expand2(vec2(1.0, 0.0)))).add(Label::new(txt(tidy(&ev.text), body(15.5), INK)));
                if ui.rect_contains_pointer(row) {
                    let r = if bot { Rect::from_min_max(row.min, pos2(b.left() - 12.0, row.max.y)) } else { Rect::from_min_max(pos2(b.right() + 12.0, row.min.y), row.max) };
                    let mut side = ui.new_child(UiBuilder::new().id_salt((ev.id, 1)).max_rect(r).layout(if bot { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }));
                    if bot { if link(&mut side, "Say again").clicked() { e.say(&ev.text) } } else if link(&mut side, "Answer this").clicked() { e.answer(if let Kind::Heard { who } = &ev.kind { who } else { "" }, &ev.text) }
                }
            }
            ui.add_space(6.0);
        });
    }

    fn composer(&mut self, ui: &mut Ui) {
        let deaf = { let s = self.e.shared(); s.state == State::On && !s.heard_any && s.on_since.elapsed() > Duration::from_secs(40) };
        if deaf {
            card(ui, |ui| {
                ui.label(format!("Nothing's coming through yet. Is the bot's Discord in the call, not deafened, with its output on {}?", self.draft.ears));
                if link(ui, "Open Setup").clicked() { self.page = Tab::Setup }
            });
        }
        let around = self.around();
        let hints = commands::suggest(&self.line, &around);
        let command = self.line.trim_start().starts_with('/');
        if command { self.hints(ui, &hints) }
        ui.horizontal(|ui| {
            if let Some(a) = choice(ui, self.ask, false, &[(false, "Say it"), (true, "Ask it")]) { self.ask = a }
            let hint = if self.ask { "It answers this in the call, or / for commands" } else { "It says exactly this in the call, or / for commands" };
            let id = Id::unique("composer");
            if command && ui.memory(|m| m.has_focus(id)) && !hints.is_empty() {
                let (up, down, tab) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)));
                let n = hints.len();
                if down { self.pick = Some(self.pick.map_or(0, |p| (p + 1) % n)) }
                if up { self.pick = Some(self.pick.map_or(n - 1, |p| (p + n - 1) % n)) }
                if tab { self.fill(ui, &hints[self.pick.unwrap_or(0).min(n - 1)].fill) }
            }
            let field = TextEdit::singleline(&mut self.line).id(id).lock_focus(command).hint_text(txt(hint, body(14.5), DIM)).desired_width(ui.available_width() - 74.0).margin(Margin::symmetric(12, 9)).char_limit(600).background_color(CARD);
            let r = ui.add(field);
            let r = spot(ui, r, "composer");
            if r.changed() { self.pick = None }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (press(ui, btn("Send").min_size(vec2(62.0, 37.0)), "Send", true).clicked() || enter) && !self.line.trim().is_empty() {
                r.request_focus();
                if command {
                    let open = commands::parse(&self.line).is_some_and(|(_, arg)| arg.is_empty()) && self.line.contains(' '); // "/model " alone opens the page
                    let hint = match self.pick { Some(i) => hints.get(i), None if open => None, None => hints.first() };
                    match hint { Some(h) if !h.ready => self.fill(ui, &h.fill), Some(h) => { let l = h.fill.clone(); self.command(&l) } None => { let l = self.line.clone(); self.command(&l) } }
                } else {
                    let t = std::mem::take(&mut self.line);
                    if self.ask { self.e.ask(t.trim()) } else { self.e.say(&t) }
                }
            }
        });
    }

    fn around(&self) -> Around {
        let m = self.e.settings().model;
        let people = self.e.people().list.iter().filter(|p| p.known() || p.heard > 1).map(|p| p.name()).collect();
        let s = self.e.shared();
        let models = match &s.models { Some(Ok(l)) if self.line.starts_with("/m") || self.line.starts_with("/e") => l.clone(), _ => vec![] };
        Around { efforts: models.iter().find(|x| x.id == m).map(|x| x.efforts.clone()).unwrap_or_default(), models, people, streams: s.screen.streams.iter().map(|x| x.who.clone()).collect(), voices: self.draft.every_voice(), acts: self.draft.every_act() }
    }
    fn fill(&mut self, ui: &Ui, line: &str) {
        self.line = line.into();
        self.pick = None;
        let id = Id::unique("composer");
        let mut st = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(self.line.chars().count()))));
        st.store(ui.ctx(), id);
        ui.memory_mut(|m| m.request_focus(id));
    }

    /// The commands that match what you typed. Click one, or use the arrows and Enter.
    fn hints(&mut self, ui: &mut Ui, hints: &[commands::Hint]) {
        if hints.is_empty() { return }
        let (mut hit, moved) = (None, self.pick.is_some());
        Frame::new().fill(CARD).corner_radius(12).inner_margin(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().id_salt("hints").max_height(232.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, h) in hints.iter().enumerate() {
                    let on = self.pick == Some(i) || (!moved && i == 0);
                    let (r, a) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::click());
                    a.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("{} {}", h.show, h.about)));
                    if on || a.hovered() { ui.painter().rect_filled(r, 7, RAISE); }
                    if on && moved { a.scroll_to_me(None) }
                    let n = ui.painter().text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, &h.show, body(14.0), INK);
                    ui.painter_at(r).text(pos2(n.right().max(r.left() + 200.0) + 14.0, r.center().y), Align2::LEFT_CENTER, &h.about, body(13.0), DIM);
                    if spot(ui, a, &format!("hint {}", h.show)).clicked() { hit = Some(h.clone()) }
                }
            });
        });
        if let Some(h) = hit { if h.ready { self.command(&h.fill) } else { self.fill(ui, &h.fill) } }
    }

    /// Runs a slash command and says in the chat what it did.
    fn command(&mut self, line: &str) {
        self.line.clear();
        self.pick = None;
        let Some((name, arg)) = commands::parse(line) else { return };
        let e = self.e.clone();
        let done: String = match (name.as_str(), arg) {
            ("stop", _) => { e.hush(); "Stopped talking".into() }
            ("ask" | "say", "") => format!("Type something after /{name}"),
            ("ask", t) => { e.ask(t); return }
            ("say", t) => { e.say(t); return }
            ("mute", _) => { e.mute(true); "Muted, still hearing".into() }
            ("unmute", _) => { e.mute(false); "Unmuted".into() }
            ("on", _) => { e.start(); return }
            ("off", _) => { e.stop(); "Turned off".into() }
            ("clear", _) => { e.clear(); return }
            ("reload", _) => { e.load_models(true); "Getting your models again".into() }
            ("model", "") => { self.page = Tab::Model; return }
            ("model", q) => {
                let list = match &e.shared().models { Some(Ok(l)) => l.clone(), _ => vec![] };
                match list.iter().find(|m| m.id == q).or_else(|| commands::find(&list, q, |m| format!("{} {}", m.name, m.id)).into_iter().find(|m| m.chat)) {
                    Some(m) => { e.try_model(m.id.clone()); format!("Trying {}", m.name) }
                    None => format!("No model like “{q}”"),
                }
            }
            ("effort", q) => {
                let m = e.settings().model;
                let have = self.model(&m).map(|m| m.efforts).unwrap_or_default();
                let q = q.to_lowercase();
                if q.is_empty() || q == "auto" { self.draft.effort.remove(&m); self.save(); "Effort: Auto".into() }
                else if have.contains(&q) { let t = format!("Effort: {}", effort_name(&q)); self.draft.effort.insert(m, q); self.save(); t }
                else if have.is_empty() { format!("{} has only one level", self.model_name(&m)) }
                else { format!("{} has: auto, {}", self.model_name(&m), have.join(", ")) }
            }
            ("voice", "") => { self.page = Tab::Voice; return }
            ("voice", q) => match commands::find(&self.draft.every_voice(), q, |v| format!("{} {} {}", v.name, v.about, v.lang)).first() {
                Some(v) => { self.draft.voice = v.id.to_string(); self.save(); if !e.has_voice(&v.file) { e.get_voice(&v.file); format!("Voice: {}, downloading it", v.name) } else { format!("Voice: {}", v.name) } }
                None => format!("No voice like “{q}”"),
            },
            ("volume", q) => match q.trim_end_matches('%').parse::<u32>() { Ok(v) if v <= 100 => { self.draft.volume = v; self.save(); format!("Volume: {v}") } _ => "Volume goes from 0 to 100".into() },
            ("speed", q) => match q.replace(',', ".").trim_end_matches('x').parse::<f32>() { Ok(v) if (0.6..=1.6).contains(&v) => { self.draft.speed = v; self.save(); format!("Speed: {v}x") } _ => "Speed goes from 0.6 to 1.6".into() },
            ("talk", q) => match q.to_lowercase().as_str() {
                "called" => { self.draft.chatty = Chatty::Named; self.save(); "Talks only if called".into() }
                "normal" => { self.draft.chatty = Chatty::Normal; self.save(); "Talks normally".into() }
                "lots" | "a lot" => { self.draft.chatty = Chatty::Lots; self.save(); "Talks a lot".into() }
                _ => "Pick called, normal or lots".into(),
            },
            ("act", "") => { self.page = Tab::Personality; return }
            ("act", q) => {
                let acts = self.draft.every_act();
                let act = acts.iter().find(|p| p.name.eq_ignore_ascii_case(q));
                let old = self.draft.persona.clone();
                match act { Some(p) => self.draft.act_like(p), None => self.draft.persona = q.into() }
                if !acts.iter().any(|p| p.text == old) { self.undo = Some(old) }
                self.save();
                format!("Acts like: {}", act.map_or(q, |p| &p.name))
            }
            ("name", "") => "Type a name after /name".into(),
            ("name", q) => { self.draft.name = q.chars().take(40).collect(); self.save(); format!("It's called {} now", self.draft.name) }
            ("look", _) => {
                if !e.shared().screen.streams.iter().any(|s| s.watched) { "It isn't watching a stream right now".into() }
                else if !e.sees(&e.settings().model) { "This model can't see pictures".into() }
                else { e.ask("What do you see on the stream right now?"); return }
            }
            ("watch", q) => {
                let l: Vec<String> = e.shared().screen.streams.iter().map(|s| s.who.clone()).collect();
                match commands::find(&l, q, |s| s.clone()).first() { Some(w) => { e.watch(w, true); format!("Opening {w}'s stream") } None => "Nobody like that is sharing".into() }
            }
            ("unwatch", _) => match e.shared().screen.streams.iter().find(|s| s.watched).map(|s| s.who.clone()) { Some(w) => { e.watch(&w, false); format!("Closing {w}'s stream") } None => "It isn't watching a stream".into() },
            ("call", q) => {
                let (who, nick) = q.split_once('=').map(|(a, b)| (a.trim(), b.trim())).unwrap_or((q, ""));
                let id = e.people().list.iter().find(|p| p.name().eq_ignore_ascii_case(who) || p.discord.eq_ignore_ascii_case(who)).map(|p| p.id);
                match id { _ if who.is_empty() || nick.is_empty() => "Like this: /call lucas = Lulu".into(), Some(id) => { e.people().rename(id, nick); format!("It calls {who} {nick} now") } None => format!("It hasn't heard anyone called {who} yet") }
            }
            _ => format!("There's no /{name}. Type / to see them all."),
        };
        e.tell(done);
    }

    /// Right side of the call: what you'd want to change without leaving it.
    fn now(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 10.0;
        card(ui, |ui| {
            label(ui, "On screen");
            self.stream_view(ui, true);
        });
        card(ui, |ui| {
            label(ui, "How much it talks");
            self.chatty(ui);
        });
        card(ui, |ui| {
            ui.horizontal(|ui| { label(ui, "Model"); ui.with_layout(Layout::right_to_left(Align::Center), |ui| if link(ui, "Change").clicked() { self.page = Tab::Model }) });
            let s = self.e.settings();
            ui.label(txt(self.model_name(&s.model), body(14.5), INK));
            let time = s.latency.get(&s.speed_key(&s.model)).map(|t| format!(", answers in {t}s")).unwrap_or_default();
            help(ui, &format!("{} effort{time}", effort_name(&s.effort_of(&s.model))));
        });
    }
    fn chatty(&mut self, ui: &mut Ui) {
        if let Some(v) = choice(ui, self.draft.chatty, true, &[(Chatty::Named, "If called"), (Chatty::Normal, "Normal"), (Chatty::Lots, "A lot")]) { self.draft.chatty = v; self.save() }
        help(ui, match self.draft.chatty { Chatty::Named => "Only when someone says its name, then it follows along for 25 seconds.", Chatty::Normal => "When it's spoken to, or has something to add.", Chatty::Lots => "Jumps in all the time." });
    }
    fn model(&self, id: &str) -> Option<Model> { match &self.e.shared().models { Some(Ok(l)) => l.iter().find(|m| m.id == id).cloned(), _ => None } }
    fn model_name(&self, id: &str) -> String { self.model(id).map(|m| m.name).unwrap_or_else(|| id.rsplit('/').next().unwrap_or(id).into()) }

    // ---------- People ----------
    fn people_page(&mut self, ui: &mut Ui) {
        title(ui, "People", "Who's who in the call.");
        self.scroll(ui, "people", |me, ui| {
            card(ui, |ui| {
                if tick(ui, &mut me.draft.people, "Tell people apart").changed() { me.save() }
                help(ui, "Names come from Discord, when someone's ring lights up. After a few seconds it knows their voice too, even while a stream covers the call. The voices stay on this PC; the model only gets names.");
            });
            if !me.draft.people { return }
            if !me.e.has_voice(people::MODEL) { card(ui, |ui| { help(ui, "Knowing voices needs a small download. Names already work without it."); me.get(ui, people::MODEL, "Download it (28 MB)") }); }
            let list = me.e.people().list.clone();
            let shown: Vec<&Person> = list.iter().filter(|p| p.known() || p.heard > 1).collect();
            if shown.is_empty() { card(ui, |ui| help(ui, "Nobody yet. They show up here once they've said something.")); return }
            card(ui, |ui| {
                for p in &shown {
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(vec2(14.0, 36.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 5.0, person_colour(&list, &p.name()));
                        let mut nick = p.nick.clone();
                        let hint = if p.discord.is_empty() { format!("{}: who's this?", p.name()) } else { p.discord.clone() };
                        let r = ui.add(TextEdit::singleline(&mut nick).id_salt(p.id).hint_text(txt(hint, body(14.5), DIM)).desired_width(240.0).margin(Margin::symmetric(12, 8)).char_limit(40));
                        if spot(ui, r, &format!("nick {}", p.discord)).changed() { me.e.people().rename(p.id, &nick) }
                        help(ui, &format!("{}heard {} time{}", if p.discord.is_empty() || p.nick.is_empty() { String::new() } else { format!("{} on Discord, ", p.discord) }, p.heard, if p.heard == 1 { "" } else { "s" }));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| if link(ui, "Forget").clicked() { me.e.people().forget(Some(p.id)) });
                    });
                }
                help(ui, "Type a name to change what the bot calls someone.");
                if link(ui, "Forget everyone").clicked() { me.e.people().forget(None) }
            });
        });
    }

    // ---------- Model ----------
    fn model_page(&mut self, ui: &mut Ui) {
        let s = self.e.settings();
        let now = self.model(&s.model);
        let (models, trials) = { let s = self.e.shared(); (s.models.clone(), s.trials.clone()) };
        let (reloading, found) = { let s = self.e.shared(); (s.reloading, s.reloaded.clone()) };
        ui.horizontal(|ui| {
            ui.label(txt("Model", head(26.0), INK));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let t = if reloading { "Reloading…" } else { "Reload models" };
                if press(ui, btn(t), "reload", !reloading).on_hover_text("Gets your models from OpenCode again, with any you just added").clicked() { self.e.load_models(true) }
                help(ui, &found);
            });
        });
        ui.label(txt("The AI that does the thinking.", body(14.0), DIM));
        ui.add_space(10.0);
        Panel::right("picked").exact_size(310.0).resizable(false).show_separator_line(false).frame(Frame::new().inner_margin(Margin { left: 18, right: 0, top: 0, bottom: 18 })).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            card(ui, |ui| {
                help(ui, "In use");
                ui.label(txt(self.model_name(&s.model), head(20.0), INK));
                help(ui, brand(s.model.split('/').next().unwrap_or("")));
                if let Some(t) = s.latency.get(&s.speed_key(&s.model)) { help(ui, &format!("Answers in about {t}s")) }
                if let Some(m) = &now { ui.horizontal(|ui| { ui.label(txt(EYE, icon(14.0), if m.sees { LIVE } else { DIM })); help(ui, if m.sees { "Can see screen shares" } else { "Can't see screen shares" }) }); }
            });
            card(ui, |ui| {
                label(ui, "Effort");
                let have = now.as_ref().map(|m| m.efforts.clone()).unwrap_or_default();
                if have.is_empty() { help(ui, "This model has only one level."); return }
                let cur = s.effort_of(&s.model);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for e in std::iter::once(String::new()).chain(have) {
                        if chip(ui, &effort_name(&e), e == cur) {
                            if e.is_empty() { self.draft.effort.remove(&s.model); } else { self.draft.effort.insert(s.model.clone(), e); }
                            self.save();
                        }
                    }
                });
                help(ui, "Higher thinks longer: better answers, but slower. For a call, Auto or Low feels best.");
            });
            if let Some((id, why)) = trials.iter().find_map(|(id, t)| if let Trial::Failed(w) = t { Some((id, w)) } else { None }) {
                card(ui, |ui| ui.label(txt(format!("{} didn't work: {why}. Still using {}.", self.model_name(id), self.model_name(&s.model)), body(13.5), BAD)));
            }
        });
        let list = match models {
            None => { help(ui, "Getting your models from OpenCode…"); return }
            Some(Err(e)) => { help(ui, &format!("Couldn't get the list: {e}")); if press(ui, btn("Try again"), "Try again", true).clicked() { self.e.shared().models = None; self.e.load_models(true) } return }
            Some(Ok(l)) => l,
        };
        let q = self.search.trim().to_lowercase();
        let hit = |m: &&Model| (if q.is_empty() { m.chat } else { m.id.to_lowercase().contains(&q) || m.name.to_lowercase().contains(&q) }) && (!self.seers || m.sees);
        let shown: Vec<&Model> = list.iter().filter(hit).collect();
        ui.horizontal(|ui| {
            let w = ui.available_width() - 146.0;
            ui.add(TextEdit::singleline(&mut self.search).hint_text(txt("Search", body(14.5), DIM)).desired_width(w).margin(Margin::symmetric(12, 8)).background_color(CARD));
            if chip(ui, "Can see screens", self.seers) { self.seers = !self.seers }
        });
        help(ui, "Click one to try it. It only switches if it answers.");
        let mut pick = None;
        ScrollArea::vertical().id_salt("models").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut last = "";
            for m in &shown {
                if m.provider != last { last = &m.provider; ui.add_space(10.0); ui.label(txt(brand(last), head(13.0), DIM)); ui.add_space(2.0) }
                let trial = trials.get(&m.id);
                let (side, col) = match trial {
                    Some(Trial::Trying(t)) => (format!("trying, {}s", t.elapsed().as_secs()), BOT),
                    Some(Trial::Failed(_)) => ("didn't work".into(), BAD),
                    None if m.id == s.model => ("in use".into(), BOT),
                    None => (s.latency.get(&s.speed_key(&m.id)).map(|t| format!("{t}s")).unwrap_or_default(), DIM),
                };
                if model_row(ui, m, m.id == s.model, &side, col, !matches!(trial, Some(Trial::Trying(_)))) { pick = Some(m.id.clone()) }
            }
            if shown.is_empty() { help(ui, "No model like that.") }
            ui.add_space(16.0);
        });
        if let Some(id) = pick { self.e.try_model(id) }
    }

    // ---------- Personality ----------
    fn self_page(&mut self, ui: &mut Ui) {
        title(ui, "Personality", "Who it is and how it acts in the call.");
        self.scroll(ui, "self", |me, ui| {
            card(ui, |ui| ui.columns(2, |c| {
                label(&mut c[0], "Name");
                me.field(&mut c[0], |d| &mut d.name, 1);
                label(&mut c[1], "Also answers to");
                me.field(&mut c[1], |d| &mut d.aliases, 1);
                help(&mut c[1], "Separate with commas.");
            }));
            card(ui, |ui| { label(ui, "How much it talks"); ui.set_max_width(420.0); me.chatty(ui) });
            card(ui, |ui| {
                label(ui, "How it acts");
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    let acts = me.draft.every_act();
                    for p in &acts {
                        if chip(ui, &p.name, me.draft.persona == p.text) && me.draft.persona != p.text {
                            let old = me.draft.persona.clone();
                            me.draft.act_like(p);
                            me.undo = (!acts.iter().any(|p| p.text == old)).then_some(old);
                            me.save();
                        }
                    }
                });
                me.field(ui, |d| &mut d.persona, 5);
                me.keep_act(ui);
                if let Some(old) = me.undo.clone() {
                    ui.horizontal(|ui| { help(ui, "Replaced your own text."); if link(ui, "Undo").clicked() { me.draft.persona = old; me.undo = None; me.save() } });
                }
            });
            card(ui, |ui| {
                if tick(ui, &mut me.draft.whole_call, "Remembers the whole call").changed() { me.save() }
                help(ui, "For notes and summaries. Otherwise it only knows the last few minutes. It uses your model more, and is still never saved.");
            });
            card(ui, |ui| {
                if tick(ui, &mut me.draft.greet, "Says hi when it turns on").changed() { me.save() }
                if me.draft.greet { me.field(ui, |d| &mut d.greeting, 1) }
                help(ui, "It's how people know it's there and can hear them.");
            });
            card(ui, |ui| me.words(ui));
        });
    }
    /// Keeps what you wrote as one of the ways to act, or lets go of one.
    fn keep_act(&mut self, ui: &mut Ui) {
        let mine = self.draft.acts.iter().position(|a| a.text == self.draft.persona);
        let new = !self.draft.persona.trim().is_empty() && !self.draft.every_act().iter().any(|a| a.text == self.draft.persona);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            if new {
                let r = ui.add(TextEdit::singleline(&mut self.naming).hint_text("Give it a name").desired_width(190.0).margin(Margin::symmetric(12, 7)).char_limit(30));
                let named = !self.naming.trim().is_empty();
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                spot(ui, r, "act name");
                if (press(ui, btn("Keep it"), "keep act", named).clicked() || enter) && named {
                    let a = Act { name: std::mem::take(&mut self.naming), text: self.draft.persona.clone(), talks: None, whole_call: self.draft.whole_call }.tidy();
                    self.draft.acts.retain(|x| x.name != a.name);
                    self.draft.acts.push(a);
                    self.undo = None;
                    self.save();
                }
            }
            if let Some(i) = mine {
                let a = self.draft.acts[i].clone();
                if link(ui, "Save it as a file").clicked() { self.e.save_file(&a.name, Ok(own::pack_act(&a))) }
                if link(ui, "Remove it").clicked() { self.draft.acts.remove(i); self.save() }
            }
            if link(ui, "Open one from a file").clicked() { self.e.open_files(vec![]) }
        });
    }
    fn words(&mut self, ui: &mut Ui) {
        label(ui, "How it says things");
        help(ui, "For names and words it gets wrong. Write them the way they sound.");
        let (mut gone, mut typed) = (None, false);
        for (i, (a, b)) in self.draft.words.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                for (t, hint, w) in [(a, "GPT", 170.0), (b, "gé pé té", 250.0)] {
                    let r = ui.add(TextEdit::singleline(t).hint_text(hint).desired_width(w).margin(Margin::symmetric(12, 7)).char_limit(100));
                    typed |= r.changed();
                    spot(ui, r, &format!("word {i} {hint}"));
                }
                if link(ui, "Remove").clicked() { gone = Some(i) }
            });
        }
        if typed { self.typed() }
        if let Some(i) = gone { self.draft.words.remove(i); self.save() }
        if link(ui, "Add a word").clicked() { self.draft.words.push(Default::default()); self.save() }
        ui.add_space(6.0);
        label(ui, "Words it never says");
        self.field(ui, |d| &mut d.never, 1);
        help(ui, "Separate with commas. It says “bip” instead.");
    }

    fn scroll(&mut self, ui: &mut Ui, id: &str, add: impl FnOnce(&mut Self, &mut Ui)) {
        ScrollArea::vertical().id_salt(id).auto_shrink(false).show(ui, |ui| {
            ui.set_max_width((ui.available_width() - 10.0).min(860.0));
            ui.spacing_mut().item_spacing.y = 10.0;
            add(self, ui);
            ui.add_space(18.0);
        });
    }
    fn field(&mut self, ui: &mut Ui, get: fn(&mut Settings) -> &mut String, rows: usize) {
        let t = get(&mut self.draft);
        let e = if rows == 1 { TextEdit::singleline(t) } else { TextEdit::multiline(t).desired_rows(rows) };
        let r = ui.add(e.desired_width(f32::INFINITY).margin(Margin::symmetric(12, 8)).char_limit(2000));
        if r.changed() { self.typed() }
        if r.lost_focus() && self.dirty.is_some() { self.save() }
    }

    // ---------- Voice ----------
    fn voice_page(&mut self, ui: &mut Ui) {
        title(ui, "Voice", "Play is just for you, in your own headphones. The call doesn't hear it.");
        self.scroll(ui, "voice", |me, ui| {
            card(ui, |ui| me.tune(ui));
            card(ui, |ui| me.yours(ui));
            for (natural, name, about) in [(true, "Natural", "The good ones. Each speaks French and English, and picks the right one by itself."), (false, "Light", "Older and more robotic, but they barely use your PC.")] {
                card(ui, |ui| {
                    ui.label(txt(name, head(17.0), INK));
                    help(ui, about);
                    let ready = me.e.has_voice(SUPER);
                    if natural && !ready { me.get(ui, SUPER, "Download them (145 MB)"); return }
                    me.voice_cards(ui, VOICES.iter().filter(|v| (v.file == SUPER) == natural));
                });
            }
        });
    }
    fn voice_cards<'a>(&mut self, ui: &mut Ui, list: impl Iterator<Item = &'a Voice>) {
        let (list, w) = (list.collect::<Vec<_>>(), (ui.available_width() - 10.0) / 2.0);
        for pair in list.chunks(2) { ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 10.0; for v in pair { self.voice_card(ui, v, w) } }); }
    }
    /// What you can change about the voice it has now.
    fn tune(&mut self, ui: &mut Ui) {
        let v = self.draft.voice_of(&self.draft.voice);
        let was = self.draft.tune_of(&v.id);
        let (mut t, mut typed) = (was, false);
        ui.label(txt(format!("How {} sounds", v.name), head(17.0), INK));
        egui::Grid::new("tune").num_columns(3).spacing(vec2(18.0, 10.0)).show(ui, |ui| {
            label(ui, "Speed");
            typed |= slider(ui, &mut self.draft.speed, 0.6..=1.6, 240.0).changed();
            help(ui, &format!("{:.2}x, for every voice", self.draft.speed));
            ui.end_row();
            label(ui, "Pitch");
            let r = slider(ui, &mut t.pitch, -6.0..=6.0, 240.0);
            spot(ui, r, "pitch");
            t.pitch = (t.pitch * 2.0).round() / 2.0;
            help(ui, &if t.pitch == 0.0 { "Its own".into() } else { format!("{:+} {}", t.pitch, if t.pitch > 0.0 { "higher" } else { "lower" }) });
            ui.end_row();
            label(ui, "Effect");
            if let Some(x) = choice(ui, t.fx, false, &FX) { t.fx = x }
            ui.end_row();
        });
        if t != was { self.draft.tune.insert(v.id.to_string(), t); typed = true }
        if typed { self.typed() }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            if press(ui, btn("Play it"), "play it", self.e.has_voice(&v.file)).clicked() { self.e.preview(self.draft.clone(), &v.id) }
            if t != Tune::default() && link(ui, "Back to its own sound").clicked() { self.draft.tune.remove(&*v.id); self.save() }
        });
    }
    /// The voices you made or brought.
    fn yours(&mut self, ui: &mut Ui) {
        ui.label(txt("Yours", head(17.0), INK));
        help(ui, "Mix two natural voices into a new one, or bring your own: a Supertonic voice (.json), or a Piper one (.onnx, with its .onnx.json next to it). Only bring voices you're allowed to use.");
        let all = self.draft.every_voice();
        self.voice_cards(ui, all[VOICES.len()..].iter());
        ui.horizontal(|ui| {
            if press(ui, btn("Mix two voices"), "mix", self.e.has_voice(SUPER)).clicked() {
                let a = Some(self.draft.voice_of(&self.draft.voice)).filter(|v| v.file == SUPER && v.speaker < own::NATURAL).map_or(1, |v| v.speaker);
                let kind = Made::Mix { a, b: if a == 3 { 1 } else { 3 }, share: 0.5 };
                let name = mixed(&kind).unwrap_or_default();
                let o = Own { id: own::new_id(&name, &self.draft.voices), name, about: "a mix".into(), kind };
                self.draft.voice = o.id.clone();
                self.draft.voices.push(o);
                self.save();
            }
            if press(ui, btn("Open a voice file"), "open voice", true).clicked() { self.e.open_files(vec![]) }
        });
        let Some(i) = self.draft.voices.iter().position(|o| o.id == self.draft.voice) else { return };
        let was = self.draft.voices[i].clone();
        let mut o = was.clone();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            label(ui, "Name");
            let r = ui.add(TextEdit::singleline(&mut o.name).desired_width(220.0).margin(Margin::symmetric(12, 7)).char_limit(30));
            spot(ui, r, "voice name");
        });
        match &mut o.kind {
            Made::Mix { a, b, share } => { ui.horizontal(|ui| {
                pick_voice(ui, "mix a", a);
                let r = slider(ui, share, 0.0..=1.0, 220.0);
                spot(ui, r, "mix share");
                pick_voice(ui, "mix b", b);
                help(ui, &format!("{:.0}% {}", *share * 100.0, own::natural_name(*b)));
            }); }
            Made::Piper { speaker, speakers, .. } if *speakers > 1 => { ui.horizontal(|ui| {
                label(ui, "Which one");
                slider(ui, speaker, 0..=*speakers - 1, 240.0);
                help(ui, &format!("{} of {speakers}", *speaker + 1));
            }); }
            _ => {}
        }
        if mixed(&was.kind).is_some_and(|n| n == was.name) && o.name == was.name { o.name = mixed(&o.kind).unwrap_or_default() }
        let (id, name, natural) = (o.id.clone(), o.name.clone(), o.natural());
        if o != was { self.draft.voices[i] = o; self.typed() }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            if natural && link(ui, "Save it as a file").clicked() { self.save(); self.e.save_file(&name, self.e.voice_file(&id)) }
            if link(ui, "Remove it").clicked() { self.save(); self.e.forget_voice(&id); self.draft = self.e.settings() }
        });
    }
    fn get(&mut self, ui: &mut Ui, file: &str, name: &str) {
        let d = self.e.shared().downloads.get(file).cloned();
        match d {
            Some(Ok(p)) => { ui.add(egui::ProgressBar::new(p as f32 / 100.0).fill(BOT).desired_width(260.0).desired_height(10.0)); help(ui, &format!("Downloading, {p}%")) }
            d => {
                if let Some(Err(e)) = d { ui.label(txt(e, body(13.0), BAD)); }
                if press(ui, btn(name), name, true).clicked() { self.e.get_voice(file) }
            }
        }
    }
    fn voice_card(&mut self, ui: &mut Ui, v: &Voice, w: f32) {
        let (cur, ready) = (self.draft.voice == v.id, self.e.has_voice(&v.file));
        let (r, a) = ui.allocate_exact_size(vec2(w, 52.0), if ready { Sense::click() } else { Sense::hover() });
        a.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ready, cur, format!("{} {}", v.name, v.about)));
        ui.painter().rect(r, 10, if cur { BOT_BUBBLE } else if a.hovered() && ready { LINE } else { RAISE }, if cur { Stroke::new(1.5, BOT) } else if a.has_focus() { Stroke::new(1.0, INK) } else { Stroke::NONE }, egui::StrokeKind::Inside);
        ui.painter().text(r.min + vec2(14.0, 17.0), Align2::LEFT_CENTER, &*v.name, head(15.0), INK);
        ui.painter().text(r.min + vec2(14.0, 36.0), Align2::LEFT_CENTER, &*v.about, body(13.0), DIM);
        let mut side = ui.new_child(UiBuilder::new().id_salt(&*v.id).max_rect(r.shrink2(vec2(8.0, 8.0))).layout(Layout::right_to_left(Align::Center)));
        let down = self.e.shared().downloads.get(&*v.file).cloned();
        match down {
            Some(Ok(p)) => help(&mut side, &format!("{p}%")),
            d if !ready => if link(&mut side, if d.is_some() { "Try again" } else { "Download" }).clicked() { self.e.get_voice(&v.file) },
            _ => {
                let b = Button::new(txt(PLAY, icon(14.0), INK)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(36.0, 36.0));
                if press(&mut side, b, &format!("play {}", v.id), true).on_hover_text("Play it for you only").clicked() { self.e.preview(self.draft.clone(), &v.id) }
                if cur { side.label(txt(CHECK, icon(14.0), BOT)); }
            }
        }
        if spot(ui, a, &v.id).clicked() && !cur { self.draft.voice = v.id.to_string(); self.save() }
    }

    // ---------- Screen ----------
    fn screen_page(&mut self, ui: &mut Ui) {
        title(ui, "Screen", "Lets it watch screen shares through the bot's Discord.");
        self.scroll(ui, "screen", |me, ui| {
            card(ui, |ui| {
                if tick(ui, &mut me.draft.look, "Let it see screen shares").changed() { me.save() }
                help(ui, "It takes a picture when it answers. Only the stream goes to the model, never messages, names or servers.");
            });
            if !me.draft.look { return }
            card(ui, |ui| me.stream_view(ui, false));
            card(ui, |ui| {
                if tick(ui, &mut me.draft.open_streams, "Open streams by itself").changed() { me.save() }
                help(ui, "The bot's account presses Watch Stream when someone starts sharing. Its name shows up as a viewer.");
                ui.add_space(4.0);
                if tick(ui, &mut me.draft.react, "Comment on the stream when nobody's talking").changed() { me.save() }
                help(ui, "At most once every 45 seconds, and only if something happens. Uses your model more.");
            });
        });
    }

    /// What it sees right now, and who's sharing.
    fn stream_view(&mut self, ui: &mut Ui, small: bool) {
        let (f, preview, on) = { let s = self.e.shared(); (s.screen.clone(), s.preview.clone(), s.state == State::On) };
        if !self.draft.look { help(ui, "Turned off."); if link(ui, "Open Screen").clicked() { self.page = Tab::Screen } return }
        let m = self.e.settings().model;
        if self.model(&m).is_some_and(|m| !m.sees) {
            ui.label(txt(format!("{} can't see pictures.", self.model_name(&m)), body(13.5), BAD));
            if link(ui, "Pick one that can").clicked() { self.page = Tab::Model; self.seers = true }
        }
        let watched = f.streams.iter().find(|s| s.watched);
        if let (Some(p), Some(_)) = (&preview, watched) {
            if self.shown.as_ref().is_none_or(|(o, _)| !Arc::ptr_eq(o, p)) {
                let image = egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.rgba);
                match &mut self.shown { Some((o, t)) => { *o = p.clone(); t.set(image, Default::default()) } none => *none = Some((p.clone(), ui.ctx().load_texture("stream", image, Default::default()))) }
            }
            if let Some((_, t)) = &self.shown {
                let w = ui.available_width().min(560.0);
                ui.add(egui::Image::new((t.id(), vec2(w, w * p.height as f32 / p.width.max(1) as f32))).corner_radius(8));
            }
        } else { self.shown = None }
        let who = |list: &[&str]| match list { [a] => format!("{a} is sharing"), l => format!("{} are sharing", l.join(" and ")) };
        let names: Vec<&str> = f.streams.iter().map(|s| s.who.as_str()).collect();
        let app = DISCORDS.iter().find(|d| d.0 == self.draft.discord).map_or("Discord", |d| d.1);
        let line = if let Some(w) = watched { format!("Watching {}", w.who) }
            else if !names.is_empty() { who(&names) }
            else if !on && !f.open { "Turn it on to see streams.".into() }
            else if !f.open { format!("{app} isn't open, or the bot is on another one. Check Setup.") }
            else if f.minimised { format!("{app} is minimised. Open its window (it can stay behind others).") }
            else if !f.in_call { format!("Open the call in {app} so it can see it. {app} has to be in English.") }
            else { "Nobody's sharing right now.".into() };
        ui.label(txt(line, body(14.0), if watched.is_some() { LIVE } else { DIM }));
        for s in &f.streams {
            if small && watched.is_some() && !s.watched { continue }
            ui.horizontal(|ui| {
                if !small || !s.watched { ui.label(txt(&s.who, body(14.5), INK)); }
                let name = if s.watched { "Stop watching" } else { "Watch" };
                if link(ui, name).clicked() { self.e.watch(&s.who, !s.watched) }
            });
        }
    }

    // ---------- Setup ----------
    fn setup_page(&mut self, ui: &mut Ui) {
        title(ui, "Setup", "Do this once and forget about it.");
        self.scroll(ui, "setup", |me, ui| {
            card(ui, |ui| me.steps(ui));
            card(ui, |ui| {
                ui.label(txt("In the bot's Discord", head(17.0), INK));
                ui.horizontal(|ui| {
                    ui.label(txt("The bot is on", body(14.5), DIM));
                    let now = DISCORDS.iter().position(|d| d.0 == me.draft.discord).unwrap_or(0);
                    if let Some(i) = choice(ui, now, false, &[(0, DISCORDS[0].1), (1, DISCORDS[1].1), (2, DISCORDS[2].1)]) { me.draft.discord = DISCORDS[i].0.into(); me.save() }
                });
                egui::Grid::new("devices").num_columns(2).spacing(vec2(18.0, 6.0)).show(ui, |ui| {
                    help(ui, "Input device"); ui.label(audio::discord_side(&me.draft.mouth)); ui.end_row();
                    help(ui, "Output device"); ui.label(&me.draft.ears); ui.end_row();
                    help(ui, "Noise suppression"); ui.label("Off"); ui.end_row();
                    help(ui, "Automatic gain control"); ui.label("Off"); ui.end_row();
                });
                if press(ui, btn("Say a test line in the call"), "test line", true).clicked() { let t = me.test_line(); me.e.say(&t) }
            });
            card(ui, |ui| {
                ui.label(txt("On this PC", head(17.0), INK));
                let outputs = me.e.shared().outputs.clone();
                for (name, ears) in [("Listens to", true), ("Talks into", false)] {
                    help(ui, name);
                    let cur = if ears { me.draft.ears.clone() } else { me.draft.mouth.clone() };
                    let mut new = cur.clone();
                    let shown = if outputs.contains(&cur) { cur.clone() } else { format!("{cur} (missing)") };
                    egui::ComboBox::from_id_salt(name).selected_text(shown).width(ui.available_width().min(480.0)).truncate().show_ui(ui, |ui| for o in &outputs { ui.selectable_value(&mut new, o.clone(), o); });
                    if new != cur { if ears { me.draft.ears = new } else { me.draft.mouth = new } me.save() }
                }
                if link(ui, "Look for new devices").clicked() { me.scan() }
            });
            card(ui, |ui| me.calls(ui));
            card(ui, |ui| {
                ui.label(txt("Keep it or share it", head(17.0), INK));
                help(ui, "One file with its name, personality, voices and words. Nothing about this PC, your people, your calls or your account goes in it. Piper voices are too big for it, so those stay here.");
                ui.horizontal(|ui| {
                    if press(ui, btn("Save my setup"), "save setup", true).clicked() { if me.dirty.is_some() { me.save() } me.e.save_file(&format!("{} setup", me.draft.name), Ok(me.e.setup_file())) }
                    if press(ui, btn("Open a setup"), "open setup", true).clicked() { me.e.open_files(vec![]) }
                    if me.e.shared().before.is_some() && link(ui, "Put back what I had").clicked() { me.e.put_back(); (me.draft, me.dirty) = (me.e.settings(), None) }
                });
            });
            card(ui, |ui| {
                ui.label(txt("The app", head(17.0), INK));
                if tick(ui, &mut me.draft.autostart, "Turn on as soon as the app opens").changed() { me.save() }
                help(ui, if me.hotkey.load(Ordering::Relaxed) { "Ctrl+Alt+M mutes it from inside a game." } else { "Ctrl+Alt+M is taken by another app, so the mute shortcut is off." });
            });
        });
    }
}

impl App {
    /// Files dropped on the window, and how it went with them.
    fn dropped(&mut self, ctx: &egui::Context) {
        let (over, files) = ctx.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.iter().map(|f| f.path().into()).collect::<Vec<PathBuf>>()));
        if !files.is_empty() { if self.dirty.is_some() { self.save() } self.e.open_files(files) }
        let trying = { let mut s = self.e.shared(); if let Some(r) = s.brought.take() { self.told = Some((Instant::now(), r)) } s.bringing };
        if self.told.as_ref().is_some_and(|(t, r)| t.elapsed() > Duration::from_secs(if r.is_ok() { 4 } else { 9 })) { self.told = None }
        let (text, col) = match &self.told { _ if over => ("Drop it to open it", INK), _ if trying => ("Trying it out…", INK), Some((_, Ok(t))) => (t.as_str(), LIVE), Some((_, Err(t))) => (t.as_str(), BAD), None => return };
        let (p, r) = (ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("told"))), ctx.content_rect());
        let g = p.layout(text.into(), body(14.5), col, 520.0);
        let b = Rect::from_center_size(r.center_bottom() - vec2(0.0, 44.0 + g.size().y / 2.0), g.size() + vec2(36.0, 24.0));
        p.rect(b, 12, RAISE, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
        p.galley(b.min + vec2(18.0, 12.0), g, col);
    }
    /// Looks for speakers without holding up the window.
    fn scan(&mut self) { self.scanned = Instant::now(); let e = self.e.clone(); std::thread::spawn(move || e.find_devices()); }

    /// What has to work before it can be in a call, ticked live.
    fn steps(&mut self, ui: &mut Ui) {
        let steps = self.e.steps();
        let left = steps.iter().filter(|s| !s.ok).count();
        ui.label(txt(if left == 0 { "Everything works" } else { "Getting it into the call" }, head(17.0), if left == 0 { LIVE } else { INK }));
        if left == 0 && !self.draft.ready { self.draft.ready = true; self.save() }
        if !steps[1].ok && self.scanned.elapsed() > Duration::from_secs(5) { self.scan() }
        let next = steps.iter().position(|s| !s.ok);
        for (i, s) in steps.iter().enumerate() {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                if s.ok { ui.painter().circle_filled(r.center(), 9.0, LIVE); ui.painter().text(r.center(), Align2::CENTER_CENTER, CHECK, icon(11.0), BG); }
                else { ui.painter().circle_stroke(r.center(), 8.5, Stroke::new(1.5, if next == Some(i) { BOT } else { LINE })); }
                ui.label(txt(s.name, head(14.5), if s.ok || next == Some(i) { INK } else { DIM }));
                let (name, go) = match s.fix { Fix::None => return, Fix::Open(t) if t == self.page => return, Fix::Open(Tab::Model) => ("Open Model", s.fix), Fix::Open(_) => ("Open Setup", s.fix), Fix::TryModel => ("Try it", s.fix), Fix::TurnOn => ("Turn it on", s.fix), Fix::TestLine => ("Say a line in the call", s.fix) };
                if link(ui, name).clicked() { match go {
                    Fix::Open(t) => { self.page = t; if t == Tab::Setup { self.scan() } }
                    Fix::TryModel => self.e.try_model(self.e.settings().model),
                    Fix::TurnOn => self.e.start(),
                    _ => self.e.say(&self.test_line()),
                } }
            });
            if next == Some(i) && !s.help.is_empty() { ui.horizontal(|ui| { ui.add_space(30.0); ui.vertical(|ui| { ui.set_max_width(ui.available_width().min(620.0)); help(ui, &s.help) }) }); }
        }
    }
    fn test_line(&self) -> String { if crate::engine::is_french(&self.draft.greeting) { "Test, un, deux, trois." } else { "Testing, one, two, three." }.into() }

    /// Picking up when someone calls the bot's account.
    fn calls(&mut self, ui: &mut Ui) {
        ui.label(txt("When someone calls the bot", head(17.0), INK));
        if let Some(a) = choice(ui, self.draft.calls.answer, false, &[(Answer::Nobody, "Let it ring"), (Answer::Known, "Pick up for people it knows"), (Answer::Anyone, "Pick up for anyone")]) { self.draft.calls.answer = a; self.save() }
        if self.draft.calls.answer == Answer::Nobody { return }
        let mut c = self.draft.calls.clone();
        let mut done = false;
        egui::Grid::new("calls").num_columns(2).spacing(vec2(18.0, 8.0)).show(ui, |ui| {
            let mut num = |ui: &mut Ui, v: &mut u32, to: u32, unit: &str| { let r = ui.add(egui::DragValue::new(v).range(1..=to).suffix(format!(" {unit}"))); done |= r.drag_stopped() || r.lost_focus(); };
            help(ui, "Hangs up after"); num(ui, &mut c.max_minutes, 600, "minutes"); ui.end_row();
            help(ui, "At most"); num(ui, &mut c.per_day, 200, "a day"); ui.end_row();
            help(ui, "Rings for");
            ui.horizontal(|ui| for i in 0..2 {
                let r = ui.add(egui::DragValue::new(&mut c.ring_seconds[i]).range(0.0..=25.0).max_decimals(1).suffix(" s"));
                done |= r.drag_stopped() || r.lost_focus();
                if i == 0 { help(ui, "to") }
            });
            ui.end_row();
            help(ui, "Never between");
            let r = ui.add(TextEdit::singleline(&mut c.quiet_hours).hint_text(txt("23-7", body(14.5), DIM)).desired_width(90.0).margin(Margin::symmetric(12, 8)).char_limit(5));
            done |= r.lost_focus();
            ui.end_row();
        });
        if c != self.draft.calls { self.draft.calls = c; self.typed() }
        if done && self.dirty.is_some() { self.save() }
        help(ui, "People it knows are the ones it has heard before. Keep the window of the bot's Discord open, it can stay behind others.");
        let rang = self.e.shared().rang.clone();
        if !rang.is_empty() { ui.label(txt(format!("Something rang, but it didn't find the button to pick up. New buttons at that moment: {}. If one of them is it, report its name so it can be added.", rang.join(", ")), body(13.0), BAD)); }
    }

    fn about_page(&mut self, ui: &mut Ui) {
        title(ui, "About", "");
        self.scroll(ui, "about", |_, ui| {
            card(ui, |ui| {
                ui.label(txt(format!("Call Bot {}", credits::version()), head(17.0), INK));
                ui.label("An AI that hears a Discord call and talks back. If someone in the call seriously asks, it says it's an AI.");
                ui.label("Part of LLM-Selfbot. Free software under the GNU GPL, version 3, with no warranty.");
                ui.horizontal(|ui| { web(ui, "Source code", credits::HOME); web(ui, "Report a problem", "https://github.com/miiazertyy/LLM-Selfbot/issues") });
            });
            card(ui, |ui| {
                ui.label(txt("What it's made of", head(17.0), INK));
                for c in &CREDITS { ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    web(ui, c.name, c.url);
                    ui.label(txt(format!("{}, by {}", c.does, c.by), body(13.5), INK));
                    help(ui, c.licence);
                }); }
            });
        });
    }
}

/// What a mix is called until you name it.
fn mixed(k: &Made) -> Option<String> { match k { Made::Mix { a, b, .. } => Some(format!("{} + {}", own::natural_name(*a), own::natural_name(*b))), _ => None } }
fn pick_voice(ui: &mut Ui, id: &str, v: &mut i32) {
    let r = egui::ComboBox::from_id_salt(id).selected_text(own::natural_name(*v)).width(110.0).show_ui(ui, |ui| for x in &VOICES[..own::NATURAL as usize] { ui.selectable_value(v, x.speaker, &*x.name); }).response;
    spot(ui, r, id);
}

/// One model: name, whether it can see, and its speed or state.
fn model_row(ui: &mut Ui, m: &Model, cur: bool, side: &str, sc: Color32, enabled: bool) -> bool {
    let (r, a) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 34.0), if enabled { Sense::click() } else { Sense::hover() });
    a.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, cur, format!("{} {side}", m.name)));
    if cur || (a.hovered() && enabled) { ui.painter().rect_filled(r, 8, if cur { BOT_BUBBLE } else { RAISE }); }
    if a.has_focus() { ui.painter().rect_stroke(r, 8, Stroke::new(1.0, INK), egui::StrokeKind::Inside); }
    let used = ui.painter().text(r.right_center() - vec2(12.0, 0.0), Align2::RIGHT_CENTER, side, body(13.0), sc).width();
    let clip = Rect::from_min_max(r.min, pos2(r.max.x - used - 44.0, r.max.y));
    let n = ui.painter_at(clip).text(r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, &m.name, body(14.5), INK);
    if m.sees { ui.painter().text(pos2(n.right().min(clip.right()) + 10.0, r.center().y), Align2::LEFT_CENTER, EYE, icon(12.0), DIM); }
    spot(ui, a.on_hover_text(&m.id).on_hover_cursor(CursorIcon::PointingHand), &m.id).clicked()
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while self.last_bar.elapsed() >= Duration::from_millis(50) { // one bar every 50 ms
            self.last_bar += Duration::from_millis(50);
            if self.last_bar.elapsed() > Duration::from_secs(12) { self.last_bar = Instant::now(); self.bars.clear() }
            self.bars.push_back(self.e.levels());
            if self.bars.len() > 220 { self.bars.pop_front(); }
        }
        let (on, busy) = { let s = self.e.shared(); (matches!(s.state, State::On | State::Loading), s.talking || s.thinking || s.state == State::Loading || !s.downloads.is_empty()) };
        let trying = self.e.shared().trials.values().any(|t| matches!(t, Trial::Trying(_)));
        if self.title != self.draft.name && self.dirty.is_none() { self.title = self.draft.name.clone(); ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{} · Call Bot", self.title))) }
        if self.dirty.is_some_and(|t| t.elapsed() > Duration::from_millis(900)) { self.save() }
        if self.dirty.is_none() { self.draft = self.e.settings() } // it can change some by itself, like its volume
        let list = self.page == Tab::Setup || (self.page == Tab::Call && !self.draft.ready); // the first-start list is on screen
        let watching = (list || (matches!(self.page, Tab::Call | Tab::Screen) && self.draft.look)) && ctx.input(|i| i.focused);
        if watching { self.e.peek() } // no previews while you're in a game

        Panel::left("rail").exact_size(228.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(RAIL).inner_margin(Margin { left: 16, right: 16, top: 14, bottom: 18 })).show(ui, |ui| self.rail(ui));
        egui::CentralPanel::default().frame(Frame::new().fill(BG).inner_margin(Margin { left: 26, right: 22, top: 20, bottom: 0 })).show(ui, |ui| match self.page {
            Tab::Call => self.call_page(ui, on),
            Tab::People => self.people_page(ui),
            Tab::Model => self.model_page(ui),
            Tab::Personality => self.self_page(ui),
            Tab::Voice => self.voice_page(ui),
            Tab::Screen => self.screen_page(ui),
            Tab::Setup => self.setup_page(ui),
            Tab::About => self.about_page(ui),
        });
        if let Some(t) = self.saved {
            if t.elapsed() < Duration::from_millis(1300) {
                let r = ctx.content_rect();
                let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("saved")));
                p.text(r.right_top() + vec2(-26.0, 32.0), Align2::RIGHT_CENTER, "Saved", head(13.5), LIVE);
            } else { self.saved = None }
        }
        self.dropped(&ctx);
        // Redraws only when something is going on, so it costs next to nothing while the call is quiet.
        let moving = busy || self.bars.iter().rev().take(150).any(|b| b.0 > 0.004 || b.1 > 0.004);
        ctx.request_repaint_after(if moving { Duration::from_millis(50) } else if self.dirty.is_some() || self.saved.is_some() || self.told.is_some() { Duration::from_millis(300) } else if trying { Duration::from_secs(1) } else if watching { Duration::from_secs(3) } else { Duration::from_secs(10) });
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) { if self.dirty.is_some() { self.save() } self.e.stop() }
}

