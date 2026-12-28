"""How both halves write: typing, waiting, reactions, slips, splitting, night hours, moods and careful mode, on some thousands of
made-up texts and settings, with the same luck on both sides.

    cargo build --example manner
    python tests/contract/manner_check.py rust/target/debug/examples/manner [seed] [--show]
"""
import json
import os
import random
import subprocess
import sys
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

os.environ["TZ"] = "EST5EDT,M3.2.0,M11.1.0"
if hasattr(time, "tzset"):
    time.tzset()
sys.path.insert(0, str(Path(__file__).resolve().parent.parent.parent))
from app.utils import behavior, helpers, humanize, languages, mood, split_response, stealth  # noqa: E402

args = [a for a in sys.argv[1:] if not a.startswith("--")]
EXE, rnd = args[0], random.Random(int(args[1]) if len(args) > 1 else 28)
pick = rnd.choice
many = lambda one, most: [one() for _ in range(rnd.randrange(most + 1))]


class Luck:
    """Python's own random, except that what comes up is written down beforehand: dice.rs has the same."""
    def __init__(self, rolls):
        self.rolls, self.at = rolls, 0

    def random(self):
        self.at += 1
        return self.rolls[(self.at - 1) % len(self.rolls)]

    def uniform(self, low, high):
        return low + (high - low) * self.random()

    def randint(self, low, high):
        return low + int(self.random() * (high - low + 1))

    def choice(self, of):
        return of[int(self.random() * len(of))]

    def choices(self, of, weights=None, k=1):
        if weights is None:
            return [self.choice(of)]
        if sum(weights) <= 0:
            raise ValueError("Total of weights must be greater than zero")
        mark, total = self.random() * sum(weights), 0
        return [next((o for o, w in zip(of, weights) if mark < (total := total + w)), of[-1])]


WORDS = ["yo", "Hello", "wsp", "nah", "school", "Tomorrow", "l'école", "https://example.com/a_b", "12:30", "é", "😭", "👍🏽", "ok.", "what?!", "Mrs.", "no...", "a" * 40, "@sam", "u", "ptdr", "\u2014", "\u2013", "it’s", "*really*", "(lol)", "[5]", "Ñandú", "İstanbul", "x2",
         "translation", "original", "thinking", "sends", "Image"]
TAGS = ["[[REACT:😂]]", "[[REACT:😂]", "[[REACT_ONLY:💀]]", "[[REACT:nope]]", "[[REACT:", "[[REACT_ONLY:", "[[REACT", "[[REACT: 🔥 ]]", "[[REACT:👍", "[[REACT:]]", "[[REACT_ONLY]]", "[[REACT:" + "x" * 41 + "]]", "[[react:😂]]", "[[REACT:❤️]]]", "[[REACT_ONLY:👍", "]]", "[["]
GAPS = [" ", " ", " ", " ", "  ", "\n", "\n\n", "\t", " \n", "\r\n", "\u2028", "   "]
ASIDES = ["(translation: hi there)", "[Translated - hello]", "(english: x", "( English \u2013 ok ]", "Changed to: hey", "* In English, hello", "(Original version)", "originally", "Here's the translation:", "heres the translations", "As an AI, no", "Note to self: x", "- reasoning", "(translation hi)", "[translation:]"]
STAGES = ["*rolls eyes*", "[Image of a wide, annoyed eye-roll emoji]", "(sends a selfie)", "*sighs* [rolls eyes]", "[5]", "(lol)", "*", "**", "***", "*" + "a" * 81 + "*", "[ Snapchat is down ]", "*a*b*", "(Sending\nit)", "[pic)", "(blinks", " *waves* \n", "*hey* you", "(what)"]


def text(words=30, tags=.15):
    out = ""
    for _ in range(rnd.randrange(words)):
        out += (pick(TAGS) if rnd.random() < tags else pick(WORDS)) + pick(GAPS)
    return out if rnd.random() < .5 else out.strip()


number = lambda low, high: pick([rnd.uniform(low, high), rnd.uniform(low, high), int(rnd.uniform(low, high)), str(round(rnd.uniform(low, high), 1)), None, "x", True, -5, 10_000])
maybe = lambda **k: {n: f() for n, f in k.items() if rnd.random() < .8}
ZONES = ["Europe/Paris", "America/New_York", "Asia/Kathmandu", "Australia/Lord_Howe", "America/Sao_Paulo", "Asia/Gaza", "Asia/Jerusalem", "America/Nuuk", "Pacific/Chatham", "Europe/Dublin", "America/Santiago", "Africa/Cairo", "Asia/Beirut", "America/Havana", "UTC", "Etc/GMT+5"]
day = lambda: pick(["", None, "never", (datetime.now() + timedelta(days=pick([-400, -2, -1, 0, 1, 2, 40]))).strftime(pick(["%Y-%m-%d", " %Y-%m-%d "])), "2031-1-5", "2020-13-40"])
asked = []


def ask(what, *with_):
    asked.append((what, [rnd.random() for _ in range(rnd.randrange(3, 40))], *with_))


for _ in range(700):
    ask("typing", {"bot": {"typing": maybe(wpm_min=lambda: number(5, 100), wpm_max=lambda: number(5, 300), max_seconds=lambda: number(1, 90), think_min=lambda: number(0, 20), think_max=lambda: number(0, 20), pause_chance=lambda: number(0, 1))}}, text(), pick([0, .005, rnd.uniform(0, 60)]))
    ask("wait", many(lambda: pick([{"time": pick([0, 5, 12.5, 30, None]), **maybe(weight=lambda: pick([0, 1, 2.5, 60, None, -1]), to=lambda: pick([3, 40, 90.5, None, "9"]))}, "x", {}]), 6))
    ask("emojis", pick([None, "", "😂,💀 🔥  😂", "x" * 9 + " ok", many(lambda: pick(["😂", " 💀 ", "", "😂", 5, "👩‍👩‍👧‍👦👍🏽", "a sentence of words", None]), 60), {"a": 1}]))
    ask("mood", {"bot": {"mood": {"moods": pick([{"chill": "Be relaxed."}, {"sad": "a", "chill": "b", "hyper é": "c"}]), "shift_interval_min": pick([1, 1800]), "shift_interval_max": pick([1800, 3600])}}})
    ask("language", pick(["fr", "fr-CA", "pt_BR", " EN ", "", "xx", "zh-Hans", "haw", "é", "nb-NO"]))
for _ in range(4000):
    ask("reaction", text(12, .5), pick([None, "😂 💀", ["🔥", "👍"]]))
    ask("slip", text(8, 0))
    ask("typo", text(8, 0))
    ask("asides", pick(GAPS).join(pick([pick(ASIDES), text(6, 0)]) for _ in range(rnd.randrange(5))))
    ask("messages", text(40, 0), pick([1, 3, 20, 60, 1900]))
    ask("pieces", text(40, 0), pick([5, 20, 60, 160]))
    ask("touched", pick([text(12, .3), pick(ASIDES) + pick(GAPS) + text(9, .2)]))
for one in STAGES + ["", " "] + [pick(["(", "[", "*"]) + pick(WORDS + ["laughs", "Selfie", " nods "]) + pick(GAPS) + pick(WORDS) + pick([")", "]", "*", ""]) for _ in range(400)]:
    ask("stage", one)
for _ in range(3000):
    at = 1_798_000_000 + rnd.randrange(3 * 365 * 86400)
    ask("there", pick(ZONES), at)
    ask("night", {**maybe(enabled=lambda: pick([True, True, 1, False]), hours=lambda: pick(["2-8", "23-7", "0-0", "22 - 6", "8", "", None, "24-3", "x-5", "12-13", "-1-5"]), timezone=lambda: pick(ZONES + ["", "Nowhere/Land"]))}, at)
part = lambda: maybe(enabled=lambda: pick([True, False]), like_sent=lambda: pick([True, 1, False]), follow_back=lambda: pick([True, False]))
for _ in range(1500):
    cfg = {"bot": maybe(conservative=lambda: maybe(enabled=lambda: pick([True, True, False]), until=day, reply_scale=lambda: number(0, 2), wait_scale=lambda: number(0, 6)), calls=lambda: maybe(enabled=lambda: pick([True, False]), vc=lambda: pick([True, False]))),
           "services": {n: {"enabled": pick([True, True, False])} for n in ("tiktok", "x", "reddit", "snap")}, **{s: {**maybe(headless=lambda: pick([True, False, "yes"]), enabled=lambda: pick([True, True, False])), **{p: part() for p in rnd.sample(stealth.PUBLIC_PARTS, 3)}} for s in ("snapchat", "tiktok", "instagram", "x", "reddit", "telegram") if rnd.random() < .6}}
    ask("careful", cfg, pick([0, 1, 20, 400, 5000, 90_000]))


def python(q):
    what, rolls, a, b, more = [*q, None, None][:5]
    luck = Luck(rolls)
    for m in (behavior, humanize, mood, stealth):
        m.random = luck
    settings = lambda *_: a
    helpers.load_config = mood.load_config = settings
    if what == "typing":
        return [behavior.typing_time(b), behavior.typing_time(b, True), behavior.think_delay(), behavior.typing_bursts(more), behavior.typing_bursts(more, True)]
    if what == "mood":
        mood.current_mood, mood.log_system = "chill", lambda *_: None
        mood.shift_mood()
        return [mood.get_mood(), mood.get_mood_prompt(), luck.randint(a["bot"]["mood"]["shift_interval_min"], a["bot"]["mood"]["shift_interval_max"])]
    if what == "careful":
        return [stealth.conservative(a)["on"], stealth.rate(b, a), stealth.pace(b, a), stealth.jitter(b), stealth.report(a)]
    if what == "there":
        return behavior._local_time(datetime.fromtimestamp(b, timezone.utc), a).strftime("%Y-%m-%d %H:%M:%S")
    return {"wait": lambda: float(behavior.pick_wait(a)), "emojis": lambda: behavior.clean_emoji_list(a), "reaction": lambda: behavior.parse_reaction_tag(a, behavior.clean_emoji_list(b)), "slip": lambda: behavior.tiny_typo_fix(a), "typo": lambda: humanize.add_typo(a, 1.0),
            "asides": lambda: humanize.strip_meta(a), "stage": lambda: humanize.strip_stage_directions(a), "touched": lambda: humanize.humanize(a, .5), "messages": lambda: split_response.split_response(a, b), "pieces": lambda: behavior.style_chunk_split(a, b),
            "language": lambda: languages.language_name(a), "night": lambda: behavior.night_window_state(a, datetime.fromtimestamp(b, timezone.utc).astimezone())}[what]()


def near(a, b) -> bool:
    """The same, a rounding of the last digit aside."""
    if isinstance(a, (list, tuple)):
        return isinstance(b, list) and len(a) == len(b) and all(map(near, a, b))
    if isinstance(a, float):
        return isinstance(b, (int, float)) and abs(a - b) <= 1e-9 * max(1, abs(a))
    return a == b


theirs = json.loads(subprocess.run([EXE], input=json.dumps(asked).encode(), capture_output=True, check=True, env=os.environ).stdout)
seen, bad, fell = {}, {}, {}
for q, r in zip(asked, theirs):
    seen[q[0]] = seen.get(q[0], 0) + 1
    try:
        p = python(q)
    except Exception as e:
        # Settings nobody can write in the panel: Python stops at them, Rust goes on without.
        fell[repr(e)[:80]] = fell.get(repr(e)[:80], 0) + 1
        continue
    if not near(p, r):
        bad.setdefault(q[0], []).append((q, p, r))
for name, n in seen.items():
    print(f"  {'FAIL' if name in bad else 'PASS'}  {name}: {n}" + (f", {len(bad[name])} not the same" if name in bad else ""))
print(f"  Python could not go on with {sum(fell.values())} of them" + "".join(f"\n        {n}  {k}" for k, n in fell.items()))
if "--show" in sys.argv:
    for name, all_ in bad.items():
        for q, p, r in sorted(all_, key=lambda b: len(json.dumps(b[0][2:])))[:4]:
            print(f"\n== {name} {q[2:]!r}"[:900], [round(x, 3) for x in q[1][:6]], "\n   python:", repr(p)[:700], "\n   rust:  ", repr(r)[:700])
sys.exit(1 if bad else 0)
