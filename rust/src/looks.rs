//! Filters for the pictures (app/utils/looks.py). The sums are Pillow's, step for step, so a picture comes out as it always
//! did: tests/contract/looks_check.py lays the two side by side.
use crate::{ai::{Ai, For}, config, db::{self, open}, gallery::{self, ONE, WORK, away, ending, lock, stem}, logs::Logs, paths::{Paths, write_whole}, personas, pictures::{self, WHOLE, flat, quick, shrink, stretch, wide}, py, reply::{Answer, No, no}};
use image::{DynamicImage, RgbImage};
use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};
use std::{f64::consts::PI, fs, path::{Path, PathBuf}, sync::{Arc, Mutex, OnceLock}, time::SystemTime};

/// Their ids, their names and the group the page shows them in, in its order.
pub const LOOKS: [(&str, &str, &str); 24] = [
    ("warm", "Warm", "Colour"), ("golden", "Golden hour", "Colour"), ("rosy", "Rosy", "Colour"), ("cool", "Cool", "Colour"), ("vivid", "Vivid", "Colour"), ("soft", "Soft glow", "Colour"),
    ("cinematic", "Cinematic", "Mood"), ("dreamy", "Dreamy", "Mood"), ("sunset", "Sunset", "Mood"), ("moody", "Moody", "Mood"), ("night", "Night", "Mood"), ("neon", "Neon", "Mood"), ("y2k", "Y2K", "Mood"),
    ("film", "Film", "Film"), ("vintage", "Vintage", "Film"), ("faded", "Faded", "Film"), ("polaroid", "Polaroid", "Film"), ("disposable", "Disposable", "Film"), ("lomo", "Lomo", "Film"), ("matte", "Matte", "Film"),
    ("mono", "B&W", "Black & white"), ("noir", "Noir", "Black & white"), ("silver", "Silver", "Black & white"), ("sepia", "Sepia", "Black & white"),
];
pub fn name(look: &str) -> Option<&'static str> { LOOKS.iter().find(|l| l.0 == look).map(|l| l.1) }

type Px = [u8; 3];

/// `a` on its way to `b`, and past it when `by` is over 1.
#[inline(always)]
fn mix(a: u8, b: u8, by: f32) -> u8 {
    let v = a as f32 + by * (b as i32 - a as i32) as f32;
    // Safe: it is a number from 0 to 255 by then. `v as u8` is the same, and one at a time.
    unsafe { v.clamp(0.0, 255.0).to_int_unchecked::<i32>() as u8 }
}
#[inline(always)]
fn grey(p: Px) -> u8 { ((p[0] as u32 * 19595 + p[1] as u32 * 38470 + p[2] as u32 * 7471 + 0x8000) >> 16) as u8 }
/// Sixteen at once, their colours apart, which the processor does together.
#[inline(always)]
fn each(im: &mut [u8], f: impl Fn(Px) -> Px) {
    let (many, rest) = im.as_chunks_mut::<48>();
    for of in many {
        let (mut r, mut g, mut b) = ([0; 16], [0; 16], [0; 16]);
        for i in 0..16 { [r[i], g[i], b[i]] = [of[i * 3], of[i * 3 + 1], of[i * 3 + 2]] }
        for i in 0..16 { [r[i], g[i], b[i]] = f([r[i], g[i], b[i]]) }
        for i in 0..16 { [of[i * 3], of[i * 3 + 1], of[i * 3 + 2]] = [r[i], g[i], b[i]] }
    }
    for p in rest.as_chunks_mut().0 { *p = f(*p) }
}

// How two pictures are laid on each other.
#[inline(always)]
fn multiply(a: u8, b: u8) -> u8 { (a as i32 * b as i32 / 255) as u8 }
#[inline(always)]
fn screen(a: u8, b: u8) -> u8 { (255 - (255 - a as i32) * (255 - b as i32) / 255) as u8 }
#[inline(always)]
fn overlay(a: u8, b: u8) -> u8 { let (a, b) = (a as i32, b as i32); (if a < 128 { a * b / 127 } else { 255 - (255 - a) * (255 - b) / 127 }).clamp(0, 255) as u8 }
#[inline(always)]
fn soft_light(a: u8, b: u8) -> u8 { let (a, b) = (a as i32, b as i32); ((255 - a) * (a * b) / 65536 + a * (255 - (255 - a) * (255 - b) / 255) / 255).clamp(0, 255) as u8 }

fn curve(f: impl Fn(f64) -> f64) -> [u8; 256] { std::array::from_fn(|v| f(v as f64).round_ties_even().clamp(0.0, 255.0) as u8) }
/// Each colour through its own curve.
fn curves(im: &mut RgbImage, r: impl Fn(f64) -> f64, g: impl Fn(f64) -> f64, b: impl Fn(f64) -> f64) { along(im, &[curve(r), curve(g), curve(b)]) }
fn all(im: &mut RgbImage, f: impl Fn(f64) -> f64) { let c = curve(f); along(im, &[c, c, c]) }
fn along(im: &mut RgbImage, [r, g, b]: &[[u8; 256]; 3]) { each(im, |p| [r[p[0] as usize], g[p[1] as usize], b[p[2] as usize]]) }
/// Deeper shadows and brighter light by k, the ends left where they are.
fn s_curve(k: f64) -> impl Fn(f64) -> f64 { move |v| 255.0 * ((v / 255.0) - k * (2.0 * PI * v / 255.0).sin() / (2.0 * PI)) }

wide! {
    fn colour(im: &mut RgbImage, by: f32) { each(im, |p| { let g = grey(p); p.map(|v| mix(g, v, by)) }) }
    fn brightness(im: &mut RgbImage, by: f32) { each(im, |p| p.map(|v| mix(0, v, by))) }
    fn contrast(im: &mut RgbImage, by: f32) {
        // Few enough at once for a sum of them to fit.
        let sum: u64 = im.chunks(48 << 10).map(|of| of.as_chunks().0.iter().map(|p| grey(*p) as u32).sum::<u32>() as u64).sum();
        let mean = (sum as f64 / (im.width() as f64 * im.height() as f64) + 0.5) as u8;
        each(im, |p| p.map(|v| mix(mean, v, by)));
    }
    fn black_and_white(im: &mut RgbImage) { each(im, |p| [grey(p); 3]) }
}

/// From one colour in the dark to another in the light, by way of a third if there is one.
fn ramp(dark: Px, mid: Option<Px>, light: Px) -> [Px; 256] {
    let go = |a: Px, b: Px, i: usize, n: i32| std::array::from_fn(|c| (a[c] as i32 + (i as i32 * (b[c] as i32 - a[c] as i32)).div_euclid(n)) as u8);
    std::array::from_fn(|i| match mid { _ if i == 255 => light, None => go(dark, light, i, 255), Some(m) if i < 127 => go(dark, m, i, 127), Some(m) => go(m, light, i - 127, 128) })
}
wide! {
    fn painted(im: &mut RgbImage, dark: Px, mid: Option<Px>, light: Px) { let r = ramp(dark, mid, light); each(im, |p| r[grey(p) as usize]) }
}
#[inline(always)]
fn lit(p: Px, by: Px, how_much: f32) -> Px { std::array::from_fn(|c| mix(p[c], soft_light(p[c], by[c]), how_much)) }
wide! {
    /// How a grade changes a mood: the shadows towards one colour and the light towards another, what is in the picture kept.
    fn tone(im: &mut RgbImage, dark: Px, mid: Option<Px>, light: Px, by: f32) { let r = ramp(dark, mid, light); each(im, |p| lit(p, r[grey(p) as usize], by)) }
}

/// Straight from one to the next.
fn straight(x: f64) -> f64 { (1.0 - x.abs()).max(0.0) }
fn summed(k: &[i32], of: impl Iterator<Item = u8>) -> u8 { (((1 << 21) + k.iter().zip(of).map(|(k, v)| k * v as i32).sum::<i32>()) >> 22).clamp(0, 255) as u8 }

wide! {
    /// Darker towards the corners.
    fn vignette(im: &mut RgbImage, amount: f64) {
        const SIDE: usize = 256;
        let shade: [u8; 256] = std::array::from_fn(|v| 255 - (amount * 255.0 * ((v as f64 - 60.0).max(0.0) / 195.0).powf(1.8)) as u8);
        let (w, h) = (im.width() as usize, im.height() as usize);
        let (across, down) = (stretch(SIDE, w, 1.0, straight), stretch(SIDE, h, 1.0, straight));
        let rows: Vec<Vec<u8>> = (0..SIDE).map(|y| {
            let round: Vec<u8> = (0..SIDE).map(|x| { let (x, y) = (x as f64 - 128.0, y as f64 - 128.0); ((x * x + y * y) * 2.0).sqrt().min(255.0) as u8 }).collect();
            across.iter().map(|(first, k)| summed(k, round[*first..].iter().copied())).collect()
        }).collect();
        for ((first, k), row) in down.iter().zip(im.chunks_exact_mut(w * 3)) {
            for (x, p) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let s = shade[summed(k, rows[*first..].iter().map(|r| r[x])) as usize];
                *p = p.map(|v| multiply(v, s));
            }
        }
    }
}

wide! {
    /// A wash of colour down the picture, one at the top to another at its foot.
    fn sky(im: &mut RgbImage, top: Px, foot: Px, by: f32) {
        let (r, w) = (ramp(top, None, foot), im.width() as usize);
        let down = stretch(256, im.height() as usize, 1.0, straight);
        for ((first, k), row) in down.iter().zip(im.chunks_exact_mut(w * 3)) {
            let c = r[summed(k, *first as u8..=255) as usize];
            each(row, |p| lit(p, c, by));
        }
    }
}

wide! {
    /// The grain of film. It is never the same twice.
    fn grain(im: &mut RgbImage, amount: f64) {
        let mut seed = [0; 8];
        let _ = getrandom::fill(&mut seed);
        let mut state = u64::from_le_bytes(seed) | 1;
        let mut next = move || { state ^= state << 13; state ^= state >> 7; state ^= state << 17; state };
        let spread = 28.0 + 30.0 * amount;
        // Working out one takes long, so there are this many, taken in no order.
        let specks: Vec<u8> = (0..1 << 15).flat_map(|_| {
            let (a, b) = ((next() >> 11) as f64 / (1u64 << 53) as f64, (next() >> 11) as f64 / (1u64 << 53) as f64);
            let far = (-2.0 * (1.0 - a).ln()).sqrt();
            [far * (2.0 * PI * b).cos(), far * (2.0 * PI * b).sin()].map(|n| (128.0 + spread * n) as u8)
        }).collect();
        let by = (0.35 * amount).min(1.0) as f32;
        for four in im.as_mut().chunks_mut(12) {
            let which = next().wrapping_mul(0x2545_f491_4f6c_dd1d);
            for (i, p) in four.as_chunks_mut::<3>().0.iter_mut().enumerate() { let n = specks[(which >> (16 * i)) as u16 as usize]; *p = p.map(|v| mix(v, overlay(v, n), by)) }
        }
    }
}

wide! {
    /// A soft bloom: the light of it, spread out over it.
    fn glow(im: &mut RgbImage, by: f32) {
        let spread = blurred(im, (im.width().min(im.height()) / 50).max(2) as f32);
        for (v, s) in im.iter_mut().zip(spread) { *v = mix(*v, screen(*v, s), by) }
    }
}

/// Three box blurs one after another, which come close to a real one.
fn blurred(im: &RgbImage, radius: f32) -> Vec<u8> {
    let s = radius * radius / 3.0;
    let l = (((12.0 * s as f64 + 1.0).sqrt() as f32 as f64 - 1.0) / 2.0).floor() as f32;
    let wide = l + (2.0 * l + 1.0) * (l * (l + 1.0) - 3.0 * s) / (6.0 * (s - (l + 1.0) * (l + 1.0)));
    let (w, h) = (im.width() as usize, im.height() as usize);
    across(&across(im.as_raw(), w, h, wide), h, w, wide)
}

wide! {
    /// Its rows blurred, and turned into columns.
    fn across(data: &[u8], w: usize, h: usize, wide: f32) -> Vec<u8> {
        /// So many rows are done before they are laid down, side by side.
        const ROWS: usize = 16;
        let r = wide as usize;
        let whole = ((1 << 24) as f32 / (wide * 2.0 + 1.0)) as u32;
        let edge = ((1 << 24) - (r as u32 * 2 + 1) * whole) / 2;
        let mut out = vec![0; data.len()];
        // A row with its ends drawn out on both sides, so that nothing has to look where it ends.
        let (mut line, mut done) = (vec![[0u8; 3]; w + 2 * r + 2], vec![[0u8; 3]; ROWS * w]);
        for (n, rows) in data.chunks(ROWS * w * 3).enumerate() {
            for (row, done) in rows.chunks_exact(w * 3).zip(done.chunks_exact_mut(w)) {
                done.copy_from_slice(row.as_chunks().0);
                for _ in 0..3 {
                    line[..=r].fill(done[0]);
                    line[r + 1..][..w].copy_from_slice(done);
                    line[r + 1 + w..].fill(done[w - 1]);
                    let mut sum = [0u32; 3];
                    for p in &line[..2 * r + 1] { for c in 0..3 { sum[c] += p[c] as u32 } }
                    for (((to, goes), comes), after) in done.iter_mut().zip(&line).zip(&line[2 * r + 1..]).zip(&line[(2 * r + 2).min(w + 2 * r + 1)..]) {
                        for c in 0..3 {
                            sum[c] = sum[c] + comes[c] as u32 - goes[c] as u32;
                            to[c] = ((sum[c] * whole + (goes[c] as u32 + after[c] as u32) * edge + (1 << 23)) >> 24) as u8;
                        }
                    }
                }
            }
            let many = rows.len() / (w * 3);
            for x in 0..w { for y in 0..many { out[(x * h + n * ROWS + y) * 3..][..3].copy_from_slice(&done[y * w + x]) } }
        }
        out
    }
}

/// The whole of a look on a picture.
fn put(im: &mut RgbImage, look: &str) {
    let same = |v: f64| v;
    match look {
        "warm" => { curves(im, |v| v * 1.06 + 6.0, |v| v * 1.01 + 2.0, |v| v * 0.88); colour(im, 1.08) }
        "golden" => { curves(im, |v| v * 1.08 + 10.0, |v| v * 1.02 + 5.0, |v| v * 0.8); contrast(im, 1.05); glow(im, 0.22) }
        "rosy" => { curves(im, |v| v * 1.05 + 8.0, |v| v * 0.97, |v| v * 1.02 + 6.0); colour(im, 1.05) }
        "cool" => { curves(im, |v| v * 0.92, |v| v + 2.0, |v| v * 1.08 + 8.0); colour(im, 0.96) }
        "vivid" => { colour(im, 1.4); contrast(im, 1.12) }
        "soft" => { glow(im, 0.55); contrast(im, 0.94) }
        // A film still: teal in the shadows, orange where the light and the skin are.
        "cinematic" => { tone(im, [0, 90, 110], None, [255, 175, 110], 0.85); all(im, s_curve(0.25)); colour(im, 0.92); vignette(im, 0.3) }
        // A daydream: a haze of light, lavender and pink through it.
        "dreamy" => {
            let lift = |v: f64| 28.0 + v * 0.86;
            glow(im, 0.7);
            curves(im, |v| lift(v) * 1.03 + 4.0, lift, |v| lift(v) * 1.05 + 8.0);
            colour(im, 0.85);
            contrast(im, 0.92)
        }
        // The light at the end of the day: orange from the top, pink and purple at the foot.
        "sunset" => { sky(im, [255, 140, 60], [170, 70, 160], 0.85); curves(im, |v| v * 1.04 + 4.0, same, |v| v * 0.94); colour(im, 1.1); glow(im, 0.18) }
        // An overcast afternoon: dark and muted, a cold teal in the shadows.
        "moody" => { tone(im, [10, 55, 55], None, [225, 220, 205], 0.7); all(im, s_curve(0.35)); brightness(im, 0.88); colour(im, 0.6); vignette(im, 0.5) }
        "night" => { let s = s_curve(0.3); curves(im, |v| s(v) * 0.85, |v| s(v) * 0.92, |v| s(v) * 1.04 + 6.0); brightness(im, 0.9); vignette(im, 0.45) }
        // A club at night: purple shadows, cyan light, pink between.
        "neon" => { tone(im, [80, 0, 120], Some([255, 60, 170]), [0, 235, 255], 0.9); colour(im, 1.3); contrast(im, 1.08) }
        // A digital camera's flash: cold, the blacks crushed, the light blooming.
        "y2k" => { let s = s_curve(0.4); curves(im, |v| s(v) * 0.94, |v| s(v) + 2.0, |v| s(v) * 1.08 + 10.0); colour(im, 1.1); glow(im, 0.25); vignette(im, 0.2) }
        "film" => { let s = s_curve(0.22); curves(im, |v| s(v) * 0.98 + 4.0, |v| s(v) + 6.0, |v| s(v) * 0.95 + 10.0); colour(im, 0.9); grain(im, 0.8) }
        "vintage" => { curves(im, |v| 26.0 + v * 0.89, |v| 20.0 + v * 0.84, |v| 30.0 + v * 0.7); colour(im, 0.78); vignette(im, 0.35); grain(im, 0.5) }
        "faded" => { all(im, |v| 24.0 + v * 0.86); colour(im, 0.82) }
        // An instant photo: cyan in the shadows, cream in the light.
        "polaroid" => { tone(im, [40, 80, 90], None, [255, 240, 205], 0.75); all(im, |v| 20.0 + v * 0.88); colour(im, 0.85); glow(im, 0.15) }
        // A disposable camera with its flash on: warm, heavy grain, dark corners.
        "disposable" => { let s = s_curve(0.3); curves(im, |v| s(v) * 1.04 + 6.0, |v| s(v) + 3.0, |v| s(v) * 0.88); colour(im, 1.15); grain(im, 0.95); vignette(im, 0.35) }
        "lomo" => { let s = s_curve(0.45); curves(im, &s, |v| s(v) * 1.02, |v| 22.0 + v * 0.82); colour(im, 1.35); vignette(im, 0.7) }
        "matte" => { all(im, |v| 30.0 + v * 0.8); colour(im, 0.85) }
        "mono" => { black_and_white(im); contrast(im, 1.1) }
        "noir" => { black_and_white(im); all(im, s_curve(0.5)); contrast(im, 1.25); vignette(im, 0.6) }
        "silver" => { black_and_white(im); all(im, |v| 18.0 + v * 0.93); painted(im, [14, 17, 22], None, [250, 252, 255]); glow(im, 0.3) }
        "sepia" => { black_and_white(im); contrast(im, 1.05); painted(im, [38, 24, 12], Some([165, 120, 78]), [255, 240, 210]); vignette(im, 0.25) }
        _ => {}
    }
}

wide! {
    fn between(im: &mut RgbImage, base: &RgbImage, by: f32) { for (d, b) in im.iter_mut().zip(base.iter()) { *d = mix(*b, *d, by) } }
}

/// The picture with this look on it, as strong as asked, from 0 to 1. What can be seen through stays so.
pub fn apply(im: DynamicImage, look: &str, strength: f64) -> DynamicImage {
    if strength <= 0.0 || name(look).is_none() || im.width() == 0 || im.height() == 0 { return im }
    let clear = im.color().has_alpha().then(|| im.to_rgba8());
    let mut done = im.into_rgb8();
    let base = (strength < 1.0).then(|| done.clone());
    put(&mut done, look);
    if let Some(base) = base { between(&mut done, &base, strength as f32) }
    let Some(mut with) = clear else { return done.into() };
    for (to, p) in with.pixels_mut().zip(done.pixels()) { to.0[..3].copy_from_slice(&p.0) }
    with.into()
}

// ── What Settings says ──

/// What the AI may put on a picture as it sends it.
const TOUCHES: [&str; 6] = ["caption", "big_text", "time", "day", "emoji", "look"];

fn number(v: &Value, none: f64, least: f64, most: f64) -> f64 { py::float(v).map_or(none, |n| least.max(most.min(n))) }
fn texts(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter(|v| py::truthy(v)).map(py::text).collect() }

/// What is put on a new picture.
pub struct Auto { pub mode: String, pub look: String, pub looks: Vec<String>, pub strength: f64, pub vary: f64 }
pub fn auto(p: &Paths, who: &str) -> Auto {
    let a = config::scoped(p, who).map(|(_, c)| c["bot"]["pictures"]["auto_look"].clone()).unwrap_or_default();
    let (mode, look) = (py::text_or_empty(&a["mode"]).trim().to_lowercase(), py::text_or_empty(&a["look"]));
    Auto {
        mode: if ["one", "random", "ai"].contains(&&mode[..]) { mode } else { "off".into() },
        look: if name(&look).is_some() { look } else { "warm".into() },
        looks: texts(&a["looks"]).into_iter().filter(|l| name(l).is_some()).collect(),
        strength: number(&a["strength"], 0.7, 0.05, 1.0),
        vary: number(&a["vary"], 0.1, 0.0, 0.5),
    }
}

impl Auto {
    /// How strong it is this time: not every one the same.
    pub fn varied(&self) -> f64 { py::rounded((self.strength + self.vary * (chance() * 2.0 - 1.0)).clamp(0.05, 1.0), 2) }
    /// For a new one, when no model has to be asked.
    pub fn pick(&self) -> Option<(&'static str, f64)> {
        let by_id = |id: &str| LOOKS.iter().map(|l| l.0).find(|l| *l == id);
        let look = match &self.mode[..] { "one" => by_id(&self.look), "random" if self.looks.is_empty() => Some(LOOKS[(chance() * LOOKS.len() as f64) as usize].0), "random" => by_id(&self.looks[(chance() * self.looks.len() as f64) as usize]), _ => None }?;
        Some((look, self.varied()))
    }
}
/// From 0 up to 1.
fn chance() -> f64 { getrandom::u64().unwrap_or(1 << 63) as f64 / 18_446_744_073_709_551_616.0 * 0.999_999 }

/// The filters there are, what the AI may add as it sends a picture, and what Settings says about both.
pub fn list(p: &Paths, who: &str) -> Answer {
    let (auto, t) = (auto(p, who), config::scoped(p, who).map(|(_, c)| c["bot"]["pictures"]["touches"].clone()).unwrap_or_default());
    Ok(json!({
        "looks": LOOKS.map(|(id, name, group)| json!({ "id": id, "name": name, "group": group })), "kinds": TOUCHES,
        "auto": { "mode": auto.mode, "look": auto.look, "looks": auto.looks, "strength": auto.strength, "vary": auto.vary },
        "touches": { "accounts": texts(&t["accounts"]), "chance": number(&t["chance"], 0.5, 0.0, 1.0),
            "kinds": t["kinds"].as_array().map_or_else(|| TOUCHES.to_vec(), |k| k.iter().filter_map(|k| TOUCHES.into_iter().find(|t| k == t)).collect()) },
    }).into())
}

// ── Before it is put on ──

type Small = Arc<OnceLock<Option<DynamicImage>>>;
type From = (PathBuf, SystemTime, u64, u32);
/// The page shows every filter on one picture at once: that is read once. The last few stay for when the strength is moved.
static SMALL: Mutex<Vec<(From, Small)>> = Mutex::new(Vec::new());

/// A small one to show, with this look on it.
fn preview(from: From, read: impl FnOnce() -> Option<Vec<u8>>, look: &str, strength: f64) -> Result<Vec<u8>, String> {
    let (wide, small) = (from.3, {
        let mut all = lock(&SMALL);
        let had = all.iter().position(|(f, _)| *f == from).map(|i| all.remove(i).1).unwrap_or_default();
        all.push((from, had.clone()));
        if all.len() > 4 { all.remove(0); }
        had
    });
    let small = small.get_or_init(|| Some(fit(pictures::open(&read()?, wide * 2).ok()?, wide)));
    let p = apply(small.clone().ok_or("it could not be read as a picture")?, look, strength.clamp(0.0, 1.0));
    quick(&flat(p).into_rgb8(), 84)
}

/// As wide as this at most, and no more than three times as high, in its own shape.
fn fit(p: DynamicImage, wide: u32) -> DynamicImage {
    let (w, h, wide) = (p.width() as f64, p.height() as f64, wide as f64);
    let (high, shape) = (wide * 3.0, w / h);
    if wide >= w && high >= h { return p }
    let near = |n: f64, off: &dyn Fn(f64) -> f64| if off(n.ceil()) < off(n.floor()) { n.ceil() } else { n.floor() }.max(1.0) as u32;
    if wide / high >= shape { shrink(&p, near(high * shape, &|n| (shape - n / high).abs()), high as u32) }
    else { shrink(&p, wide as u32, near(wide / shape, &|n| if n == 0.0 { 0.0 } else { (shape - wide / n).abs() })) }
}
fn wide(w: i64) -> u32 { w.clamp(64, 1200) as u32 }

/// One of the pictures with a look on it. It is made from the original, so what is on it by now doesn't matter.
pub async fn on_one(p: Paths, who: String, id: String, look: String, strength: f64, w: i64) -> Result<Vec<u8>, No> {
    if !look.is_empty() && name(&look).is_none() { return no(400, "no such look") }
    let _turn = WORK.acquire().await;
    away(move || {
        let who = gallery::whose(&p, &who)?;
        let folder = personas::pictures(&p, &who);
        let Some(file) = Some(&id).filter(|i| !i.is_empty()).and_then(|i| gallery::find(&folder, "", i)).filter(|f| !gallery::is_video(f)) else { return no(404, "picture not found") };
        let from = original(&p, &db::pictures(&open(&p), &who).remove(&file).unwrap_or_default().original).unwrap_or_else(|| folder.join(&file));
        let Ok(m) = fs::metadata(&from) else { return no(404, "picture not found") };
        preview((from.clone(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), wide(w)), || fs::read(from).ok(), &look, strength).or_else(|e| no(500, e))
    }).await
}

/// A made-up one, for when there is none to show it on: a sunset over hills, and someone in front of them.
pub async fn on_none(look: String, strength: f64, w: i64) -> Result<Vec<u8>, No> {
    if !look.is_empty() && name(&look).is_none() { return no(400, "no such filter") }
    let _turn = WORK.acquire().await;
    away(move || preview((PathBuf::new(), SystemTime::UNIX_EPOCH, 0, wide(w)), || Some(include_bytes!("sample.jpg").to_vec()), &look, strength).or_else(|e| no(500, e))).await
}

// ── Putting it on ──

fn kept(p: &Paths) -> PathBuf { p.config("pictures_originals") }
fn original(p: &Paths, file: &str) -> Option<PathBuf> { Some(kept(p).join(file)).filter(|f| gallery::plain(file) && f.is_file()) }

/// What a look is made from is kept, by what is in it: the same picture twice is one file.
fn keep(p: &Paths, data: &[u8], ending: &str) -> Result<String, String> {
    let sum: String = Sha1::digest(data).iter().take(12).map(|b| format!("{b:02x}")).collect();
    let (name, path) = (format!("{sum}.{ending}"), kept(p).join(format!("{sum}.{ending}")));
    if !path.exists() { write_whole(&path, data).map_err(|e| py::os_error(&e))? }
    Ok(name)
}

/// One that has a look on it: it is another file now.
pub struct Dressed { pub name: String, pub id: String, pub strength: f64 }

/// Puts a look on one, made from the original, or takes it off again with "". It has another name afterwards only when it has
/// to be another kind of file: a GIF comes out a PNG.
pub fn dress(p: &Paths, who: &str, file: &str, look: &str, strength: f64) -> Result<Dressed, String> {
    let (folder, why) = (personas::pictures(p, who), |e: std::io::Error| py::os_error(&e));
    let path = folder.join(file);
    let Some(m) = fs::metadata(&path).ok().filter(|m| m.is_file()) else { return Err("picture not found".into()) };
    if gallery::is_video(file) { return Err("videos can't take a filter".into()) }
    let (id, row) = (gallery::id(&path, &m), db::pictures(&open(p), who).remove(file).unwrap_or_default());
    let before = original(p, &row.original);
    if before.is_none() && look.is_empty() { return if row.look.is_empty() { Ok(Dressed { name: file.into(), id, strength: 0.0 }) } else { Err("its original is gone, so the filter can't be removed".into()) } }
    let from: &Path = before.as_deref().unwrap_or(&path);
    let (data, kind) = (fs::read(from).map_err(why)?, ending(&from.to_string_lossy()));
    let made = if look.is_empty() { None } else {
        if pictures::moves(std::io::Cursor::new(&data)) { return Err("animated pictures can't take a filter".into()) }
        Some(pictures::save(apply(pictures::open(&data, WHOLE)?, look, strength), &kind, pictures::colours(&data).as_deref())?)
    };
    let original = if before.is_some() { row.original } else { keep(p, &data, &kind)? };
    let (data, kind) = made.map_or((data, kind), |(d, k)| (d, k.into()));
    let _one = lock(&ONE);
    // That took a while: others may have gone, and it has another number.
    let Some(now) = gallery::find(&folder, "", &id) else { return Err("picture not found".into()) };
    let mut new = if ending(&now) == kind { now.clone() } else { format!("{}.{kind}", stem(&now)) };
    if new != now && folder.join(&new).exists() { new = format!("IMG_{}.{kind}", gallery::next(&folder)) }
    write_whole(&folder.join(&new), data).map_err(why)?;
    if new != now { let _ = fs::remove_file(folder.join(&now)); }
    gallery::forget(p, &id);
    let id = fs::metadata(folder.join(&new)).map(|m| gallery::id(&folder.join(&new), &m)).map_err(why)?;
    let strength = if look.is_empty() { 0.0 } else { py::rounded(strength, 2) };
    db::picture_dressed(p, who, &now, &new, (look, strength, &original)).map_err(|e| e.to_string())?;
    Ok(Dressed { name: new, id, strength })
}
pub fn put_on(p: &Paths, who: &str, file: &str, look: &str, strength: f64) -> Result<(String, f64), String> { dress(p, who, file, look, strength).map(|d| (d.name, d.strength)) }

/// Puts a look on some of them, one after another.
pub async fn put_on_these(p: Paths, logs: Arc<Logs>, who: String, b: Value) -> Answer {
    let Some(items) = b["items"].as_array().filter(|i| !i.is_empty()).cloned() else { return no(400, "which pictures?") };
    let look = py::text_or_empty(&b["look"]);
    if !look.is_empty() && name(&look).is_none() { return no(400, "no such look") }
    let Some(strength) = b.get("strength").map_or(Some(0.7), py::float).map(|s| 0.05f64.max(1f64.min(s))) else { return no(400, "strength is a number from 0 to 1") };
    if items.iter().any(|i| !i.is_object()) { return no(400, "items must be objects") }
    let q = p.clone();
    let (who, files, missing) = away(move || {
        let who = gallery::whose(&q, &who)?;
        let (folder, mut files, mut missing) = (personas::pictures(&q, &who), Vec::new(), Vec::new());
        for i in &items {
            let (name, id) = (py::text_or_empty(&i["name"]), py::text_or_empty(&i["id"]));
            match gallery::find(&folder, &name, &id) { Some(f) => if !files.contains(&f) { files.push(f) }, None => missing.push(if name.is_empty() { id } else { name }) }
        }
        Ok((who, files, missing))
    }).await?;
    let (mut results, mut done) = (Vec::new(), 0);
    for f in files {
        let _turn = WORK.acquire().await;
        let (p, who, look) = (p.clone(), who.clone(), look.clone());
        results.push(away(move || Ok(match put_on(&p, &who, &f, &look, strength) { Ok((name, s)) => json!({ "name": name, "look": look, "strength": s }), Err(e) => json!({ "name": f, "error": e }) })).await?);
        if results.last().is_some_and(|r| r["error"].is_null()) { done += 1 }
    }
    if done > 0 {
        let many = format!("{done} picture{}", if done == 1 { "" } else { "s" });
        logs.add("pictures", &match name(&look) { Some(n) => format!("Added the {n} filter to {many}."), None => format!("Removed the filter from {many}.") }, None);
    }
    Ok(json!({ "ok": true, "results": results, "missing": missing }).into())
}

// ── Asking which ──

/// A look a model named, by its id or by the name the page shows.
fn meant(said: &str) -> Option<&'static str> {
    let said = said.trim().to_lowercase();
    let said = match &said[..] { "black and white" | "bw" => "mono", "golden_hour" => "golden", "soft_glow" => "soft", s => s };
    LOOKS.iter().find(|l| l.0 == said || l.1.to_lowercase() == said).map(|l| l.0)
}

/// The look that suits a picture, going by what is in it: none when nobody can say.
pub async fn suits(ai: &Ai, who: &str, seen: &str) -> Option<&'static str> {
    let all = LOOKS.map(|(id, name, _)| format!("{id} ({name})")).join(", ");
    let ask = [
        json!({ "role": "system", "content": "You pick a photo filter. You answer with one JSON object and nothing else." }),
        json!({ "role": "user", "content": format!("A photo: {}\nWhich one of these filters suits it best: {all}?\nAnswer exactly: {{\"look\": \"<id>\"}}", if seen.is_empty() { "a selfie" } else { seen }) }),
    ];
    let f = For { job: "small", persona: who, account: "pictures", chat: "", hurry: false, first: None, turn: 0 };
    let said = ai.chat(&f, &ask, Some(40), Map::from_iter([("temperature".into(), 0.8.into())])).await.ok()?;
    meant(&py::text_or_empty(py::object_in(&said.text)?.get("look")?))
}

/// The one the AI would put on a picture, to look at first.
pub async fn suggested(p: Paths, ai: Arc<Ai>, who: String, b: Value) -> Answer {
    let (who, seen) = away(move || {
        let who = gallery::whose(&p, &who)?;
        let Some(file) = gallery::find(&personas::pictures(&p, &who), &py::text_or_empty(&b["name"]), &py::text_or_empty(&b["id"])) else { return no(404, "picture not found") };
        let seen = db::pictures(&open(&p), &who).remove(&file).unwrap_or_default().description;
        if seen.is_empty() { no(409, "describe the picture first: the AI picks from what it shows") } else { Ok((who, seen)) }
    }).await?;
    match suits(&ai, &who, &seen).await { Some(l) => Ok(json!({ "ok": true, "look": l, "name": name(l) }).into()), None => no(502, "the AI could not be asked") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn what_a_model_calls_them() {
        assert_eq!(["noir", " Golden Hour ", "b&w", "black and white", "soft_glow", "", "sparkle"].map(meant), [Some("noir"), Some("golden"), Some("mono"), Some("mono"), Some("soft"), None, None]);
    }

    #[test]
    fn its_own_shape() {
        let size = |w, h, to| { let p = fit(DynamicImage::new_rgb8(w, h), to); (p.width(), p.height()) };
        assert_eq!([size(1600, 1200, 360), size(100, 90, 360), size(100, 4000, 360), size(1200, 1601, 64), size(5000, 1, 64)], [(360, 270), (100, 90), (27, 1080), (64, 85), (64, 1)]);
    }

    #[test]
    fn on_and_off_again() {
        let p = Paths { data: std::env::temp_dir().join(format!("looks-{}", std::process::id())) };
        let _ = fs::remove_dir_all(&p.data);
        let on = personas::pictures(&p, personas::DEFAULT);
        fs::create_dir_all(&on).unwrap();
        let im = DynamicImage::from(RgbImage::from_fn(60, 40, |x, y| Rgb([x as u8 * 4, y as u8 * 6, 90])));
        for (n, kind) in ["png", "jpg", "webp"].iter().enumerate() { fs::write(on.join(format!("IMG_{}.{kind}", n + 1)), pictures::save(im.clone(), kind, None).unwrap().0).unwrap(); }
        im.save(on.join("IMG_4.gif")).unwrap();
        // One that was put there by hand already has the name it would get.
        fs::write(on.join("IMG_4.png"), "mine").unwrap();
        let read = |f: &str| fs::read(on.join(f)).unwrap();
        let before = ["IMG_1.png", "IMG_2.jpg", "IMG_3.webp", "IMG_4.gif"].map(read);
        assert_eq!(put_on(&p, "default", "IMG_1.png", "noir", 0.456), Ok(("IMG_1.png".into(), 0.46)));
        assert_eq!(put_on(&p, "default", "IMG_2.jpg", "warm", 1.0), Ok(("IMG_2.jpg".into(), 1.0)));
        assert_eq!(put_on(&p, "default", "IMG_3.webp", "warm", 1.0), Ok((if cfg!(feature = "webp") { "IMG_3.webp" } else { "IMG_3.png" }.into(), 1.0)));
        assert_eq!(put_on(&p, "default", "IMG_4.gif", "mono", 1.0), Ok(("IMG_5.png".into(), 1.0)));
        assert!(!on.join("IMG_4.gif").exists() && read("IMG_4.png") == b"mine" && read("IMG_1.png") != before[0]);
        assert_eq!(pictures::open(&read("IMG_1.png"), WHOLE).unwrap(), apply(im, "noir", 0.456));
        assert_eq!(fs::read_dir(kept(&p)).unwrap().count(), 4);
        assert_eq!(put_on(&p, "default", "IMG_9.png", "mono", 1.0), Err("picture not found".into()));
        assert_eq!(put_on(&p, "default", "IMG_4.png", "", 1.0), Ok(("IMG_4.png".into(), 0.0)));
        assert!(put_on(&p, "default", "IMG_4.png", "mono", 1.0).is_err());
        // Without its row nobody knows what it was made from: it is the same as one that never had a look.
        assert_eq!(put_on(&p, "default", "IMG_1.png", "", 1.0), Ok(("IMG_1.png".into(), 0.0)));
    }
}
