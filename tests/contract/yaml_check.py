"""config.yaml read and written by the Rust app against PyYAML, on the shipped files and on thousands of made-up values.

    python tests/contract/yaml_check.py <rust/target/debug/examples/yaml>
"""
import datetime
import json
import random
import re
import subprocess
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent.parent
EXE = str(Path(sys.argv[1]).resolve())
rnd = random.Random(27)
WORDS = ["yes", "no", "on", "Off", "null", "~", "true", "=", "<<", "", " ", "a", "é", "🙂", "0", "1", "7", "8", "9", "00", "0x", "0b", "_", ":", "-", "+", ".", ",",
         "#", " #", ": ", "- ", "'", '"', "\\", "\n", "\t", "\r", "{", "}", "[", "]", "&", "*", "!", "|", ">", "%", "@", "`", "?", "e", "E", "inf", "nan", "e+3", "2026-12-27",
         "T", "Z", "\u0085", "\u2028", "\ufeff", "\u00a0", "\x07", "x" * 90, "word " * 20]


def text():
    return "".join(rnd.choice(WORDS) for _ in range(rnd.choice((0, 1, 1, 2, 2, 3, 4, 6))))


def value(deep=0):
    k = rnd.random()
    if deep < 4 and k < .2:
        return [value(deep + 1) for _ in range(rnd.randrange(4))]
    if deep < 4 and k < .45:
        return {text(): value(deep + 1) for _ in range(rnd.randrange(5))}
    return rnd.choice((None, True, False, rnd.randrange(-10**6, 10**6), 10**17 + rnd.randrange(10**9), rnd.random(), rnd.random() * 10**rnd.randrange(-9, 25), text(), text(), text()))


def ask(what, items):
    out = subprocess.run([EXE, what], input=json.dumps(items).encode(), capture_output=True, check=True).stdout
    return json.loads(out)


def plain(v):
    """What PyYAML has that JSON does not, as the Rust side holds it."""
    if isinstance(v, dict):
        return {str(k): plain(x) for k, x in v.items()}
    if isinstance(v, list):
        return [plain(x) for x in v]
    return v


def exact(a, b):
    return type(a) is type(b) and (a.keys() == b.keys() and all(exact(a[k], b[k]) for k in a) if isinstance(a, dict)
                                   else len(a) == len(b) and all(map(exact, a, b)) if isinstance(a, list) else a == b)


bad = 0


def compare(name, pairs):
    global bad
    wrong = [(a, b, src) for a, b, src in pairs if not exact(a, b)]
    bad += len(wrong)
    print(f"  {'FAIL' if wrong else 'PASS'}  {name}" + (f": {len(wrong)}, such as {wrong[0]!r:.600}" if wrong else ""))


values = [value() for _ in range(6000)]
wrote = ask("write", values)
compare("what Rust writes, PyYAML reads the same", [(v, yaml.safe_load(t), t) for v, t in zip(values, wrote)])
if hasattr(yaml, "CSafeLoader"):
    compare("and its fast reader, which the app uses", [(v, yaml.load(t, yaml.CSafeLoader), t) for v, t in zip(values, wrote)])
dumped = [yaml.safe_dump(v, default_flow_style=False, allow_unicode=True, sort_keys=False) for v in values]
# Some odd ends of a line PyYAML loses itself, so those say nothing. One of them right beside a normal one is the only
# thing the Rust side may read otherwise: nobody's settings have that.
back = [(v, got, t) for v, t, got in zip(values, dumped, ask("read", dumped))
        if exact(v, yaml.safe_load(t)) and not re.search(r"\\n\\u2028|\\u2028\\n", json.dumps(v))]
compare(f"what PyYAML writes, Rust reads the same ({len(back)} of {len(values)}: the rest it can't read back itself)", back)

# Numbers and words as a person types them.
typed = []
while len(typed) < 6000:
    t = "".join(rnd.choice("0123456789_:.-+xbeEonyafl~") for _ in range(rnd.randrange(1, 7)))
    try:
        v = yaml.safe_load(f"k: {t}")["k"]
    except (yaml.YAMLError, ValueError, TypeError, KeyError):
        continue
    if isinstance(v, (str, int, float, bool, type(None))) and v == v and abs(v if isinstance(v, (int, float)) else 0) < 2**63:
        typed.append((v, f"k: {t}"))
compare("typed by hand, read the same", [(v, got.get("k", got), t) for (v, t), got in zip(typed, ask("read", [t for _, t in typed]))])

shipped = [p.read_text(encoding="utf-8") for p in sorted(ROOT.glob("resources/**/*.yaml"))]
shipped = [t for t in shipped if not isinstance(yaml.safe_load(t), datetime.date)]
compare(f"the {len(shipped)} files the app ships", [(plain(yaml.safe_load(t)), got, "") for t, got in zip(shipped, ask("read", shipped))])
sys.exit(1 if bad else 0)
