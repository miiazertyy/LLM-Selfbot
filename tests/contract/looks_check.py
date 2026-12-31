"""Every filter on the same pictures, by Pillow (app/utils/looks.py) and by the Rust app (rust/src/looks.rs): what comes out has
to be the same, to the last pixel. So does one made smaller. Grain is never the same twice, so for that it is how much there is of it.

    python tests/contract/looks_check.py rust/target/release/examples/ai"""
import base64
import datetime
import json
import os
import random
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT), str(Path(__file__).resolve().parent)]
os.environ["LLMSELFBOT_DATA_DIR"] = tempfile.mkdtemp(prefix="looks-")

from PIL import Image, ImageChops, ImageFont, ImageStat  # noqa: E402

import internet  # noqa: E402

from app.utils import looks  # noqa: E402

# Windows has no Raqm, so Pillow sets one letter after the other there, as the app is used.
truetype = ImageFont.truetype
ImageFont.truetype = lambda *a, **k: truetype(*a, **{**k, "layout_engine": ImageFont.Layout.BASIC})

GRAINY = {"vintage", "film", "disposable"}


def scene(w: int, h: int) -> Image.Image:
    """Every shade there is, hard edges, and specks."""
    rnd = random.Random(w * h)
    across, down = Image.linear_gradient("L").rotate(90).resize((w, h)), Image.linear_gradient("L").resize((w, h))
    im = Image.merge("RGB", (across, down, ImageChops.difference(across, down)))
    for _ in range(40):
        x, y = rnd.randrange(w), rnd.randrange(h)
        im.paste(tuple(rnd.randrange(256) for _ in range(3)), (x, y, x + rnd.randrange(1, w // 4 + 2), y + rnd.randrange(1, h // 4 + 2)))
    return im


#: What a model may want on a picture, and the language it is in.
TOUCHES = (
    ({"caption": "on my way \u2728", "caption_pos": "lower", "big_text": "hiii \U0001f618"}, "en"),
    ({"caption": "a much longer caption that needs more than one line to fit", "caption_pos": "middle"}, "en"),
    ({"emoji": ["\U0001f60d", "\U0001f525"]}, "en"), ({"emoji": "\u2764\ufe0f", "emoji_pos": "top-left"}, "en"), ({"emoji": ["\U0001f618", "\u2728", "\U0001f525", "\U0001f60d"], "emoji_pos": "bottom-left"}, "en"),
    ({"big_text": "O\u00f9 \u00e7a ? jamais de la vie, Tooooo long", "big_text_pos": "middle"}, "fr"),
    ({"caption": "x " * 200, "big_text": "W" * 16, "big_text_pos": "bottom"}, "en"),
    ({"caption": 5, "time": "false", "emoji": "no", "look": "Noir "}, "en"), ({"caption": "null", "day": 0, "emoji": []}, "en"),
    # Windows' own letters, and its emoji for one that Apple's folder lacks.
    *([({"time": True, "day": True, "sticker_pos": "bottom-left"}, "en"), ({"day": True}, "fr"), ({"emoji": ["\U0001f62d", "\U0001f44d"], "windows": True}, "en")] if os.environ.get("WINDIR") else []),
)


def touches(ask) -> int:
    """The same words and stickers on the same pictures. Pillow moves each letter onto the dots and the Rust app sets it where
    the font wants it, as a phone does, so for words it is the band, and how much of them there is and where."""
    def white(p):
        """Where the letters are. No shade of the picture is near white: this is where a letter covers half a dot."""
        return ImageChops.darker(ImageChops.darker(*p.split()[:2]), p.split()[2]).point(lambda v: 255 * (v > 160))
    bad = 0
    folder = Path(os.environ["LLMSELFBOT_DATA_DIR"])
    (folder / "config").mkdir(exist_ok=True)
    (folder / "config" / "config.yaml").write_text("bot: {}\n")
    (folder / "cache" / "emoji_apple").mkdir(parents=True)
    for name in internet.EMOJI:
        (folder / "cache" / "emoji_apple" / f"{name}.png").write_bytes(internet.emoji(name))
    now = datetime.datetime.fromtimestamp(1800000000, datetime.timezone.utc)
    for size in ((720, 960), (1280, 720), (300, 300)):
        # Nothing but soft shades beneath, so that what differs is what was drawn.
        im = Image.merge("RGB", [Image.linear_gradient("L").rotate(turn).resize(size) for turn in (0, 90, 180)])
        for said, language in TOUCHES:
            looks.random.uniform = lambda a, b, by=len(str(said)) % 7 / 7: a + (b - a) * by
            got = ask("touch", askew=len(str(said)) % 7 / 7, w=im.width, h=im.height, rgb=base64.b64encode(im.tobytes()).decode(), said=said, language=language, now=1800000000)
            what = looks.clean_touch(said, looks.TOUCH_KINDS)
            if (got["what"], got["told"]) != (what, looks.describe_touch(what)):
                bad += 1
                print(f"  FAIL  {said}: {got['what']} ({got['told']})\n    {what}")
                continue
            want = looks.draw_touch(im, what, language, now).convert("RGB")
            got = Image.frombytes("RGB", size, base64.b64decode(got["rgb"]))
            off, edge = ImageChops.difference(got, want), (0, 0, 2, im.height)
            if {"caption", "big_text", "time", "day"} & set(what):
                a, b = white(got), white(want)
                ink = [ImageStat.Stat(x).sum[0] / 255 for x in (a, b)]
                moved = max(abs(x - y) for x, y in zip(a.getbbox(), b.getbbox()))
                fine = max(hi for _, hi in off.crop(edge).getextrema()) <= 1 and abs(ink[0] - ink[1]) <= 0.25 * ink[1] and moved <= 0.03 * im.width
                told = f"at the edge {off.crop(edge).getextrema()}, ink {ink}, {a.getbbox()} {b.getbbox()}"
            else:
                told = f"{ImageStat.Stat(off).mean} apart"
                fine = max(ImageStat.Stat(off).mean) < 0.15 * (4 if "windows" in said else 1)
            if not fine or os.environ.get("TELL"):
                bad += not fine
                print(f"  {'    ' if fine else 'FAIL'}  {str(said)[:90]} on {size}: {told}")
    return bad


def main() -> int:
    bad = 0
    # Nobody to ask for more of Apple's emoji.
    looks._fetch_apple = lambda name: (0, b"")
    p = subprocess.Popen([sys.argv[1]], env={**os.environ, "LLMSELFBOT_WEB_AT": "http://127.0.0.1:1"}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    for size in ((640, 480), (97, 333), (256, 256), (900, 60), (3, 2), (1, 1)):
        im = scene(*size)
        for look in looks.LOOKS:
            for strength in (1.0, 0.37):
                p.stdin.write(json.dumps(["filter", {"w": im.width, "h": im.height, "rgb": base64.b64encode(im.tobytes()).decode(), "look": look, "strength": strength}]) + "\n")
                p.stdin.flush()
                got = Image.frombytes("RGB", size, base64.b64decode(json.loads(p.stdout.readline())["ok"]))
                want = looks.apply_look(im, look, strength)
                if look in GRAINY:
                    if size != (640, 480):
                        continue
                    a, b = ImageStat.Stat(got), ImageStat.Stat(want)
                    grain = [ImageStat.Stat(ImageChops.difference(x, looks.apply_look(im, look, strength))).mean for x in (got, want)]
                    fine = all(abs(x - y) < 0.6 for x, y in zip(a.mean + a.stddev + grain[0], b.mean + b.stddev + grain[1]))
                    said = f"{a.mean} {a.stddev} {grain[0]}\n    {b.mean} {b.stddev} {grain[1]}"
                else:
                    off = [hi for _, hi in ImageChops.difference(got, want).getextrema()]
                    fine, said = off == [0, 0, 0], f"off by up to {off}"
                if not fine:
                    bad += 1
                    print(f"  FAIL  {look} at {strength} on {size}: {said}")
    im = scene(400, 300).convert("RGBA")
    im.putalpha(scene(400, 300).getchannel("B"))
    for clear in (False, True):
        for to in ((360, 270), (77, 300), (9, 8), (1, 1), (400, 300), (900, 675)):
            p.stdin.write(json.dumps(["resize", {"w": im.width, "h": im.height, "rgba": base64.b64encode(im.tobytes()).decode(), "clear": clear, "to_w": to[0], "to_h": to[1]}]) + "\n")
            p.stdin.flush()
            got = Image.frombytes("RGBA", to, base64.b64decode(json.loads(p.stdout.readline())["ok"]))
            want = (im if clear else im.convert("RGB")).resize(to, Image.Resampling.LANCZOS).convert("RGBA")
            off = [hi for _, hi in ImageChops.difference(got, want).getextrema()]
            if any(off):
                bad += 1
                print(f"  FAIL  made {to}, {'see-through' if clear else 'whole'}: off by up to {off}")

    def ask(what, **kw):
        p.stdin.write(json.dumps([what, kw]) + "\n")
        p.stdin.flush()
        return json.loads(p.stdout.readline())["ok"]
    bad += touches(ask)
    p.stdin.close()
    print(f"looks: {len(looks.LOOKS)}, not the same: {bad}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
