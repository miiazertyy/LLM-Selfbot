//! Pictures on their way to a model that looks at them (app/utils/ai.py): always one still JPEG. The bytes of a sticker or
//! a moving one, as they come, are turned away as "invalid image data".
use crate::{ai::{Ai, Fail, For}, http};
use base64::{Engine, prelude::BASE64_STANDARD};
use image::{AnimationDecoder, DynamicImage, GrayImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgb, RgbImage, RgbaImage, codecs::{gif::GifDecoder, jpeg::JpegEncoder, png::{CompressionType, FilterType as PngFilter, PngDecoder, PngEncoder}, webp::WebPDecoder}};
use jpeg_decoder::PixelFormat;
use jpeg_encoder::{ColorType, SamplingFactor};
use serde_json::{Map, Value, json};
use std::{io::{BufRead, Cursor, Seek}, time::Duration};
use tokio::task::spawn_blocking;

/// The biggest that Groq takes.
const MOST: usize = 20 << 20;
/// The longest side worth sending: the models make anything bigger smaller themselves, after all of it went up.
const SIDE: u32 = 2048;
/// What one may need in memory to be read: a tiny file can say it is as big as a house.
const ROOM: u64 = 400 << 20;
/// Said along with a conversation whose picture was written into it.
pub const SEEN: &str = " Images sent to you appear as '[Image of ...]', treat that description as an image you can actually see.";

pub fn unbase64(text: &str) -> Option<Vec<u8>> { BASE64_STANDARD.decode(text.trim()).ok() }

/// The first frame of any picture as a JPEG, smaller and plainer until it fits.
pub fn still(data: &[u8]) -> Result<Vec<u8>, String> {
    let why = |e: image::ImageError| e.to_string();
    let mut r = ImageReader::new(Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(ROOM);
    r.limits(limits);
    let mut p = r.decode().map_err(why)?;
    if p.width().max(p.height()) > SIDE { p = within(&p, SIDE) }
    p = flat(p);
    let mut quality = 85;
    loop {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, quality).encode_image(&p).map_err(why)?;
        if out.len() <= MOST { return Ok(out) }
        if quality > 40 { quality -= 15 } else { p = shrink(&p, p.width() / 2, p.height() / 2) }
    }
}

/// A picture, the first of a moving one, turned the way it is looked at. When it is wanted small, with its shorter side at
/// least this long, a photo is read small as well: in half the time, and in a little of the memory.
pub fn open(data: &[u8], least: u32) -> Result<DynamicImage, String> {
    let why = |e: image::ImageError| e.to_string();
    let mut d = ImageReader::new(Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?.into_decoder().map_err(why)?;
    if d.total_bytes() > ROOM { return Err("it is too big".into()) }
    let (turned, (w, h)) = (d.orientation().map_err(why)?, d.dimensions());
    let small = if data.starts_with(b"\xff\xd8") && w.min(h) / 2 >= least { a_part(data, (w, h), least) } else { None };
    let mut p = match small { Some(p) => p, None => DynamicImage::from_decoder(d).map_err(why)? };
    p.apply_orientation(turned);
    Ok(p)
}

fn a_part(data: &[u8], (w, h): (u32, u32), least: u32) -> Option<DynamicImage> {
    let to = |n: u32| (n as u64 * least as u64).div_ceil(w.min(h) as u64) as u16;
    let mut d = jpeg_decoder::Decoder::new(data);
    let (w, h) = d.scale(to(w), to(h)).ok()?;
    let p = d.decode().ok()?;
    match d.info()?.pixel_format {
        PixelFormat::RGB24 => RgbImage::from_raw(w.into(), h.into(), p).map(Into::into),
        PixelFormat::L8 => GrayImage::from_raw(w.into(), h.into(), p).map(Into::into),
        _ => None,
    }
}

/// No longer than this on either side, in its own shape.
fn within(p: &DynamicImage, side: u32) -> DynamicImage {
    let by = side as f64 / p.width().max(p.height()) as f64;
    shrink(p, (p.width() as f64 * by).round() as u32, (p.height() as f64 * by).round() as u32)
}

/// Work on many pixels, built twice: for any processor, and by the wide instructions of those that have them, which most from
/// after 2013 do. It takes about half as long there.
macro_rules! wide {
    ($($(#[$about:meta])* fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)? $body:block)+) => {$(
        $(#[$about])*
        fn $name($($a: $t),*) $(-> $r)? {
            #[inline(always)]
            fn go($($a: $t),*) $(-> $r)? $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                fn wider($($a: $t),*) $(-> $r)? { go($($a),*) }
                // Safe: it is asked first.
                if is_x86_feature_detected!("avx2") { return unsafe { wider($($a),*) } }
            }
            go($($a),*)
        }
    )+};
}
pub(crate) use wide;

/// Which of `from` places, and how much of each, make up each of `to`, in 22 bits, by a filter that looks this far. All of it
/// is Pillow's: a picture comes out as it always did, to the pixel.
pub(crate) fn stretch(from: usize, to: usize, reach: f64, filter: impl Fn(f64) -> f64) -> Vec<(usize, Vec<i32>)> {
    let scale = from as f64 / to as f64;
    let (wide, by) = (scale.max(1.0) * reach, 1.0 / scale.max(1.0));
    (0..to).map(|x| {
        let at = (x as f64 + 0.5) * scale;
        let (first, last) = ((at - wide + 0.5).max(0.0) as usize, ((at + wide + 0.5) as usize).min(from));
        let k: Vec<f64> = (first..last).map(|i| filter((i as f64 - at + 0.5) * by)).collect();
        let sum: f64 = k.iter().sum();
        (first, k.iter().map(|w| { let w = w / sum * (1 << 22) as f64; (if w < 0.0 { w - 0.5 } else { w + 0.5 }) as i32 }).collect())
    }).collect()
}
fn lanczos(x: f64) -> f64 {
    let sinc = |x: f64| if x == 0.0 { 1.0 } else { let x = x * std::f64::consts::PI; x.sin() / x };
    if (-3.0..3.0).contains(&x) { sinc(x) * sinc(x / 3.0) } else { 0.0 }
}

wide! {
    /// Its rows as columns.
    fn turned(data: &[[u8; 4]], w: usize, h: usize) -> Vec<[u8; 4]> {
        let mut out = vec![[0; 4]; data.len()];
        // In squares, so that both ends of it stay near.
        for y in (0..h).step_by(16) { for x in (0..w).step_by(16) {
            for y in y..(y + 16).min(h) { for x in x..(x + 16).min(w) { out[x * h + y] = data[y * w + x] } }
        } }
        out
    }

    /// Each new row, out of the old ones that make it up.
    fn rows(data: &[[u8; 4]], w: usize, of: &[(usize, Vec<i32>)]) -> Vec<[u8; 4]> {
        let (mut out, mut sum) = (vec![[0; 4]; w * of.len()], vec![[0i32; 4]; w]);
        for ((first, k), to) in of.iter().zip(out.chunks_exact_mut(w)) {
            sum.fill([1 << 21; 4]);
            for (k, row) in k.iter().zip(data[first * w..].chunks_exact(w)) { for (s, p) in sum.iter_mut().zip(row) { for c in 0..4 { s[c] += k * p[c] as i32 } } }
            for (to, s) in to.iter_mut().zip(&sum) { *to = s.map(|v| (v >> 22).clamp(0, 255) as u8) }
        }
        out
    }
}

/// Made this big, as Pillow's LANCZOS does it.
pub fn shrink(p: &DynamicImage, w: u32, h: u32) -> DynamicImage {
    if (w, h) == (p.width(), p.height()) { return p.clone() }
    let (kind, w, h, mut from) = (p.color(), w.max(1) as usize, h.max(1) as usize, p.to_rgba8());
    let (was, high) = (from.width() as usize, from.height() as usize);
    // What can't be seen has a colour too, which is not to run into the rest.
    if kind.has_alpha() { for p in from.pixels_mut() { let a = p.0[3] as u32; for c in &mut p.0[..3] { let v = *c as u32 * a + 128; *c = (((v >> 8) + v) >> 8) as u8 } } }
    let across = rows(&turned(from.as_chunks().0, was, high), high, &stretch(was, w, 3.0, lanczos));
    let mut to = rows(&turned(&across, high, w), w, &stretch(high, h, 3.0, lanczos));
    if kind.has_alpha() { for p in &mut to { let a = p[3] as u32; if a > 0 && a < 255 { for c in &mut p[..3] { *c = (255 * *c as u32 / a).min(255) as u8 } } } }
    let to: DynamicImage = RgbaImage::from_raw(w as u32, h as u32, to.into_flattened()).expect("as big as it was asked for").into();
    if kind.has_alpha() { to } else if kind.has_color() { to.into_rgb8().into() } else { to.into_luma8().into() }
}

/// The same for the whole of it.
pub const WHOLE: u32 = u32::MAX;

/// Whether it moves, by what it is and not by its name.
pub fn moves(from: impl BufRead + Seek) -> bool {
    let Ok(r) = ImageReader::new(from).with_guessed_format() else { return false };
    let (kind, from) = (r.format(), r.into_inner());
    match kind {
        Some(ImageFormat::Gif) => GifDecoder::new(from).is_ok_and(|d| d.into_frames().take(2).filter(Result::is_ok).count() > 1),
        Some(ImageFormat::WebP) => WebPDecoder::new(from).is_ok_and(|d| d.has_animation()),
        Some(ImageFormat::Png) => PngDecoder::new(from).and_then(|d| d.is_apng()).unwrap_or(false),
        _ => false,
    }
}

/// A JPEG, packed as tightly as it goes: a fifth smaller than the usual way.
pub fn jpeg(p: &RgbImage, quality: u8) -> Result<Vec<u8>, String> { packed(p, quality, false, true) }
/// One to look at once, as fast as it goes.
pub fn quick(p: &RgbImage, quality: u8) -> Result<Vec<u8>, String> { packed(p, quality, false, false) }
/// One to send: it shows up blurry at once and gets sharp, and is a little smaller again.
fn photo(p: &RgbImage, quality: u8) -> Result<Vec<u8>, String> { packed(p, quality, true, true) }
fn packed(p: &RgbImage, quality: u8, bit_by_bit: bool, tight: bool) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut e = jpeg_encoder::Encoder::new(&mut out, quality);
    e.set_progressive(bit_by_bit);
    e.set_sampling_factor(SamplingFactor::R_4_2_0);
    e.set_optimized_huffman_tables(tight);
    let side = |n: u32| u16::try_from(n).map_err(|_| "it is too big".to_string());
    e.encode(p, side(p.width())?, side(p.height())?, ColorType::Rgb).map_err(|e| e.to_string())?;
    Ok(out)
}

/// The biggest file that is sure to be taken as an attachment.
pub const SENT: usize = 8 << 20;

/// A picture as the kind of file it was, or as the one that can hold it, with that one's ending.
pub fn save(p: DynamicImage, ending: &str) -> Result<(Vec<u8>, &'static str), String> {
    match ending {
        "jpg" => return Ok((photo(&flat(p).into_rgb8(), 92)?, "jpg")),
        "jpeg" => return Ok((photo(&flat(p).into_rgb8(), 92)?, "jpeg")),
        "webp" => if let Some(out) = webp(&p) { return Ok((out, "webp")) },
        _ => {}
    }
    let mut out = Vec::new();
    p.write_with_encoder(PngEncoder::new_with_quality(&mut out, CompressionType::Default, PngFilter::Adaptive)).map_err(|e| e.to_string())?;
    if out.len() <= SENT { return Ok((out, "png")) }
    drop(out);
    let p = flat(p).into_rgb8();
    let mut quality = 90;
    loop { let out = photo(&p, quality)?; if out.len() <= SENT || quality <= 70 { return Ok((out, "jpg")) } quality -= 10 }
}

#[cfg(feature = "webp")]
fn webp(p: &DynamicImage) -> Option<Vec<u8>> {
    use libwebp_sys::{WebPEncodeRGB, WebPEncodeRGBA, WebPFree};
    let (w, h, clear) = (i32::try_from(p.width()).ok()?, i32::try_from(p.height()).ok()?, p.color().has_alpha());
    let mut out = std::ptr::null_mut();
    unsafe {
        let n = if clear { let p = p.to_rgba8(); WebPEncodeRGBA(p.as_ptr(), w, h, w.checked_mul(4)?, 92.0, &mut out) } else { let p = p.to_rgb8(); WebPEncodeRGB(p.as_ptr(), w, h, w.checked_mul(3)?, 92.0, &mut out) };
        if out.is_null() { return None }
        let done = std::slice::from_raw_parts(out, n).to_vec();
        WebPFree(out.cast());
        (n > 0).then_some(done)
    }
}
#[cfg(not(feature = "webp"))]
fn webp(_: &DynamicImage) -> Option<Vec<u8>> { None }

/// A square of it for a persona's face, a little above the middle, which is where a face is.
pub fn face(data: &[u8]) -> Result<Vec<u8>, String> {
    let p = open(data, 256)?;
    let (w, h) = (p.width(), p.height());
    let side = w.min(h);
    let p = shrink(&p.crop_imm((w - side) / 2, ((h - side) as f64 * 0.3) as u32, side, side), 256, 256).into_rgb8();
    jpeg(&p, 88)
}

/// On white: a sticker's cutout would be a black block.
pub fn flat(p: DynamicImage) -> DynamicImage {
    if !p.color().has_alpha() { return if p.color().has_color() { p.into_rgb8().into() } else { p.into_luma8().into() } }
    let p = p.into_rgba8();
    let mut out = RgbImage::new(p.width(), p.height());
    for (to, from) in out.pixels_mut().zip(p.pixels()) {
        let [r, g, b, a] = from.0.map(u32::from);
        *to = Rgb([r, g, b].map(|c| ((c * a + 255 * (255 - a) + 127) / 255) as u8));
    }
    out.into()
}

/// A picture as it goes to a model, from an address or from one that is written out already.
async fn ready(url: &str) -> Result<String, String> {
    let data = match url.strip_prefix("data:").and_then(|u| u.split_once(',')) {
        Some((head, b)) => {
            let data = unbase64(b).ok_or("not a picture")?;
            let kind = head.split(';').next().unwrap_or("");
            if matches!(kind, "" | "image/jpeg" | "image/png") && data.len() <= MOST { return Ok(format!("data:{};base64,{}", if kind.is_empty() { "image/jpeg" } else { kind }, BASE64_STANDARD.encode(data))) }
            data
        }
        None => {
            let got = http::ask(url, &[], None, Duration::from_secs(15)).await.map_err(|t| t.why())?;
            if got.status != 200 { return Err(format!("HTTP {}", got.status)) }
            got.body.to_vec()
        }
    };
    let jpeg = spawn_blocking(move || still(&data)).await.map_err(|e| e.to_string())??;
    Ok(format!("data:image/jpeg;base64,{}", BASE64_STANDARD.encode(jpeg)))
}

fn with_picture(text: &str, picture: &str) -> Value { json!({ "role": "user", "content": [{ "type": "text", "text": text }, { "type": "image_url", "image_url": { "url": picture } }] }) }

impl Ai {
    /// A reply to a message with a picture: described first, and answered by the one that writes the replies. With the
    /// answer comes the message with the description in it, which is what the conversation is remembered by.
    pub async fn reply_seeing(&self, f: &For<'_>, instructions: &str, said: &str, url: &str, talk: &[Value]) -> Result<(String, Option<String>), Fail> {
        let user = |text: &str| json!({ "role": "user", "content": text });
        let picture = match ready(url).await {
            Ok(p) => p,
            Err(why) => {
                self.say(f, &format!("The picture could not be read ({why}), answering the words alone"));
                let only = [user(said)];
                return Ok((self.reply(f, instructions, if talk.is_empty() { &only } else { talk }, None).await?, None));
            }
        };
        let ask = format!("Describe / Explain in detail this image sent by a Discord user to an AI who will be responding to the message '{said}' based on your output as the AI cannot see the image. So make sure to tell the AI any key details about the image that you think are important to include in the response, especially any text on screen that the AI should be aware of.");
        let seen = match self.chat(&For { job: "vision", ..*f }, &[with_picture(&ask, &picture)], None, Map::new()).await {
            Ok(s) => format!("{said} [Image of {}]", s.text),
            Err(e) => { self.logs().add(f.account, &format!("AI image Error: {e}"), Some("error")); return Err(e) }
        };
        let mut all = talk.to_vec();
        if all.last().is_some_and(|m| m["role"] == "user") { all.pop(); }
        all.push(user(&seen));
        let instructions = if talk.is_empty() { instructions.into() } else { format!("{instructions}{SEEN}") };
        Ok((self.reply(f, &instructions, &all, None).await?, Some(seen)))
    }

    /// The same by the model that looks at it, in one go: for a call, where two is a wait everyone hears.
    pub async fn answer_seeing(&self, f: &For<'_>, instructions: &str, said: &str, url: &str) -> Result<String, Fail> {
        let got = match ready(url).await {
            Ok(p) => self.chat(&For { job: "vision", ..*f }, &[json!({ "role": "system", "content": instructions }), with_picture(said, &p)], None, Map::new()).await.map_err(|e| e.to_string()),
            Err(why) => Err(why),
        };
        match got {
            Ok(s) if !s.text.trim().is_empty() => { self.think(f, &s); return Ok(s.text) }
            Ok(_) => {}
            Err(why) => self.say(f, &format!("The picture could not be looked at ({why}); answering without it")),
        }
        self.reply(f, instructions, &[json!({ "role": "user", "content": said })], None).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    #[test]
    fn one_still_on_white() {
        let mut p = RgbaImage::from_pixel(40, 30, Rgba([0, 0, 0, 0]));
        for x in 0..20 { for y in 0..30 { p.put_pixel(x, y, Rgba([200, 0, 0, 255])) } }
        for f in [ImageFormat::Png, ImageFormat::Gif, ImageFormat::WebP] {
            let mut raw = Cursor::new(Vec::new());
            DynamicImage::from(p.clone()).write_to(&mut raw, f).unwrap();
            let got = image::load_from_memory_with_format(&still(raw.get_ref()).unwrap(), ImageFormat::Jpeg).unwrap().into_rgb8();
            assert_eq!(got.dimensions(), (40, 30));
            assert!(got.get_pixel(35, 15).0.iter().all(|c| *c > 250) && got.get_pixel(5, 15).0[0] > 190 && got.get_pixel(5, 15).0[1] < 12, "{f:?}");
        }
        let mut raw = Cursor::new(Vec::new());
        DynamicImage::new_luma8(5000, 100).write_to(&mut raw, ImageFormat::Png).unwrap();
        assert_eq!(image::load_from_memory(&still(raw.get_ref()).unwrap()).unwrap().into_luma8().dimensions(), (2048, 41));
        assert!(still(b"<html>").is_err() && still(b"").is_err());
    }
}
