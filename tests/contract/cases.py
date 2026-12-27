"""The questions contract.py asks, and the made-up data folder they are asked about. Nothing in it is anyone's: every key,
name and message here was invented."""
import re
import os

# Shaped like the real things, and none of them is one.
ENV = """# --- Discord ---
DISCORD_TOKEN_1=made-up-token-number-one
DISCORD_PROXY_1=http://user:pass@127.0.0.1:9
DISCORD_TOKEN_2=made-up-token-number-two

# --- Snapchat ---
SNAP_USERNAME=made.up.one
SNAP_PASSWORD=made-up-password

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
