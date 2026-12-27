"""LLM-Selfbot's side of calls through the Discord app, against the real Call Bot program (callbot/), where it was built.

Windows only, and only with callbot.exe there: GitHub's Windows build makes it first (build-exe.yml, which sets
CALLBOT_REQUIRED so a missing one is a failure and not a skip). No sound device, no Discord and no model is needed: what
is tried is that both sides speak the same words. Real calls are callbot/examples/bridge.rs.
"""
import asyncio
import json
import os
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(ROOT / "tests"))
from fixtures import use_shipped_config  # noqa: E402

BOX = use_shipped_config()
os.environ["LOCALAPPDATA"] = str(BOX / "local")         # not the Call Bot of whoever runs this
from app.voice import discordapp  # noqa: E402

PASS, FAIL = [], []


def check(name, cond, extra=""):
    (PASS if cond else FAIL).append(name)
    print(("  PASS  " if cond else "  FAIL  ") + name + (f"  [{extra}]" if extra and not cond else ""))


def same(a, b):
    """Call Bot keeps numbers in half the length, so 0.35 comes back as 0.3499999940395355."""
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(same(a[k], b[k]) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(map(same, a, b))
    if isinstance(a, float) or isinstance(b, float):
        return a is not None and b is not None and abs(a - b) < 1e-6
    return a == b


async def until(what, seconds=15):
    for _ in range(int(seconds * 20)):
        if what():
            return True
        await asyncio.sleep(0.05)
    return False


async def main():
    app = discordapp.CallApp()
    t = time.monotonic()
    await app.start()
    print(f"  started in {time.monotonic() - t:.2f} s")
    try:
        hello, now = app.view["hello"], app.view["settings"]["settings"]
        check("it says what it can do", len(hello["commands"]) > 15 and len(hello["voices"]) > 10 and hello["rules"])
        check("and what it is made of", len(hello["credits"]) > 10 and all(len(c) == 5 for c in hello["credits"]))
        check("its state comes with the list of what is missing",
              await until(lambda: app.view["state"]) and app.view["state"]["steps"], app.view["state"])
        check("it starts off", app.on == "off")
        got = lambda: app.view["settings"]["settings"]          # noqa: E731
        check("LLM-Selfbot's own model answers, and its own settings decide on calls",
              await until(lambda: got()["model"] == discordapp.MODEL and got()["calls"]["answer"] == "nobody"), now)
        check("its model is in the list", await until(lambda: any(
            m["id"] == discordapp.MODEL for m in (app.view["models"] or {}).get("list") or [])), app.view["models"])

        # Everything the Calls page can set, as it sends it (webui/src/lib/calls).
        mix = {"id": "own-test-1", "name": "Test mix", "about": "", "kind": {"mix": {"a": 1, "b": 3, "share": 0.35}}}
        for part in ({"volume": 20, "speed": 1.25, "chatty": "lots", "whole_call": True}, {"voices": [mix], "voice": mix["id"]},
                     {"tune": {mix["id"]: {"pitch": -2.5, "fx": "phone"}}}, {"words": [["GG", "djee djee"]], "never": "bro"},
                     {"acts": [{"name": "Bored cat", "text": "You're a cat.", "talks": None, "whole_call": False}]},
                     {"look": False, "react": False, "people": False, "discord": "DiscordPTB", "greet": False}):
            app.send({"t": "set", "settings": part})
            check(f"takes {', '.join(part)}", await until(lambda: all(same(got().get(k), v) for k, v in part.items()), 5),
                  json.dumps({k: got().get(k) for k in part}))
        check("a mix is one of its voices then", any(v["id"] == mix["id"] for v in app.view["settings"]["voices"]))

        saved = {}
        for what, which in (("setup", ""), ("act", "Bored cat")):
            saved[what] = await app.export(what, which)
            check(f"a {what} goes in a file", saved[what]["name"].endswith(".json") and json.loads(saved[what]["text"]))
        # A voice's file holds the sound itself, which is in the natural voices' download. There is none here.
        try:
            why = str(await app.export("voice", mix["id"]))
        except RuntimeError as e:
            why = str(e)
        check("a voice that is not downloaded says so", why == "Download the natural voices first", why)
        app.send({"t": "set", "settings": {"acts": []}})
        await until(lambda: not got()["acts"], 5)
        spot = BOX / "act.json"
        spot.write_text(saved["act"]["text"], encoding="utf-8")
        back = await app.bring(spot)
        check("and comes back from it",
              back["ok"] and await until(lambda: any(a["name"] == "Bored cat" for a in got()["acts"]), 5), back)
        spot.write_text("{}", encoding="utf-8")
        back = await app.bring(spot)
        check("a file that is none of these is refused, in words", not back["ok"] and back["text"], back)
    finally:
        proc, gone = app.proc, app.close()
        gone.join(8)
    check("closing its input ends it by itself", proc.returncode == 0, proc.returncode)


if discordapp.why_not():
    print(f"  SKIP  {discordapp.why_not()}")
    sys.exit(1 if os.environ.get("CALLBOT_REQUIRED") else 0)
asyncio.run(main())
print(f"\n{len(PASS)} passed, {len(FAIL)} failed")
sys.exit(1 if FAIL else 0)
