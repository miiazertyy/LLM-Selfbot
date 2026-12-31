"""The pictures and videos of the contract's groups about them: plain colours in quarters, which every packer leaves alone."""
import io
import struct
import zlib
from pathlib import Path

from PIL import Image

RED, GREEN, BLUE, YELLOW = (224, 32, 32), (32, 192, 32), (32, 32, 224), (224, 224, 32)


def quarters(w: int, h: int, *colours) -> Image.Image:
    im = Image.new("RGB", (w, h))
    for i, colour in enumerate(colours or (RED, GREEN, BLUE, YELLOW)):
        im.paste(colour, (i % 2 * w // 2, i // 2 * h // 2, w, h))
    return im


def packed(im: Image.Image, kind: str, **more) -> bytes:
    out = io.BytesIO()
    im.save(out, kind, **more)
    # One that was saved as a JPEG remembers how, and can't be saved as a BMP or a TIFF after that.
    for one in (im, *more.get("append_images", ())):
        one.encoderconfig = ()
    return out.getvalue()


def flat(im: Image.Image) -> bytes:
    """A PNG that isn't pressed together, so that it is as long everywhere: how small one gets is up to each system's own zlib."""
    rows = b"".join(b"\0" + im.crop((0, y, im.width, y + 1)).tobytes() for y in range(im.height))
    parts = [rows[i:i + 65535] for i in range(0, len(rows), 65535)]
    data = b"\x78\x01" + b"".join(struct.pack("<BHH", p is parts[-1], len(p), len(p) ^ 0xFFFF) + p for p in parts) + struct.pack(">I", zlib.adler32(rows))
    head = struct.pack(">IIBBBBB", im.width, im.height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + b"".join(struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d)) for k, d in ((b"IHDR", head), (b"IDAT", data), (b"IEND", b"")))


def fill(folder: Path) -> None:
    folder.mkdir(parents=True, exist_ok=True)
    big, other = quarters(1600, 1200), quarters(300, 300, BLUE, RED, RED, GREEN)
    clear = Image.new("RGBA", (200, 100), (0, 0, 0, 0))
    clear.paste((*RED, 255), (0, 0, 100, 100))
    for name, data in {
        # A photo, and the same one saved again smaller, as something else, and turned on its side.
        "IMG_1.jpg": packed(big, "JPEG", quality=90), "IMG_2.png": packed(big.resize((400, 300)), "PNG"), "IMG_3.webp": packed(big.resize((640, 480)), "WEBP", lossless=True),
        "IMG_4.jpg": packed(big.rotate(90, expand=True), "JPEG", quality=90),
        "IMG_5.gif": packed(other, "GIF", save_all=True, append_images=[big.resize((300, 300))], duration=100), "IMG_6.GIF": packed(other, "GIF"),
        "IMG_7.webp": packed(other, "WEBP", lossless=True, save_all=True, append_images=[big.resize((300, 300))], duration=100),
        # Number 8 is missing.
        "IMG_9.jpeg": packed(big.convert("L"), "JPEG", quality=90), "IMG_10.jpg": packed(Image.new("RGB", (120, 1200)), "JPEG"), "IMG_11.png": packed(Image.new("RGB", (120, 1200), "white"), "PNG"),
        "IMG_12.png": packed(clear, "PNG"), "IMG_13.png": packed(quarters(40, 30), "PNG"), "IMG_20.jpg": packed(big.convert("CMYK"), "JPEG", quality=90),
        "IMG_21.mp4": b"not a video, whatever it is called", "a holiday é.jpg": packed(other, "JPEG", quality=90), "notes.txt": b"not a picture", "IMG_x.png": b"",
    }.items():
        (folder / name).write_bytes(data)
