"""Calls through the Discord app (app/voice/discordapp.py), against a stand-in for Call Bot (callapp_fake.py).

It runs only while it is needed; LLM-Selfbot's own models answer, as the persona of the account, with Call Bot's rules
last and no tools; LLM-Selfbot's own call settings decide whether a ring is picked up; who is in the call is matched to
Discord accounts; and afterwards each person's words go in its memory of them, nobody else's. The page's WebSocket takes
only what a page may ask, and only from the panel itself.
"""
import asyncio
import io
import json
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(ROOT / "tests"))
from fixtures import use_shipped_config  # noqa: E402

BOX = use_shipped_config()
import app.web.logbus as logbus  # noqa: E402
logbus.LOGS_DIR = BOX / "logs"
logbus.bus.file_path = BOX / "logs" / "app.jsonl"
(BOX / "logs").mkdir(exist_ok=True)

from app.core import ipc  # noqa: E402
from app.utils import ai, personas  # noqa: E402
from app.utils.db import init_db  # noqa: E402
from app.voice import discordapp, session  # noqa: E402
from app.voice.discordapp import CallApp  # noqa: E402
from app.web.routes import callapp_routes  # noqa: E402

init_db()
PASS, FAIL = [], []


def check(name, cond, extra=""):
    (PASS if cond else FAIL).append(name)
    print(("  PASS  " if cond else "  FAIL  ") + name + (f"  [{extra}]" if extra and not cond else ""))


FAKE = [sys.executable, str(ROOT / "tests" / "callapp_fake.py")]
HOME = BOX / "callbot"
ROOM = {"people": [], "dm": "", "me": "ana_bot"}
asked_ipc, seen = [], []
CALLS = dict(session.DEFAULTS, enabled=True, ring_seconds=[0, 0], through_app=["discord_2"])
discordapp.calls_cfg = lambda cfg=None: dict(CALLS)
discordapp.LEFT_S = 0.1


async def fake_ipc(target, cmd, payload=None, timeout=10.0):
    asked_ipc.append((target, cmd))
    return ROOM


async def fake_reply(prompt, instructions, history=None, max_tokens=None):
    seen.append({"text": prompt, "system": instructions, "first": dict(ai.FIRST.get()), "fast": ai.REALTIME.get()})
    if "slow" in prompt:
        try:
            await asyncio.sleep(30)
        except asyncio.CancelledError:
            seen.append("cancelled")
            raise
    if "broken" in prompt:
        raise RuntimeError("the model is on fire")
    return " Salut Max. "


async def fake_picture(prompt, instructions, image_url):
    seen.append({"text": prompt, "picture": image_url, "first": dict(ai.FIRST.get())})
    return "Nice goal."


ipc.send_and_wait = fake_ipc
ai._initialised = True
ai.generate_response = fake_reply
ai.answer_to_picture = fake_picture


def told(t=None):
    f = HOME / "told.jsonl"
    # Whole lines only: it may be writing the last one now.
    rows = [json.loads(x) for x in f.read_text(encoding="utf-8").split("\n")[:-1]] if f.exists() else []
    return [r for r in rows if t is None or r["t"] == t]


async def until(fn, seconds=8.0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if fn():
            return True
        await asyncio.sleep(0.02)
    return bool(fn())


def play(app, *what):
    app.send({"t": "cmd", "line": "play " + json.dumps(list(what))})


def state(**k):
    return {"t": "state", **k}


IN_CALL = state(state="on", screen={"in_call": True, "minimised": False})
OUT = state(state="on", screen={"in_call": False, "minimised": False}, on_call=None)


async def main():
    print("== where it runs ==")
    app = CallApp()
    if sys.platform != "win32":
        check("anywhere but Windows it says so, and starts nothing", "Windows" in app.problem() and not app.running)
        check("and no account goes through it there", not discordapp.through("discord_2"))
    broken = CallApp(FAKE + ["--broken"])
    try:
        await broken.start()
        why = ""
    except RuntimeError as e:
        why = str(e)
    check("when it can't start, its own reason is what you read", "already open" in why, why)
    check("and nothing is left running", not broken.running)

    print("\n== starting ==")
    app = CallApp(FAKE)
    page = asyncio.Queue()
    app.watch(page)
    check("opening the page's list alone starts nothing", not app.running)
    await app.start()
    check("it starts when asked", app.running and app.on == "off")
    await until(lambda: told("about"))
    first = told("set")[0]["settings"]
    check("with the app's own models, persona and greeting", first["model"] == "app:calls" and first["persona"] == ""
          and first["greeting"] == "")
    check("and it never decides by itself to pick up", first["calls"] == {"answer": "nobody", "max_minutes": 10})
    m = told("models")[0]["list"]
    check("it is told which model answers", len(m) == 1 and m[0]["id"] == "app:calls" and m[0]["name"], str(m))
    persona = (BOX / "config" / "instructions.txt").read_text(encoding="utf-8")
    check("and who it is: the persona of the account", persona.strip()[:200] in told("about")[0]["text"])
    check("for the first account picked for this", app.account == "discord_2")

    print("\n== a call ==")
    ROOM["people"] = [{"id": "111", "name": "Max", "known": True, "avatar": "a.png"},
                      {"id": "222", "name": "Zoé", "known": False}]
    from app.utils.memory import get_memory, set_memory
    set_memory("111", "job", "plays the drums")
    await app.turn_on()
    check("on", await until(lambda: app.on == "on"))
    check("its account's runner is asked who is there", (2, "call_people") in asked_ipc)
    check("people are matched by Discord account", told("people")[-1]["list"] == [["Max", "111"], ["Zoé", "222"]])
    about = told("about")[-1]["text"]
    check("what it remembers of whoever is there comes with who it is", "plays the drums" in about and "Max, Zoé" in about)
    check("with a word about not saying it in front of the others", "Only Max knows this" in about)
    check("it answers to what the account is called on Discord", await until(
        lambda: any(s["settings"].get("aliases") == "ana_bot" or s["settings"].get("name") == "ana_bot"
                    for s in told("set"))))

    app.send({"t": "cmd", "line": "x"})
    play(app, {"t": "ask", "id": 7, "model": "app:calls", "about": "Your name is Ana.", "text": "Max: salut"})
    check("a question is answered by LLM-Selfbot's model", await until(
        lambda: any(a["id"] == 7 and a.get("text") == "Salut Max." for a in told("answer"))))
    q = seen[-1]
    check("who it is first, its rules after, and owning up to being an AI last",
          q["system"].index("Your name is Ana.") < q["system"].index("RULES: only words.") <
          q["system"].index("say yes") and q["system"].rstrip().endswith("everything else here."))
    check("asked as something that can't wait", q["fast"] is True)
    CALLS["think"] = "openai:gpt-5-mini"
    play(app, {"t": "ask", "id": 8, "model": "app:calls", "about": "", "text": "look", "picture": "QUJD"})
    check("a picture goes with the question", await until(lambda: any(a["id"] == 8 for a in told("answer")))
          and seen[-1]["picture"] == "data:image/jpeg;base64,QUJD")
    check("to the model picked for calls, when it can see",
          seen[-1]["first"].get("replies") == {"provider": "openai", "model": "gpt-5-mini"}
          and seen[-1]["first"].get("vision") == {"provider": "openai", "model": "gpt-5-mini"})
    CALLS["think"] = ""
    play(app, {"t": "ask", "id": 9, "model": "app:calls", "about": "", "text": "broken"})
    check("a model that fails says why", await until(
        lambda: any(a["id"] == 9 and "on fire" in a.get("error", "") for a in told("answer"))))
    play(app, {"t": "ask", "id": 10, "model": "app:calls", "about": "", "text": "slow"})
    await until(lambda: seen[-1] != "cancelled" and "slow" in seen[-1].get("text", ""))
    play(app, {"t": "never_mind", "id": 10})
    check("one that isn't wanted any more is dropped", await until(lambda: seen[-1] == "cancelled")
          and not any(a["id"] == 10 for a in told("answer")))

    print("\n== its memory afterwards ==")
    kept, logged = [], []

    async def fake_remember(record, log=None):
        kept.append(record)
    session.remember = fake_remember
    from app.utils import chatlog
    chatlog.put = lambda *a: logged.append(a)
    ROOM["dm"] = "111"
    play(app, IN_CALL, {"t": "event", "id": 1, "kind": "heard", "who": "Max", "account": "111", "text": "I got a new job at the bakery, I start on Monday!"},
         {"t": "event", "id": 2, "kind": "heard", "who": "Zoé", "account": "222", "text": "ok"},
         {"t": "event", "id": 3, "kind": "said", "text": "Congrats!"},
         {"t": "event", "id": 4, "kind": "heard", "who": "Voice 3", "account": "", "text": "who is this talking right here, nobody knows me"})
    await until(lambda: len(app.events) >= 4)
    await asyncio.sleep(0.1)
    play(app, state(state="on", screen={"in_call": False, "minimised": True}))
    await asyncio.sleep(0.4)
    check("Discord minimised is not the end of a call", app._call is not None and not kept)
    play(app, OUT)
    check("the call over, it goes in its memory of who said enough", await until(lambda: kept)
          and [r["uid"] for r in kept] == ["111"], str(kept))
    check("their words and its own, nobody else's",
          [x["text"] for x in kept[0]["transcript"]] == ["I got a new job at the bakery, I start on Monday!", "Congrats!"])
    check("a call of a few seconds isn't written in the chat log", not logged)
    kept.clear()
    CALLS["remember"] = False
    app._call = {**discordapp._new_call(), "at": time.time() - 90, "people": {"111": "Max"},
                 "lines": [("heard", "111", "x" * 60)]}
    app.dm = "111"
    app._finish_call()
    await asyncio.sleep(0.2)
    check("nothing is kept with Remember calls off", not kept and not logged)
    CALLS["remember"] = True
    app._call = {**discordapp._new_call(), "at": time.time() - 90, "people": {"111": "Max"},
                 "lines": [("heard", "111", "x" * 60)]}
    app.dm = "111"
    app._finish_call()
    check("a DM's call is a line in its chat", await until(lambda: logged) and logged[0][:2] == (2, "111")
          and logged[0][5]["kind"] == "call", str(logged))
    await app.turn_off()
    check("off again", await until(lambda: app.on == "off"))

    print("\n== someone rings ==")
    ROOM.update(people=[], dm="")

    def ring(account="discord_2", uid="111", known=True):
        app.heard_from(account, {"t": "ring", "uid": uid, "name": "Max", "known": known})
    check("a ring and who is in the call are only for here, the rest is the Chats tab's too",
          app.heard_from("discord_2", {"t": "call_room", "people": []}) is True
          and app.heard_from("discord_2", {"t": "call", "uid": "9", "call": None}) is False
          and app.heard_from("discord_2", {"t": "typing"}) is False)
    before = len(told("pick_up"))
    ring(known=False)
    await asyncio.sleep(0.3)
    check("a stranger rings out, by the app's own call settings", len(told("pick_up")) == before and app.on == "off")
    day = session.calls_today("discord_2")
    ring()
    check("someone it knows is picked up", await until(lambda: len(told("pick_up")) == before + 1)
          and told("pick_up")[-1] == {"t": "pick_up", "who": "Max", "minutes": 10})
    check("it was turned on for it, without its usual hello", told("on")[-1]["hello"] is False)
    check("and it counts for the day", await until(lambda: session.calls_today("discord_2") == day + 1))
    app.heard_from("discord_2", {"t": "call", "uid": "111", "call": {"state": "together"}})
    await asyncio.sleep(0.2)
    check("the ring ending because it picked up changes nothing", app.on == "on")
    ring(uid="222")
    await asyncio.sleep(0.2)
    check("a second one rings out meanwhile", len(told("pick_up")) == before + 1)
    play(app, OUT)
    check("after the call it goes off again", await until(lambda: app.on == "off"))
    CALLS["ring_seconds"] = [2, 2]
    ring()
    await until(lambda: app.on == "on")
    app.heard_from("discord_2", {"t": "call", "uid": "111", "call": None})
    check("they gave up: nothing is pressed, and it goes off", await until(lambda: app.on == "off")
          and len(told("pick_up")) == before + 1)
    CALLS["ring_seconds"] = [0, 0]

    print("\n== files ==")
    got = await app.export("setup")
    check("a setup comes out as a file", got == {"name": "setup.json", "text": "{}"})
    try:
        await app.export("act", "gone")
        why = ""
    except RuntimeError as e:
        why = str(e)
    check("or why not", why == "that one is gone")

    print("\n== when nothing needs it ==")
    discordapp.IDLE_S = 0.2
    app._mind_idle()
    await asyncio.sleep(0.5)
    check("it stays while the page is open", app.running)
    app.unwatch(page)
    check("and closes after, so it costs nothing", await until(lambda: not app.running))
    app.watch(page)
    await app.start()
    app.send({"t": "cmd", "line": "die"})
    check("if it crashes, the page is told", await until(lambda: "stopped by itself" in app.snapshot()["error"]))
    app.close()

    second = CallApp(FAKE)
    await second.start()
    n = len(told("set"))
    await asyncio.sleep(0.2)
    check("the second time, what you changed stays: only who picks up is set",
          all(set(s["settings"]) == {"calls"} or "name" in s["settings"] for s in told("set")[n - 1:]))
    second.close()


asyncio.run(main())

print("\n== the page's connection ==")
from fastapi import FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402
from starlette.websockets import WebSocketDisconnect  # noqa: E402

discordapp.IDLE_S = 60
live = CallApp(FAKE)
callapp_routes.APP = live
api = FastAPI()
api.include_router(callapp_routes.router)
with TestClient(api) as client:
    s = client.get("/api/callapp").json()
    check("asking whether it can starts nothing", s["running"] is False and s["state"] == "off")
    check("and says which accounts pick up through it", isinstance(s["picked"], list), s)
    try:
        with client.websocket_connect("/api/callapp/ws", headers={"origin": "https://evil.example"}) as ws:
            ws.receive_text()
        refused = False
    except WebSocketDisconnect:
        refused = True
    check("another website can't connect", refused and not live.running)

    with client.websocket_connect("/api/callapp/ws", headers={"origin": "http://testserver"}) as ws:
        def nxt(t, tries=60):
            for _ in range(tries):
                m = json.loads(ws.receive_text())
                if m["t"] == t:
                    return m
        check("the page gets everything at once", nxt("snapshot")["running"] is False)
        got = nxt("snapshot")
        check("and again once it is going", got["running"] and got["settings"]["settings"]["model"] == "app:calls")
        ws.send_text(json.dumps({"t": "set", "settings": {"volume": 20}}))
        for _ in range(10):
            v = nxt("settings")["settings"]["volume"]
            if v == 20:
                break
        check("a setting changed on it is changed", v == 20)
        ws.send_text(json.dumps({"t": "answer", "id": 1, "text": "no"}))
        ws.send_text(json.dumps({"t": "pick_up", "who": "x"}))
        n = (len(told("answer")), len(told("pick_up")))
        ws.send_text(json.dumps({"t": "devices"}))
        for _ in range(100):
            if told("devices"):
                break
            time.sleep(0.02)
        check("a page can't answer for it or pick up on its own", n == (len(told("answer")), len(told("pick_up"))))
        live._told = {}
        n = len(told("models"))
        ws.send_text(json.dumps({"t": "refresh"}))
        for _ in range(100):
            if len(told("models")) > n:
                break
            time.sleep(0.02)
        check("a model picked on the page is told to it", len(told("models")) > n)
        ws.send_text(json.dumps({"t": "look", "on": True, "picture": True}))
        for _ in range(100):
            if told("look") and told("look")[-1]["on"]:
                break
            time.sleep(0.02)
        check("levels and pictures only while it is on screen", told("look")[-1] == {"t": "look", "on": True, "picture": True})

        H = {"x-llmselfbot": "1"}
        r = client.post("/api/callapp/bring", files=[("files", ("a.json", io.BytesIO(b"{}")))])
        check("files only come from the panel", r.status_code == 403)
        r = client.post("/api/callapp/bring", headers=H, files=[
            ("files", ("../../évil voice.onnx", io.BytesIO(b"x"))), ("files", ("évil voice.onnx.json", io.BytesIO(b"{}")))])
        check("a Piper voice's two files arrive side by side, under their own names",
              r.status_code == 200 and r.json()["text"] == "évil voice.onnx + évil voice.onnx.json", r.text)
        r = client.post("/api/callapp/bring", headers=H, files=[("files", ("run.exe", io.BytesIO(b"MZ")))])
        check("nothing but voices and .json", r.status_code == 409 and ".onnx" in r.text)
        r = client.post("/api/callapp/bring", headers=H, files=[("files", ("bad.json", io.BytesIO(b"{}")))])
        check("one it can't use says why", r.status_code == 409 and "isn't one of these" in r.text)
        check("nothing is left behind", not list((HOME / "incoming").iterdir()))
        r = client.post("/api/callapp/export", headers=H, json={"what": "voice", "id": "super#1"})
        check("a voice is saved to share", r.status_code == 200 and r.json()["name"] == "voice.json")
    live.close()

print("\n== accounts ==")
from app.utils import configstore  # noqa: E402
configstore.config_path = lambda: BOX / "config" / "config.yaml"
check("the accounts picked follow an account when one before it is removed",
      "bot.calls.through_app" in personas.ACCOUNT_LISTS
      and personas.renumber_ids(["discord_1", "discord_3"], "discord", 1) == ["discord_2"])
runner = (ROOT / "app/platforms/discord_runner.py").read_text(encoding="utf-8").replace("\r\n", "\n")
sync = runner.split("async def _voice_sync(", 1)[1].split("\nasync def ", 1)[0]
check("the account's own connection stays out of voice then", "if on and _through_app():\n        on = False" in sync)
note = runner.split("def _ring_note(call)", 1)[1].split("\nasync def ", 1)[0]
check("and a ring is handed over instead of texted about",
      note.index("if _through_app():") < note.index('calls.get("reply_ring", True)'))

print("\n== the app closes ==")


async def quitting():
    b = CallApp(FAKE)
    await b.start()
    proc = b.proc
    t = time.monotonic()
    await asyncio.to_thread(b.quit)
    check("it is gone before the app is", proc.returncode is not None and not b.running, time.monotonic() - t)
    b.quit()
    check("and that can be said twice", b.proc is None)
asyncio.run(quitting())
stop = (ROOT / "app/web/supervisor.py").read_text(encoding="utf-8").split("def stop_all(self):", 1)[1].split("\n    def ", 1)[0]
check("every way out goes through it", "APP.quit" in stop and "return" not in stop.split("join(timeout", 1)[0])

print("\n== the page's own thinking (Node) ==")
import shutil  # noqa: E402
import subprocess  # noqa: E402
if not shutil.which("node"):
    print("  SKIP  needs Node")
else:
    proc = subprocess.run(["node", str(ROOT / "tests" / "calls_logic.mjs")], capture_output=True, text=True, timeout=120,
                          encoding="utf-8", errors="replace")
    print(proc.stdout.strip())
    check("calls_logic.mjs passes", proc.returncode == 0, proc.stderr[-600:])

print(f"\n{len(PASS)} passed, {len(FAIL)} failed")
sys.exit(1 if FAIL else 0)
