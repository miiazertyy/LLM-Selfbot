"""What the contract's upload groups send: a picture of every kind a phone, a camera or a screenshot makes, archives of them,
and things that only say they are one. The four in photos/ are kept as files: not everything that reads those can write them."""
import io
import json
import zipfile
from pathlib import Path

from album import BLUE, GREEN, RED, flat, packed, quarters
from PIL import Image

PHOTOS = Path(__file__).resolve().parent / "photos"


def archive(*files, folder: str = "") -> bytes:
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in files:
            z.writestr(folder + name, data)
    return out.getvalue()


def side() -> Image.Exif:
    ex = Image.Exif()
    ex[0x0112] = 6
    return ex


def film(seconds, size=100, w=1920, h=1080, fps="30/1", sound=True, **more) -> bytes:
    """What the made-up ffprobe says of it, and what the made-up ffmpeg makes of it (programs.py): `size` bytes a second at
    its first quality."""
    streams = [{"codec_type": "video", "codec_name": "hevc", "width": w, "height": h, "avg_frame_rate": fps, **more.pop("video", {})}]
    return json.dumps({"streams": streams + [{"codec_type": "audio", "codec_name": "aac"}] * sound, "format": {"duration": str(seconds)}, "makes": size, **more}).encode()


im, other = quarters(320, 240), quarters(320, 240, BLUE, RED, RED, GREEN)
clear = Image.new("RGBA", (200, 100), (0, 0, 0, 0))
clear.paste((*RED, 255), (0, 0, 100, 100))
png, jpg = packed(im, "PNG"), packed(im, "JPEG", quality=90)
SENT = {
    # The flat one is as long everywhere, for an answer that says how long it is.
    "png": png, "flat_png": flat(im), "jpg": jpg, "webp": packed(im, "WEBP", lossless=True), "gif": packed(im, "GIF"),
    "moves_gif": packed(im, "GIF", save_all=True, append_images=[other], duration=100), "moves_webp": packed(im, "WEBP", lossless=True, save_all=True, append_images=[other], duration=100),
    # What a phone makes: turned by a mark in it, two in one file, and one that moves.
    **{p.stem + "_" + p.suffix[1:]: p.read_bytes() for p in sorted(PHOTOS.iterdir())},
    "side_jpg": packed(im, "JPEG", quality=90, exif=side()), "two_jpg": packed(im, "MPO", save_all=True, append_images=[other]),
    # What a computer makes.
    "bmp": packed(im, "BMP"), "tif": packed(im, "TIFF", compression="tiff_lzw"), "pages_tif": packed(im, "TIFF", save_all=True, append_images=[other]), "clear_tif": packed(clear, "TIFF"),
    "ico": packed(clear.resize((64, 64)), "ICO", sizes=[(64, 64)]), "ppm": packed(im, "PPM"), "tga": packed(im, "TGA"), "qoi": b"qoif" + (4).to_bytes(4, "big") + (2).to_bytes(4, "big") + b"\3\0" + b"\xfe\xe0\x20\x20\xc3" * 2 + b"\0" * 7 + b"\1",
    "deep_png": packed(Image.new("I;16", (30, 20), 40000), "PNG"), "grey_bmp": packed(im.convert("L"), "BMP"), "few_bmp": packed(im.convert("P"), "BMP"),
    # Wider than is any use, once with room to spare and once turned.
    "wide_png": packed(quarters(5000, 1000), "PNG"), "wide_side_jpg": packed(quarters(5000, 1000), "JPEG", quality=80, exif=side()),
    # And what is none of it.
    "words": b"not a picture at all, whatever it is called", "half_png": png[:len(png) // 2], "half_jpg": jpg[:300], "svg": b'<svg xmlns="http://www.w3.org/2000/svg"/>', "nothing": b"",
    "zip": archive(("b/Two.JPG", jpg), ("a/one.png", png), ("a/", b""), (".DS_Store", b"x"), ("__MACOSX/a/one.png", png), ("a/__MACOSX/x.png", png), ("a/notes.txt", b"hello"), ("c.heic", (PHOTOS / "photo.heic").read_bytes()), folder="My pictures/"),
    "zip_of_nothing": archive((".DS_Store", b"x"), ("__MACOSX/one.png", png)), "zip_of_words": archive(("notes.txt", b"hello")), "zip_empty": archive(), "half_zip": archive(("a.png", png))[:-30],
    # Videos: short, one that has to be made smaller, once and three times, too long to fit, and the odd ones.
    "clip": film(8.5), "big": film(60, 200_000), "stubborn": film(60, 200_000, shy=2), "never_fits": film(60, 200_000, shy=9), "long": film(7200, 100_000), "longish": film(500, 100_000, sound=False),
    "fast": film(4, w=3840, h=2160, fps="60000/1001", sound=False), "phone": film(4, video={"side_data_list": [{"rotation": -90}]}), "timeless": film("N/A"), "timeless_big": film("N/A", 20_000_000),
    "breaks": film(4, breaks="line one\nError while decoding: é made up\n"), "speaks": film(4, says=True), "song": json.dumps({"streams": [{"codec_type": "audio"}], "format": {"duration": "200"}}).encode(), "torn": b"not even that",
    "zip_with_video": archive(("a.png", png), ("b.MOV", film(4)), ("c.mp4", b"torn")),
}
