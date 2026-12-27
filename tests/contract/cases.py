"""The questions contract.py asks, and the made-up data folder they are asked about. Nothing in it is anyone's: every key,
name and message here was invented."""
import json
import os
import random
import re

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
    look = DATA_DIR / "config" / "appearance"
    look.mkdir(parents=True)
    (look / "font.woff2").write_bytes(b"wOF2 not a real one")
    (look / "background.webp").write_bytes(b"RIFF not a real one either")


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
    for folder, account, who in (("snap_people", 1, "made-up-5"), ("tiktok_people", 2, "tt_three"), ("tiktok_people", 1, "tt_two-x")):
        d = data / "cache" / folder
        d.mkdir(parents=True, exist_ok=True)
        (d / f"{account}_{who}.webp").write_bytes(b"x")
        os.utime(d / f"{account}_{who}.webp", (1799990000, 1799990000))
        (d / f"contacts_{account}.json").write_text(json.dumps({who: {"name": "é", "file": f"{account}_{who}.webp"}, "made-up-4": {"file": "../x.webp"}}))


def get(path, **k):
    return {"path": path, **k}


def post(path, send, **k):
    return {"method": "POST", "path": path, "send": send, **k}


def delete(path, **k):
    return {"method": "DELETE", "path": path, **k}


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
    "looks": {"files": ["config/appearance/font.woff2"], "cases": [
        get("/api/appearance"), get("/api/appearance/font", heads=["cache-control"]), get("/api/appearance/background", heads=["cache-control"]),
        delete("/api/appearance/font"), delete("/api/appearance/other"), get("/api/appearance/font"), get("/api/appearance"),
        delete("/api/appearance/font"),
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
