//! Any picture someone adds, as one that can be sent (app/utils/imageimport.py). What can be sent already is kept as it is, to
//! the byte. The rest is made into a JPEG when it was packed as a photo before, or else a PNG. Its name says nothing: only
//! what is in it does.
use crate::{gallery::ending, health::program, paths::Paths, pictures::{self, ROOM, SENT, UpTo, WHOLE, flat, photo, png, shrink, within}, videos::{self, Aside}};
use image::{Delay, DynamicImage, Frame, ImageFormat, RgbaImage, codecs::gif::{GifEncoder, Repeat}};
use memchr::memchr;
use std::{ffi::OsStr, fs, io::Cursor, time::Duration};

/// Any longer is a picture of nothing useful once it is sent.
const LONGEST: u32 = 4096;
const NOT_ONE: &str = "not an image, or not one that can be read";

pub struct Made { pub data: Vec<u8>, pub ending: &'static str, /** What was done to it, when that is worth telling. */ pub note: String }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// Taken everywhere as it is, by the ending it should have.
    Own(&'static str),
    /// An iPhone's, and Android's.
    Heif(&'static str),
    Known(ImageFormat, &'static str),
    /// One for ffmpeg.
    Rare(&'static str),
}

fn kind(d: &[u8]) -> Option<Kind> {
    if d.get(4..8) == Some(b"ftyp") {
        // The first says what it is mostly, the others what else can read it.
        let brands = || d[8..d.len().min(u32::from_be_bytes([d[0], d[1], d[2], d[3]]) as usize).max(8)].as_chunks::<4>().0.iter();
        if brands().any(|b| matches!(b, b"avif" | b"avis")) { return Some(Kind::Heif("AVIF")) }
        return brands().any(|b| matches!(b, b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"mif3")).then_some(Kind::Heif("HEIF"))
    }
    let is = |any: &[&[u8]]| any.iter().any(|s| d.starts_with(s));
    if is(&[b"8BPS"]) { return Some(Kind::Rare("PSD")) }
    if is(&[b"\0\0\0\x0cjP  \r\n\x87\n", b"\xff\x4f\xff\x51"]) { return Some(Kind::Rare("JPEG 2000")) }
    if is(&[b"\0\0\0\x0cJXL \r\n\x87\n", b"\xff\x0a"]) { return Some(Kind::Rare("JPEG XL")) }
    if is(&[b"DDS "]) { return Some(Kind::Rare("DDS")) }
    if is(&[b"\x76\x2f\x31\x01"]) { return Some(Kind::Rare("EXR")) }
    if is(&[b"\x01\xda"]) { return Some(Kind::Rare("SGI")) }
    if is(&[b"\x0a\x05\x01"]) { return Some(Kind::Rare("PCX")) }
    Some(match image::guess_format(d) {
        Ok(ImageFormat::Png) => Kind::Own("png"),
        Ok(ImageFormat::Jpeg) => Kind::Own("jpg"),
        Ok(ImageFormat::Gif) => Kind::Own("gif"),
        Ok(ImageFormat::WebP) => Kind::Own("webp"),
        Ok(f @ ImageFormat::Bmp) => Kind::Known(f, "BMP"),
        Ok(f @ ImageFormat::Tiff) => Kind::Known(f, "TIFF"),
        Ok(f @ ImageFormat::Ico) => Kind::Known(f, "ICO"),
        Ok(f @ ImageFormat::Pnm) => Kind::Known(f, "PPM"),
        Ok(f @ ImageFormat::Qoi) => Kind::Known(f, "QOI"),
        // The one that doesn't say what it is: by how its first bytes have to look.
        Err(_) if d.len() > 18 && d[1] < 2 && matches!(d[2], 1..=3 | 9..=11) && matches!(d[16], 8 | 15 | 16 | 24 | 32) => Kind::Known(ImageFormat::Tga, "TGA"),
        _ => return None,
    })
}

/// How big it would be at no more than the longest side.
fn sized(w: u32, h: u32) -> (u32, u32) {
    let by = LONGEST as f64 / w.max(h) as f64;
    if by >= 1.0 { return (w, h) }
    let to = |n: u32| (n as f64 * by).round().max(1.0) as u32;
    (to(w), to(h))
}

pub fn convert(p: &Paths, data: Vec<u8>, name: &str) -> Result<Made, String> {
    let not_one = |_: String| NOT_ONE.to_string();
    let k = kind(&data).ok_or(NOT_ONE)?;
    let mut note = match k { Kind::Own(_) => String::new(), Kind::Heif(n) | Kind::Known(_, n) | Kind::Rare(n) => format!("converted from {n}") };
    let (mut colours, mut long) = (None, false);
    let im = match k {
        Kind::Own(own) => {
            let (w, h) = whole(&data)?;
            long = w.max(h) > LONGEST;
            if data.len() <= SENT && !long { return Ok(Made { note: if ending(name) == own { note } else { format!("saved as .{own}") }, data, ending: own }) }
            // Its frames can't be made into one still without losing them.
            if own != "jpg" && pictures::moves(Cursor::new(&data)) { return Ok(Made { data, ending: own, note }) }
            colours = pictures::colours(&data);
            let (tw, th) = sized(w, h);
            pictures::open(&data, if long { tw.min(th) } else { WHOLE }).map_err(not_one)?
        }
        Kind::Heif(n) => {
            if n == "AVIF" && let Some(data) = moving(&data) { return Ok(Made { data, ending: "gif", note }) }
            heif(&data)?
        }
        Kind::Known(f, _) => { colours = pictures::colours(&data); pictures::open_as(&data, WHOLE, Some(f)).map_err(not_one)? }
        Kind::Rare(n) => by_ffmpeg(p, &data, n)?,
    };
    drop(data);
    // A long one that is read small already is not always as small as that.
    let (w, h) = sized(im.width(), im.height());
    let im = if (w, h) != (im.width(), im.height()) { long = true; shrink(&im, w, h) } else { im };
    let mut say = |what: String| { if !note.is_empty() { note += ", " } note += &what };
    if long { say(format!("scaled to {w}x{h}")) }
    let im: DynamicImage = if im.color().has_alpha() { im.into_rgba8().into() } else { im.into_rgb8().into() };
    let was_photo = matches!(k, Kind::Own("jpg") | Kind::Heif(_)) && !im.color().has_alpha();
    let colours = colours.as_deref();
    // Not a PNG of what was packed as a photo: it would be ten times as big.
    if !was_photo && let Some(data) = png(&im, colours)? { return Ok(Made { data, ending: "png", note }) }
    let mut im = flat(im).into_rgb8();
    for quality in [88, 75, 60] {
        let data = photo(&im, quality, colours)?;
        if data.len() > SENT { continue }
        if !(was_photo && quality == 88) { say("compressed to fit".into()) }
        return Ok(Made { data, ending: "jpg", note })
    }
    for _ in 0..4 {
        let (w, h) = (im.width() / 2, im.height() / 2);
        im = shrink(&im.into(), w, h).into_rgb8();
        let data = photo(&im, 80, colours)?;
        if data.len() <= SENT { say("resized to fit".into()); return Ok(Made { data, ending: "jpg", note }) }
    }
    Err("image is too large to send even after resizing".into())
}

/// Any picture there is a reader for, turned the way it should be, and of a big photo no more than is needed for one that is
/// `least` wide and high.
pub fn read(p: &Paths, data: &[u8], least: u32) -> Result<DynamicImage, String> {
    match kind(data).ok_or(NOT_ONE)? { Kind::Own(_) => pictures::open(data, least), Kind::Heif(_) => heif(data), Kind::Known(f, _) => pictures::open_as(data, WHOLE, Some(f)), Kind::Rare(n) => by_ffmpeg(p, data, n) }
}

fn heif(data: &[u8]) -> Result<DynamicImage, String> {
    let o = heifer::Options::new().with_max_threads(crate::gallery::hands()).with_max_pixels(ROOM / 4).with_fallback_to_coded_color(true);
    let i = heifer::decode_srgb_rgba8(data, &o).map_err(|_| NOT_ONE)?;
    let clear = i.has_alpha && i.data.iter().skip(3).step_by(4).any(|a| *a < 255);
    let im = DynamicImage::from(RgbaImage::from_raw(i.width, i.height, i.data).ok_or(NOT_ONE)?);
    Ok(if clear { im } else { im.into_rgb8().into() })
}

/// Whether all of it is there, and how big it is: a photo that arrived halfway is grey from there on.
fn whole(data: &[u8]) -> Result<(u32, u32), String> {
    let size = pictures::size(data).map_err(|_| NOT_ONE)?;
    if !data.starts_with(b"\xff\xd8") { return pictures::open(data, WHOLE).map(|_| size).map_err(|e| if e == pictures::TOO_BIG { e } else { NOT_ONE.into() }) }
    if ends(data) { Ok(size) } else { Err(NOT_ONE.into()) }
}

/// Whether a JPEG goes on to its end, which is written in it: seen without reading the picture itself, which takes a hundred times
/// as long. The end of the small one that a camera puts in front is not it.
pub fn ends(d: &[u8]) -> bool {
    let (mut at, mut picture) = (2, false);
    while let Some(n) = d.get(at..).and_then(|d| memchr(0xff, d)) {
        at += n + 1;
        match d.get(at) {
            Some(0xd9) => return picture,
            // Part of the picture, or nothing yet.
            None | Some(0 | 1 | 0xd0..=0xd8 | 0xff) => {}
            Some(m) => { picture |= *m == 0xda; at += 1 + d.get(at + 1..at + 3).map_or(0, |n| u16::from_be_bytes([n[0], n[1]]) as usize) }
        }
    }
    false
}

/// An AVIF that moves, as a GIF: smaller until it can be sent.
fn moving(data: &[u8]) -> Option<Vec<u8>> {
    let all = heifer::read_sequence(data).ok()??;
    if all.frames.len() < 2 { return None }
    let o = heifer::Options::new().with_max_threads(crate::gallery::hands()).with_max_pixels(ROOM / 16);
    let mut side = all.width.max(all.height);
    for _ in 0..4 {
        let mut out = UpTo::new(SENT);
        let mut g = GifEncoder::new_with_speed(&mut out, 10);
        g.set_repeat(Repeat::Infinite).ok()?;
        let done = heifer::decode_sequence_with_options(data, &o).ok()?.zip(&all.frames).try_for_each(|(f, about)| {
            let f = f.ok()?;
            let im = DynamicImage::from(RgbaImage::from_raw(f.width, f.height, f.to_rgba8())?);
            let im = if im.width().max(im.height()) > side { within(&im, side) } else { im };
            g.encode_frame(Frame::from_parts(im.into_rgba8(), 0, 0, Delay::from_saturating_duration(Duration::from_secs_f64(about.duration.clamp(0.0, 60.0))))).ok()
        });
        drop(g);
        if done.is_some() { return Some(out.all) }
        side /= 2;
    }
    None
}

/// One that hardly anybody has, by the program that reads the videos too.
fn by_ffmpeg(p: &Paths, data: &[u8], what: &str) -> Result<DynamicImage, String> {
    let with = program(p, "ffmpeg").ok_or_else(|| format!("a {what} picture needs ffmpeg to be read. Get it on the System page, then add it again."))?;
    let from = Aside::new(p, "bin").map_err(|e| e.to_string())?;
    fs::write(&from.0, data).map_err(|e| e.to_string())?;
    let args = ["-hide_banner", "-nostdin", "-i"].map(OsStr::new).into_iter().chain([from.0.as_os_str()]).chain(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "pipe:1"].map(OsStr::new));
    let got = videos::run(&with, args, 60).filter(|(fine, out)| *fine && !out.is_empty()).ok_or(NOT_ONE)?;
    pictures::open(&got.1, WHOLE).map_err(|_| NOT_ONE.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage, codecs::png::PngEncoder, ImageEncoder};

    fn paths() -> Paths { Paths { data: std::env::temp_dir().join(format!("convert-{}", std::process::id())) } }
    fn made(data: &[u8], name: &str) -> Result<(String, String, u32, u32), String> {
        convert(&paths(), data.to_vec(), name).map(|m| { let i = pictures::open(&m.data, WHOLE).unwrap(); (m.ending.into(), m.note, i.width(), i.height()) })
    }
    fn noise(w: u32, h: u32) -> RgbImage { let mut n = 7u32; RgbImage::from_fn(w, h, |_, _| { n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); Rgb([(n >> 24) as u8, (n >> 16) as u8, (n >> 8) as u8]) }) }
    fn as_png(p: &RgbImage) -> Vec<u8> { png(&p.clone().into(), None).unwrap().unwrap() }

    #[test]
    fn what_it_is() {
        let ftyp = |b: &str| [&(8 + b.len() as u32).to_be_bytes()[..], b"ftyp", b.as_bytes(), b"and more of it"].concat();
        assert_eq!([ftyp("heic\0\0\0\0mif1"), ftyp("mif1\0\0\0\0avif"), ftyp("mif1\0\0\0\0heic"), ftyp("isom\0\0\0\0mp42")].map(|d| kind(&d)), [Some(Kind::Heif("HEIF")), Some(Kind::Heif("AVIF")), Some(Kind::Heif("HEIF")), None]);
        assert_eq!([&b"8BPS and more"[..], b"\xff\x0a", b"\x89PNG\r\n\x1a\n", b"just words in a file, which is no picture", b""].map(kind), [Some(Kind::Rare("PSD")), Some(Kind::Rare("JPEG XL")), Some(Kind::Own("png")), None, None]);
        assert!([4, 7, 8, 9, 20, 40].iter().all(|n| kind(&[0, 0, 0, 200, b'f', b't', b'y', b'p'].iter().copied().cycle().take(*n).collect::<Vec<_>>()).is_none()));
    }

    #[test]
    fn kept_when_it_can_be_sent() {
        let (a, b) = (as_png(&noise(30, 20)), photo(&noise(40, 30), 90, None).unwrap());
        assert_eq!(made(&a, "a.PNG"), Ok(("png".into(), "".into(), 30, 20)));
        assert_eq!(made(&b, "a.png"), Ok(("jpg".into(), "saved as .jpg".into(), 40, 30)));
        assert!(convert(&paths(), b.clone(), "x.jpg").unwrap().data == b);
        // Half of one is none.
        for d in [&a[..a.len() / 2], &b[..b.len() / 2], &b[..b.len() - 2], b"words"] { assert_eq!(made(d, "a.png"), Err(NOT_ONE.into())) }
    }

    #[test]
    fn made_to_fit() {
        assert_eq!([sized(5000, 1000), sized(4096, 1), sized(9000, 1), sized(100, 8192)], [(4096, 819), (4096, 1), (4096, 1), (50, 4096)]);
        let long = photo(&RgbImage::from_pixel(5000, 1000, Rgb([200, 30, 30])), 90, None).unwrap();
        assert_eq!(made(&long, "a.jpg"), Ok(("jpg".into(), "scaled to 4096x819".into(), 4096, 819)));
        // A PNG of noise is as big as its points: too big for one, and a JPEG of it is not.
        let mut big = Vec::new();
        PngEncoder::new(&mut big).write_image(&noise(2000, 1500), 2000, 1500, image::ExtendedColorType::Rgb8).unwrap();
        assert!(big.len() > SENT);
        assert_eq!(made(&big, "a.png"), Ok(("jpg".into(), "compressed to fit".into(), 2000, 1500)));
    }

    #[test]
    fn a_phones() {
        let at = |data: &[u8]| { let i = pictures::open(&convert(&paths(), data.to_vec(), "x").unwrap().data, WHOLE).unwrap().into_rgb8(); let (w, h) = i.dimensions(); [(w / 4, h / 4), (w * 3 / 4, h / 4), (w / 4, h * 3 / 4), (w * 3 / 4, h * 3 / 4)].map(|(x, y)| i[(x, y)].0.map(|c| c > 128)) };
        let (red, green, blue, yellow) = ([true, false, false], [false, true, false], [false, false, true], [true, true, false]);
        assert_eq!(at(include_bytes!("../../tests/contract/photos/photo.heic")), [red, green, blue, yellow]);
        // Held upright: a mark in it says so.
        assert_eq!(at(include_bytes!("../../tests/contract/photos/side.heic")), [blue, red, yellow, green]);
        assert_eq!(made(include_bytes!("../../tests/contract/photos/side.heic"), "IMG_1.HEIC"), Ok(("jpg".into(), "converted from HEIF".into(), 240, 320)));
        let m = convert(&paths(), include_bytes!("../../tests/contract/photos/moves.avif").to_vec(), "x.avif").unwrap();
        assert!(m.ending == "gif" && pictures::moves(Cursor::new(&m.data)));
    }

    #[test]
    fn its_colours_stay() {
        let mut c = vec![0; 200];
        c[16..20].copy_from_slice(b"RGB ");
        let long = photo(&RgbImage::from_pixel(4200, 10, Rgb([200, 30, 30])), 90, Some(&c)).unwrap();
        assert_eq!(pictures::colours(&convert(&paths(), long, "a.jpg").unwrap().data), Some(c));
    }
}
