"""Every filter on the same pictures, by Pillow (app/utils/looks.py) and by the Rust app (rust/src/looks.rs): what comes out has
to be the same, to the last pixel. So does one made smaller. Grain is never the same twice, so for that it is how much there is of it.

    python tests/contract/looks_check.py rust/target/release/examples/ai"""
import base64
import json
import os
import random
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
os.environ["LLMSELFBOT_DATA_DIR"] = tempfile.mkdtemp(prefix="looks-")

from PIL import Image, ImageChops, ImageStat  # noqa: E402

from app.utils import looks  # noqa: E402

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


def main() -> int:
    bad = 0
    p = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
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
    p.stdin.close()
    print(f"looks: {len(looks.LOOKS)}, not the same: {bad}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
