"""The questions contract.py asks, and the made-up data folder they are asked about. Nothing in it is anyone's: every key,
name and message here was invented."""
import json
import os
import random
import re
import time
from urllib.parse import quote

from apple import GROUPS as APPLE
from bot_page import GROUPS as BOT_PAGE
from chats import CHATS
from nearby import FILES
from community import GROUPS as COMMUNITY
from practice import GROUPS as PRACTICE
from sent import SENT
from socials import GROUPS as SOCIALS_PAGES
from system import GROUPS as SYSTEM
from talk import GROUPS as TALK

IN = "/api/accounts/telegram/sign-in"
# As in telegram_there.py, which needs Telethon and is only loaded for this.
PLAIN, LOCKED, NOBODYS, PASSWORD = "+15550100001", "+15550100002", "+15550100003", "Café 42 "


def step(what, **body):
    return post(f"{IN}/{what}", body)


# What a runner reads on someone's profile.
KNOWN = {"tt_three": {"bio": "é" * 500, "followers": 12.0, "verified": True, "posts": [
    {"url": "https://example.com/1", "caption": "one", "views": 1200, "cover": "https://example.com/1.jpg"}, {"url": "javascript:x"}, {"url": "https://example.com/3", "cover": "data:x"}, {"url": "https://example.com/4"}]}}
# Shaped like the real things, and none of them is one.
ENV = """# --- Discord ---
DISCORD_TOKEN_1=made-up-token-number-one
DISCORD_PROXY_1=http://user:pass@127.0.0.1:9
DISCORD_TOKEN_2=made-up-token-number-two

# --- Snapchat ---
SNAP_USERNAME=made.up.one
SNAP_PASSWORD=made-up-password

TIKTOK_USERNAME_1=made.up.tt
TIKTOK_USERNAME_2=made.up.tt2
TIKTOK_USERNAME_4=after.a.gap
X_USERNAME_1=made_up_x
REDDIT_USERNAME_1=switched_off
TELEGRAM_SESSION_1=made-up-session

GROQ_API_KEY_1=gsk_made_up_key_one_0001
GROQ_API_KEY_3=gsk_made_up_key_three_0003
OPENROUTER_API_KEY=short
MY_OWN=été = "quoted" # not a comment
EMPTY=
"""


def make_data() -> None:
    """Fills the folder LLMSELFBOT_DATA_DIR names. In a process of its own: the app reads its folder once."""
    from app.utils.paths import DATA_DIR, seed_data_dir
    assert os.environ["LLMSELFBOT_DATA_DIR"] == str(DATA_DIR)
    seed_data_dir()
    (DATA_DIR / "config" / ".env").write_text(ENV, encoding="utf-8")
    (DATA_DIR / "config" / "panel.json").write_text(
        '{"theme": "midnight", "snow": true, "dashOrder": ["stats", "logs"], "gone": 1}', encoding="utf-8")
    # Everyone's settings as shipped, with what people do to theirs: an ID, words YAML reads as something else, a setting
    # the app doesn't know, and a social switched off.
    path = DATA_DIR / "config" / "config.yaml"
    path.write_text(re.sub(r"owner_id: \d+", "owner_id: 123456789012345678", path.read_text(encoding="utf-8"))
                    + "\nmine:\n  on_off: 'on'\n  really: on\n  octal: 0o17\n  old_octal: 017\n  time: 1:30\n  day: '2026-12-27'\n"
                      "  text: |\n    two\n    lines\n  table: {enabled: yes, some_thing: [1, 2.5, ~, {a: b}]}\n  empty:\n", encoding="utf-8")
    from app.utils import configstore, personas
    configstore.set_value("reddit.enabled", False)
    zoe = personas.create("Zoé", color="#ff8800")["id"]
    personas.create("Max", color="#00aa00")
    configstore.set_value("bot.trigger", "zoé, zo", zoe)
    configstore.set_value("bot.reactions.chance", 0.75, zoe)
    configstore.set_value("bot.quiet_hours", ["01-06"], zoe)
    assert zoe == "zoe"
    make_messages(DATA_DIR)
    make_usage()
    look = DATA_DIR / "config" / "appearance"
    look.mkdir(parents=True)
    (look / "font.woff2").write_bytes(b"wOF2 not a real one")
    (look / "background.webp").write_bytes(b"RIFF not a real one either")
    make_accounts(DATA_DIR)
    make_pictures(DATA_DIR / "config")


def make_usage():
    """What models have been used for, as the runners count it (app/utils/usage.py)."""
    from app.utils import usage
    now = float(os.environ["LLMSELFBOT_NOW"])
    limits = [{"what": "requests", "window": "day", "limit": 1000, "remaining": 400, "reset_at": now + 900}, {"what": "tokens", "window": "minute", "limit": 8000, "remaining": 10, "reset_at": now - 5}]
    for i, (provider, model, job, days, key, more) in enumerate((
            ("groq", "openai/gpt-oss-120b", "replies", 0, "GROQ_API_KEY_1", {"limits": limits}), ("groq", "openai/gpt-oss-120b", "small", 0, "GROQ_API_KEY_3", {"limits": limits[:1]}),
            ("groq", "openai/gpt-oss-120b", "replies", 0, "GROQ_API_KEY_9", {"limits": [{"what": "tokens", "window": "hour", "remaining": 3}, {"what": "requests", "window": "second", "limit": 5}]}),
            ("groq", "whisper-large-v3-turbo", "stt", 1, "", {"ok": False, "status": 500}), ("groq", "openai/gpt-oss-120b", "replies", 3, "", {"ok": False, "limited": True}),
            ("openrouter", "a/first", "replies", 6, "", {}), ("openrouter", "?", "other", 0, "", {}), ("mistral", "voxtral-small", "stt", 0, "", {"in": 0, "out": 0}), ("mistral", "thinks", "small", 2, "", {}),
            ("local", "é model", "replies", 0, "", {"reasoning": 40}), ("local", "é model", "vision", 40, "", {}), ("cerebras", "says-nothing", "web", 5, "", {}))):
        usage.save({"provider": provider, "model": model, "job": job, "ok": True, "limited": False, "status": 200, "in": 1000 + i, "out": 50 + i, "reasoning": 0, "ms": 700 + i, "key": key,
                    "limits": [], "at": now - days * 86400 - 60 * i, **more})


def make_accounts(data):
    """What the accounts' runners leave behind: who each is, what it is doing, and whom it speaks as."""
    def keep(path, what):
        path.parent.mkdir(exist_ok=True)
        path.write_text(json.dumps(what), encoding="utf-8")
    cfg, now = data / "config", float(os.environ["LLMSELFBOT_NOW"])
    keep(cfg / "identity_1.json", {"username": "made.up", "display_name": "Made Up é", "id": 123456789012345678, "avatar": "https://cdn.discordapp.com/avatars/1/a.png",
                                   "banner": "https://cdn.discordapp.com/banners/1/b.png", "accent": "#AABBCC"})
    # Neither may end up in the page's own style.
    keep(cfg / "identity_2.json", {"username": "other", "id": None, "banner": "https://cdn.discordapp.com/banners/1/b.png\"); x", "accent": "red; x"})
    keep(cfg / "identity_snap_1.json", {"username": "made.up.one", "display_name": "One", "picture": "identity_snap_1.webp", "background": "identity_snap_1_bg.png", "picture_kind": "bitmoji"})
    keep(cfg / "identity_tiktok_1.json", {"username": "made.up.tt", "display_name": None, "picture": "identity_tiktok_1.jpg"})
    keep(cfg / "identity_tiktok_2.json", {"username": "made.up.tt2", "picture": "../config/.env"})
    keep(cfg / "identity_x_1.json", {"display_name": "never signed in"})
    for name in ("identity_snap_1.webp", "identity_snap_1_bg.png", "identity_tiktok_1.jpg"):
        (cfg / name).write_bytes(b"a picture, or so it says")
        os.utime(cfg / name, (1799990000, 1799990000))
    ipc = data / "ipc"
    keep(ipc / "snap_state.json", {"account": 1, "state": "ready", "detail": "", "at": now + 500})
    keep(ipc / "tiktok_state_1.json", {"account": "1", "state": "code", "detail": "Type the code", "at": now - 500, "site": {"ok": False}, "game": "no"})
    keep(ipc / "tiktok_state_2.json", {"account": 2, "state": "signing_in", "at": now + 400.5, "game": {"on": True}})
    keep(ipc / "tiktok_state_old.json", {"account": 2, "state": "ready", "at": now - 9000})
    (ipc / "x_state.json").write_text("{ half", encoding="utf-8")
    for folder in ("tiktok-made.up.tt", "tiktok-made.up.tt2", "x-made_up_x", "reddit-switched_off", "reddit-taken"):
        keep(cfg / f"{folder}-profile" / "Cookies", {})
    keep(cfg / "tiktok-made.up.tt-cookies.json", [])
    keep(cfg / "personas.json", {"accounts": {"tiktok_1": "zoe", "x_1": "gone", "nothing_1": "zoe", "discord_2": "max"}})


def make_pictures(cfg):
    """Zoé's: one that a phone held sideways took, one lying down, and what is no picture at all."""
    from PIL import Image
    d = cfg / "personas" / "zoe" / "pictures"
    d.mkdir(exist_ok=True)

    def quarters(w, h):
        im = Image.new("RGB", (w, h))
        for i, colour in enumerate(((224, 32, 32), (32, 192, 32), (32, 32, 224), (224, 224, 32))):
            im.paste(colour, (i % 2 * w // 2, i // 2 * h // 2, w, h))
        return im
    turned = Image.Exif()
    turned[0x0112] = 6
    quarters(400, 400).save(d / "turned.jpg", quality=95, exif=turned)
    quarters(900, 300).save(d / "wide.PNG")
    (d / "not one.gif").write_bytes(b"GIF says so")
    (d / "notes.txt").write_text("not a picture")
    originals = cfg / "pictures_originals"
    originals.mkdir()
    for name, age in (("kept.jpg", 9999), ("hers.jpg", 9999), ("nobody.jpg", 9999), ("just-now.jpg", 0)):
        (originals / name).write_bytes(b"x")
        os.utime(originals / name, (float(os.environ["LLMSELFBOT_NOW"]) - age,) * 2)
    from app.utils import db, personas
    db.ensure_persona_schema()
    with db._connect() as conn:
        for persona, name, original in ((personas.DEFAULT, "a.jpg", "kept.jpg"), ("zoe", "turned.jpg", "hers.jpg"), ("zoe", "wide.PNG", "")):
            conn.execute("INSERT INTO pictures (persona, filename, description, original) VALUES (?,?,?,?)", (persona, name, "é", original))


def make_messages(data):
    """Half a year of replies: the same ones every time, no two people level with each other."""
    from app.utils import db
    db.init_db()
    now, rnd = float(os.environ["LLMSELFBOT_NOW"]), random.Random(27)
    logs = [("message_log", "user_id", "user_stats", [123456789012345000 + i for i in range(9)], (1, 2, None)),
            ("message_log_snap", "chat_id", "user_stats_snap", [f"made-up-{i}" for i in range(6)], (None, 1)),
            ("message_log_tiktok", "chat_id", "user_stats_tiktok", ["tt_one", "tt_two-x", "tt_three"], (1, 2, 3, None)),
            ("message_log_x", "chat_id", "user_stats_x", ["x_a", "xg_123"], (1,)),
            ("message_log_telegram", "chat_id", "user_stats_telegram", ["tg_1"], (1,))]
    with db._connect() as conn:
        for table, col, stats, people, accounts in logs:
            n = 0
            for i, who in enumerate(people):
                name = "" if i == 1 else f"Person {i} é"
                times = sorted(now - 60 - rnd.random() ** 3 * 180 * 86400 for _ in range(7 + 13 * i + i * i))
                times += [now - 600 * (i + 1), now - 86400 * 40 - i * 977]
                for t in times:
                    n += 1
                    conn.execute(f"INSERT INTO {table} ({col}, username, ts, account) VALUES (?,?,?,?)", (who, name, t, accounts[n % len(accounts)]))
                conn.execute(f"INSERT INTO {stats} ({col}, username, message_count, first_seen) VALUES (?,?,?,?)",
                             (who, name, len(times), min(times) if i % 3 else now - 5 * 86400))
    db.set_profile_details(123456789012345008, username="made.up", avatar="https://cdn.discordapp.com/avatars/1/a.png")
    from app.utils import memory
    for who, key, what, persona in ((123456789012345008, "name", "Made é", None), (123456789012345008, "likes", "tea", None), ("tt_two-x", "likes", "coffee", None), ("tt_two-x", "name", "é", None),
                                    (123456789012345008, "likes", "rain", "zoe"), (123456789012345008, "job", "none", "zoe"), (123456789012345003, "name", "Only told", "max"), ("im_12345", "name", "Ann", None)):
        memory.set_memory(who, key, what, persona)
        time.sleep(0.002)
    memory.set_persona(123456789012345008, "be kind", "zoe")
    memory.link_people(123456789012345008, "tt_two-x")
    sig = "v2|20|medium|auto|1"
    for who, about, count, how, lines, persona in ((123456789012345008, "Rain, and why.", 12, sig, [{"mine": 1, "text": "é" * 310}, {"text": ""}, {"text": "ok"}], "zoe"), (123456789012345008, "Tea.", 3, sig, None, None),
                                                   ("tt_three", "Old one.", 20, sig, None, None), ("made-up-5", "Another length.", 5, "v2|5|short|fr|0", None, None)):
        db.set_summary(who, about, count, how, "recent" if lines else "", lines, persona)
    with db._connect() as conn:
        # When each was learned and written, the same every time.
        conn.execute("UPDATE user_memory SET learned_at = ? + rowid WHERE learned_at > 0", (now - 5000,))
        conn.execute("UPDATE user_summaries SET generated_at = ? - (CASE persona WHEN 'zoe' THEN 100 ELSE 7000 END)", (now,))
        conn.execute("UPDATE user_summaries SET recent = 'not json' WHERE user_key = 'made-up-5'")
    for folder, account, who in (("snap_people", 1, "made-up-5"), ("tiktok_people", 2, "tt_three"), ("tiktok_people", 1, "tt_two-x")):
        d = data / "cache" / folder
        d.mkdir(parents=True, exist_ok=True)
        (d / f"{account}_{who}.webp").write_bytes(b"x")
        os.utime(d / f"{account}_{who}.webp", (1799990000, 1799990000))
        (d / f"contacts_{account}.json").write_text(json.dumps({who: {"name": "é", "file": f"{account}_{who}.webp", **KNOWN.get(who, {})}, "made-up-4": {"file": "../x.webp"}}))


def get(path, **k):
    return {"path": path, **k}


def post(path, send, **k):
    return {"method": "POST", "path": path, "send": send, **k}


def delete(path, **k):
    return {"method": "DELETE", "path": path, **k}


def patch(path, send, **k):
    return {"method": "PATCH", "path": path, "send": send, **k}


def write(path, send, **k):
    return {"method": "PUT", "path": path, "send": send, **k}


def tool(name, args=None, who=None, **k):
    """One tool, as the program an AI app starts sends it."""
    return post("/api/apptools/call", {"tool": name, **({"args": args} if args is not None else {}), **({"who": who} if who else {})}, headers=PANEL, settled=True, **k)


def change(key, value, **more):
    return tool("change_setting", {"key": key, "value": value, **more})


def asked(text, **more):
    """A question in the Ask box, and what came of it."""
    return [post("/api/apptools/ask", {"text": text, **more}, headers=PANEL, settled=True, keep={"job": "id"}), get("/api/apptools/ask/<job>", headers=PANEL, settled=True, until="done")]


PANEL = {"X-LLMSelfbot": "1"}

# As in mail_there.py.
OPENS = 'made "up" é\\1'


def mailbox(address, password="", server=""):
    return post("/api/mail", {"address": address, "password": password, "server": server}, headers=PANEL)


def says(*servers):
    """A page of settings, as mail apps read them: (kind, name, port, how it is protected) of each server in it."""
    return "<clientConfig>" + "".join(f'<incomingServer type="{kind}">\n<hostname> {name} </hostname><port>{port}</port><socketType>{how}</socketType></incomingServer>' for kind, name, port, how in servers) + "</clientConfig>"


HERE = ("imap", "127.0.0.1", "{MAILPORT}", "SSL")
AUTO = "mail/config-v1.1.xml?emailaddress="
#: Where a domain says how its mail is read, or who has it.
SETTINGS = {
    "autoconfig.thunderbird.net/v1.1/listed.example": [200, says(("pop3", "pop.example", 995, "SSL"), ("imap", "127.0.0.1", 9, "STARTTLS"), HERE)],
    f"autoconfig.itself.example/{AUTO}one%2Btwo%40itself.example": [200, says(HERE)],
    f"wellknown.example/.well-known/autoconfig/{AUTO}me%40wellknown.example": [200, says(HERE)],
    f"autoconfig.moved.example/{AUTO}me%40moved.example": [302, "", {"location": "https://settings.example/mail.xml"}],
    "settings.example/mail.xml": [200, says(HERE)],
    "cloudflare-dns.com/dns-query?name=behind.example&type=MX": [200, {"Status": 0, "Answer": [{"type": 16, "data": "text"}, {"type": 15, "data": "20 mx2.other.example."}, {"type": 15, "data": "10 MX1.eu.Host.example."}]}],
    "autoconfig.thunderbird.net/v1.1/host.example": [200, says(HERE)],
    # Asked of the second one when the first can't say. Nobody has its settings, so it is guessed.
    "cloudflare-dns.com/dns-query?name=googles.example&type=MX": [503, "busy"],
    "dns.google/resolve?name=googles.example&type=MX": [200, {"Answer": [{"data": "5 mail.protonmail.example."}]}],
    # Its settings are only to be had without HTTPS: they could be anybody's.
    f"autoconfig.open.example/{AUTO}me%40open.example": [302, "", {"location": "http://settings.example/mail.xml"}],
}


def dropped(what, name="", **k):
    """An export of someone's own chats."""
    return post(f"/api/from-chats/upload?name={quote(name or CHATS[what][0])}", CHATS[what][1], headers=PANEL, changes=["id"], **k)


def chats(**k):
    return get("/api/from-chats/status", headers=PANEL, changes=["id"], **k)


def chat(what, send=None, **k):
    return post(f"/api/from-chats/{what}", send, headers=PANEL, changes=["id"], **k)


#: The persona is asked for, and how that went.
WRITTEN = [post("/api/from-chats/write", None, headers=PANEL, body="status"), chats(until=lambda v: v["write"]["state"] in ("done", "failed"))]


def local(**more):
    """What the page of this computer's own models shows."""
    return get("/api/local/status", changes=["pull.finished_at", "pull.last.at", "fix.at"], **more)


def pulled(name, **more):
    """A model asked for, and how that went once it is over."""
    return [post("/api/local/pull", {"model": name, **more}), get("/api/local/pull/status", changes=["finished_at", "last.at"], until=lambda v: not v["active"])]


#: What is stopping the bot from working, now.
WELL = get("/api/health/blocking")


def on(base, **more):
    """The server in use."""
    return post("/api/config/field", {"key": "bot.local.base_url", "value": base}, **more)


#: llama.cpp back up after it was started again, with what it has now.
BACK = {"until": lambda v: v["reachable"] and not v["restarting"]}


# A settings file someone passed around: what is the same, what differs, the wrong kinds, what isn't a setting here, and what
# is only taken when it is ticked.
SHARED = {"app": "LLMSelfbot", "kind": "settings", "format": 1, "version": "1.8.1", "settings": {
    "bot": {"owner_id": 999999999999999999, "trigger": "hey", "prefix": 5, "quiet_hours": ["01-02", 3], "nothing": {"here": 1},
            "typing_speed": "fast", "mood": {"moods": {"new": "very new", "é": "x"}, "enabled": "yes"},
            "late_reply": {"openers": {"en": ["hi"], "fr": "salut"}}, "reactions": {"chance": 1, "emojis": ["👍"]},
            "local": {"api_key": "someone-s", "base_url": "http://192.0.2.1:1", "my_token": "x"}, "refusal": {"enabled": None, "extra_phrases": []},
            "groq_models": [], "providers": [{"id": "p"}]},
    "services": {"webui": {"port": 9000.0, "bind": "0.0.0.0"}, "discord": {"enabled": 1}},
    "notifications": {"error_webhook": "http://192.0.2.1/x"},
    "mine": {"on_off": True, "octal": 7.5, "time": 91.0, "text": None, "empty": "full", "table": {"enabled": False, "some_thing": ["a", True]}}}}


def shared(**changes) -> str:
    return json.dumps({**SHARED, **changes})


#: What of a picture depends on the file it is, and on who packed it.
FILMS = ("film", "short", "first", "song", "timeless", "unseen", "torn", "nothing")
PICTURES = ["pictures.*.id", "pictures.*.size", "pictures.*.dupes.*"]
LOGGED = ["lines.*.ts", "lines.*.time"]
DONE = {"until": lambda s: not s["running"] and not s["looks"]["running"]}
SEES = {"bot.groq_image_model": "talk-eyes", "bot.models": {"small": [{"provider": "mistral", "model": "talk-a"}]}}


def put(what, name="", persona="max", **k):
    """A file added on the Pictures page."""
    return post(f"/api/pictures?persona={persona}", ("file", name or what.replace("_", "."), SENT[what]), **k)


def status(**k):
    return get("/api/pictures/status", **k)


def told(n, **k):
    """The last lines about the pictures in the log."""
    return get(f"/api/logs?n={n}&source=pictures", changes=LOGGED, **k)


def album(n, persona="max"):
    """All that is in it by now, and each of them."""
    return [get(f"/api/pictures?persona={persona}", changes=PICTURES, keep={f"p{i}": f"pictures.{i}.id" for i in range(n)}), *[get(f"/api/pictures/id/<p{i}>?persona={persona}", body="picture") for i in range(n)]]


def config(key, value):
    return post("/api/config/field", {"key": key, "value": value})


IN_ALBUM = {n: f"pictures.{i}.id" for i, n in enumerate(("photo", "png", "webp", "side", "gif", "still", "moves", "grey", "black", "white", "clear", "tiny", "cmyk", "video"))}

#: Without a browser of its own, each half says what it is that it misses.
WHY = ["browser.why"]

GROUPS = {
    # Signing in to a made-up Telegram (telegram_there.py): the code is 12345, and what a number ends with is what comes of it.
    "telegram_sign_in": {"telegram": True, "has": {"config/.env": "telegram_env"}, "files": ["config/.env"], "cases": [
        get(f"{IN}/status"), step("code", code="12345"), step("password", password="x"), step("cancel"),
        *[step("start", **b) for b in ({}, {"phone": "+1 555"}, {"phone": PLAIN, "api_id": "x"}, {"phone": PLAIN, "api_hash": "short"}, {"phone": PLAIN, "index": 5}, {"phone": PLAIN, "proxy": "nonsense"},
                                       {"phone": PLAIN, "api_hash": "0" * 32}, {"phone": "+1 (555) 010-0009"}, {"phone": "0015550100008"}, {"phone": "+15550100007"}, {"phone": "+15550100006"})], get(f"{IN}/status"),
        # Straight in, with the first account's pair.
        step("start", phone="+1 555 010 0001"), get(f"{IN}/status"), step("code", code=" - "), step("code", code="1 1 1"), step("password", password="x"), step("code", code="123-45"), get(f"{IN}/status"), get(f"{IN}/status"),
        # Two-step verification, all of it through a proxy that is then the account's.
        step("start", phone=LOCKED, api_id=" 777 ", api_hash="AB" * 16, proxy="{PROXY}"), step("code", code="12345"), get(f"{IN}/status"), step("password", password=""), step("password", password="café 42"), step("password", password=PASSWORD), get(f"{IN}/status"),
        # The first one again, by its number in the list, with what is stored of it.
        step("start", index=2), step("code", code="99999"), get(f"{IN}/status"), step("start", index=2, proxy=""), step("code", code="12345"), get(f"{IN}/status"),
        step("start", phone=NOBODYS), step("code", code="12345"), step("start", phone=PLAIN), step("cancel"), step("code", code="12345"), get(f"{IN}/status"), get("/api/accounts/slots"),
    ]},
    # Not found, the wrong method, and a body that is not JSON: what every route shares.
    "shared": {"cases": [
        get("/api/nothing-here"), post("/api/nothing-here", {}), get("/api/"),
        {"method": "PUT", "path": "/api/prefs", "send": {}},
        {"method": "POST", "path": "/api/env/keys/groq", "send": {"value": ""}},
    ]},
    "prefs": {"files": ["config/panel.json"], "cases": [
        get("/api/prefs"),
        post("/api/prefs", {"prefs": {"theme": "dawn", "chatDrafts": {"discord:1": "salut é 🙂"}, "customBgDim": 0.35}}),
        get("/api/prefs"),
        post("/api/prefs", {"prefs": {"theme": None, "motion": False}}),
        post("/api/prefs", {"prefs": {"zzz": 1, "aaa": 2, "font": "x"}}),
        post("/api/prefs", {"prefs": ["theme"]}), post("/api/prefs", {}),
        get("/api/prefs"),
    ]},
    "env": {"files": ["config/.env", "config/.env.bak"], "cases": [
        get("/api/env"),
        post("/api/env", {"updates": {"SNAP_PASSWORD": "made…word", "MY_OWN": " changed ", "NEW_ONE": 12, "NOPE": None}, "deletes": ["EMPTY", "NOT_THERE"]}),
        post("/api/env", {"updates": {"bad key": "x"}}), post("/api/env", {"updates": [], "deletes": []}), post("/api/env", {}),
        get("/api/env"),
    ]},
    # The mailboxes codes are read from. The mail server is a made-up one over TLS (mail_there.py).
    "mail": {"mail": True, "web": True, "only": "linux", "files": ["config/.env"], "sites": SETTINGS, "cases": [
        get("/api/mail"), get("/api/mail", headers=PANEL), post("/api/mail", {"address": "a@b.example"}),
        *(mailbox(*a) for a in (("",), ("not one", "x"), ("a@b", "x"), ("a b@c.example", "x"), ("a@b.example", ""), ("a@b.example", "x", "no server"), ("a@b.example", "x", "b:1"), ("me@proton.me", "x"),
                                ("Me@Own.example", "wrong", "{MAIL}"), (" Me@Own.example ", OPENS, " {MAIL} "), ("me@own.example", OPENS, "{MAIL}"), ("me@own.example", OPENS, "localhost:{MAILPORT}"),
                                ("one@listed.example", OPENS), ("one+two@itself.example", OPENS), ("me@wellknown.example", OPENS), ("me@moved.example", OPENS), ("me@behind.example", OPENS),
                                ("me@googles.example", OPENS), ("me@open.example", OPENS), ("me@guessed.example", OPENS), ("other@Own.example", OPENS, "localhost:{MAILPORT}"))),
        get("/api/mail", headers=PANEL), post("/api/mail/1/test", {}), post("/api/mail/1/test", {}, headers=PANEL), post("/api/mail/77/test", {}, headers=PANEL), post("/api/mail/x/test", {}, headers=PANEL),
        delete("/api/mail/2"), delete("/api/mail/2", headers=PANEL), delete("/api/mail/2", headers=PANEL), delete("/api/mail/-1", headers=PANEL), delete("/api/mail/x", headers=PANEL),
        mailbox("last@own.example", OPENS, "{MAIL}"), get("/api/mail", headers=PANEL), get("/api/env"),
    ]},
    "config": {"files": ["config/config.yaml"], "cases": [
        get("/api/config"), get("/api/config?persona=zoe"), get("/api/config?persona=max"), get("/api/config?persona=nobody"),
        get("/api/config?persona=../x"), get("/api/config?persona=%20default+"), get("/api/config/raw"),
        post("/api/config", {"config": []}), post("/api/config", {"config": {"mine": 1}}), post("/api/config", {}),
        post("/api/config/raw", {"text": " "}), post("/api/config/raw", {"text": "{", }, changes=["detail"]),
        post("/api/config/raw", {"text": "[1]"}), post("/api/config/raw", {"text": "{\"bot\": {\"owner_id\": 123456789012345678, \"é\": [1.0, 2]}}"}),
        get("/api/config"), get("/api/config?persona=zoe"),
        post("/api/config", {"config": {"bot": {"prefix": "!", "yes": "no"}, "discord": {"enabled": False}}}), get("/api/config/raw"),
    ]},
    "field": {"files": ["config/config.yaml", "config/personas/zoe/settings.yaml", "config/personas/max/settings.yaml"], "cases": [
        post("/api/config/field", {"key": "bot.owner_id", "value": " 223456789012345678 "}),
        post("/api/config/field", {"key": "bot.owner_id", "value": "me"}),
        post("/api/config/field", {"key": "", "value": 1}), post("/api/config/field", {"key": "bot.trigger", "persona": "nobody"}),
        post("/api/config/field", {"key": "bot.mood.moods", "value": "{\"chill\": \"calm\", \"é\": \"x: y\"}"}),
        post("/api/config/field", {"key": "bot.mood.moods", "value": "[1]"}), post("/api/config/field", {"key": "bot.mood.moods", "value": "{"}),
        post("/api/config/field", {"key": "bot.quiet_hours", "value": "[\"23-07\"]"}), post("/api/config/field", {"key": "bot.quiet_hours", "value": "{}"}),
        post("/api/config/field", {"key": "brand.new.setting", "value": 1.0}), post("/api/config/field", {"key": "brand.new.setting.under", "value": 1}),
        post("/api/config/field", {"key": "mine.empty", "value": None}), post("/api/config/field", {"key": "mine.empty.x", "value": 1}),
        # A persona's own, the same as everyone's (not kept), the app's own (everyone's), and one inside another.
        post("/api/config/field", {"key": "bot.trigger", "value": "Max!", "persona": "max"}),
        post("/api/config/field", {"key": "bot.reactions.chance", "value": 0.5, "persona": "zoe"}),
        post("/api/config/field", {"key": "bot.quiet_hours", "value": ["23-07"], "persona": "zoe"}),
        post("/api/config/field", {"key": "services.webui.port", "value": "8899", "persona": "zoe"}),
        post("/api/config/field", {"key": "bot.local", "value": {"base_url": "http://x", "model": "m", "deep": {"a": 1}}, "persona": "zoe"}),
        post("/api/config/field", {"key": "bot.mood.moods.chill", "value": "very", "persona": "zoe"}),
        post("/api/config/field", {"key": "bot.mood.moods", "value": {"one": "two"}, "persona": "zoe"}),
        get("/api/config?persona=zoe"), get("/api/config?persona=max"), get("/api/config"),
        post("/api/config/field", {"key": "discord.enabled", "value": False}),
        post("/api/config/refusal-phrase", {"phrase": "  I’m  just an AI "}), post("/api/config/refusal-phrase", {"phrase": "i'm just AN ai"}),
        post("/api/config/refusal-phrase", {"phrase": "no"}), post("/api/config/refusal-phrase", {}),
    ]},
    "file": {"files": ["config/config.yaml"], "cases": [
        get("/api/config/export"), get("/api/config/export?personal=true"), get("/api/config/export?personal=No"), get("/api/config/export?personal=maybe"),
        post("/api/config/import/preview", {"text": shared()}), post("/api/config/import/preview", {"text": shared(kind="other")}),
        post("/api/config/import/preview", {"text": shared(kind="other", app="other")}), post("/api/config/import/preview", {"text": "[]"}),
        post("/api/config/import/preview", {"text": "{\"bot\": {\"trigger\": \"plain\", \"owner_id\": 123456789012345678}}"}),
        post("/api/config/import/preview", {"text": "{\"bot\": 1}"}), post("/api/config/import/preview", {"text": ""}), post("/api/config/import/preview", {}),
        post("/api/config/import/preview", {"text": shared(settings={"bot": {"trigger": "x" * 20001}})}),
        post("/api/config/import", {"text": shared()}), post("/api/config/import", {"text": shared(), "keys": []}),
        post("/api/config/import", {"text": shared(), "keys": ["bot.prefix", "bot.nothing.here"]}), post("/api/config/import", {"text": "{}", "keys": ["bot.trigger"]}),
        post("/api/config/import", {"text": shared(), "keys": ["bot.trigger", "bot.mood.moods", "bot.reactions.chance", "services.webui.port", "mine.time", "bot.owner_id"]}),
        post("/api/config/import/preview", {"text": shared()}), get("/api/config/raw"),
    ]},
    "schema": {"cases": [
        get("/api/config/schema"), get("/api/config/schema?persona=zoe"), get("/api/config/schema?persona=default"),
        get("/api/config/schema?persona=nobody"),
    ]},
    "texts": {"files": ["config/instructions.txt", "config/.env"], "cases": [
        get("/api/instructions"), post("/api/instructions", {"text": "You are Mía.\r\nTwo lines, é 🙂\n"}), get("/api/instructions"),
        get("/api/config/schema?persona=default", changes=["fields"]), post("/api/instructions", {}), get("/api/instructions"),
        get("/api/secrets"), post("/api/secrets", {"secrets": {"GROQ_API_KEY_1": "gsk_…0001", "SNAP_USERNAME": "other", "N": 1}}),
        get("/api/secrets"), post("/api/secrets", {}),
    ]},
    "stats": {"cases": [
        get("/api/socials"), get("/api/stats/overview"), get("/api/stats/leaderboard"), get("/api/stats/leaderboard?filter=7d"),
        get("/api/stats/leaderboard?filter=%201.5%20W"), get("/api/stats/leaderboard?filter=nonsense"),
        *[get(f"/api/stats/detail{q}", changes=["generated_at"]) for q in ("", "?days=1", "?days=7", "?days=90", "?days=0", "?days=-3", "?days=9999")],
        get("/api/stats/detail?days=lots"), get("/api/stats/detail?days=1.5"),
        *[get(f"/api/accounts/activity{q}", changes=["generated_at"]) for q in ("", "?days=30", "?days=1", "?days=14.0")],
        post("/api/config/field", {"key": "discord.enabled", "value": False}), post("/api/config/field", {"key": "tiktok.enabled", "value": False}),
        get("/api/socials"), get("/api/stats/overview"), get("/api/stats/detail?days=30", changes=["generated_at"]),
        get("/api/accounts/activity", changes=["generated_at"]),
    ]},
    "accounts": {"cases": [
        get("/api/accounts"), get("/api/status", changes=["uptime", "port"]),
        *[get(f"/api/accounts/{x}", heads=["cache-control"]) for x in ("snapchat_1/picture", "snapchat_1/banner", "tiktok_1/picture", "tiktok_1/banner",
                                                                    "tiktok_2/picture", "discord_1/picture", "x_1/picture", "nobody_1/picture")],
        post("/api/accounts/tiktok_9/start", {}), post("/api/accounts/tiktok_9/stop", {}), post("/api/accounts/tiktok_9/wipe", {}),
        get("/api/accounts/tiktok_9/details"), post("/api/accounts/discord_1/dance", {}), post("/api/accounts/nobody_1/start", {}),
        post("/api/services/webui/stop", {}), post("/api/services/nothing/start", {}), post("/api/services/telegram/dance", {}),
        post("/api/config/field", {"key": "tiktok.enabled", "value": False}), post("/api/config/field", {"key": "discord.enabled", "value": False}), get("/api/accounts"),
    ]},
    "slots": {"files": ["config/.env", "config/.env.bak", "config/personas.json", "config/config.yaml", "config/personas/zoe/settings.yaml", "config/*-profile/*", "config/*cookies.json",
                        "config/identity_*", "config/identity_tiktok_1.json", "config/identity_1.json"], "cases": [
        get("/api/accounts/slots"),
        post("/api/accounts/slots/discord", {"token": " made-up-token-number-three ", "proxy": "http://127.0.0.1:7"}), post("/api/accounts/slots/discord", {"token": " "}),
        post("/api/accounts/slots/discord", {"token": "x", "proxy": "127.0.0.1"}), post("/api/accounts/slots/snapchat", {"username": "two", "password": 12, "other": 1}),
        post("/api/accounts/slots/tiktok", {"username": "../x"}), post("/api/accounts/slots/tiktok", {"username": "@New.One"}), post("/api/accounts/slots/tiktok", {}),
        post("/api/accounts/slots/instagram", {"username": "@Some.One", "password": "p w", "totp": "g54m e4e3 t37w 6ixh"}),
        post("/api/accounts/slots/instagram", {"username": "é"}), post("/api/accounts/slots/instagram", {"username": "ok", "totp": "123456"}),
        post("/api/accounts/slots/x", {"username": "https://x.com/Second_One/status/1", "email": "made.up@example.com", "proxy": "socks5://u:p@h:1"}),
        post("/api/accounts/slots/x", {"username": "https://x.com/Second_One/status/1", "email": "made.up@example.com", "proxy": "socks5://h:1"}),
        post("/api/accounts/slots/x", {"username": "much_too_long_for_this"}), post("/api/accounts/slots/x", {"username": "ok", "totp": "no"}),
        post("/api/accounts/slots/reddit", {"username": "/u/Off-Too"}), post("/api/accounts/slots/reddit", {"username": "no"}), post("/api/accounts/slots/reddit", {"username": "fine", "totp": "é"}),
        post("/api/accounts/slots/whatsapp", {"username": "+1 (202) 555-0100"}), post("/api/accounts/slots/whatsapp", {"username": "12"}),
        post("/api/accounts/slots/minecraft", {"username": "Made_Up", "host": "minecraft://play.example.net:25570/", "auth": " Microsoft"}),
        post("/api/accounts/slots/minecraft", {"username": "made_up"}), post("/api/accounts/slots/minecraft", {"username": "made up"}),
        *[post("/api/accounts/slots/minecraft", {"username": "Other", **more}) for more in ({"port": 70000}, {"port": "0"}, {"host": "a_b"}, {"host": "::1"}, {"auth": "other"}, {"host": "h:x"})],
        post("/api/accounts/slots/minecraft", {"host": "h"}), post("/api/accounts/slots/minecraft", {"username": "Other", "port": "0080", "auth": None}),
        post("/api/accounts/slots/imessage", {"server": "Phone", "password": "x", "relay": "mine"}, changes=["slots.*.relay"]),
        post("/api/accounts/slots/imessage", {"server": "192.168.1.9", "password": "p"}, changes=["slots.*.relay"]), post("/api/accounts/slots/imessage", {"server": "ftp://x"}),
        post("/api/accounts/slots/telegram", {"session": "x"}), post("/api/accounts/slots/nothing", {}),
        # Changing one.
        post("/api/accounts/slots/discord/1", {"proxy": ""}, changes=["slots.*.relay"]), post("/api/accounts/slots/discord/1", {"token": "", "proxy": "h"}),
        post("/api/accounts/slots/discord/2", {"token": "made-up-token-number-two-b"}, changes=["slots.*.relay"]), post("/api/accounts/slots/discord/9", {"token": "x"}),
        post("/api/accounts/slots/discord/0", {"token": "x"}), post("/api/accounts/slots/discord/x", {}), post("/api/accounts/slots/nothing/1", {}),
        post("/api/accounts/slots/tiktok/1", {"username": "@Renamed"}, changes=["slots.*.relay"]), post("/api/accounts/slots/tiktok/1", {"username": "made.up.tt2"}),
        post("/api/accounts/slots/tiktok/1", {"username": "/"}), post("/api/accounts/slots/reddit/1", {"username": "taken"}), post("/api/accounts/slots/reddit/2", {"username": "moved", "password": "p"}, changes=["slots.*.relay"]),
        post("/api/accounts/slots/minecraft/1", {"username": "MADE_UP", "port": ""}, changes=["slots.*.relay"]), post("/api/accounts/slots/minecraft/2", {"username": "made_up"}),
        post("/api/accounts/slots/imessage/1", {"server": "phone", "password": "y"}, changes=["slots.*.relay"]), post("/api/accounts/slots/imessage/2", {"server": "phone", "renew_relay": True}, changes=["slots.*.relay"]),
        post("/api/accounts/slots/snapchat/1", {"username": "", "password": "", "proxy": "h:9"}, changes=["slots.*.relay"]),
        # Taking one out.
        post("/api/config/field", {"key": "bot.calls.through_app", "value": ["discord_1", "discord_3", "x_1", "nobody"]}),
        post("/api/config/field", {"key": "bot.pictures.touches.accounts", "value": ["tiktok_1", "tiktok_2", "discord_2"], "persona": "zoe"}),
        *[delete(f"/api/accounts/slots/{x}", changes=["slots.*.relay"]) for x in ("discord/1", "tiktok/1", "x/1", "reddit/1", "snapchat/2", "minecraft/2", "discord/9", "discord/x", "nothing/1", "discord/2", "discord/1", "discord/1")],
        get("/api/accounts/slots", changes=["slots.*.relay"]), get("/api/accounts"), get("/api/accounts/activity", changes=["generated_at"]),
    ]},
    "looks": {"files": ["config/appearance/*"], "cases": [
        get("/api/appearance"), get("/api/appearance/font", heads=["cache-control"]), get("/api/appearance/background", heads=["cache-control"]),
        delete("/api/appearance/font"), delete("/api/appearance/other"), get("/api/appearance/font"), get("/api/appearance"),
        delete("/api/appearance/font"),
        post("/api/appearance/font", ("file", "My é.Face.TTF", "not really a font")), get("/api/appearance/font", heads=["cache-control"]),
        post("/api/appearance/font", ("file", "b.woff", "another")), get("/api/appearance"),
        *[post("/api/appearance/font", f) for f in (("file", "b.woff", ""), ("file", "b.exe", "x"), ("file", ".ttf", "x"), ("other", "b.ttf", "x"))],
        post("/api/appearance/font", {"file": 1}), get("/api/appearance"),
        *[c for w, n in (("jpg", "x.PNG"), ("side_heic", "IMG_1.HEIC"), ("wide_png", ""), ("moves_webp", "é")) for c in (post("/api/appearance/background", ("file", n, SENT[w]), changes=["size"]), get("/api/appearance/background", body="picture"))],
        *[post("/api/appearance/background", (k, "a.jpg", SENT[w])) for k, w in (("file", "words"), ("file", "half_jpg"), ("file", "nothing"), ("other", "jpg"))], get("/api/appearance", changes=["background.size"]), delete("/api/appearance/background"), get("/api/appearance"),
    ]},
    "pictures": {"web": True, "album": "config/personas/max/pictures", "has": {f"cache/chat_media/{n}": "seen" for n in ("123_0.gif", "a-b_c_12.png", "123_0.exe", "123.png")},
                 "files": ["config/personas/*/pictures/*", "config/pictures_originals/*", "cache/thumbs/*", "cache/posters/*", "cache/stickers/*"], "cases": [
        get("/api/pictures"), get("/api/pictures?persona=nobody"), get("/api/pictures?persona=zoe", changes=["pictures.*.id", "pictures.*.size"], keep={"turned": "pictures.1.id", "fake": "pictures.0.id"}),
        get("/api/pictures?persona=max", changes=PICTURES, keep=IN_ALBUM),
        *[get(f"/api/pictures/id/<{n}>", heads=["cache-control", "accept-ranges"], body="picture") for n in ("photo", "png", "webp", "gif")], get("/api/pictures/id/<fake>?persona=zoe"),
        *[get(f"/api/pictures/id/{n}") for n in ("<photo>?persona=zoe", "<photo>?persona=nobody", "000000000000", "0", "a.b", "0" * 41, "%20")],
        # Filters are still Python's: it has to know a picture by the same id.
        get("/api/pictures/id/<photo>/preview?look=noir&strength=0", body="picture"), get("/api/pictures/id/<side>/preview?look=noir&strength=0&persona=max", body="picture"),
        # Part of one, as a video is played.
        *[get("/api/pictures/id/<video>", headers={"Range": r}, heads=["content-range", "accept-ranges", "content-length"]) for r in ("bytes=0-", "bytes=0-9", "bytes=30-", "bytes=30-900", "bytes=-5", "bytes=-500")],
        *[get("/api/pictures/id/<video>", headers={"Range": "bytes=34-"}, heads=["content-range"], body="length"), get("/api/pictures/id/<video>", headers={"Range": "bytes=2-5", "If-Range": "another"})],
        *[get(f"/api/pictures/id/<{n}>/thumb?w={w}", heads=["cache-control"], body="picture") for n, w in (("photo", 200), ("photo", 97), ("photo", 9999), ("photo", -5), ("photo", 96), ("side", 160), ("turned", 240), ("png", 640), ("webp", 360),
                                                                                                           ("gif", 100), ("still", 100), ("moves", 100), ("grey", 160), ("black", 96), ("white", 96), ("clear", 96), ("tiny", 160), ("cmyk", 160))],
        get("/api/pictures/id/<photo>/thumb", body="picture"), get("/api/pictures/id/<photo>/thumb?w=x"), get("/api/pictures/id/<fake>/thumb", heads=["cache-control"]), get("/api/pictures/id/nothing/thumb"), get("/api/pictures/id/<photo>/thumb?persona=zoe"),
        get("/api/pictures/id/<photo>/poster"), get("/api/pictures/id/<video>/poster"), get("/api/pictures/id/<video>/thumb"), get("/api/pictures/id/nothing/poster"),
        get("/api/pictures/IMG_2.png?persona=max", heads=["cache-control"], body="picture"), get("/api/pictures/IMG_2.png"), get("/api/pictures/IMG_2.png?persona=nobody"), get("/api/pictures/a%20holiday%20%C3%A9.jpg?persona=max", body="picture"),
        get("/api/pictures/..%5Cpersona.yaml?persona=max"), get("/api/pictures/IMG_8.png?persona=max"),
        *[post(f"/api/pictures/{n}/desc?persona=max", x) for n, x in (("IMG_2.png", {"description": "  A house, é  "}), ("IMG_2.png", {"description": " "}), ("IMG_2.png", {}), ("IMG_8.png", {"description": "x"}),
                                                                      ("whatever", {"description": "By its id", "id": "<gif>"}), ("IMG_2.png", {"description": "x", "id": "000000000000"}), ("IMG_20.jpg", {"description": "Printed"}))],
        post("/api/pictures/turned.jpg/desc?persona=zoe", {"description": "Changed, and its look stays"}), post("/api/pictures/x.jpg/desc?persona=nobody", {"description": "x"}),
        *[post("/api/pictures/delete?persona=max", x) for x in ({}, {"items": []}, {"names": "x"}, {"items": ["x"]}, {"names": [5]}, {"names": ["../persona.yaml"]}, {"names": ["it's é\n"]}, {"names": [""]}, {"items": [{"name": "IMG_8.png"}, {"id": "nothing"}, {}]})],
        # Those after it move up, and what is said of them goes along.
        delete("/api/pictures/IMG_1.jpg?persona=max"), delete("/api/pictures/IMG_1.jpg?persona=max&id=<photo>"), delete("/api/pictures/whatever?persona=max&id=<side>"), delete("/api/pictures/x?persona=nobody"),
        get("/api/pictures?persona=max", changes=PICTURES),
        post("/api/pictures/delete?persona=max", {"items": [{"name": "whatever", "id": "<gif>"}, {"name": "gone", "id": "<gif>x"}, {"name": "IMG_1.png"}]}), post("/api/pictures/delete?persona=max", {"names": ["IMG_2.jpeg", "IMG_2.jpeg", "IMG_77.jpg"]}),
        get("/api/pictures?persona=max", changes=PICTURES), get("/api/pictures/id/<cmyk>/thumb?w=96", body="picture"), get("/api/pictures/id/<gif>"), get("/api/pictures?persona=zoe", changes=PICTURES),
        *[get(f"/api/media/chat/{n}", heads=["cache-control"]) for n in ("123_0.gif", "a-b_c_12.png", "123_0.exe", "123.png", "123_1.gif", "..%5C..%5Cconfig%5C.env", "..%5C123_0.gif")],
        *[get(f"/api/media/sticker/{n}.json", heads=["cache-control"]) for n in ("1", "1", "3", "4", "6", "x", "1" * 25, "..")], get("/api/media/sticker/5.json", changes=["detail"]),
    ]},
    "filters": {"web": True, "album": "config/personas/max/pictures", "has": {"config/.env": "voices"}, "set": {"bot.models": {"small": [{"provider": "mistral", "model": "talk-a"}]}},
                "files": ["config/personas/max/pictures/*", "config/pictures_originals/*", "cache/thumbs/*"], "cases": [
        get("/api/pictures/looks"), get("/api/pictures/looks?persona=max"), get("/api/pictures/looks?persona=nobody"),
        *[post("/api/config/field", {"key": f"bot.pictures.{k}", "value": v}) for k, v in (("auto_look", {"mode": " AI ", "look": "sparkle", "looks": ["noir", "sparkle", "warm"], "strength": "0.9", "vary": 3}),
                                                                                             ("touches", {"accounts": ["discord_1", "", 5], "chance": -1, "kinds": ["look", "sparkle", "time"]}))], get("/api/pictures/looks"),
        *[post("/api/config/field", {"key": f"bot.pictures.{k}", "value": v}) for k, v in (("auto_look", {"mode": False, "strength": None, "vary": "much"}), ("touches", {"chance": True, "kinds": "time"}))], get("/api/pictures/looks"),
        *[get(f"/api/pictures/sample-preview?{q}", heads=["cache-control"], body="picture") for q in ("", "look=noir", "look=sunset&strength=1&w=200", "look=neon&strength=5&w=70", "w=1", "look=mono&w=9999", "look=&strength=0.5&w=100.0")],
        *[get(f"/api/pictures/sample-preview?{q}") for q in ("look=sparkle", "strength=x", "w=x", "strength=")],
        get("/api/pictures?persona=max", changes=PICTURES, keep=IN_ALBUM),
        *[get(f"/api/pictures/id/<{n}>/preview?persona=max&look={q}", heads=["cache-control"], body="picture") for n, q in (("photo", "noir&strength=1"), ("photo", "&w=100"), ("side", "cinematic&w=200"), ("png", "vivid&w=1200"), ("webp", "matte&w=90"),
            ("gif", "mono"), ("moves", "warm&strength=1"), ("grey", "sepia&strength=1&w=300"), ("clear", "cool"), ("tiny", "silver&strength=1"), ("cmyk", "faded&w=1"), ("white", "night&strength=1"))],
        *[get(f"/api/pictures/id/{q}") for q in ("<video>/preview?persona=max&look=noir", "<photo>/preview?persona=max&look=sparkle", "<photo>/preview?persona=nobody", "000000000000/preview", "a.b/preview", "<photo>/preview?persona=max&strength=x")],
        *[post("/api/pictures/look?persona=max", b) for b in ({}, {"items": []}, {"items": "x"}, {"items": [{"id": "<photo>"}], "look": "sparkle"}, {"items": [{"id": "<photo>"}], "look": "noir", "strength": "x"},
            {"items": [{"id": "<photo>"}], "look": "noir", "strength": None}, {"items": ["x"], "look": "noir"}, {"items": [{"name": "gone.jpg"}, {"id": "000000000000"}, {}], "look": "noir"}, {"items": [{"id": "<photo>"}, {"name": "IMG_2.png"}], "look": ""})],
        post("/api/pictures/look?persona=nobody", {"items": [{"id": "<photo>"}], "look": "noir"}),
        # One, then all kinds of them at once: what can't have one says why.
        post("/api/pictures/look?persona=max", {"items": [{"name": "whatever", "id": "<photo>"}], "look": "noir", "strength": 1}), get("/api/logs?n=1&source=pictures", changes=LOGGED),
        post("/api/pictures/look?persona=max", {"items": [{"name": n} for n in ("IMG_1.jpg", "IMG_2.png", "IMG_3.webp", "IMG_5.gif", "IMG_6.GIF", "IMG_6.GIF", "IMG_7.webp", "IMG_9.jpeg", "IMG_12.png", "IMG_20.jpg", "IMG_21.mp4", "gone.png")], "look": "silver", "strength": "0.456"}),
        get("/api/logs?n=1&source=pictures", changes=LOGGED), get("/api/pictures?persona=max", changes=PICTURES, keep=IN_ALBUM),
        *[get(f"/api/pictures/id/<{n}>?persona=max", body="picture") for n in ("photo", "png", "webp", "still", "grey", "clear", "cmyk")], get("/api/pictures/id/<photo>/preview?persona=max&look=warm&strength=1", body="picture"),
        post("/api/pictures/look?persona=max", {"items": [{"id": "<still>"}, {"id": "<photo>"}, {"id": "<black>"}], "look": ""}), get("/api/logs?n=1&source=pictures", changes=LOGGED),
        get("/api/pictures?persona=max", changes=PICTURES, keep=IN_ALBUM), *[get(f"/api/pictures/id/<{n}>?persona=max", body="picture") for n in ("photo", "still")],
        # The one the AI would pick.
        *[post(f"/api/pictures/ai-look?persona={who}", b) for who, b in (("max", {}), ("max", {"name": "gone.png"}), ("max", {"id": "<photo>"}), ("nobody", {"id": "<photo>"}))],
        post("/api/pictures/whatever/desc?persona=max", {"description": "A house at the sea", "id": "<photo>"}), post("/api/pictures/ai-look?persona=max", {"name": "x", "id": "<photo>"}),
        
        # What it would put on one as it sends it, and all it can.
        post("/api/config/field", {"key": "bot.pictures.touches", "value": {"kinds": ["caption", "time", "emoji", "look"]}}),
        *[post(f"/api/pictures/touch-preview?persona={who}", b, changes=["image"]) for who, b in (("max", {}), ("max", {"name": "gone.png"}), ("max", {"id": "<photo>"}), ("nobody", {"id": "<photo>"}), ("max", {"id": "<photo>", "kinds": []}), ("max", {"id": "<photo>", "kinds": "time"}),
            ("max", {"id": "<photo>", "kinds": ["hat", "look"]}), ("max", {"id": "<photo>", "kinds": ["hat", "day", 5]}), ("max", {"id": "<photo>", "kinds": ["look", "emoji", "day", "time", "big_text", "caption"], "all": True}), ("max", {"id": "<png>", "all": 1}), ("max", {"id": "<moves>", "all": True}), ("max", {"id": "<video>", "all": True}))],
        post("/api/config/field", {"key": "bot.models", "value": {"small": [{"provider": "mistral", "model": "talk-tiny"}]}}), post("/api/pictures/ai-look?persona=max", {"id": "<photo>"}), post("/api/pictures/touch-preview?persona=max", {"id": "<photo>"}),
    ]},
    # Added: kept as it is when it can be sent, else made into something that can.
    "uploads": {"web": True, "has": {"config/.env": "voices"}, "set": SEES, "files": ["config/personas/max/pictures/*", "config/pictures/*"], "cases": [
        status(), put("nothing", "empty.png"), put("png", persona="nobody"), post("/api/pictures", ("other", "a.png", SENT["png"])), post("/api/pictures", {"file": 1}),
        put("png", "One é.PNG"), put("jpg", "photo.png"), put("jpg", "x.jpeg"), put("webp"), put("gif", "noname"), *[put(w) for w in ("moves_gif", "moves_webp", "photo_heic", "side_heic", "still_avif", "moves_avif", "two_jpg")],
        *[put(w) for w in ("bmp", "tif", "pages_tif", "clear_tif", "ico", "ppm", "tga", "qoi", "deep_png", "grey_bmp", "few_bmp", "wide_png", "wide_side_jpg", "side_jpg")],
        *[put(w, n) for w, n in (("words", "a.jpg"), ("half_png", ""), ("svg", ""))],
        *album(26), told(200), status(), get("/api/logs?n=1&source=ai", changes=LOGGED),
        # Described again, or for the first time.
        *[post(f"/api/pictures/{n}/analyse?persona=max{q}", None) for n, q in (("IMG_1.png", ""), ("IMG_99.png", ""), ("whatever", "&id=<p1>"), ("IMG_1.png", "&id=000000000000"), ("..%5Cpersona.yaml", ""))],
        post("/api/pictures/describe-missing?persona=max", {}), post("/api/pictures/describe-missing?persona=max", None), post("/api/pictures/describe-missing?persona=nobody", {}),
        *[post(f"/api/pictures/x/desc?persona=max&id=<p{i}>", {"description": d, "id": f"<p{i}>"}) for i, d in ((2, " "), (3, "é" * 321), (4, "é" * 320))],
        post("/api/pictures/describe-missing?persona=max", {}), status(**DONE), post("/api/pictures/describe-missing?persona=max", {"long": True}), status(**DONE), get("/api/pictures?persona=max", changes=PICTURES), told(4),
        # Nothing to be had from the model.
        *[c for m in ("talk-cut-short", "talk-never-done", "talk-thinks-aloud") for c in (config("bot.groq_image_model", m), post("/api/pictures/IMG_1.png/analyse?persona=max", None))],
        config("bot.groq_image_model", "talk-never-done"), post("/api/pictures/x/desc?persona=max&id=<p2>", {"description": "", "id": "<p2>"}), post("/api/pictures/describe-missing?persona=max", {}), status(**DONE), told(2),
        config("bot.groq_image_model", "missing"), post("/api/pictures/IMG_1.png/analyse?persona=max", None, changes=["reason"]),
    ]},
    "zips": {"web": True, "has": {"config/.env": "voices"}, "set": SEES, "files": ["config/personas/max/pictures/*", "config/pictures/*"], "cases": [
        put("zip", "My pictures.zip"), status(**DONE), *album(3), told(200), put("zip", "no ending", persona=""), status(**DONE), get("/api/pictures", changes=PICTURES),
        *[put(w, n) for w, n in (("zip_of_nothing", "a.zip"), ("zip_of_words", "a.zip"), ("zip_empty", "a.zip"), ("jpg", "really.zip"))], *[put(w, "a.zip", changes=["detail"]) for w in ("half_zip", "words")],
        told(200), status(), get("/api/pictures?persona=max", changes=PICTURES),
    ]},
    # What Settings puts on new ones, and on all of them.
    "dressed": {"web": True, "has": {"config/.env": "voices"}, "set": {**SEES, "bot.pictures.auto_look": {"mode": "one", "look": "noir", "strength": 0.8, "vary": 0}}, "files": ["config/personas/max/pictures/*", "config/pictures_originals/*"], "cases": [
        *[put(w) for w in ("png", "jpg", "gif", "moves_gif")], config("bot.pictures.auto_look", {"mode": "random", "looks": ["silver"], "strength": 1, "vary": 0}), put("webp"), put("zip"), status(**DONE), *album(8), told(200),
        config("bot.pictures.auto_look", {"mode": "ai", "strength": 0.5, "vary": 0}), put("jpg"), put("gif"), put("moves_gif"), put("zip"), status(**DONE), *album(14), told(200),
        config("bot.models", {"small": [{"provider": "mistral", "model": "talk-never-done"}]}), put("jpg"), told(200),
        config("bot.models", {"small": [{"provider": "mistral", "model": "talk-a"}]}), post("/api/pictures/auto-look?persona=max", None), status(**DONE), *album(15), told(200),
        config("bot.pictures.auto_look", {"mode": "one", "look": "mono", "strength": 1, "vary": 0}), post("/api/pictures/auto-look?persona=max", None), status(**DONE), *album(15), told(200),
        config("bot.pictures.auto_look", {"mode": "off"}), *[post(f"/api/pictures/auto-look?persona={who}", None) for who in ("max", "nobody")], put("jpg"), told(200), status(),
    ]},
    # No key at all, none for whoever looks at pictures, and one that is over its limit.
    "blind": {"web": True, "has": {"config/.env": "nothing"}, "cases": [put("png"), get("/api/pictures?persona=max", changes=PICTURES), post("/api/pictures/IMG_1.png/analyse?persona=max", None), told(3),
        # Whatever asks a model says that there is none, and the panel is still there after it.
        put("zip"), status(**DONE), told(200), post("/api/pictures/describe-missing?persona=max", {}), status(**DONE), post("/api/calls/preview", {"voice": "x"}), post("/api/providers/groq/try", {"model": "talk-a"}), get("/api/pictures?persona=max", changes=PICTURES)]},
    "half_blind": {"web": True, "has": {"config/.env": "only_mistral"}, "set": {"bot.models": {"replies": [{"provider": "mistral", "model": "talk-a"}]}}, "cases": [
        put("png"), config("bot.models", {"replies": [{"provider": "mistral", "model": "talk-a"}], "vision": [{"provider": "mistral", "model": "talk-eyes"}]}), put("png"),
        config("bot.models", {"replies": [{"provider": "mistral", "model": "talk-a"}], "vision": [{"provider": "openai", "model": "talk-eyes"}]}), put("png", changes=["reason"]),
    ]},
    "limited": {"has": {"config/.env": "limited"}, "set": SEES, "cases": [
        put("png", changes=["reason"]), post("/api/pictures/describe-missing?persona=max", {}), status(until=lambda s: not s["running"], changes=["reason"]), get("/api/pictures?persona=max", changes=PICTURES),
    ]},
    "films": {"web": True, "near": {"programs": ["ffmpeg", "ffprobe"], "there": []}, "has": {"config/.env": "voices"}, "set": SEES, "files": ["config/personas/max/pictures/*", "cache/convert/*"], "cases": [
        *[put(w, n) for w, n in (("clip", "My clip é.mov"), ("clip", "a/b/clip.MP4"), ("speaks", "x.webm"), ("fast", "x.mkv"), ("phone", "x.3gp"), ("timeless", "x.ts"), ("big", "x.avi"), ("stubborn", "x.avi"), ("longish", "x.avi"))],
        *[put(w, n) for w, n in (("never_fits", "x.mp4"), ("long", "x.mp4"), ("timeless_big", "x.mp4"), ("breaks", "x.mp4"), ("song", "x.mp4"), ("torn", "x.mp4"), ("nothing", "x.mp4"))],
        config("bot.pictures.video_max_mb", 2), put("long", "x.mp4"), put("big", "x.mp4"), config("bot.pictures.video_max_mb", None), told(200), get("/api/pictures?persona=max", changes=PICTURES), status(),
        put("zip_with_video", "all.zip"), status(**DONE), told(200), post("/api/pictures/IMG_1.mp4/analyse?persona=max", None), config("bot.pictures.auto_look", {"mode": "one", "look": "noir", "vary": 0}),
        post("/api/pictures/auto-look?persona=max", None), status(**DONE), put("clip", "x.mp4"), get("/api/pictures?persona=max", changes=PICTURES),
    ]},
    "no_ffmpeg": {"near": {"programs": [], "there": []}, "cases": [put("clip", "x.mov"), put("zip_with_video", "all.zip"), status(**DONE, changes=["workers"])]},
    "videos": {"web": True, "near": {"programs": ["ffmpeg", "ffprobe"], "there": []}, "has": {f"config/personas/max/pictures/IMG_{i}.mp4": n for i, n in enumerate(FILMS, 1)}, "files": ["cache/thumbs/*", "cache/posters/*"], "cases": [
        get("/api/pictures?persona=max", changes=PICTURES[:1], keep={n: f"pictures.{i}.id" for i, n in enumerate(FILMS)}),
        *[get(f"/api/pictures/id/<{n}>/poster", heads=["cache-control"], **({"body": "picture"} if n in FILMS[:3] or n == "timeless" else {})) for n in FILMS],
        *[get(f"/api/pictures/id/<{n}>/thumb?w=160", heads=["cache-control"], body="picture") for n in ("film", "short")], get("/api/pictures/id/<song>/thumb?w=160"), get("/api/pictures/id/<film>/thumb", body="picture"),
        delete("/api/pictures/IMG_1.mp4?persona=max"), get("/api/pictures?persona=max", changes=PICTURES[:1]),
    ]},
    "people": {"files": [], "cases": [
        get("/api/people/settings"), *[get(f"/api/people/{who}", changes=["fetched_at"]) for who in (
            "123456789012345008", "123456789012345008?persona=zoe", "123456789012345008?persona=max", "123456789012345008?persona=gone", "123456789012345003", "99999999999999999999999", "42",
            "tt_two-x", "tt_two-x?persona=zoe", "tt_three", "tt_nobody-here", "ttg_fb5f25ec03", "made-up-5", "made-up-1", "nobody", "a%20b+c", "ig_a-b", "igg_1", "x_a", "xg_123", "rd_a-b", "rdg_1", "wa_33612345678", "wag_1", "mc_steve_99",
            "mcs_play", "tg_1", "tgg_5", "im_p33612345678", "im_12345", "im_made_2e_up_40_example_2e_com", "im_h0123456789abcdef01234567", "img_5")],
        delete("/api/people/cache"), delete("/api/people/cache"), get("/api/people/settings"), get("/api/people/123456789012345008"),
        post("/api/config/field", {"key": "bot.profile_cache.enabled", "value": False}), get("/api/people/settings"), get("/api/people/123456789012345008"),
    ]},
    "memory": {"files": [], "cases": [
        *[get(f"/api/memory{q}") for q in ("", "?persona=zoe", "?persona=%20max+", "?persona=gone", "?persona=../x")],
        *[get(f"/api/memory/{who}") for who in ("123456789012345008", "123456789012345008?persona=zoe", "tt_two-x", "tt_two-x?persona=zoe", "42", "nobody", "a%20b+c", "42?persona=gone")],
        # A fact by hand, one that was there, one of another account of theirs, and what is no text.
        *[write("/api/memory/" + who, b) for who, b in (
            ("123456789012345008", {"key": "city", "value": "Porto é"}), ("123456789012345008", {"key": "likes", "value": "water"}), ("tt_two-x", {"key": "name", "value": 12}), ("tt_two-x?persona=zoe", {"key": "age", "value": None}),
            ("x_new", {"key": "ok", "value": True}), ("7", {"key": "seen"}), ("7", {"key": ""}), ("7", {}), ("7?persona=gone", {"key": "a", "value": "b"}))],
        get("/api/memory"), get("/api/memory?persona=zoe"), get("/api/memory/123456789012345008"), get("/api/memory/tt_two-x"),
        write("/api/memory/7", {"persona": "be brief"}), write("/api/memory/7?persona=max", {"persona": "be loud", "key": "name", "value": "Sev"}), get("/api/memory/7"), get("/api/memory/7?persona=max"), get("/api/memory?persona=max"),
        write("/api/memory/7", {"persona": ""}), write("/api/memory/7", {"persona": None}), get("/api/memory/7"),
        # Who is whom.
        *[post("/api/memory/link", b) for b in ({}, {"user_id": "7"}, {"user_id": " 7 ", "other_id": 7}, {"user_id": 7, "other_id": "x_new"}, {"user_id": "x_new", "other_id": "tt_two-x"}, {"user_id": "made-up-5", "other_id": "7"},
                                                {"user_id": "7", "other_id": "made-up-5"})],
        get("/api/memory"), get("/api/memory/7"), get("/api/memory/made-up-5"), get("/api/people/7", changes=["fetched_at"]),
        *[post("/api/memory/unlink", b) for b in ({}, {"user_id": " "}, {"user_id": "nobody"}, {"user_id": "7"}, {"user_id": 7})],
        get("/api/memory"), get("/api/memory/7"), get("/api/memory/x_new"),
        post("/api/memory/unlink", {"user_id": "tt_two-x"}), post("/api/memory/unlink", {"user_id": "x_new"}), get("/api/memory"),
        # What they talked about: kept, old, written another way, and nobody to write a new one.
        *[get(f"/api/memory/{q}") for q in (
            "123456789012345008/summary", "123456789012345008/summary?persona=zoe", "123456789012345008/summary?persona=max", "123456789012345008/summary?persona=gone", "123456789012345008/summary?cached=true",
            "123456789012345008/summary?cached=1&persona=default", "123456789012345008/summary?cached=1&persona=max", "123456789012345008/summary?persona=zoe&force=true", "123456789012345008/summary?persona=zoe&force=1&cached=1",
            "tt_three/summary", "tt_three/summary?persona=zoe", "tt_three/summary?persona=max", "made-up-5/summary", "made-up-5/summary?cached=yes", "ig_a/summary", "42/summary", "42/summary?cached=true", "42/summary?cached=x", "42/summary?force=")],
        post("/api/config/field", {"key": "bot.memory_summary.messages", "value": 5}), post("/api/config/field", {"key": "bot.memory_summary.length", "value": "short"}), post("/api/config/field", {"key": "bot.memory_summary.language", "value": "fr"}),
        post("/api/config/field", {"key": "bot.memory_summary.include_my_messages", "value": False}), get("/api/memory/made-up-5/summary"), get("/api/memory/123456789012345008/summary?persona=zoe"),
        post("/api/config/field", {"key": "bot.memory_summary.refresh_minutes", "value": 0}), get("/api/memory/made-up-5/summary"), post("/api/config/field", {"key": "bot.memory_summary.refresh_minutes", "value": 100000}), get("/api/memory/made-up-5/summary"),
        # Forgotten: one thing, then all of it with what they talked about.
        *[{"method": "DELETE", "path": f"/api/memory/{who}", "send": b} for who, b in (
            ("123456789012345008", {"key": "city"}), ("123456789012345008", {"key": "never there"}), ("123456789012345008?persona=zoe", {}), ("made-up-5", {"key": ""}), ("42", {}), ("42?persona=gone", {}))],
        get("/api/memory"), get("/api/memory?persona=zoe"), get("/api/memory/made-up-5/summary"), get("/api/memory/123456789012345008/summary?persona=zoe"),
        post("/api/config/field", {"key": "bot.memory_summary.enabled", "value": False}), get("/api/memory/42/summary"), get("/api/memory/42/summary?persona=gone"),
    ]},
    # What it saw online in its free time, and some more of that now (pages.py says what the model wants to see).
    "online": {"web": True, "near": {"programs": ["node"], "there": []}, "has": {"config/.env": "voices", "config/personas/zoe/web_journal.json": "journal", "config/personas/max/web_journal.json": "words"},
               "set": {"bot.models": {"web": [{"provider": "mistral", "model": "talk-scout-free"}]}, "bot.web": {"free_time": True, "sessions_per_day": 99}}, "files": ["config/personas/zoe/web_journal.json"], "cases": [
        *[get(f"/api/web/journal{q}", changes=WHY) for q in ("", "?persona=zoe", "?persona=+max%20", "?persona=gone", "?persona=../x")], get("/api/web/now"),
        *[delete(f"/api/web/journal/{at}") for at in ("zoe/1799990000.5", "zoe/1799990000.5", "zoe/1799980000", "zoe/x", "gone/1", "default/1")], get("/api/web/journal?persona=zoe", changes=WHY),
        *[post("/api/web/browse-now", b) for b in ({"persona": "gone"}, {"persona": "zoe"})],
        get("/api/web/now", changes=["since", "last.at", "last.seconds", "shot_at"], until=lambda v: v["last"] and not v["busy"]), get("/api/web/journal?persona=zoe", changes=["entries.*.ts", *WHY]),
        # The first of them went: the file keeps when, which is never the same.
        post("/api/config/field", {"key": "bot.web.sessions_per_day", "value": 0}), post("/api/config/field", {"key": "bot.web.free_time", "value": False}), get("/api/web/journal", changes=WHY),
    ]},
    # The same where its own browser can run: through Node for the one, and by itself for the other.
    "online_sees": {"web": True, "near": {"programs": ["node", "google-chrome-stable"], "there": []}, "has": {"snapchat/node_modules/puppeteer-extra/index.js": "words"}, "cases": [get("/api/web/journal")]},
    # A persona from someone's own chats (chats.py). What the model is sent says how they were counted and picked.
    "from_chats": {"web": True, "has": {"config/.env": "voices", "config/identity_telegram_1.json": "me"}, "set": {"bot.models": {"small": [{"provider": "mistral", "model": "talk-a"}]}}, "files": ["cache/from_chats/*/*", "config/personas/*", *[f"config/personas/{p}/{f}" for p in ("sam-lee", "sammy") for f in ("persona.yaml", "settings.yaml", "instructions.txt")], "config/personas.json"], "cases": [
        get("/api/from-chats/status"), *[post(f"/api/from-chats/{w}", {}) for w in ("upload", "remove", "write", "create", "reset")], get("/api/from-chats/nothing", headers=PANEL),
        chats(), post("/api/from-chats/create", {"name": "x"}, headers=PANEL), *[post(f"/api/from-chats/upload{q}", b"MZ", headers=PANEL, changes=["id"]) for q in ("", "?name=evil.exe", "?name=a%2Fzip", "?name=.zip")],
        *[dropped(w) for w in ("notes", "torn", "script", "plain", "half", "silent", "one_telegram", "one_instagram")], *WRITTEN, chat("remove", {"key": "file-1"}), chat("remove", {"key": "nope"}), chat("remove", {}),
        # One WhatsApp chat waits for a second, and each that comes or goes can change whose they are.
        dropped("android"), dropped("iphone"), dropped("nobody"), chat("remove", {"key": "file-11"}), dropped("both", "a/b/Chats.zip"), *WRITTEN, chat("reset"),
        *[dropped(w) for w in ("snapchat", "tiktok", "x", "reddit", "comments", "telegram")], *WRITTEN, chat("reset"),
        # Its answer is no persona, then nothing at all, then one.
        dropped("instagram"), dropped("discord"), config("bot.models", {"small": [{"provider": "mistral", "model": "talk-writes"}]}), *WRITTEN, post("/api/from-chats/create", {"name": " Sam   Lee ", "color": "#7c8cff", "color2": "#f472b6"}, headers=PANEL, settled=True), chats(), get("/api/personas", settled=True),
        dropped("discord", "again.zip"), config("bot.models", {"small": [{"provider": "mistral", "model": "talk-never-done"}]}), *WRITTEN, config("bot.models", {"small": [{"provider": "mistral", "model": "talk-writes-shy"}]}), *WRITTEN,
        post("/api/from-chats/create", {}, headers=PANEL, settled=True), dropped("silent"),
    ]},
    "models": {"web": True, "files": ["config/.env", "config/groq_models.json"], "cases": [
        get("/api/providers"), get("/api/providers?persona=zoe"), get("/api/providers?persona=nobody"),
        get("/api/providers/groq/models"), get("/api/providers/groq/models"), get("/api/providers/groq/models?refresh=yes"), get("/api/providers/groq/models?refresh=x"),
        get("/api/providers/openai/models"), get("/api/providers/nothing/models"),
        *[post(f"/api/providers/{p}/key", {"key": k}) for p, k in (
            ("openai", " k-openai "), ("openai", "k-openai"), ("openai", "k two"), ("anthropic", "k-refused"), ("anthropic", "k-anthropic"), ("gemini", "k-gemini"), ("openrouter", "k-second"), ("mistral", "k-limited"),
            ("deepseek", "k-forbidden"), ("xai", "k-blocked"), ("together", "k-together"), ("cerebras", "k-cerebras"), ("cohere", "k-cohere"), ("deepinfra", "k-deepinfra"), ("fireworks", "k-broke"),
            ("elevenlabs", "k-eleven"), ("deepgram", "k-deepgram"), ("minimax", "k-minimax"), ("local", "x"), ("nothing", "x"), ("huggingface", ""), ("venice", None))],
        *[get(f"/api/providers/{p}/models") for p in ("openai", "anthropic", "anthropic", "gemini", "openrouter", "mistral", "deepseek", "xai", "together", "cerebras", "cohere", "deepinfra", "fireworks", "elevenlabs",
                                                      "deepgram", "minimax", "venice")],
        post("/api/providers/elevenlabs/key", {"key": ""}), get("/api/providers/elevenlabs/models"), post("/api/providers/elevenlabs/key", {"key": "refused"}), get("/api/providers/elevenlabs/models"),
        *[post(f"/api/providers/{p}/try", {"model": m}, changes=["ms"]) for p, m in (
            ("groq", "openai/gpt-oss-120b"), ("openai", "missing"), ("openai", "too-big"), ("openai", "wont-load"), ("openai", "thinks"), ("openai", " says-nothing "), ("openai", "not-json"),
            ("anthropic", "claude-made-up-1"), ("mistral", "x"), ("deepseek", "x"), ("xai", "x"), ("fireworks", "x"), ("venice", "x"), ("openai", ""), ("nothing", "x"))],
        post("/api/providers/groq/try", {}),
        # The keys someone took out, and the ones that rest.
        post("/api/providers/openrouter/key", {"key": ""}), post("/api/providers/anthropic/key", {"key": "k-third"}), get("/api/providers"), get("/api/env/keys/openrouter"),
    ]},
    "plan": {"files": ["config/config.yaml", "config/personas/zoe/settings.yaml"], "cases": [
        *[post("/api/models/plan", x) for x in (
            {}, {"replies": "groq"}, {"replies": [{"provider": "nothing", "model": "x"}]}, {"replies": [{"provider": "groq"}]}, {"replies": [{"provider": "", "model": ""}, 5, None]}, {"replies": [{"provider": "deepgram", "model": "x"}]},
            {"replies": [{"provider": "groq", "model": "a"}], "vision": {"provider": "deepseek", "model": "x"}}, {"replies": [{"provider": "groq", "model": "a"}], "tts": [{"provider": "groq", "model": ""}]})],
        post("/api/models/plan", {"replies": [{"provider": " anthropic ", "model": "claude-made-up-1"}, {"provider": "groq", "model": "openai/gpt-oss-120b"}, {"provider": "groq", "model": "openai/gpt-oss-120b", "voice": "x"},
                                              {"provider": "local", "model": "é:8b"}, {"provider": "local", "model": "second"}],
                                  "small": {"provider": "groq", "model": "openai/gpt-oss-20b"}, "vision": [{"provider": "local", "model": "sees"}, {"provider": "gemini", "model": "gemini-3.8-flash"}],
                                  "stt": [], "tts": {"provider": "groq", "model": "canopylabs/orpheus-v1-english", "voice": " troy "}, "web": [{"provider": "groq", "model": "a"}, None, {"provider": "groq", "model": "a"}], "other": 1}),
        get("/api/providers"), get("/api/config?persona=default"),
        post("/api/models/plan", {"replies": [{"provider": "openai", "model": "gpt-5.5"}], "tts": [{"provider": "local", "model": "speaks", "voice": "v"}, {"provider": "openai", "model": "tts-1"}], "vision": None}),
        post("/api/models/plan?persona=zoe", {"replies": [{"provider": "local", "model": "hers"}], "stt": {"provider": "local", "model": "hears"}}), get("/api/providers?persona=zoe"), get("/api/providers"),
        post("/api/models/plan?persona=zoe", {"replies": []}), post("/api/models/plan?persona=nobody", {"replies": []}), get("/api/providers?persona=zoe"),
        post("/api/models/plan", {"replies": []}), get("/api/providers"),
        *[post("/api/config/field", {"key": k, "value": v}) for k, v in (
            ("bot.local", {"enabled": True, "model": " old ", "vision": 1, "tts_voice": "x", "base_url": "localhost:1234/", "context_length": "100"}), ("bot.groq_models", "one, two ,"), ("bot.models", {"stt": {"provider": "openai", "model": 5}}))],
        get("/api/providers"), post("/api/config/field", {"key": "bot.local", "value": None}), post("/api/config/field", {"key": "bot.groq_small_model", "value": ""}), get("/api/providers"),
    ]},
    "own": {"web": True, "files": ["config/config.yaml", "config/.env"], "cases": [
        *[post("/api/providers/own", x) for x in (
            {}, {"name": "x"}, {"name": "x", "jobs": ["chat"]}, *[{"name": "x", "jobs": ["chat"], "base_url": u} for u in ("a b", "ftp://x", "https://", "http://u:p@h", "http://h:port", "http://[::1")],
            {"name": "x", "jobs": ["chat"], "base_url": "https://h", "key_header": "a b"}, {"name": "x", "jobs": ["chat"], "base_url": "https://h", "key_header": "Host"}, {"name": "x", "jobs": ["chat"], "base_url": "https://h", "key": "a b"},
            {"name": "x", "jobs": ["chat"], "base_url": "https://h", "headers": {"a b": "c"}}, {"name": "x", "jobs": ["chat"], "base_url": "https://h", "headers": {"Content-Type": "c"}}, {"name": "x", "jobs": ["chat"], "base_url": "https://h", "headers": {"x": "é"}},
            {"name": "oPENai", "jobs": ["chat"], "base_url": "https://h"}, {"id": "groq", "name": "x"}, {"id": "own-nothing", "name": "x"})],
        # The front page pasted, and found under /v1; its key in a header of its own; none that answers; a page; one that hangs up.
        post("/api/providers/own", {"name": "  My   Server é ", "jobs": ["stt", "chat", "x"], "base_url": "{WEB}/mine.example/v1/chat/completions?x=1", "key": "k-mine", "headers": {"X-Other": "yes", "X-Gone": ""}, "color": "#7c9cff", "models": "typed one, mine-chat\n typed one"}),
        post("/api/providers/own", {"name": "My server", "jobs": ["chat", "vision", "tts"], "base_url": "http://{WEB}/mine.example/", "key": "k-refused", "key_header": "X-Mine"}),
        post("/api/providers/own", {"name": "Page", "jobs": ["chat"], "base_url": "https://page.example", "no_key": True}),
        post("/api/providers/own", {"name": "Quiet", "jobs": ["chat"], "base_url": "https://quiet.example/v1beta", "key_header": "authorization", "key": "k-quiet", "color": "red"}),
        post("/api/providers/own", {"name": "Down", "jobs": ["tts"], "base_url": "http://{WEB}/down.example/v2"}, changes=["error"]),
        post("/api/providers/own", {"name": "quiet", "jobs": ["chat"], "base_url": "https://quiet.example"}),
        get("/api/providers"), *[get(f"/api/providers/{p}/models") for p in ("own-my-server", "own-my-server-x2", "own-page", "own-quiet", "own-down")],
        post("/api/providers/own", {"id": "own-my-server", "name": "Renamed", "jobs": ["chat"], "base_url": "http://{WEB}/mine.example/v1", "key": "k-mine-2", "headers": {"X-Other": "", "X-New": "1"}}),
        post("/api/providers/own", {"id": "own-my-server-x2", "name": "My server", "jobs": ["chat"], "base_url": "http://{WEB}/mine.example", "key": "k-good", "key_header": "X-Mine", "models": ["  a  b ", "", "a b"]}),
        *[get(f"/api/providers/{p}/models") for p in ("own-my-server", "own-my-server-x2")], post("/api/providers/own-my-server-x2/try", {"model": "mine-chat"}, changes=["ms"]),
        post("/api/models/plan", {"replies": [{"provider": "own-my-server", "model": "mine-chat"}], "vision": {"provider": "own-my-server", "model": "x"}}),
        post("/api/models/plan", {"replies": [{"provider": "own-my-server", "model": "mine-chat"}]}),
        delete("/api/providers/own/own-my-server"), delete("/api/providers/own/own-my-server"), delete("/api/providers/own/groq"), get("/api/providers"), get("/api/providers/own-my-server/models"),
        post("/api/providers/own-page/key", {"key": "now it has"}), post("/api/providers/own-page/key", {"key": "k-page"}),
    ]},
    "calls": {"web": True, "has": {"config/.env": "voices"}, "cases": [
        *[get(f"/api/calls/speaker-voices{q}") for q in ("", "?provider=groq", "?provider=deepgram&persona=zoe", "?provider=cartesia", "?provider=fish", "?provider=elevenlabs&persona=nobody", "?provider=minimax", "?provider=local&model=kokoro",
                                                          "?provider=local&model=builtin%3Asupertonic-3", "?provider=together&model=x")],
        *[post("/api/calls/preview", b, heads=["cache-control"]) for b in (
            {}, {"voice": "diana"}, {"engine": "own", "provider": "same", "persona": "zoe"}, {"provider": "deepgram", "model": "aura-2"}, {"provider": "deepgram", "model": "", "voice": "aura-2-luna-en"}, {"provider": "elevenlabs", "model": "eleven_v3", "voice": "e-one"},
            {"provider": "elevenlabs", "model": "eleven_v3"}, {"provider": "elevenlabs", "voice": "gone"}, {"provider": "cartesia", "model": "sonic-3"}, {"provider": "gemini", "voice": "Puck"}, {"provider": "fish"}, {"provider": "openai", "model": "tts-1", "voice": "alloy"},
            {"provider": "openai", "model": "gpt-4o-mini-tts"}, {"provider": "xai", "model": "grok-tts"}, {"provider": "local", "model": "builtin:supertonic-3", "voice": "F1"})],
        post("/api/calls/preview", {"provider": "openai", "model": "mute", "voice": "x"}, changes=["detail"]),
        *[post("/api/calls/speed", b, changes=["ms", "legs.*.ms"]) for b in ({}, {"persona": "zoe", "speak": "fish:s1", "voice": "f-one", "hear": "deepgram:nova-3", "think": "openai:talk-quick"}, {"speaker": "elevenlabs", "voice": "e-one"},
                                                                            {"speak": "elevenlabs:eleven_v3", "voice": "gone"}, {"speak": "local:builtin:supertonic-3"})],
        post("/api/models/plan", {"replies": [{"provider": "mistral", "model": "talk-a"}], "tts": [{"provider": "rime", "model": "coda"}], "stt": [{"provider": "elevenlabs", "model": "scribe_v2"}]}),
        *[post("/api/config/field", {"key": f"bot.calls.{k}", "value": v}) for k, v in (("think", "openai:talk-b"), ("speak", "cartesia:sonic-3"), ("voice", "c-two"))],
        post("/api/calls/speed", {}, changes=["ms", "legs.*.ms"]), post("/api/calls/speed", {"speak": "", "voice": None, "think": ""}, changes=["ms", "legs.*.ms"]), post("/api/calls/preview", {"voice": "lyra"}),
        post("/api/models/plan", {"replies": [{"provider": "mistral", "model": "talk-a"}], "tts": [{"provider": "local", "model": "builtin:supertonic-3"}]}), post("/api/calls/preview", {}), post("/api/calls/speed", {}, changes=["ms", "legs.*.ms"]),
    ]},
    "calls_broken": {"web": True, "has": {"config/.env": "voiceless"}, "set": {"bot.models": {"replies": [{"provider": "mistral", "model": "talk-a"}], "tts": [{"provider": "deepgram", "model": "aura-2"}]}}, "cases": [
        *[get(f"/api/calls/speaker-voices?provider={p}") for p in ("cartesia", "elevenlabs", "fish")],
        *[post("/api/calls/preview", {"provider": p, "model": "x", "voice": "x"}) for p in ("deepgram", "cartesia", "rime")],
        post("/api/calls/preview", {}, changes=["detail"]), post("/api/calls/speed", {}, changes=["ms", "legs.*.ms", "legs.speak.reason", "reason"]),
    ]},
    "used": {"web": True, "files": [], "cases": [
        *[get(f"/api/models/usage{q}") for q in ("", "?days=1", "?days=60", "?days=0", "?days=x")],
        *[post(f"/api/providers/{p}/key", {"key": k}) for p, k in (("openai", "k-openai"), ("anthropic", "k-anthropic"), ("gemini", "k-gemini"), ("mistral", "k-mistral"), ("deepseek", "k-deepseek"), ("xai", "k-refused"), ("together", "k-broke"),
                                                                ("cerebras", "k-cerebras"), ("elevenlabs", "k-eleven"), ("deepgram", "k-deepgram"), ("cohere", "k-cohere"))],
        post("/api/models/plan", {"replies": [{"provider": "openai", "model": "newest"}, {"provider": "openai", "model": "tts-1"}, {"provider": "anthropic", "model": "claude-made-up-1"}, {"provider": "xai", "model": "x"}, {"provider": "together", "model": "x"}]}),
        get("/api/models/left", changes=["at", "providers.*.at"]), get("/api/models/left", changes=["at", "providers.*.at"]), get("/api/models/left?refresh=1", changes=["at", "providers.*.at"]), get("/api/models/usage"),
    ]},
    "keys": {"files": ["config/.env"], "cases": [
        get("/api/env/keys/groq"), get("/api/env/keys/discord"), get("/api/env/keys/snapchat"), get("/api/env/keys/tiktok"),
        get("/api/env/keys/openrouter"), get("/api/env/keys/nothing"),
        post("/api/env/keys/groq", {"value": " gsk_made_up_key_four_0004 "}), post("/api/env/keys/groq", {"value": " "}),
        post("/api/env/keys/discord", {"value": "made-up-token-number-three", "DISCORD_PROXY": "http://127.0.0.1:8"}),
        delete("/api/env/keys/discord/2"), delete("/api/env/keys/discord/9"), delete("/api/env/keys/discord/x"),
        post("/api/env/keys/snapchat/1", {"keep": True, "SNAP_PASSWORD": "another-made-up"}),
        post("/api/env/keys/snapchat/1", {"value": ""}), post("/api/env/keys/snapchat/4", {"value": "x"}),
        delete("/api/env/keys/groq/1"),
        get("/api/env/keys/groq"), get("/api/env/keys/discord"), get("/api/env/keys/snapchat"),
    ]},
    "personas": {"files": ["config/personas.json", "config/instructions.txt", "config/pictures_originals/*", "backups/instructions*", "config/personas/*", "config/personas/*/*", "config/personas/*/pictures/*",
                           *[f"config/personas/{i}/{f}" for i in ("default", "max", "new-persona", "new-persona-2", "unicode-2", "default-2", "zoe-2", "zoe-3") for f in ("persona.yaml", "settings.yaml", "instructions.txt")]], "cases": [
        get("/api/personas", settled=True), *[get(f"/api/personas/{i}", settled=True) for i in ("default", "zoe", "max", "nobody", "Zoe", "..")],
        *[post("/api/personas", x, settled=True) for x in (
            {}, {"name": "  \n ", "color": "#ABCDEF", "color2": "nope"}, {"name": " Üni  cödé №2 ", "color": "#12345", "color2": "#aabbcc"}, {"name": "Default", "color": 5}, {"name": "x" * 60}, {"name": "日本"},
            {"name": "Zoé", "copy_from": "zoe"}, {"name": "zoe", "copy_from": "zoe", "copy_memory": True, "color": "#ff0000"}, {"name": "x", "copy_from": "nobody"}, {"name": "x", "copy_from": "../zoe"}, {"name": "From the start", "copy_from": "default", "copy_memory": 1})],
        get("/api/people/123456789012345008?persona=zoe-2", changes=["fetched_at"]), get("/api/people/123456789012345008?persona=zoe-3", changes=["fetched_at"]),
        *[patch(f"/api/personas/{i}", x, settled=True) for i, x in (
            ("zoe", {}), ("zoe", {"name": " Zo\té "}), ("zoe", {"name": " "}), ("zoe", {"color": "#111111", "color2": "#222222"}), ("zoe", {"color": "#333333"}), ("zoe", {"color2": "#444444"}), ("zoe", {"color": "red"}),
            ("default", {"name": "Me"}), ("default", {"color": "#00ff00"}), ("nobody", {"name": "x"}), ("max", {"name": "y" * 50}))],
        get("/api/personas/zoe/text"), get("/api/personas/nobody/text"),
        *[post(f"/api/personas/{i}/text", x) for i, x in (
            ("zoe", {"text": "# Zoé\r\n\r\n[A note\nover two lines]\nYou are **Zoé**, 22.\r\nmore"}), ("zoe", {"text": 5}), ("zoe", {}), ("nobody", {"text": "x"}), ("max", {"text": ""}), ("default", {"text": "Your name is Mia. " * 9}), ("default", {"text": "You are Mia.\n"}))],
        get("/api/personas/zoe/text"), get("/api/personas/zoe", settled=True), get("/api/personas/default", settled=True),
        *[post(f"/api/personas/{i}/assign", x) for i, x in (
            ("zoe", {"account": "tiktok_1"}), ("zoe", {"account": "discord_1"}), ("default", {"account": "tiktok_1"}), ("default", {"account": "x_1"}), ("max", {"account": "telegram_12"}), ("max", {"account": "discord_01"}), ("max", {}), ("nobody", {"account": "discord_1"}))],
        get("/api/personas/zoe/avatar"), get("/api/personas/nobody/avatar"),
        *[post("/api/personas/zoe/avatar", x, settled=True) for x in ({"picture": "wide.PNG"}, {}, {"picture": "../persona.yaml"}, {"picture": ".x"}, {"picture": "gone.jpg"}, {"picture": "notes.txt"})],
        get("/api/personas/zoe/avatar", body="picture", heads=["cache-control"]), *[c for w in ("side_heic", "clear_tif", "gif") for c in (post("/api/personas/zoe/avatar", ("file", "x", SENT[w]), settled=True), get("/api/personas/zoe/avatar", body="picture"))], post("/api/personas/zoe/avatar", {"picture": "turned.jpg"}, settled=True), get("/api/personas/zoe/avatar", body="picture"),
        post("/api/personas/zoe/avatar", ("file", "x.png", "not a picture")), post("/api/personas/zoe/avatar", ("other", "x.png", "not a picture")), post("/api/personas/zoe/avatar", ("file", "x.png", "")), post("/api/personas/nobody/avatar", ("file", "x.png", "x")),
        post("/api/personas/nobody/avatar", {"picture": "wide.PNG"}), post("/api/personas", {"name": "With a face", "copy_from": "zoe"}, settled=True), get("/api/personas/with-a-face/avatar", body="picture"),
        delete("/api/personas/zoe/avatar"), delete("/api/personas/zoe/avatar"), delete("/api/personas/nobody/avatar"), get("/api/personas/zoe/avatar"),
        *[delete(f"/api/personas/zoe/settings/{k}") for k in ("bot.trigger", "bot.trigger", "bot.reactions", "bot", "nothing")], delete("/api/personas/nobody/settings/bot"), get("/api/personas/zoe", settled=True),
        delete("/api/personas/default"), delete("/api/personas/nobody"), delete("/api/personas/zoe"), delete("/api/personas/zoe"), delete("/api/personas/zoe-2"), get("/api/personas", settled=True), get("/api/people/123456789012345008?persona=zoe", changes=["fetched_at"]),
    ]},
    "tools": {"files": ["config/config.yaml", "config/ai_changes.json", "config/personas/zoe/settings.yaml", "config/personas/zoe/instructions.txt", "config/personas/*"], "cases": [
        post("/api/config/field", {"key": "bot.priority_prefix", "value": "zoé, zo", "persona": "zoe"}), post("/api/config/field", {"key": "bot.refusal.extra_phrases", "value": ["no way"], "persona": "zoe"}), post("/api/config/field", {"key": "bot.ignore_chance", "value": 0.75, "persona": "zoe"}),
        post("/api/apptools/call", {"tool": "list_personas"}), post("/api/apptools/call", {"tool": "list_personas"}, headers={"X-LLMSelfbot": "2"}), get("/api/apptools/changes"), post("/api/apptools/undo", {}), post("/api/apptools/ask", {"text": "x"}), get("/api/apptools/ask/x"),
        tool("nothing"), tool(""), tool("search_settings"), tool("search_settings", {"query": " "}), tool("search_settings", {"query": "zzzz"}), tool("search_settings", {"query": "?!"}), tool("search_settings", {"query": "typing speed", "persona": "nobody"}),
        *[tool("search_settings", {"query": q, **more}) for q, more in (
            ("typing speed", {}), ("Quiet hours", {"persona": "zoe"}), ("how often it reacts", {"limit": "3"}), ("token key password", {"limit": 99}), ("reddit", {}), ("careful mode", {"limit": 2.9}), ("model", {"limit": 0}), ("emoji voice story", {"limit": -5}), ("the", {"limit": "x"}))],
        *[tool("get_setting", {"key": k, **more}) for k, more in (
            ("bot.priority_prefix", {}), ("bot.priority_prefix", {"persona": "Zoé"}), ("bot.refusal.extra_phrases", {"persona": "zoe"}), ("bot.owner_id", {}), ("bot.local.api_key", {}), ("bot.conservative.enabled", {}), ("bot.message_style.mode", {}), ("tiktok.posting.enabled", {}), ("services.webui.port", {}),
            ("mine.table", {}), ("mine.text", {}), ("reddit.enabled", {}), ("nope", {}), ("", {}), ("bot.typing", {}))],
        *[change(k, v) for k, v in (
            ("bot.priority_prefix", "hey, mia"), ("bot.priority_prefix", "hey, mia"), ("bot.priority_prefix", ""), ("bot.priority_prefix", ["a"]), ("bot.priority_prefix", None), ("bot.priority_prefix", "é" * 20001), ("bot.typing.wpm_min", "55"), ("bot.typing.wpm_min", 55.5), ("bot.typing.wpm_min", "fast"), ("bot.typing.wpm_min", -1),
            ("bot.typing.wpm_min", 10 ** 9), ("bot.typing.wpm_min", True), ("bot.ignore_chance", "0.25"), ("bot.ignore_chance", 2), ("bot.web.enabled", "off"), ("bot.web.enabled", "perhaps"), ("bot.message_style.mode", "nothing like it"), ("bot.refusal.extra_phrases", '["02-07"]'),
            ("bot.refusal.extra_phrases", "02-07"), ("bot.refusal.extra_phrases", {"a": 1}), ("bot.refusal.extra_phrases", "[1, 2]"), ("bot.owner_id", "5"), ("bot.local.base_url", "http://x"), ("bot.local.api_key", "x"), ("telegram.enabled", True), ("bot.conservative.enabled", True), ("bot.conservative.enabled", False),
            ("bot.allow_dm", False), ("bot.allow_dm", True), ("tiktok.posting.enabled", True), ("tiktok.posting.per_day", 1), ("telegram.dry_run", False), ("mine.octal", "8"), ("mine.time", 90.5), ("mine.table", {"enabled": False}), ("mine.empty", "x"), ("reddit.enabled", True), ("nope", 1))],
        tool("change_setting", {"key": "bot.priority_prefix"}), tool("change_setting"),
        change("bot.ignore_chance", 0.5, persona="zoe"), change("bot.ignore_chance", 0.25, persona="zoe"), change("bot.prefix", "!", persona="Zoé"), change("bot.prefix", "?", persona="max"), change("bot.prefix", "?", persona="nobody"), change("services.webui.bind", "0.0.0.0", persona="zoe"),
        tool("undo_change", {"id": "nope"}), tool("undo_change"), tool("undo_change", {}), tool("recent_changes", {}), post("/api/apptools/undo", {}, headers=PANEL, settled=True), get("/api/config/schema?persona=zoe"),
        tool("change_setting", {"key": "bot.priority_prefix", "value": "one"}, keep={"one": "result.change_id"}), change("bot.priority_prefix", "two"), tool("undo_change", {"id": "<one>"}), post("/api/apptools/undo", {"id": "<one>"}, headers=PANEL), tool("undo_change"), post("/api/apptools/undo", {"id": "<one>"}, headers=PANEL, settled=True),
        post("/api/apptools/undo", {"id": "<one>"}, headers=PANEL), get("/api/apptools/changes", headers=PANEL, settled=True),
        tool("list_personas"), tool("read_persona", {"id": "zoe"}), tool("read_persona", {"id": "ZOÉ"}), tool("read_persona", {"id": "nobody"}), tool("read_persona"),
        *[tool("write_persona", x, who="  An   app with a very long name that goes on and on and on ") for x in ({"id": "zoe"}, {"id": "zoe", "text": " \n"}, {"id": "zoe", "text": "x" * 60001}, {"id": "nobody", "text": "x"}, {"id": "zoe", "text": "You are Zoé. Key: gsk_made_up_key_one_0001, and short, éé.\r\nTwo two."})],
        tool("write_persona", {"id": "zoe", "text": "You are Zoé. Key: gsk_made_up_key_one_0001, and short, éé.\nTwo two."}), tool("read_persona", {"id": "zoe"}),
        *[tool("edit_persona", {"id": "zoe", "edits": x}) for x in (None, [], "x", [{}], [{"find": "", "replace": "x"}], [{"find": "Zoé", "replace": None}], [{"find": "not there" * 9, "replace": "x"}], [{"find": "wo", "replace": "x"}], [{"find": "Two two.", "replace": "One."}, {"find": "nope", "replace": ""}],
                                                                    [{"find": "Two two.", "replace": "One."}, {"find": "One.", "replace": "Three."}], [{"find": "Three.", "replace": "Three."}])],
        tool("read_persona", {"id": "zoe"}), tool("undo_change", {}, who=" "), tool("undo_change"), tool("undo_change"), tool("read_persona", {"id": "zoe"}),
        tool("create_persona"), tool("create_persona", {"name": " "}), tool("create_persona", {"name": "Nora"}, keep={"nora": "result.change_id"}), post("/api/personas/nora/assign", {"account": "discord_1"}), tool("undo_change", {"id": "<nora>"}),
        post("/api/personas/default/assign", {"account": "discord_1"}), tool("undo_change", {"id": "<nora>"}), tool("undo_change", {"id": "<nora>"}), tool("list_personas"), get("/api/apptools/changes", headers=PANEL, settled=True),
        post("/api/config/field", {"key": "bot.disabled_socials", "value": 1}), get("/api/config"),
    ]},
    "ask": {"web": True, "files": ["config/ai_changes.json", "config/personas/zoe/settings.yaml"], "cases": [
        *[post("/api/apptools/ask", x, headers=PANEL) for x in ({}, {"text": " "}, {"text": "x" * 2001})], get("/api/apptools/ask/nope", headers=PANEL),
        delete("/api/env/keys/groq/1"), delete("/api/env/keys/groq/1"), post("/api/providers/openai/key", {"key": "sk-made-up-0001"}), post("/api/models/plan", {"replies": [{"provider": "openai", "model": "works-well"}]}),
        *asked('do: search_settings {"query": "typing speed"} | change_setting {"key": "bot.typing.wpm_min", "value": "44"} | say Done, it types faster.'),
        *asked("do: say Which one?", history=[{"role": "user", "text": "é" * 3000}, {"role": "assistant", "text": "Yes?"}, {"role": "system", "text": "no"}, {"role": "user", "text": 5}, "x"]),
        *asked("do: say Later.", history=[{"role": "user", "text": f"{i}"} for i in range(12)]),
        *asked('do: change_setting {"key": "bot.prefix", "value": "%"} && get_setting {"key": "bot.prefix"} && change_setting {"key": "bot.owner_id", "value": "1"} && nothing {} && list_personas && recent_changes && list_personas {} | undo_change | say Undone.', persona="zoe"),
        *asked('do: get_setting {"key": "bot.priority_prefix"} && get_setting {not json} && get_setting [5] | raw {"tool": "read_persona", "args": {"id": "max"}} | raw   Just words. '),
        *asked("do: list_personas"), *asked("hello", persona="nobody"), get("/api/apptools/changes", headers=PANEL, settled=True),
        post("/api/models/plan", {"replies": [{"provider": "openai", "model": "works-without"}]}),
        *asked('do: change_setting {"key": "bot.typing.wpm_min", "value": "45"} | say Slower.', persona="zoe", history=[{"role": "assistant", "text": "Hé"}, {"role": "user", "text": "hi"}]),
        post("/api/models/plan", {"replies": [{"provider": "openai", "model": "works-shy"}]}), *asked('do: create_persona {"name": "Ann"} | say Made her.'),
        post("/api/models/plan", {"replies": [{"provider": "openai", "model": "works-thinks"}]}), *asked("do: say I thought about it."),
        post("/api/models/plan", {"replies": [{"provider": "openai", "model": "works-mute"}]}), *asked("do: say nothing"),
    ]},
    # This computer's own models: Ollama's and the others', and Hugging Face (nearby.py).
    "local": {"web": True, "near": {"programs": ["ollama"], "there": ["11434", "1234", "8080", "5000", "1337", "12434"]},
              "files": ["config/config.yaml", "config/personas/zoe/settings.yaml", "cache/hf_pictures/*"], "cases": [
        get("/api/local/detect"), local(), get("/api/providers/local/models"),
        *[post("/api/local/probe", x) for x in ({}, {"base_url": " "}, *({"base_url": b} for b in (
            "localhost:11434", "http://127.0.0.1:1234/", "127.0.0.1:8080", "http://127.0.0.1:5000/v1", "127.0.0.1:1337", "http://127.0.0.1:12434/engines/v1", "127.0.0.1:9", "http://127.0.0.1:8080/nothing")),
            {"base_url": "127.0.0.1:1234", "api_key": " k-studio "}, {"base_url": "127.0.0.1:1234", "api_key": "wrong"})],
        get("/api/local/detect", settled=True), post("/api/local/probe", {"base_url": "127.0.0.1:8080", "api_key": 5}),
        # Trying one, and what is said of one that won't load.
        *[post("/api/providers/local/try", {"model": m}, changes=["ms"]) for m in ("llama3.1:8b", "nope", "", "hf.co/made/Draft-14B-GGUF:latest", "hf.co/made/Huge-27B-Wild-GGUF:Q4_K_M")],
        # Downloads.
        *[post("/api/local/pull", x) for x in ({}, {"model": " "}, {"model": "x", "base_url": "127.0.0.1:1234"}, {"model": "made/Nothing-GGUF"})],
        *[c for m in ("broken", "fine:1b", "hf.co/made/Tiny-4B-it-GGUF:Q8_0", "made/Tiny-4B-it-GGUF", "huggingface.co/made/Draft-14B-GGUF", "made/Mixed-7B-GGUF", "nobody/there") for c in pulled(m)],
        post("/api/local/pull/cancel", {}), post("/api/local/pull", {"model": "slow:1"}), post("/api/local/pull", {"model": "slow:1"}), post("/api/local/pull", {"model": "slow:2"}), post("/api/local/pull", {"model": "after:1"}), post("/api/local/pull", {"model": "slow:2"}),
        post("/api/local/pull/unqueue", {}), post("/api/local/pull/unqueue", {"model": "slow:2"}), post("/api/local/pull/unqueue", {"model": "slow:2"}), post("/api/local/pull/cancel", {}),
        get("/api/local/pull/status", changes=["finished_at", "last.at"], until=lambda v: not v["active"] and v["model"] == "after:1"), get("/api/providers/local/models?refresh=1"),
        # Taken off, and out of the settings that name it.
        post("/api/models/plan", {"replies": [{"provider": "local", "model": "llama3.1:8b"}, {"provider": "groq", "model": "x"}], "vision": {"provider": "local", "model": "llama3.1:8b"}, "small": [{"provider": "local", "model": "gone"}, {"provider": "groq", "model": "y"}]}),
        post("/api/config/field", {"key": "bot.models.replies", "value": [{"provider": "local", "model": "llama3.1:8b"}, {"provider": "local", "model": "after:1"}], "persona": "zoe"}), post("/api/config/field", {"key": "bot.local.vision_model", "value": "llama3.1:8b"}),
        local(),
        *[post("/api/local/delete", x) for x in ({}, {"model": "nope"}, {"model": "voice-of:latest"}, {"model": "llama3.1:8b"}, {"model": "llama3.1:8b"}, {"model": "x", "base_url": "127.0.0.1:1234"})],
        get("/api/providers/local/models"), get("/api/config/schema?persona=zoe"),
        *[post("/api/local/forget", x) for x in ({}, {"models": [" "]}, {"models": ["gone", "after:1", 5]})], get("/api/providers"),
        # Where they are.
        *[post("/api/local/reveal", x) for x in ({}, {"model": "nope"}, {"model": "after:1"})], post("/api/local/open-folder", {}), post("/api/local/open-folder", {"base_url": "127.0.0.1:9"}),
        # Starting what runs, what can't be started, and what isn't here.
        *[post("/api/local/start", x) for x in ({}, {"server": "nope"}, {"server": "vllm"}, {"server": "jan"}, {"server": "lmstudio"})], get("/api/local/start/status", changes=["at"]),
        # Hugging Face.
        *[get(f"/api/local/hf/sizes?{q}") for q in ("", "repo=x", "repo=made/Tiny-4B-it-GGUF", "repo=https://huggingface.co/made/Sees-4B-GGUF&kind=ollama", "repo=made/Huge-27B-Wild-GGUF", "repo=nobody/there", "repo=made/Old-Name", "repo=made/Flaky-4B-GGUF", "repo=made/Nothing-GGUF")],
        *[get(f"/api/local/hf/search?{q}") for q in ("q=%20huge-9b%20", "q=made/Tiny-4B-it-GGUF:Q4_K_M", "q=nothing%20answers", "size=medium", "size=huge&kind=sees", "kind=code&sort=new", "sort=nope&size=nope&kind=nope")],
        get("/api/local/hf/search"), get("/api/local/hf/search?sort=trending"), get("/api/local/hf/search?cursor=abc%3D%3D!"), get("/api/local/hf/search?cursor=abc%3D%3D"),
        get("/api/local/hf/pictures"), get("/api/local/hf/pictures?authors=made,other,busy,away,nobody,.no,", until=lambda v: not v["waiting"]),
        *[get(f"/api/local/hf/picture?author={a}", heads=["cache-control"]) for a in ("made", "busy", "other", "away", "../x", "")],
        # An address that answers nothing.
        on("http://127.0.0.1:9"), local(), post("/api/local/forget", {"models": ["x"]}), post("/api/local/delete", {"model": "x"}), post("/api/local/pull", {"model": "x"}), get("/api/providers/local/models?refresh=1"), post("/api/providers/local/try", {"model": "x"}),
        on("http://127.0.0.1:1234"), local(), post("/api/config/field", {"key": "bot.local.api_key", "value": "k-studio"}), local(), get("/api/local/detect"), post("/api/local/reveal", {"model": "qwen/qwen3-8b"}), post("/api/local/restart", {}),
    ]},
    # llama.cpp, which the app starts, and gives files to.
    "llama": {"web": True, "near": {"programs": ["llama"], "there": []}, "has": {"models/Old-Q4_K_M.gguf": "whole", "models/Lora-r8.gguf": "lora"},
              "files": ["models/*", "models/*/*", "models/sources.json", "config/config.yaml"], "cases": [
        local(), on("http://127.0.0.1:8080"), local(), post("/api/local/restart", {}), local(), post("/api/local/start", {}), get("/api/local/detect"), get("/api/providers/local/models"),
        *[c for m in ("nothing", "made/Nothing-GGUF", "nobody/there", "made/Tiny-4B-it-GGUF:Q2_K", "made/Huge-27B-Wild-GGUF", "made/Gated-7B-GGUF") for c in [post("/api/local/pull", {"model": m})]],
        *pulled("made/Tiny-4B-it-GGUF"), local(**BACK), *pulled("https://huggingface.co/made/Sees-4B-GGUF"), local(**BACK), *pulled("made/Tiny-4B-it-GGUF"), get("/api/local/hf/sizes?repo=made/Tiny-4B-it-GGUF"), get("/api/local/hf/sizes?repo=made/Sees-4B-GGUF"),
        post("/api/providers/local/try", {"model": "Lora-r8"}, changes=["ms"]), post("/api/providers/local/try", {"model": "Tiny-4B-it-Q4_K_M"}, changes=["ms"]),
        *[post("/api/local/reveal", {"model": m}) for m in ("Sees-4B-Q4_K_M", "Old-Q4_K_M", "../Old-Q4_K_M")], post("/api/local/open-folder", {}),
        # Files of one's own.
        *[post(f"/api/local/import?name={n}", FILES[w]) for n, w in (("a.txt", "whole"), ("", "whole"), (".x.gguf", "whole"), ("Old-Q4_K_M.gguf", "whole"), ("words.gguf", "words"), ("a%20lora.gguf", "lora"), ("eyes.gguf", "sees"), ("helper.gguf", "draft"))],
        post("/api/local/import?name=New%20one.gguf", FILES["whole"]), local(**BACK), post("/api/local/import?name=Big-00001-of-00002.gguf", FILES["split"]), post("/api/local/import?name=Big-00002-of-00002.GGUF", FILES["split"]), local(**BACK),
        *[post("/api/local/delete", {"model": m}) for m in ("nope", "a/b", "New one")], local(**BACK), post("/api/local/delete", {"model": "Sees-4B-Q4_K_M"}), local(**BACK), get("/api/local/start/status", changes=["at"]),
    ]},
    # What starts with the app, and a model in use that is not one: looked into, and the real one fetched.
    "repair": {"web": True, "begin": True, "near": {"programs": ["llama"], "there": []}, "has": {"models/Draft-of-Tiny-4B-it-Q8_0.gguf": "draft", "models/sources.json": "came_from"}, "set": {"bot.models": {"replies": [{"provider": "local", "model": "Draft-of-Tiny-4B-it-Q8_0"}]}},
               "files": ["models/*", "models/sources.json", "config/config.yaml"], "cases": [
        local(until=lambda v: v["fix"]["state"] == "fixed" and v["reachable"] and not v["restarting"]), get("/api/providers"),
    ]},
    # One too big for this computer, with something smaller to switch to.
    "too_big": {"web": True, "begin": True, "near": {"programs": ["ollama"], "there": ["11434"]}, "set": {"bot.models": {"replies": [{"provider": "local", "model": "hf.co/made/Huge-27B-Wild-GGUF:Q4_K_M"}]}},
                "files": ["config/config.yaml"], "cases": [
        local(until=lambda v: v["fix"]["state"] == "stuck"), post("/api/local/fix/use-alt", {}), local(until=lambda v: v["fix"]["state"] == "fixed"), post("/api/local/fix/use-alt", {}), post("/api/providers/local/try", {"model": "hf.co/made/Huge-9B-Wild-GGUF:Q4_K_M"}, changes=["ms"]),
    ]},
    # What is stopping the bot from working: nothing it runs on, half of it, or all of it here.
    "health": {"web": True, "near": {"programs": [], "there": []}, "cases": [
        get("/api/health"), get("/api/health"), WELL,
        *[post("/api/config/field", {"key": k, "value": v}) for k, v in (("bot.calls.vc", True), ("bot.groq_models", ["gone-model", "never-was", "new-vl-é", "whisper-large-v3-turbo"]), ("bot.groq_small_model", ""), ("bot.groq_image_model", "openai/gpt-oss-120b"), ("bot.groq_whisper_model", "canopylabs/orpheus-v1-english"), ("bot.groq_tts_model", "whisper-large-v3-turbo"))], WELL,
        # Switched off, it is said of nowhere.
        post("/api/config/field", {"key": "discord.enabled", "value": False}), post("/api/config/field", {"key": "snapchat.enabled", "value": False}), WELL, post("/api/config/field", {"key": "tiktok.enabled", "value": False}), WELL,
    ]},
    "health_nobody": {"web": True, "near": {"programs": [], "there": []}, "has": {"config/.env": "nobody", "config/instructions.txt": "blank", "config/update_ignored.json": "ignored"}, "set": {"bot.calls.vc": True}, "cases": [
        WELL, post("/api/config/field", {"key": "services.telegram.enabled", "value": False}), post("/api/instructions", {"text": " \n"}), WELL, post("/api/models/plan", {"replies": [{"provider": "openai", "model": "a"}, {"provider": "local", "model": "b"}], "small": {"provider": "groq", "model": "x"}, "tts": {"provider": "openai", "model": "y"}}), WELL,
    ]},
    "health_apart": {"web": True, "near": {"programs": ["node", "ffmpeg", "google-chrome-stable"], "there": []}, "has": {"config/.env": "owner", "bin/opus.dll": "nothing"}, "set": {"bot.calls.vc": True}, "cases": [WELL, post("/api/models/plan", {"replies": [{"provider": "groq", "model": "x"}, {"provider": "openai", "model": "talk-minute"}]}), WELL]},
    "health_browser": {"web": True, "near": {"programs": ["node"], "there": []}, "cases": [WELL], "has": {"config/.env": "phones", "snapchat/node_modules/x": "nothing", "snapchat/chrome.txt": "no_chrome", "mindcraft/main.js": "nothing", "mindcraft/node_modules/mineflayer/x": "nothing"}},
    "health_well": {"web": True, "near": {"programs": ["node"], "there": []}, "cases": [WELL], "has": {"config/.env": "phones", "snapchat/node_modules/x": "nothing", "snapchat/chrome.txt": "chrome", "bin/ffmpeg": "nothing",
                    "mindcraft/main.js": "nothing", "mindcraft/node_modules/mineflayer/x": "nothing", "mindcraft/node_modules/socket.io-client/x": "nothing"}},
    "health_torn": {"web": True, "near": {"programs": [], "there": []}, "has": {"config/config.yaml": "torn"}, "cases": [get("/api/health/blocking", changes=["issues.*.detail"])]},
    # The models on this computer: down, in the middle of starting, locked, without what is asked of it, and too big.
    "health_local": {"web": True, "near": {"programs": ["llama"], "there": ["11434", "1234"]}, "cases": [
        post("/api/models/plan", {"replies": [{"provider": "local", "model": "llama3.1:8b"}], "small": {"provider": "local", "model": "gone"}, "vision": {"provider": "local", "model": "gone"}, "tts": {"provider": "local", "model": "voice"}}), WELL,
        post("/api/models/plan", {"replies": [{"provider": "local", "model": "hf.co/made/Huge-27B-Wild-GGUF:Q4_K_M"}, {"provider": "groq", "model": "openai/gpt-oss-120b"}], "small": {"provider": "groq", "model": "openai/gpt-oss-120b"}, "vision": {"provider": "local", "model": "gone"}, "tts": None}), WELL,
        on("http://127.0.0.1:1234"), WELL, on("http://127.0.0.1:8080"), WELL, on("http://127.0.0.1:4891"), WELL, on("http://127.0.0.1:9/v1"), WELL,
        post("/api/models/plan", {"replies": [{"provider": "local", "model": "x"}], "small": {"provider": "local", "model": "x"}, "vision": {"provider": "local", "model": "x"}, "stt": {"provider": "local", "model": "x"}, "tts": {"provider": "local", "model": "x"}}), WELL,
        on("http://127.0.0.1:8080"), WELL,
    ]},
    # Files given to Ollama, which makes its own of them.
    "given": {"web": True, "near": {"programs": ["ollama"], "there": ["11434"]}, "files": ["models/*"], "cases": [
        post("/api/local/import?name=My%20Model_v2.gguf", FILES["whole"]), post("/api/local/import?name=refuse%20me.gguf", FILES["whole"]), post("/api/local/import?name=x.gguf", b""), local(),
    ]},
    **TALK, **SYSTEM, **APPLE, **SOCIALS_PAGES, **PRACTICE, **COMMUNITY, **BOT_PAGE,
}
