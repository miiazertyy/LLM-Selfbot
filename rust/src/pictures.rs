//! Pictures on their way to a model that looks at them (app/utils/ai.py): always one still JPEG. The bytes of a sticker or
//! a moving one, as they come, are turned away as "invalid image data".
use crate::{ai::{Ai, Fail, For}, http};
use base64::{Engine, prelude::BASE64_STANDARD};
use image::{DynamicImage, GrayImage, ImageDecoder, ImageReader, Limits, Rgb, RgbImage, codecs::jpeg::JpegEncoder, imageops::FilterType};
use jpeg_decoder::PixelFormat;
use jpeg_encoder::{ColorType, SamplingFactor};
use serde_json::{Map, Value, json};
use std::{io::Cursor, time::Duration};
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
    if p.width().max(p.height()) > SIDE { p = p.thumbnail(SIDE, SIDE) }
    p = flat(p);
    let mut quality = 85;
    loop {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, quality).encode_image(&p).map_err(why)?;
        if out.len() <= MOST { return Ok(out) }
        if quality > 40 { quality -= 15 } else { p = p.resize_exact((p.width() / 2).max(1), (p.height() / 2).max(1), FilterType::Triangle) }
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

/// Smaller, and sharp. The quick way does most of it when there is a lot to do.
pub fn shrink(p: &DynamicImage, w: u32, h: u32) -> DynamicImage {
    if p.width() > w * 4 && p.height() > h * 4 { p.thumbnail_exact(w * 2, h * 2).resize_exact(w, h, FilterType::Lanczos3) } else { p.resize_exact(w, h, FilterType::Lanczos3) }
}

/// A JPEG, packed as tightly as it goes: a fifth smaller than the usual way.
pub fn jpeg(p: &RgbImage, quality: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut e = jpeg_encoder::Encoder::new(&mut out, quality);
    e.set_sampling_factor(SamplingFactor::R_4_2_0);
    e.set_optimized_huffman_tables(true);
    let side = |n: u32| u16::try_from(n).map_err(|_| "it is too big".to_string());
    e.encode(p, side(p.width())?, side(p.height())?, ColorType::Rgb).map_err(|e| e.to_string())?;
    Ok(out)
}

/// A square of it for a persona's face, a little above the middle, which is where a face is.
pub fn face(data: &[u8]) -> Result<Vec<u8>, String> {
    let p = open(data, 256)?;
    let (w, h) = (p.width(), p.height());
    let side = w.min(h);
    let p = p.crop_imm((w - side) / 2, ((h - side) as f64 * 0.3) as u32, side, side).resize_exact(256, 256, FilterType::Lanczos3).into_rgb8();
    jpeg(&p, 88)
}

/// On white: a sticker's cutout would be a black block.
fn flat(p: DynamicImage) -> DynamicImage {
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
    use image::{ImageFormat, Rgba, RgbaImage};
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
