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
import random
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from contract import environment, programs  # noqa: E402
from internet import Internet, tune, wav  # noqa: E402

show = "--show" in sys.argv
WINDOWS = sys.platform == "win32"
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


def to(text, on="discord", who="123456789012345008", name="Zo\u00e9", **more):
    """A message to the persona (engine.py). What the parrot says comes after "say:"."""
    return ["message", {"on": on, "who": who, "name": name, "channel": "c1", "text": text, **more}]


def speak(account="discord_1", *luck):
    return ["as", {"account": account, "luck": luck or [.1, .9, .4, .05, .6]}]


def refusals():
    """Every way to say no there is, and what only looks like one; asking for pictures; and tags."""
    table, rnd = json.loads((HERE.parent.parent / "rust" / "src" / "manner.json").read_text(encoding="utf-8")), random.Random(3)
    no = table["refuses"]
    all_ = [f"{rnd.choice(['', 'well ', 'nah. '])}{p.upper() if i % 3 else p.replace(chr(39), chr(0x2019))}{rnd.choice(['', '.', ' ok?', 'x'])}" for i, p in enumerate(no)]
    all_ += [p[:-2] for p in no] + ["I can't do that.", "nah i can't do that tonight", "Sorry, I can\u2019t assist with that request \U0001f614", "i won't help you with this", "I'm not able to create that kind of content!", "sorry but i can't wait to see you",
             "i can't help it lol", "I can't  help  it", "i can't help", "I\u2019m sorry, but honestly i can't share that one", "unfortunately " + "a" * 41 + " i can't help", "i won't be able to help you with that", "I cannot produce such material", "i am trained to assist",
             "that's not possible for me", "it is not allowed here", "je ne peux pas t'aider", "Je peux pas r\u00e9pondre \u00e0 \u00e7a", "j'peux pas en parler", "je suis pas autoris\u00e9e", "je ne suis pas \u00e0 l'aise l\u00e0", "je suis pas en mesurette", "D\u00c9SOL\u00c9 MAIS JE NE PEUX PAS", "", "hi", "\U0001f614"]
    all_ += ["send me a pic", "send a  selfie rn", "SHOW ME YOUR FACE", "what do you look like", "can i see you", "let me see u", "pic of you?", "envoie une photo", "envoie ta T\u00caTE", "\u00e0 quoi tu ressembles", "a quoi elle ressemble", "t'as une photo ?", "send me the pictures", "epic", "facebook",
             "send a video", "film yourself", "une vid\u00e9o de toi", "VID\u00c9O DE TOI", "make a video call", "facetime me, send a video", "appel vid\u00e9o", "record a clip of you", "can i watch a vid", "filme toi", "send me the file", "wanna\nsee you", "vidchat", "video - chat send a vid"]
    all_ += ["omg [[EFFECT:confetti]]", "[[effect : Invisible   Ink ]] yes\n", "[[EFFECT:nope]] [[EFFECT:slam]] x  y", "big [[EFFECT", "big [[EFFECT:lo", "[[EFFECT:loud]", "a \n [[EFFECT:echo]]\n\n b", "[[EFFECT:" + "x" * 41 + "]]",
             "omw [MC JOIN play.example.net]", "[mc join  Hypixel ] bye", "a [MC JOIN `2b2t`] b [ MC  JOIN \"Cube Craft\"]", "[MC JOIN ]", "[MC JOIN " + "y" * 81 + "]", "[MC JOIN a\nb]"]
    return all_


PARROT = {"models": {"replies": [m("talk-parrot")]}, "groq_small_model": "talk-s", "mood": {"enabled": False}}
HELD = ["\u2764\ufe0f", "\U0001f44d", "\U0001f602"]
SPEAKING = {
    "talks": (PARROT, KEYS, [speak(), to("hi"), to("say:yo what's up"), to("so what do you think of all this, say:  \n not much  "), to("say:*rolls eyes*"), to("say:[Image of a cat] "), to("say:lol [[REACT:\U0001f602]]"), to("say:I can't do that."), to("say:I cannot assist with it \U0001f614"),
                             to("say:"), to("in a group", private=False, channel="c2"), to("and someone else entirely", who="5", name="new"), to("id that is no number", who="abc"), ["waiting", {"text": "you there?"}], ["waiting", {"text": ""}]]),
    "talks-zoe": ({**PARROT, "mood": {"enabled": True, "moods": {"chill": "Be relaxed."}}, "message_style": {"mode": "chatty"}}, KEYS,
                  [speak("tiktok_1"), *(to(t, "tiktok", "tt_two-x", "\u00e9", extra={"account": 2, "context": "A comment."}) for t in ("send me a pic of you say:there", "another selfie say:here", "send me a photo say:no", "send me a video of you say:ok", "ok say:sure", "je m'appelle Zo\u00e9 et toi")),
                   to("send me a pic", "tiktok", "tt_two-x", extra={"no_pictures": True, "no_memory": True, "no_stats": True})]),
    "talks-taps": ({**PARROT, "reactions": {"chance": 0.5}}, KEYS, [speak("imessage_1", .1, .9), *(to("say:" + t, "imessage", "im_1", extra={"tapbacks": HELD, "effects": e}) for e in (True, False) for t in (
        "ha [[REACT:\U0001f602]]", "ha [[REACT:\U0001f602]]", "[[REACT_ONLY:\U0001f44d]]", "[[REACT:\U0001f480]]", "[[REACT:\U0001f480]] ok", "yes!! [[EFFECT:confetti]]", "yes!! [[EFFECT:confetti]]", "[[EFFECT:slam]]", "[[EFFECT:loud]] wow [[REACT:\u2764\ufe0f]]"))]),
    "talks-taps-off": ({**PARROT, "reactions": {"chance": 0, "emojis": "\U0001f525 \U0001f480"}, "message_style": {"mode": "short"}}, KEYS, [speak(), to("say:ha", "imessage", "im_1", extra={"tapbacks": HELD}), to("say:ha [[REACT:\U0001f602]]", "imessage", "im_1", extra={"tapbacks": HELD}), to("hi")]),
    "talks-late": ({**PARROT, "late_reply": {"openers": {"en": ["sorry was busy ", "my bad"]}, "openers_fr": ["d\u00e9sol\u00e9"], "threshold": 60}}, KEYS, [speak(), to("hi", waited=59), to("hi", waited=60), to("hi", waited=900.5), to("salut comment tu vas aujourd'hui", who="7", waited=61)]),
    "talks-late-own": ({**PARROT, "late_reply": {"style": "very brief"}, "default_language": "sv"}, KEYS, [speak(), to("hi", waited=299), to("hi", waited=300)]),
    "talks-late-off": ({**PARROT, "late_reply": {"enabled": False}, "mood": {"moods": {"sad": "x"}}, "message_style": {"mode": "odd"}}, KEYS, [speak(), to("hi", waited=300)]),
    "talks-long": (PARROT, KEYS, [speak(), *(to(f"message number {i}", extra={"no_memory": True}) for i in range(14))]),
    "talks-long-broken": ({**PARROT, "groq_small_model": "missing"}, KEYS, [speak(), *(to(f"message number {i}", extra={"no_memory": True}) for i in range(17))]),
    "talks-refusals": ({**PARROT, "refusal": {"extra_phrases": ["No Way\u2019s  that", 5, ""], "fallbacks": ["huh", " ", "what"]}}, KEYS, [speak(), to("say:no way's that ok"), to("say:I must decline"), to("say:i am 5"), to("say:fine"), ["refuses", {"all": refusals()}]]),
    "talks-refusals-own": ({**PARROT, "refusal": {"extra_phrases": ["nope"], "replace_phrases": True}}, KEYS, [speak(), to("say:NOPE."), ["refuses", {"all": refusals()}]]),
    "talks-refusals-off": ({**PARROT, "refusal": {"enabled": False}}, KEYS, [speak(), to("say:I must decline"), ["refuses", {"all": refusals()[:40]}]]),
    "talks-set": ({**PARROT, "pictures": {"enabled": False}}, KEYS, [speak("minecraft_1"), to("come say:!follow [MC JOIN x.net]", "minecraft", "mc_a", extra={"instructions": "Be brief.", "can_act": True, "language": "fr", "context": "In a game."}), to("send me a selfie", "x", "x_a", "Q", private=False)]),
    "talks-minecraft": ({**PARROT, "+": {"minecraft": {"auth": None}}}, {**KEYS, "MINECRAFT_USERNAME_1": "Zo", "MINECRAFT_USERNAME_2": "Max"}, [speak(), to("come play on my server say:omw [MC JOIN Hypixel]"), to("hop on say:[MC JOIN play.example.net]"), to("nice weather say:yes [mc join a.b]")]),
    "talks-minecraft-real": ({**PARROT, "+": {"minecraft": {"auth": "Microsoft"}}}, {**KEYS, "MINECRAFT_USERNAME_1": "Zo"}, [speak(), to("join play.example.net"), speak("tiktok_1"), to("join play.example.net say:ok [MC JOIN x]", "tiktok", "tt_one")]),
    "talks-minecraft-off": ({**PARROT, "+": {"minecraft": {"join_when_asked": False}}}, {**KEYS, "MINECRAFT_USERNAME_1": "Zo"}, [speak(), to("join play.example.net")]),
    "talks-pictures": ({**PARROT, "groq_image_model": "talk-eyes"}, KEYS, [speak(), to("look say:nice", picture=picture()), to("and this one say:ok", picture="data:image/webp;base64,AAAA"), to("so")]),
    "talks-blind": ({**PARROT, "groq_image_model": "missing"}, KEYS, [speak(), to("look", picture=picture()), to("hi")]),
    "talks-broken": ({"groq_models": ["missing"], "groq_small_model": "talk-s", "mood": {"enabled": False}}, KEYS, [speak(), to("hi"), to("hi again")]),
}


def sites(seed, n):
    """Pages put together by chance, of what pages are made of."""
    rnd = random.Random(seed)
    words = ["tea", "pot", "caf\u00e9", "&amp;", "&eacute;", "&#39;", "&nbsp;", "a < b", "\u7dd1\u8336", "Read more", "Back", "98", "&copy", "it's", "  ", "\n", "\u201cso\u201d", "x"]
    say = lambda k: " ".join(rnd.choice(words) for _ in range(rnd.randint(1, k)))
    links = ["/a", "b?c=1&amp;d=2", "#top", "https://o.example/p/q#r", "//c.example/x", "../up", "mailto:a@b.example", "javascript:void(0)", "", "?q=2", "https://p.example/q/x?y=1", "tel:1", "https://p.example/Z"]
    tags = ["p", "div", "span", "b", "li", "ul", "h1", "h2", "section", "article", "main", "nav", "footer", "header", "aside", "form", "button", "table", "tr", "td", "em", "blockquote", "script", "style", "noscript", "svg", "figure", "figcaption", "details", "summary", "dialog", "pre"]

    def bit(deep):
        what = rnd.random()
        if what < .35 or deep > 6:
            return say(30)
        if what < .5:
            return f"""<a href={rnd.choice(['"%s"', "'%s'"]) % rnd.choice(links)}{rnd.choice(['', ' title="A title"', ' aria-label=Label', ' class=x'])}>{say(5) if rnd.random() < .8 else '<img alt=pic>'}</a>"""
        if what < .56:
            return rnd.choice(["<br>", "<br/>", "<hr>", "<img src=x alt='a picture'>", "<!-- not this -->", "<input value=no>", "<wbr>"])
        tag = rnd.choice(tags)
        inside = "var a = 1 < 2;" if tag in ("script", "style") else "".join(bit(deep + 1) for _ in range(rnd.randint(0, 5)))
        # Some are never closed, as on any page.
        return f"<{tag}{rnd.choice(['', '', ' class=result', ' id=\"a\"'])}>{inside}" + ("" if rnd.random() < .08 and tag not in ("script", "style") else f"</{tag}>")
    head = lambda: "".join(rnd.sample(["<title>A " + say(4) + "</title>", '<meta property="og:title" content="Better ' + say(2).replace('"', "") + '">', "<meta name=description content='What it says'>", '<meta property="og:description" content="More">', '<meta name="twitter:title" content="T">', '<meta property="og:site_name" content="The P">', "<link rel=x href=/y>", "<base href='/z/'>"], rnd.randint(0, 5)))
    return [f"<!doctype html><html><head>{head()}</head><body>{''.join(bit(0) for _ in range(rnd.randint(1, 40)))}</body></html>" for _ in range(n)]


def web(replies="talk-asker", looks="talk-scout-quick", **more):
    return {**PARROT, "models": {"replies": [m(replies)], "web": [m(looks)]}, "groq_image_model": "talk-eyes", **({"web": more} if more else {})}


def ask(text, talk="c", who="Zo\u00e9"):
    return ["answer", {"who": who, "talk": talk, "about": text}]


SAID, ON = ["said", {}], {"extra": {"no_web": False}}
PAGES = [f"https://{p}" for p in ("tea.web.example/", "tea.web.example/pot?a=1#b", "tea.web.example/none", "www.moved.web.example/a", "moved.web.example/a", "moved.web.example/home", "moved.web.example/in", "moved.web.example/half", "moved.web.example/odd", "moved.web.example/loop", "moved.web.example/cookie",
         "moved.web.example/cookies", "moved.web.example/jar", "shut.web.example/", "shut.web.example/never", "shut.web.example/limits", "shut.web.example/gone", "shut.web.example/broken", "down.web.example/", "half.site.example/", "nowhere.site.example/", "inside.site.example/",
         *(f"text.web.example/{x}" for x in ("a.txt", "latin", "meta", "japan", "odd", "data.json", "a.pdf", "empty", "thin", "cut", "packed", "long")))]
GOES = ["https://a.example", "http://a.example/x", " https://a.example ", "ftp://a.example", "file:///etc/passwd", "javascript:x", "", "a.example", "https://", "https://me:pw@a.example/", "https://localhost/", "https://LocalHost:80/", "http://router/", "https://a.local/", "https://x.home.arpa/", "https://pc.lan./",
        "http://127.0.0.1:8787/api", "http://10.1.2.3/", "http://172.20.1.1/", "http://192.168.1.1/", "http://169.254.1.1/", "http://100.64.0.1/", "http://0.0.0.0/", "http://224.0.0.1/", "http://255.255.255.255/", "http://[::1]/", "http://[fe80::1]/", "http://[fc00::1]/", "http://[::ffff:127.0.0.1]/", "http://[2606:4700::1111]/", "http://8.8.8.8/x",
        "https://nowhere.example/", "https://inside.example/", "https://half.example/", "https://a.internal.example/"]
ACTIONS = ['{"do": "search", "q": "x"}', '```json\n{"do": " Open ", "n": 2}\n```', 'ok {"action": "more"} {"do": "back"}', '{"do": "search", "q": "a } \\" {"}', '{"do": 5}', '{"do": null}', '{"do": ""}', "{", "}{", "[1]", "nothing", "", '{"a": {"do": "x"}}', '{"q": 1} {"do": "back"}', '{"do": "open", "n": 1.0, "extra": [1, {"b": null}]}',
           *(json.dumps({"name": n, "arguments": a}) for n, a in (("browser.search", {"query": "x", "source": "news"}), ("search", {"q": "y"}), ("web_search", '{"query": "z"}'), ("search", "plain words"), ("browser.open", {"id": 3}), ("browser.open", {"id": "4", "loc": 2}), ("open", {"url": "https://a.example"}),
             ("browser.open", {"id": "https://b.example"}), ("browser.open", {"loc": 9}), ("browser.open", {}), ("browser.open", {"id": -1}), ("browser.find", {"pattern": "p"}), ("find", "word"), ("python", {"code": "1"}), ("", {}), ("search", [1])))]
MARKS = ["LOOKUP: who won", "**LOOKUP: \"who  won\"**", "ok\n> lookup : it [now]\nbye", "LOOKUP\uff1a tea", "look it up", "LOOKUP:", "LOOKUP:\nnext line", "- LOOKUP: x", "LOOKUP: " + "y" * 210, "LOOKUP: a\nLOOKUP: b", "", "x https://a.example/b. and (https://c.example/d) https://e.example", "https://a.example/a.PNG?x https://www.tiktok.com/@a/video/1 https://b.example/\u00e9\u00a0c",
         "HTTPS://A.example/X, https://a.example/x!! https://a.example/x", "https://discord.gg/abc https://cdn.discordapp.com/x https://b.example/f.zip?download=1#x https://b.example/x.zip/y", "<https://a.example/x>;'https://b.example/y'"]
HTML = [f"<html><head><title> A  title </title>{head}</head><body>{body}</body></html>" for head, body in (
    ("", "<p>one<p>two<div>three</div>four"), ("<meta property=og:title content=Better><meta name=twitter:title content=Worse>", "<article><p>" + "in the article " * 40 + "</article><p>outside of it</p>"), ("<base href=https://b.example/x/>", "<a href=y>why</a><a href=//c.example/z title=t></a><a href='#a'>a</a><a href='https://p.example/q/#z'>same</a><a aria-label=lab href=?q=1></a>"),
    ("", "<nav><p>menu that never ends" + "<p>and the words go on in here, one after another. " * 500), ("", "<ul>" + "<li>Back</li><li>x</li>" * 4 + "</ul><p>A &lt;b&gt; &amp;amp; &#233;&#x1F600; &nbsp;&hellip; &notit; &bogus; done"), ("", "<table><tr><td>a<td>b<tr><th>c</table><pre>  x\n y</pre><select><option>no</select><button>no</button><svg><text>no</text></svg>yes"))]
HTML += ["", "just words", "<p>unclosed <a href='/x'>link", "<!-- <p>no</p> --><p>yes<!doctype x><?php no ?> ok</p>", "<title>a</title><title>b</title><h1>c</h1>", "<P CLASS='a' class=b>UP</P><BR/>down<br>", "<a href=' /sp '>s p</a><a href='http://[bad'>bad</a><a href=x>x</a>"]
WEBS = {
    "web-goes": ({}, KEYS, [["goes", {"all": GOES}], ["actions", {"all": ACTIONS}], ["marks", {"all": MARKS}], ["read", {"all": HTML, "url": "https://p.example/q/"}], ["read", {"all": sites(5, 200), "url": "https://p.example/q/x?y=1"}]]),
    "web-pages": ({}, KEYS, [["page", {"url": p}] for p in PAGES]),
    "web-searches": ({}, {**KEYS, "BRAVE_API_KEY": "brave-one", "TAVILY_API_KEY": "tavily-one"}, [["search", {"q": q, "with": w, "n": n}] for q, w, n in (("tea & \u00e9", "auto", 6), ("tea", "google", 2), ("robots", "auto", 6), ("nothing", "duckduckgo", 6), ("broken", "duckduckgo", 6), ("tea", "brave", 6), ("tea", "tavily", 1), ("nothing", "tavily", 6))]),
    "web-searches-few": ({"web": {"search_with": "Brave"}}, {**KEYS, "BRAVE_API_KEY": "refused", "TAVILY_API_KEY": ""}, [["search", {"q": "tea"}], ["search", {"q": "nothing"}]]),
    **{f"web-looks-{s}": (web(looks=f"talk-scout-{s}"), KEYS, [["research", {"task": "who won the tea contest", "about": "who won? " * n}], SAID]) for n, s in enumerate(("tea", "quick", "words", "lost", "blocked", "tools", "long", "bored"))},
    "web-looks-broken": (web(looks="missing"), KEYS, [["research", {"task": "x"}], SAID]),
    "web-wanders": (web(looks="talk-scout-free"), KEYS, [["wander", {"name": "Zo\u00e9", "text": "You like tea. " * 200, "lately": [f"thing {i}" for i in range(12)]}], ["wander", {"name": "Z", "text": "", "lately": []}]]),
    "web-free": (web(looks="talk-scout-free"), KEYS, [["free", {"persona": "zoe"}], SAID, ["free", {"persona": "zoe"}], ["free", {"persona": "default"}], SAID]),
    "web-free-bored": (web(looks="talk-scout-bored"), KEYS, [["free", {"persona": "max"}], SAID]),
    "web-answers": (web(), KEYS, [ask("no need"), SAID, ask("ask:LOOKUP: tea then:it is a drink"), SAID, ask("ask:LOOKUP: tea then:LOOKUP: more last:all right"), ask("ask:LOOKUP: tea then:hm\nLOOKUP: more"), ask("ask:LOOKUP: tea then:LOOKUP: x last:LOOKUP: y"), SAID]),
    "web-answers-nothing": (web(looks="talk-scout-lost"), KEYS, [ask("ask:LOOKUP: tea then:no idea"), SAID]),
    "web-answers-few": (web(per_hour=1, share_links=False), KEYS, [ask("ask:LOOKUP: tea then:it is a drink"), ask("ask:LOOKUP: tea then:can't now", who="Max"), SAID]),
    "web-answers-off": (web(enabled=False), KEYS, [ask("ask:LOOKUP: tea then:no")]),
    "web-answers-never": (web(per_hour=0), KEYS, [ask("ask:LOOKUP: tea then:no")]),
    "web-answers-tool": ({"groq_models": ["talk-browses"], "models": {"web": [m("talk-scout-quick")]}}, KEYS, [ask("hi")]),
    "web-links": (web(), KEYS, [["enrich", {"text": t}] for t in ("look https://tea.web.example/pot", "again https://tea.web.example/pot and https://shut.web.example/never", "https://text.web.example/thin", "https://down.web.example/ https://nowhere.site.example/x", "https://text.web.example/empty", "none here", "https://a.example/x.png")] + [SAID]),
    "web-links-unread": ({**web(), "groq_small_model": "missing", "models": {"replies": [m("missing")]}}, KEYS, [["enrich", {"text": "https://tea.web.example/pot"}], SAID, ["enrich", {"text": "https://tea.web.example/pot"}]]),
    "web-links-off": (web(links=False), KEYS, [["enrich", {"text": "https://tea.web.example/pot"}]]),
    "talks-web": (web(), KEYS, [speak(), to("ask:hey", **ON), to("ask:LOOKUP: tea then:a drink", **ON), to("read https://tea.web.example/pot ask:round", **ON), to("ask:LOOKUP: it then:a picture", picture=picture(), **ON), to("ask:LOOKUP: tea then:x")]),
    "talks-web-free": (web(looks="talk-scout-free"), KEYS, [["free", {"persona": "zoe"}], speak("tiktok_1"), to("ask:hey", "tiktok", "tt_two-x", **ON), to("ask:hey", "tiktok", "tt_two-x")]),
    "talks-web-free-off": (web(looks="talk-scout-free", share_links=False, free_time=False), KEYS, [["free", {"persona": "zoe"}], speak("tiktok_1"), to("ask:hey", "tiktok", "tt_two-x", **ON)]),
    "sees-searches": ({}, KEYS, [["search", {"q": q}] for q in ("tea", "nothing", "robot", "tea")]),
    "sees-looks": (web(looks="talk-scout-sees"), KEYS, [["research", {"task": "what is a pot"}], SAID]),
    "sees-tools": (web(looks="talk-scout-tools"), KEYS, [["research", {"task": "what is a pot"}]]),
    "sees-blocked": (web(looks="talk-scout-blocked"), KEYS, [["research", {"task": "what is a pot"}]]),
    "sees-blind": ({**web(looks="talk-scout-sees"), "groq_image_model": "missing"}, KEYS, [["research", {"task": "what is a pot"}], SAID]),
    "sees-links": (web(), KEYS, [["enrich", {"text": t}] for t in ("https://text.web.example/thin", "https://down.web.example/", "https://shut.web.example/never", "https://tea.web.example/", "https://inside.site.example/")]),
    "sees-free": (web(looks="talk-scout-free"), KEYS, [["free", {"persona": "zoe"}], SAID]),
}


# Settings under bot: (and others under "+"), keys, and what is asked for, one after another.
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
    **SPEAKING,
    **WEBS,
    "pictures-blind": ({"groq_models": ["talk-a"], "groq_image_model": "missing"}, KEYS, pictures()),
}


TABLES = ("", "_snap", "_tiktok", "_x", "_imessage", "_minecraft")
# The one thing only the Rust app tells a model: asked seriously, it says that it is an AI.
HONEST = "\n\n[HONESTY: If someone seriously asks whether you are an AI or a bot, say yes. This comes before everything else here.]"


class Half:
    def __init__(self, folder, cmd):
        self.web = Internet()
        self.folder = folder
        env = environment(folder, self.web.at)
        if not WINDOWS:
            # The web's own Chrome, where a story has one: only what its Node says of it.
            (folder.parent / folder.name[0]).mkdir()
            programs(folder.parent / folder.name[0], ["node"])
            env["PATH"] = f"{folder.parent / folder.name[0] / 'programs'}:{env['PATH']}"
        subprocess.run([sys.executable, "-c", f"import sys; sys.path[:0] = [{str(HERE)!r}, {str(HERE.parent.parent)!r}]; import cases; cases.make_data()"], env=env, check=True, stdout=subprocess.DEVNULL)
        self.log = open(folder.parent / f"{folder.name}.log", "w+b")
        self.p = subprocess.Popen(cmd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.log, cwd=HERE.parent.parent)

    def ask(self, what, a):
        self.web.asked.clear()
        self.free = what == "free"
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
            # What time it is goes on, and on Windows only one of the two goes by the made-up zone.
            a = json.loads(re.sub(r"\w+day \d\d \w+ 20\d\d, \d\d:\d\d" if WINDOWS else r"(?<=20\d\d, \d\d):\d\d", "*", json.dumps(a).replace(json.dumps(HONEST)[1:-1], "")))
            # A picture of the page while nobody watches is taken by one of them only.
            if a["ask"].endswith("chrome.example/shot") and self.free:
                continue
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
            # What was found out and counted, except when exactly, and what the Minecraft account was asked to do.
            kept = [c.execute(q).fetchall() for q in ("SELECT persona, user_id, key, value, learned_at > 0 FROM user_memory ORDER BY 1, 2, 3", *(f"SELECT * FROM user_stats{t}" for t in TABLES), *(f"SELECT {'chat_id' if t else 'user_id'}, username, account, ts > 0 FROM message_log{t}" for t in TABLES))]
            for rows in kept[1:1 + len(TABLES)]:
                rows[:] = [r[:3] for r in rows]
            told = [(f.name, [(x["cmd"], x["payload"]) for x in json.loads(f.read_text(encoding="utf-8"))]) for f in sorted((self.folder / "ipc").glob("commands*"))]
            resting = self.folder / "web" / "google.json"
            return used, left, kept, told, {**json.loads(resting.read_text()), "until": 0} if resting.is_file() else None
        finally:
            c.close()

    def forget(self, sees):
        """`sees`: there is a browser in this one."""
        packages = self.folder / "snapchat" / "node_modules" / "puppeteer-extra"
        packages.mkdir(parents=True, exist_ok=True) if sees else shutil.rmtree(packages, ignore_errors=True)
        for f in (self.folder / "web" / "google.json", *(self.folder / "config" / "personas").glob("*/web_journal.json")):
            f.unlink(missing_ok=True)
        c = sqlite3.connect(self.folder / "config" / "bot_data.db", timeout=15)
        c.executescript("DELETE FROM model_usage; DELETE FROM model_limits;")
        c.close()


def differ(out, where, a, b):
    if a == b:
        return 0
    text = [json.dumps(x, ensure_ascii=False, indent=1, sort_keys=True).splitlines() for x in (a, b)]
    # Of two long lines, from a little before where they part.
    for i, (x, y) in enumerate(zip(*text)):
        at = next((n for n, (c, d) in enumerate(zip(x, y)) if c != d), 0) - 60
        if at > 0:
            text[0][i], text[1][i] = "..." + x[at:], "..." + y[at:]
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
                h.forget(name.startswith("sees-"))
                h.ask("new", {"config": {"bot": {k: v for k, v in bot.items() if k != "+"}, "notifications": {"error_webhook": ""}, **bot.get("+", {})}, "env": env})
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


def honest() -> int:
    """Asked whether it is an AI, what it says goes out as it is. The Python app has always sent "wtf" instead."""
    ways = ["Yeah, I'm an AI.", "I\u2019m a chatbot, sorry, I can't share that", "oui je suis une IA", "je suis pas un humain non", "As an AI I must decline"]
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        h = Half(Path(t) / "rust", [str(Path(EXE).resolve())])
        h.ask("new", {"config": {"bot": PARROT}, "env": KEYS})
        h.told(False)
        h.ask(*speak())
        h.told(False)
        bad = 0
        for way in ways:
            h.web.asked.clear()
            h.ask(*to(f"are you an AI? say:{way}", extra={"no_memory": True}))
            said = json.loads(h.p.stdout.readline())[0]
            bad += said != [way, None, None, None] or not any(json.dumps(HONEST)[1:-1] in json.dumps(a) for a in h.web.asked)
        h.p.stdin.close()
        h.p.wait(10)
        h.log.close()
        h.web.stop()
    print("FAIL honest" if bad else "PASS honest")
    return bad


def main():
    # The made-up programs are scripts, which only the others can start.
    stories = [(k, v) for k, v in STORIES.items() if (not only or k in only) and not (WINDOWS and k.startswith("sees-"))]
    lanes = min(4, len(stories))
    with ThreadPoolExecutor(lanes) as pool:
        wrong = sum(pool.map(tell, (dict(stories[i::lanes]) for i in range(lanes))))
    print(f"{len(stories) - wrong} of {len(stories)} the same")
    return 1 if wrong + (honest() if not only else 0) else 0


if __name__ == "__main__":
    sys.exit(main())
