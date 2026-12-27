"""The questions contract.py asks, and the made-up data folder they are asked about. Nothing in it is anyone's: every key,
name and message here was invented."""
import json
import os
import random
import re
import time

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


GROUPS = {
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
    "looks": {"files": ["config/appearance/font.woff2"], "cases": [
        get("/api/appearance"), get("/api/appearance/font", heads=["cache-control"]), get("/api/appearance/background", heads=["cache-control"]),
        delete("/api/appearance/font"), delete("/api/appearance/other"), get("/api/appearance/font"), get("/api/appearance"),
        delete("/api/appearance/font"),
        post("/api/appearance/font", ("file", "My é.Face.TTF", "not really a font")), get("/api/appearance/font", heads=["cache-control"]),
        post("/api/appearance/font", ("file", "b.woff", "another")), get("/api/appearance"),
        *[post("/api/appearance/font", f) for f in (("file", "b.woff", ""), ("file", "b.exe", "x"), ("file", ".ttf", "x"), ("other", "b.ttf", "x"))],
        post("/api/appearance/font", {"file": 1}), get("/api/appearance"),
    ]},
    "people": {"files": [], "cases": [
        get("/api/people/settings"), *[get(f"/api/people/{who}", changes=["fetched_at"]) for who in (
            "123456789012345008", "123456789012345008?persona=zoe", "123456789012345008?persona=max", "123456789012345008?persona=gone", "123456789012345003", "99999999999999999999999", "42",
            "tt_two-x", "tt_two-x?persona=zoe", "tt_three", "tt_nobody-here", "made-up-5", "made-up-1", "nobody", "a%20b+c", "ig_a-b", "igg_1", "x_a", "xg_123", "rd_a-b", "rdg_1", "wa_33612345678", "wag_1", "mc_steve_99",
            "mcs_play", "tg_1", "tgg_5", "im_p33612345678", "im_12345", "im_made_2e_up_40_example_2e_com", "im_h0123456789abcdef01234567", "img_5")],
        delete("/api/people/cache"), delete("/api/people/cache"), get("/api/people/settings"), get("/api/people/123456789012345008"),
        post("/api/config/field", {"key": "bot.profile_cache.enabled", "value": False}), get("/api/people/settings"), get("/api/people/123456789012345008"),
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
}
