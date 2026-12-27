"""Stands in for Call Bot (callbot/src/bridge.rs) in tests/test_callapp.py: the same lines in and out, no sound.

What it is told is kept in <home>/told.jsonl. It hears, asks and rings when a test sends it {"t": "play", ...}.
"""
import json
import sys
from pathlib import Path

args = sys.argv
home = Path(args[args.index("--home") + 1])
settings_file = Path(args[args.index("--settings") + 1])
told = open(home / "told.jsonl", "a", encoding="utf-8")

settings = {"name": "ChatGPT", "aliases": "GPT", "persona": "Be a bored cat.", "model": "opencode/x", "greeting": "Salut",
            "autostart": True, "volume": 49, "calls": {"answer": "known", "max_minutes": 10}}
if settings_file.exists():
    settings.update(json.loads(settings_file.read_text(encoding="utf-8")))
state = {"t": "state", "state": "off", "detail": "", "on_call": None, "screen": {"in_call": False, "minimised": False}}


def say(msg):
    sys.stdout.write(json.dumps(msg, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def tell_settings():
    settings_file.write_text(json.dumps(settings), encoding="utf-8")
    say({"t": "settings", "settings": settings, "voices": []})


sys.stdin.reconfigure(encoding="utf-8")
sys.stdout.reconfigure(encoding="utf-8")
if "--broken" in args:
    say({"t": "error", "of": "start", "text": "Call Bot is already open in its own window. Close that one first."})
    sys.exit(0)
say({"t": "hello", "version": "test", "rules": "RULES: only words.", "commands": [], "voices": []})
say(state)
say({"t": "settings", "settings": settings, "voices": []})

for line in sys.stdin:
    m = json.loads(line)
    told.write(line)
    told.flush()
    t = m["t"]
    if t == "set":
        settings.update(m["settings"])
        tell_settings()
    elif t == "on":
        state["state"] = "loading"
        say(state)
        state["state"] = "on"
        say(state)
    elif t == "off":
        state.update(state="off", on_call=None, screen={"in_call": False, "minimised": False})
        say(state)
    elif t == "pick_up":
        state.update(on_call=m["who"], screen={"in_call": True, "minimised": False})
        say(state)
    elif t == "cmd":
        if m["line"].startswith("play "):       # a test's own: what should happen now
            for out in json.loads(m["line"][5:]):
                if out.get("t") == "state":
                    state.update(out)
                    out = state
                say(out)
        elif m["line"] == "die":
            sys.exit(3)
    elif t == "bring":
        ok = not m["path"].endswith("bad.json")
        there = sorted(p.name for p in Path(m["path"]).parent.iterdir())
        say({"t": "brought", "path": m["path"], "ok": ok, "text": " + ".join(there) if ok else "That isn't one of these"})
    elif t == "export":
        if m["id"] == "gone":
            say({"t": "error", "of": "export", "text": "that one is gone"})
        else:
            say({"t": "file", "name": f"{m['what']}.json", "text": "{}"})
