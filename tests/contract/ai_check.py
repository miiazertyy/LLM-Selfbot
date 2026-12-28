"""Replies, small jobs, pictures and hearing: rust/src/ai.rs against app/utils/ai.py, asked for the same things with the same
settings on the same made-up internet (internet.py).

    python tests/contract/ai_check.py <rust/target/debug/examples/ai> [story ...] [--show]

What comes of each has to be the same, what they ask the providers for, and what is counted. Trying the same thing again is
left out: Groq's own library waits out a limit and asks the same key up to twice more, where the Rust app goes on to the next.
"""
import base64
import difflib
import io
import json
import re
import sqlite3
import struct
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from contract import environment  # noqa: E402
from internet import Internet, tune, wav  # noqa: E402

show = "--show" in sys.argv
EXE, *only = [a for a in sys.argv[1:] if a != "--show"]


def m(name, provider="mistral"):
    return {"provider": provider, "model": name}


def picture():
    from PIL import Image
    out = io.BytesIO()
    Image.new("RGB", (4, 4), (9, 99, 200)).save(out, "PNG")
    return "data:image/png;base64," + base64.b64encode(out.getvalue()).decode()


KEYS = {"GROQ_API_KEY_1": "groq-one", "MISTRAL_API_KEY": "mistral-one", "OPENAI_API_KEY": "openai-one", "ANTHROPIC_API_KEY": "anthropic-one"}
MORE = {**KEYS, "GROQ_API_KEY_2": "groq-two", "MISTRAL_API_KEY_2": "mistral-two"}
HI = ["reply", {"prompt": "hi é", "instructions": "be nice"}]
LONG = ["reply", {"instructions": "be nice", "history": [{"role": "user" if i % 2 else "assistant", "content": f"line {i}"} for i in range(1, 10)]}]
KNOWN = {"name": "Zoé", "age": "22"}
SMALL = [["remember", {"said": "I live in \"Paris\"", "answered": "ok {}", "known": KNOWN}], ["remember", {"said": "x", "answered": "y"}], ["forget", {"said": "lol no", "known": KNOWN}],
         ["forget", {"said": "lol no", "known": {}}], ["language", {"history": LONG[1]["history"], "now": "line 9"}], ["language", {"history": [], "now": "salut"}],
         ["shorten", {"history": LONG[1]["history"], "instructions": "be nice"}], ["shorten", {"history": LONG[1]["history"][:8], "instructions": "be nice"}],
         ["summary", {"lines": [["Me", "hi"], ["Zoé", "tea?"]], "their": "Zoé", "length": "short", "language": "fr"}], ["summary", {"lines": [["Me", "hi"]], "their": "Z", "length": "?", "language": "auto"}],
         ["summary", {"lines": [], "their": "Z", "length": "short", "language": "sv"}], ["condense", {"prompt": "me", "instructions": "Long one", "max_tokens": 900}],
         *(["nudge", {"said": "you there?", "days": d, "instructions": "be nice"}] for d in (0.25, 2, 4.06))]
WEB = ["web", {"messages": [{"role": "system", "content": "look it up"}, {"role": "user", "content": "tea"}]}]
HEAR = ["hear", {"sound": base64.b64encode(b"OggS made up").decode(), "name": "voice.ogg"}]


TALKS = {**KEYS, **{f"{p}_API_KEY": f"{p.lower()}-one" for p in ("DEEPGRAM", "CARTESIA", "ELEVENLABS", "GEMINI", "XAI", "FISH", "RIME", "MINIMAX")}}
# Marks, links, faces and dashes that are not for reading out, and enough of it for several pieces.
NOTE = ["note", {"text": " <@123> **hey** you \u2014 it's `me` \U0001f600\u2600 https://a.example/b?c "}]
STORY = ["note", {"text": "So we went to the lake. It was cold! Was it? " * 9 + "word " * 60 + "The end."}]
HEAR_WAV = ["hear", {"sound": base64.b64encode(wav(tune("hi"), 16000)).decode(), "name": "call.wav"}]


def line(text="Hey, it's me.", **calls):
    return ["line", {"calls": calls, "text": text}]


def sounds():
    """Every kind of WAV a speech server sends, from and to the speeds in use."""
    def kind(kind, bits, body, rate=24000, channels=1, longer=b""):
        head = struct.pack("<HHIIHH", kind, channels, rate, 0, 0, bits) + longer
        return b"RIFF\0\0\0\0WAVE" + b"LIST" + struct.pack("<I", 3) + b"abc\0" + b"fmt " + struct.pack("<I", len(head)) + head + b"data" + struct.pack("<I", len(body)) + body + b"tail"
    loud = [((i * 7919) % 2400 - 1200) / 1000 for i in range(500)]
    whole = tune("a long one", 1500)
    ext = struct.pack("<HHIH14s", 22, 16, 4, 3, b"\0" * 14)
    all_ = [wav(whole, r) for r in (8000, 16000, 22050, 24000, 44100, 48000)] + [
        wav(whole, 48000, 2), wav(whole, 24000, ends=False), kind(3, 32, struct.pack("<500f", *loud)), kind(3, 64, struct.pack("<500d", *loud)), kind(0xFFFE, 32, struct.pack("<500f", *loud), longer=ext),
        kind(1, 8, bytes(range(256))), kind(1, 24, bytes((i * 37) % 256 for i in range(900))), kind(1, 32, struct.pack("<500i", *(int(s * 1.7e9) for s in loud)))]
    return [["sound", {"wav": base64.b64encode(w).decode(), "to": to}] for w in all_ for to in (16000, 24000, 48000)]


def pictures():
    p = picture()
    return [["picture", {"prompt": "nice?", "instructions": "be nice", "url": p, "history": LONG[1]["history"]}], ["picture", {"prompt": "nice?", "instructions": "be nice", "url": p}],
            ["picture", {"prompt": "nice?", "instructions": "be nice", "url": "data:image/webp;base64,AAAA", "history": LONG[1]["history"][-1:]}], ["look", {"prompt": "nice?", "instructions": "be nice", "url": p}]]


# Settings under bot:, keys, and what is asked for, one after another.
STORIES = {
    "plain": ({"groq_models": ["talk-a", "talk-b"], "max_reply_tokens": 200}, KEYS, [HI, LONG, ["reply", {"prompt": "hi", "instructions": "", "max_tokens": 1500}]]),
    "small": ({"groq_models": ["talk-a", "talk-b"], "groq_small_model": "talk-s"}, KEYS, SMALL),
    "small-elsewhere": ({"models": {"replies": [m("talk-a")], "small": [m("talk-thinks-aloud", "openai")]}}, KEYS, SMALL),
    "small-no-groq": ({"models": {"replies": [m("talk-a", "gemini"), m("talk-b")]}}, {"MISTRAL_API_KEY": "mistral-one"}, SMALL[:3] + [WEB, HEAR]),
    "small-broken": ({"groq_models": ["talk-hiccup"], "groq_small_model": "missing"}, KEYS, SMALL[::3]),
    "sampling": ({"models": {"replies": [m("talk-a"), m("talk-c", "anthropic")]}, "sampling": {"temperature": 3, "top_p": "0.5", "frequency_penalty": "", "presence_penalty": -9}}, KEYS, [HI]),
    "sampling-few": ({"models": {"replies": [m("talk-c", "anthropic")]}, "sampling": {"temperature": 0, "top_p": "x", "frequency_penalty": 1}}, KEYS, [HI]),
    "sampling-refused": ({"models": {"replies": [m("talk-plain"), m("talk-c")]}, "sampling": {"temperature": 1, "top_p": 0.5}}, KEYS, [HI, HI]),
    "sampling-refused-groq": ({"groq_models": ["talk-plain"], "sampling": {"top_p": 0.5}}, KEYS, [HI, HI]),
    "limited": ({"groq_models": ["talk-minute", "talk-b"]}, MORE, [HI, HI]),
    "limited-all": ({"groq_models": ["talk-minute", "talk-moment"]}, KEYS, [HI, HI, ["rested", {}], HI]),
    "limited-keys": ({"models": {"replies": [m("talk-minute"), m("talk-b")]}}, MORE, [HI, HI]),
    "refused-key": ({"models": {"replies": [m("talk-a"), m("talk-b", "openai")]}}, {**MORE, "MISTRAL_API_KEY": "refused"}, [HI, HI]),
    "refused-all": ({"models": {"replies": [m("talk-a")]}}, {"MISTRAL_API_KEY": "refused", "MISTRAL_API_KEY_2": "broke"}, [HI, *SMALL[:1]]),
    "down": ({"models": {"replies": [m("talk-hangs-up"), m("talk-hiccup"), m("missing", "openai"), m("talk-b", "groq")]}}, KEYS, [HI, HI]),
    "down-all": ({"models": {"replies": [m("talk-hiccup"), m("missing", "openai")]}}, KEYS, [HI, SMALL[-1]]),
    "short": ({"groq_models": ["talk-short"]}, KEYS, [HI, ["reply", {"prompt": "hi", "instructions": "", "max_tokens": 1500}]]),
    "short-never": ({"groq_models": ["talk-short"], "max_reply_tokens": 5000}, KEYS, [HI]),
    "too-long": ({"groq_models": ["talk-small"]}, KEYS, [LONG, HI]),
    "too-long-both": ({"models": {"replies": [m("talk-tiny"), m("talk-small", "openai")]}}, KEYS, [LONG]),
    "too-long-first": ({"models": {"replies": [m("talk-tiny"), m("talk-b", "openai")]}}, KEYS, [LONG, LONG]),
    "too-long-ever": ({"groq_models": ["talk-tiny"]}, KEYS, [LONG, HI]),
    "thinks": ({"models": {"replies": [m("talk-thinks"), m("talk-b")]}}, KEYS, [HI]),
    "thinks-aloud": ({"models": {"replies": [m("talk-thinks-aloud")]}}, KEYS, [HI]),
    "thinks-long": ({"models": {"replies": [m("talk-thinks-long")]}}, KEYS, [HI, ["reply", {"prompt": "hi", "instructions": "", "max_tokens": 850}]]),
    "cut-short": ({"models": {"replies": [m("talk-cut-short")]}}, KEYS, [HI]),
    "never-done": ({"models": {"replies": [m("talk-never-done")]}}, KEYS, [HI]),
    "together": ({"models": {"replies": [m("talk-a"), m("talk-b"), m("talk-c", "openai")]}}, KEYS, [["together", {"n": 3}], HI]),
    "nobody": ({"models": {"replies": [m("talk-a", "gemini")]}}, KEYS, [HI, ["nobody", {}]]),
    "nobody-hears": ({"models": {"replies": [m("talk-a")], "stt": [m("w", "openai")], "vision": [m("v", "gemini")], "small": [m("s", "openai")], "web": [m("s", "openai")]}}, {"MISTRAL_API_KEY": "x"},
                     [HEAR, *pictures(), WEB, SMALL[0]]),
    "wont-load": ({"models": {"replies": [m("talk-no-memory", "local"), m("talk-b")]}, "local": {"base_url": "https://mine.example/v1", "enabled": True}}, KEYS, [HI, HI, ["nobody", {}]]),
    "wont-load-any": ({"models": {"replies": [m("wont-load", "local")]}, "local": {"base_url": "https://mine.example/v1", "enabled": True, "api_key": "mine"}}, KEYS, [HI, ["nobody", {}], HI, ["rested", {}], HI]),
    "web": ({"groq_models": ["talk-a"], "groq_web_model": "talk-web", "models": {"web": [m("talk-w")]}}, KEYS, [WEB]),
    "web-groq": ({"groq_models": ["talk-a"], "models": {"web": [m("talk-browses", "groq")]}}, KEYS, [WEB]),
    "web-limited": ({"groq_models": ["talk-a"], "models": {"web": [m("talk-minute"), m("talk-b", "openai")]}}, KEYS, [WEB]),
    "hear": ({"groq_models": ["talk-a"], "groq_whisper_model": "ears"}, KEYS, [HEAR]),
    "hear-elsewhere": ({"groq_models": ["talk-a"], "groq_whisper_model": "ears", "models": {"stt": [m("deaf", "openai"), m("ears-2", "openai")]}}, KEYS, [HEAR]),
    "hear-nothing": ({"groq_models": ["talk-a"], "groq_whisper_model": "deaf"}, KEYS, [HEAR]),
    **{f"speaks-{p}": ({"models": {"tts": [{**m(model, p), "voice": voice}]}}, TALKS, [NOTE, STORY, line(), line(speak=f"{p}:{model}"), line(speak=f"{p}:{model}", voice=voice)])
       for p, model, voice in (("deepgram", "aura-2", "aura-2-apollo-en"), ("elevenlabs", "eleven_v3", "e-one"), ("cartesia", "sonic-3", "c-two"), ("gemini", "gemini-3.8-flash-tts", "Puck"), ("mistral", "voxtral-mini-tts-3-0", "voice_447"),
                               ("xai", "grok-tts", "rex"), ("fish", "s1", "f-one"), ("rime", "coda", "lyra"), ("minimax", "speech-2.8-hd", "English_radiant_girl"), ("openai", "gpt-4o-mini-tts", "cedar"))},
    "speaks-groq": ({}, TALKS, [NOTE, STORY, line(), line(voice="diana"), line(speak="groq:canopylabs/orpheus-v1-english", voice="diana")]),
    "speaks-groq-set": ({"tts": {"voice": "hannah", "tones": ["[sad]"]}, "groq_tts_model": "other-voice"}, TALKS, [NOTE, STORY, line()]),
    "speaks-no-tones": ({"tts": {"voice": "hannah", "tones": []}}, TALKS, [NOTE]),
    "speaks-off": ({"tts": {"enabled": False}}, TALKS, [NOTE]),
    "speaks-nothing": ({}, TALKS, [["note", {"text": "https://a.example \U0001f600 **"}]]),
    "speaks-older": ({"models": {"tts": [m("gemini-2.5-pro-preview-tts", "gemini")]}}, TALKS, [["note", {"text": "the older way"}], line("the older way")]),
    "speaks-quiet": ({"models": {"tts": [m("gemini-3.8-flash-tts", "gemini")]}}, TALKS, [["note", {"text": "quiet"}], ["rested", {}], line("quiet", speak="gemini:gemini-3.8-flash-tts")]),
    "speaks-chain": ({"models": {"tts": [{**m("eleven_v3", "elevenlabs"), "voice": "gone"}, {**m("mute", "openai"), "voice": "cedar"}, {**m("s1", "fish"), "voice": "f-two"}]}}, TALKS, [NOTE]),
    "speaks-instead": ({"models": {"tts": [{**m("s1", "fish"), "voice": "f-two"}]}}, TALKS, [line(speak="elevenlabs:eleven_v3", voice="gone"), line(speak="elevenlabs:eleven_v3"), line(speaker="elevenlabs", voice="e-one"),
                         line(speaker="elevenlabs", voice="e-one", elevenlabs_model="eleven_turbo_v2_5"), line(speak="nowhere:x"), line(speak="openai:mute", voice="cedar"),
                         *(line(speak=f"minimax:m-{x}") for x in ("odd", "limited", "refused"))]),
    "speaks-no-key": ({"models": {"tts": [m("aura-2", "deepgram"), {**m("tts-1", "openai"), "voice": "alloy"}]}}, KEYS, [NOTE, line(), line(speak="deepgram:aura-2")]),
    "speaks-keys": ({"models": {"tts": [m("aura-2", "deepgram")]}}, {**TALKS, "DEEPGRAM_API_KEY": "refused", "DEEPGRAM_API_KEY_2": "limited", "DEEPGRAM_API_KEY_3": "deepgram-three"}, [NOTE, line()]),
    "speaks-breaks": ({"models": {"tts": [{**m("tts-1", "openai"), "voice": "alloy"}]}}, KEYS, [["note", {"text": STORY[1]["text"].replace("The end", "BREAK")}]]),
    "speaks-breaks-own": ({"models": {"tts": [m("coda", "rime")]}}, TALKS, [["note", {"text": "word " * 200 + "BREAK."}]]),
    **{f"hears-{p}": ({"models": {"stt": [m(model, p)]}}, TALKS, [HEAR, HEAR_WAV]) for p, model in (("deepgram", "nova-3"), ("elevenlabs", "scribe_v2"), ("cartesia", "ink-whisper"))},
    "hears-older": ({"models": {"stt": [m("nova-2", "deepgram")]}}, TALKS, [HEAR]),
    "hears-instead": ({"groq_whisper_model": "ears", "models": {"stt": [m("nova-3", "deepgram"), m("scribe_v2", "elevenlabs")]}}, {**KEYS, "DEEPGRAM_API_KEY": "broke"}, [HEAR]),
    "voices": ({}, TALKS, [["voices", {"provider": p, "model": "m"}] for p in ("groq", "openai", "gemini", "mistral", "xai", "deepgram", "rime", "minimax", "cartesia", "fish", "elevenlabs", "cartesia", "local", "together", "nowhere", "")]
               + [["voices", {"provider": "local", "model": "builtin:supertonic-3"}]]),
    "voices-refused": ({}, {**KEYS, "CARTESIA_API_KEY": "refused", "FISH_API_KEY": "broke"}, [["voices", {"provider": p}] for p in ("cartesia", "fish")]),
    "wants-a-voice": ({}, KEYS, [["wants", {"all": ["Send me a voice message", "send it with your voice", "prove that you are human", "prove ur real", "are you a bot?", "are you an ai", "are you reality", "SPEAK", "speaker", "you're a bot", "you are bot", "you're bots",
                      "let me hear ur voice", "can we hear you", "not real person", "say something", "talk to  me", "hi", "", "é speak é", "voice\nmessage", "SEND\nvoice"]}]]),
    "sound": ({}, KEYS, sounds()),
    "pictures": ({"groq_models": ["talk-a"], "groq_image_model": "talk-eyes"}, KEYS, pictures()),
    "pictures-elsewhere": ({"groq_models": ["talk-a"], "models": {"vision": [m("talk-eyes")]}}, KEYS, pictures()),
    "pictures-blind": ({"groq_models": ["talk-a"], "groq_image_model": "missing"}, KEYS, pictures()),
}


class Half:
    def __init__(self, folder, cmd):
        self.web = Internet()
        self.folder = folder
        env = environment(folder, self.web.at)
        subprocess.run([sys.executable, "-c", f"import sys; sys.path[:0] = [{str(HERE)!r}, {str(HERE.parent.parent)!r}]; import cases; cases.make_data()"], env=env, check=True, stdout=subprocess.DEVNULL)
        self.log = open(folder.parent / f"{folder.name}.log", "w+b")
        self.p = subprocess.Popen(cmd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.log, cwd=HERE.parent.parent)

    def ask(self, what, a):
        self.web.asked.clear()
        self.web.hold = a.get("n", 0) if what == "together" else 0
        self.p.stdin.write((json.dumps([what, a]) + "\n").encode())
        self.p.stdin.flush()

    def told(self, together):
        """What came of it, and what was asked for on the way."""
        line = self.p.stdout.readline()
        if not line:
            self.log.seek(0)
            raise SystemExit(f"{self.folder.name} ended: {self.log.read().decode(errors='replace')[-3000:]}")
        asked = []
        for a in self.web.told() if together else self.web.asked[:]:
            # Rust tells Anthropic who is asking in its own way as well, as both do to try a model.
            if "x-api-key" in a["who"]:
                a["who"] = {k: v for k, v in a["who"].items() if k in ("authorization", "content-type")}
            # Which of Groq's keys is next: Python goes round them, Rust leaves the one that ran out for last.
            if a["who"].get("authorization") == "Bearer groq-two":
                a["who"]["authorization"] = "Bearer groq-one"
            if together or not asked or asked[-1] != a:
                asked.append(a)
        return json.loads(line), asked

    def counted(self):
        c = sqlite3.connect(self.folder / "config" / "bot_data.db")
        try:
            # Trying again counts again, so failures are there or not, and which of Groq's keys it was is not the same.
            used = c.execute("SELECT provider, model, job, requests, errors > 0, limited > 0, input_tokens, output_tokens, reasoning_tokens FROM model_usage ORDER BY 1, 2, 3").fetchall()
            # Python doesn't say which of Groq's keys spoke.
            left = [(p, n, k[:12] or "GROQ_API_KEY" * (p == "groq"), [{x: y for x, y in one.items() if x != "reset_at"} | {"resets": "reset_at" in one} for one in json.loads(d)]) for p, n, k, d in
                    c.execute("SELECT provider, model, key, data FROM model_limits ORDER BY 1, 2, 3")]
            return used, left
        finally:
            c.close()

    def forget(self):
        c = sqlite3.connect(self.folder / "config" / "bot_data.db", timeout=15)
        c.executescript("DELETE FROM model_usage; DELETE FROM model_limits;")
        c.close()


def differ(out, where, a, b):
    if a == b:
        return 0
    text = [json.dumps(x, ensure_ascii=False, indent=1, sort_keys=True).splitlines() for x in (a, b)]
    out.append(f"  {where}:\n" + "\n".join("    " + line[:300] for line in list(difflib.unified_diff(*text, "python", "rust", n=2, lineterm=""))[2:60]))
    return 1


def tell(stories) -> int:
    """How many of these don't come out the same."""
    wrong = 0
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        halves = [Half(Path(t) / "python", [sys.executable, str(HERE / "ai_python.py")]), Half(Path(t) / "rust", [str(Path(EXE).resolve())])]
        for name, (bot, env, steps) in stories.items():
            bad = 0
            for h in halves:
                h.forget()
                h.ask("new", {"config": {"bot": bot, "notifications": {"error_webhook": ""}}, "env": env})
            for h in halves:
                h.told(False)
            out = []
            for i, (what, a) in enumerate(steps):
                for h in halves:
                    h.ask(what, a)
                got = [h.told(what == "together") for h in halves]
                if show:
                    out.append(f"{name} {i} {what} " + json.dumps(got[1][0], ensure_ascii=False)[:300] + str([f"{x['ask'].split(' ')[1].split('/')[0]}:{x.get('sent', {}).get('model')}" for x in got[1][1]]))
                bad += differ(out, f"{name}, {i} {what}, what came of it", got[0][0], got[1][0]) + differ(out, f"{name}, {i} {what}, what was asked", got[0][1], got[1][1])
            # Counted a moment after the answer.
            for h in halves:
                h.ask("settle", {})
                h.told(False)
            bad += differ(out, f"{name}, what is counted", *(h.counted() for h in halves))
            print("\n".join([("FAIL " if bad else "PASS ") + name, *out]), flush=True)
            wrong += bool(bad)
        for h in halves:
            h.p.stdin.close()
            h.p.wait(10)
            h.log.close()
            h.web.stop()
        if show:
            print(re.sub(r"\x1b\[[0-9;]*m", "", (Path(t) / "python.log").read_text(encoding="utf-8", errors="replace"))[-6000:])
            print("---- rust")
            log = Path(t) / "rust" / "logs" / "app.jsonl"
            print("\n".join(json.loads(line)["text"] for line in log.read_text(encoding="utf-8").splitlines())[-6000:])
    return wrong


def main():
    stories = [(k, v) for k, v in STORIES.items() if not only or k in only]
    lanes = min(4, len(stories))
    with ThreadPoolExecutor(lanes) as pool:
        wrong = sum(pool.map(tell, (dict(stories[i::lanes]) for i in range(lanes))))
    print(f"{len(stories) - wrong} of {len(stories)} the same")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
