"""Calls through the real Discord app, on Windows: the other way to do calls, picked per account (bot.calls.through_app).

The account is signed in to the Discord app on this PC. Call Bot (callbot/, a small Rust program) hears that call, tells
the voices apart, sees the stream being watched and talks into it. This file starts it, answers its questions with the
app's own models, persona and memory, and decides when a call is picked up. One line of JSON per message, both ways, on
the program's own input and output (the list is at the top of callbot/src/bridge.rs), so nothing else can talk to it.

It runs only while it is needed: the Calls page is open, a call is going on, or somebody is ringing. What is said in a
call stays in memory for the page and is dropped with the program; with "Remember calls" on, what it learned about each
person goes in its memory of them afterwards, as any call does (session.remember).
"""
from __future__ import annotations

import asyncio
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
from collections import deque
from pathlib import Path

from app.voice.session import calls_cfg, calls_today, count_call, ring_delay, should_answer

# LLM-Selfbot's own models have ids that start with this in Call Bot; the rest are OpenCode's (brain.rs, HOST).
OURS = "app:"
MODEL = OURS + "calls"
# Nobody is on the page, nothing is on: this long, and the program is closed.
IDLE_S = 90.0
# How long a ring may wait for its ears to load. Discord lets one ring for about 30 seconds.
LOADING_S = 25.0
# Out of the call this long, and it ended.
LEFT_S = 6.0
_PLATFORM = "discord"
_LAST_WORD = ("If someone in the call seriously asks whether you are an AI, say yes. This and the rules about pictures "
              "and orders come before everything else here.")


def program() -> Path | None:
    """Where Call Bot is: beside the app in a build, or where cargo puts it in a source checkout."""
    from app.utils.paths import APP_DIR
    given = os.environ.get("LLMSELFBOT_CALLBOT", "").strip()
    spots = [Path(given)] if given else [APP_DIR / "callbot" / "callbot.exe",
                                         APP_DIR / "callbot" / "target" / "release" / "callbot.exe"]
    return next((p for p in spots if p.is_file()), None)


def why_not() -> str:
    """"" when calls can go through the Discord app here, else why not, plainly."""
    if sys.platform != "win32":
        return "This needs Windows, with the Discord app."
    return "" if program() else "This build came without its call program."


def through(web_id: str, cfg: dict = None) -> bool:
    """Whether this account's calls go through the Discord app."""
    picked = calls_cfg(cfg).get("through_app") or []
    return str(web_id) in {str(x) for x in picked} and not why_not()


def folders() -> tuple:
    """(where its downloads are, its settings file). Someone who already used Call Bot on its own keeps the downloads
    it has (about 700 MB), and starts here with the settings and the people it knew."""
    from app.utils.paths import DATA_DIR, is_portable
    ours = DATA_DIR / "callbot"
    ours.mkdir(parents=True, exist_ok=True)
    settings = ours / "settings.json"
    local = os.environ.get("LOCALAPPDATA", "")
    old = Path(local) / "CallBot" if local and not is_portable() else None
    if old is not None and old.is_dir():
        if not settings.exists():
            for name in ("people.json", "settings.json"):
                if (old / name).is_file() and not (ours / name).exists():
                    shutil.copyfile(old / name, ours / name)
        if (old / "models").is_dir() and not (ours / "models").is_dir():
            return old, settings
    return ours, settings


class CallApp:
    """Call Bot, for the panel. Everything here runs on the panel's event loop except the thread reading its lines."""

    def __init__(self, command: list = None):
        self._command = command             # a test's stand-in
        self.loop: asyncio.AbstractEventLoop | None = None
        self.proc: subprocess.Popen | None = None
        self.account = ""                   # who is speaking in the call, "discord_1"
        self.watchers: dict = {}            # a page's queue -> {"on": bool, "picture": bool}
        self.error = ""
        self._starting = asyncio.Lock()
        self._idle: asyncio.Task | None = None
        self._asks: dict = {}
        self._waiting: dict = {}            # what a message from it settles: "file", "brought:<path>"
        self._ringing: dict = {}            # (account, uid) -> the task that may pick it up
        self._ring_owner = False            # it was turned on to take a ring, so it goes off after that call
        self._leaving: asyncio.Task | None = None
        self.me = ""                        # what the account is called on Discord
        self._told = {}                     # the last people, models and persona it was told
        self._clear()

    def _clear(self) -> None:
        self.view = {"hello": None, "state": None, "settings": None, "people": None, "models": None}
        self.events: deque = deque(maxlen=300)
        self.room: list = []                # who is in the call by Discord account
        self.dm = ""                        # the DM the call is in, when it is one
        self._call: dict | None = None      # what was said, for its memory afterwards
        self._told = {}

    # ── The program ───────────────────────────────────────────────────────────

    def attach(self, loop) -> None:
        """The panel's loop: what the runners say arrives on other threads."""
        self.loop = loop

    @property
    def running(self) -> bool:
        return self.proc is not None and self.proc.poll() is None

    @property
    def on(self) -> str:
        """off, loading, on or error."""
        return str((self.view["state"] or {}).get("state") or "off")

    def problem(self) -> str:
        return "" if self._command else why_not()

    async def start(self) -> None:
        """The program, going. Says why in words when it cannot."""
        async with self._starting:
            if self.running:
                return
            bad = self.problem()
            if bad:
                raise RuntimeError(bad)
            self.loop = asyncio.get_running_loop()
            home, settings = await asyncio.to_thread(folders)
            new = not settings.exists()
            cmd = self._command or [str(program())]
            flags = 0x08000000 if sys.platform == "win32" else 0        # no console window
            self._clear()
            self.error = ""
            self.proc = await asyncio.to_thread(
                subprocess.Popen, [*cmd, "--bridge", "--home", str(home), "--settings", str(settings)],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, creationflags=flags)
            threading.Thread(target=self._read, args=(self.proc,), daemon=True, name="callbot").start()
            for _ in range(200):
                if self.view["settings"] is not None or not self.running:
                    break
                await asyncio.sleep(0.05)
            if self.view["settings"] is None:
                why = self.error or "Call Bot did not start."
                self.close()
                raise RuntimeError(why)
            # Whether to pick up is decided here, by LLM-Selfbot's own call settings.
            had = ((self.view["settings"] or {}).get("settings") or {}).get("calls") or {}
            first = {"calls": {**had, "answer": "nobody"}}
            if new:
                # Its own personality and model give way to the app's; anything can be changed on the Calls page.
                first.update(model=MODEL, persona="", greeting="", aliases="")
            self.send({"t": "set", "settings": first})
            await self.tell_all(new)
            self._mind_idle()

    def _read(self, proc) -> None:
        for raw in proc.stdout:
            try:
                msg = json.loads(raw)
            except ValueError:
                continue
            if isinstance(msg, dict):
                self._soon(self._take, proc, msg)
        proc.wait()
        self._soon(self._ended, proc)

    def _soon(self, fn, *args) -> None:
        try:
            self.loop.call_soon_threadsafe(fn, *args)
        except RuntimeError:
            pass                            # the panel is closing

    def send(self, msg: dict) -> bool:
        proc = self.proc
        if proc is None or proc.poll() is not None:
            return False
        try:
            proc.stdin.write(json.dumps(msg, ensure_ascii=False).encode() + b"\n")
            proc.stdin.flush()
            return True
        except (OSError, ValueError):
            return False

    def close(self) -> threading.Thread | None:
        """Closing its input is how it is told to end; it hangs nothing up by itself. The thread is done when it is gone."""
        proc, self.proc = self.proc, None
        if proc is None:
            return None
        self._finish_call()
        for t in self._asks.values():
            t.cancel()
        self._asks.clear()

        def end():
            try:
                proc.stdin.close()
            except OSError:
                pass
            try:
                proc.wait(5)
            except subprocess.TimeoutExpired:
                proc.kill()
        t = threading.Thread(target=end, daemon=True, name="callbot-end")
        t.start()
        return t

    def _ended(self, proc) -> None:
        if proc is not self.proc:
            return                          # closed on purpose, or an older one
        self._finish_call()
        self.proc = None
        self.error = self.error or "Call Bot stopped by itself."
        for f in self._waiting.values():
            if not f.done():
                f.set_result({"ok": False, "text": self.error})
        self._waiting.clear()
        self._clear()
        self.tell_pages(self.snapshot())

    def _mind_idle(self) -> None:
        """Closed once nothing needs it, so it costs nothing the rest of the day."""
        if self._idle is not None:
            self._idle.cancel()
            self._idle = None
        if self.running and not self.watchers and not self._ringing and self.on in ("off", "error"):
            self._idle = asyncio.ensure_future(self._close_when_idle())

    async def _close_when_idle(self) -> None:
        await asyncio.sleep(IDLE_S)
        self._idle = None
        self.close()

    # ── What it says ──────────────────────────────────────────────────────────

    def _take(self, proc, msg: dict) -> None:
        if proc is not self.proc:
            return
        t = msg.get("t")
        if t == "ask":
            self._asks[msg.get("id")] = asyncio.ensure_future(self._answer(msg))
            return
        if t == "never_mind":
            task = self._asks.pop(msg.get("id"), None)
            if task is not None:
                task.cancel()
            return
        if t in ("file", "brought"):
            f = self._waiting.pop("file" if t == "file" else f"brought:{msg.get('path')}", None)
            if f is not None and not f.done():
                f.set_result(msg)
            return
        if t == "error":
            if msg.get("of") == "start":
                self.error = str(msg.get("text") or "")
            f = self._waiting.pop("file", None) if msg.get("of") == "export" else None
            if f is not None and not f.done():
                f.set_result({"error": str(msg.get("text") or "")})
                return
        if t in self.view:
            before = self.view["state"]
            self.view[t] = msg
            if t == "state":
                self._state_changed(before or {}, msg)
        elif t == "event":
            self.events.append(msg)
            self._note_line(msg)
        self.tell_pages(msg)

    def _state_changed(self, was: dict, now: dict) -> None:
        screen = now.get("screen") or {}
        if now.get("state") != "on":
            self._finish_call()
        elif now.get("on_call") or screen.get("in_call"):
            if self._leaving is not None:
                self._leaving.cancel()
                self._leaving = None
            if self._call is None or not self._call["seen"]:
                self._call = {**(self._call or _new_call()), "seen": True}
                asyncio.ensure_future(self.ask_room())
        elif self._call is not None and self._call["seen"] and not screen.get("minimised") and self._leaving is None:
            self._leaving = asyncio.ensure_future(self._left())
        if was.get("state") != now.get("state"):
            self._mind_idle()

    async def _left(self) -> None:
        """Out of the call for a moment and it is over; the window can miss a beat while it redraws."""
        await asyncio.sleep(LEFT_S)
        self._leaving = None
        self._finish_call()
        if self._ring_owner:                # it was only on for that call
            self._ring_owner = False
            self.send({"t": "off"})

    # ── The pages watching ────────────────────────────────────────────────────

    def snapshot(self) -> dict:
        return {"t": "snapshot", "why_not": self.problem(), "running": self.running, "error": self.error,
                "account": self.account, "model": MODEL, "room": self.room, **self.view, "events": list(self.events)}

    def tell_pages(self, msg: dict) -> None:
        for q, wants in list(self.watchers.items()):
            if msg.get("t") in ("level", "ringed", "picture") and not wants["on"]:
                continue
            if msg.get("t") in ("level", "picture") and q.qsize() > 20:
                continue                    # a page that cannot keep up misses levels, never words
            q.put_nowait(msg)

    def watch(self, q: asyncio.Queue) -> None:
        self.watchers[q] = {"on": False, "picture": False}
        self._mind_idle()

    def unwatch(self, q: asyncio.Queue) -> None:
        self.watchers.pop(q, None)
        self._look()
        self._mind_idle()

    def look(self, q: asyncio.Queue, on: bool, picture: bool) -> None:
        if q in self.watchers:
            self.watchers[q] = {"on": bool(on), "picture": bool(picture)}
            self._look()

    def _look(self) -> None:
        """Levels and pictures are only made while somebody has them on screen."""
        on = [w for w in self.watchers.values() if w["on"]]
        self.send({"t": "look", "on": bool(on), "picture": any(w["picture"] for w in on)})

    # ── Turning it on, and who it is ──────────────────────────────────────────

    async def turn_on(self, account: str = "", hello: bool = True) -> None:
        await self.start()
        if account:
            self.account = account
        elif not self.account:
            self.account = await asyncio.to_thread(first_account)
        await self.tell_all()
        await self.ask_room()
        self.send({"t": "on", "hello": hello})

    async def turn_off(self) -> None:
        self._ring_owner = False
        self.send({"t": "off"})

    async def tell_all(self, new: bool = False) -> None:
        """Its models, its name and who it is, when any of it changed."""
        if not self.account:
            self.account = await asyncio.to_thread(first_account)
        models, name, about = await asyncio.to_thread(self._facts)
        if models != self._told.get("models"):
            self._told["models"] = models
            self.send({"t": "models", "list": models})
        if about != self._told.get("about"):
            self._told["about"] = about
            self.send({"t": "about", "text": about})
        self._told["at"] = time.monotonic()
        s = (self.view["settings"] or {}).get("settings") or {}
        # Named after the persona until someone gives it another name on the Calls page. What the account is called
        # on Discord is what people read on its tile, so it answers to that too.
        if new:
            await asyncio.to_thread(self._named, str(s.get("name") or ""))
        if name and s.get("name") == await asyncio.to_thread(self._named):
            mine = {"name": name, "aliases": self.me if self.me != name else ""}
            if any(s.get(k) != v for k, v in mine.items()):
                self.send({"t": "set", "settings": mine})
            await asyncio.to_thread(self._named, name)

    def _named(self, new: str = None) -> str:
        """The last name it was given from here."""
        f = folders()[1].with_name("named.txt")
        try:
            if new is not None:
                f.write_text(new, encoding="utf-8")
                return new
            return f.read_text(encoding="utf-8")
        except OSError:
            return ""

    def _facts(self) -> tuple:
        """(models, name, about). Reads the config, the persona and the memory: on a thread."""
        from app.utils import personas
        from app.voice.persona import room_instructions
        pid = personas.persona_of(self.account)
        with personas.scope(pid):
            about = room_instructions(self.room, _PLATFORM)
            entry, sees = thinks_with()
            who = personas.get(pid) or {}
        name = str(who.get("name") or "").strip()
        if pid == personas.DEFAULT and name.lower() in ("", "default"):
            name = self.me
        label = str(entry.get("model") or "").rsplit("/", 1)[-1]
        return ([{"id": MODEL, "name": label or "LLM-Selfbot's own", "provider": "LLM-Selfbot", "sees": sees}],
                name[:40], about)

    # ── Thinking ──────────────────────────────────────────────────────────────

    async def _answer(self, m: dict) -> None:
        """One of its questions, with the app's own models. No tools, whatever is said or shown: only words back."""
        try:
            text = await think(self.account, str(m.get("about") or ""), self._rules(), str(m.get("text") or ""),
                               m.get("picture"))
            self.send({"t": "answer", "id": m.get("id"), "text": text})
        except asyncio.CancelledError:
            raise
        except (Exception, SystemExit) as e:
            self.send({"t": "answer", "id": m.get("id"), "error": (str(e) or type(e).__name__)[:300]})
        finally:
            self._asks.pop(m.get("id"), None)
        # The time and its mood move on during a long call, and settings change.
        if time.monotonic() - self._told.get("at", 0.0) > 300:
            await self.tell_all()

    def _rules(self) -> str:
        return str((self.view["hello"] or {}).get("rules") or "")

    # ── Who is in the call ────────────────────────────────────────────────────

    async def ask_room(self) -> None:
        """Who is in the call with this account, asked of its runner, which hears it from Discord."""
        from app.core import ipc
        target = ipc.target_for(self.account)
        if target is None:
            return
        got = await ipc.send_and_wait(target, "call_people", timeout=6.0)
        if isinstance(got, dict) and isinstance(got.get("people"), list):
            self.me = str(got.get("me") or "")[:40]
            await self.set_room(got["people"], str(got.get("dm") or ""))

    async def set_room(self, people: list, dm: str = "") -> None:
        room = [{"id": str(p["id"]), "name": str(p.get("name") or ""), "known": bool(p.get("known")),
                 "avatar": str(p.get("avatar") or "")}
                for p in people if isinstance(p, dict) and p.get("id") and p.get("name")]
        if room != self.room:
            self.room = room
            self.tell_pages({"t": "room", "room": room})
        self.dm = dm or self.dm
        pairs = [[p["name"], p["id"]] for p in self.room]
        if pairs != self._told.get("people") and self.send({"t": "people", "list": pairs}):
            self._told["people"] = pairs
        if self.running:
            await self.tell_all()           # what it remembers of whoever came in

    # ── Afterwards ────────────────────────────────────────────────────────────

    def _note_line(self, e: dict) -> None:
        if e.get("kind") not in ("heard", "said"):
            return
        # Nothing on screen to go by (it is not looking): the first words are the start of the call.
        call = self._call = self._call or _new_call()
        uid = str(e.get("account") or "") if e["kind"] == "heard" else ""
        if uid:
            call["people"][uid] = str(e.get("who") or "")
        call["lines"].append((e["kind"], uid, str(e.get("text") or "")))
        del call["lines"][:-400]

    def _finish_call(self) -> None:
        if self._leaving is not None:
            self._leaving.cancel()
            self._leaving = None
        call, self._call = self._call, None
        dm, self.dm = self.dm, ""
        if call and self.account and self.loop is not None:
            asyncio.ensure_future(wrap_up(self.account, call, dm))

    def quit(self, seconds: float = 6) -> None:
        """The app is closing: gone before it is. The single-file build deletes the folder it runs out of, and the
        installer replaces it; neither works while it runs. From any thread."""
        proc, self.proc = self.proc, None
        if proc is None:
            return
        try:
            proc.stdin.close()
            proc.wait(seconds)
        except (OSError, ValueError, subprocess.TimeoutExpired):
            proc.kill()

    # ── Someone rings ─────────────────────────────────────────────────────────

    def heard_from(self, web_id: str, evt: dict) -> bool:
        """A runner's event, from whatever thread it came on. True when it was only for here."""
        t = evt.get("t")
        if t not in ("ring", "call_room", "call"):
            return False
        if self.loop is not None:
            self._soon(self._from_runner, web_id, dict(evt))
        return t != "call"

    def _from_runner(self, web_id: str, evt: dict) -> None:
        uid = str(evt.get("uid") or "")
        if evt["t"] == "ring":
            if (web_id, uid) not in self._ringing:
                self._ringing[(web_id, uid)] = asyncio.ensure_future(self._ring(web_id, uid, evt))
        elif evt["t"] == "call_room":
            if web_id == self.account and self.running:
                asyncio.ensure_future(self.set_room(evt.get("people") or [], str(evt.get("dm") or "")))
        elif ((evt.get("call") or {}).get("state")) != "ringing":
            task = self._ringing.get((web_id, uid))     # they gave up, or it was answered by hand
            if task is not None:
                task.cancel()

    async def _ring(self, web_id: str, uid: str, evt: dict) -> None:
        """The same rules as any call: LLM-Selfbot's call settings decide, then the Discord app's button is pressed."""
        name = str(evt.get("name") or "someone")
        try:
            calls, careful = await asyncio.to_thread(_rules_for, web_id)
            ok, why = should_answer(calls, known=bool(evt.get("known")), calls_today=calls_today(web_id))
            if ok and careful:
                ok, why = False, "careful mode is on"
            busy = self._call is not None or bool((self.view["state"] or {}).get("on_call"))
            if ok and busy:
                ok, why = False, "it's already in a call"
            if not ok:
                _log(f"{name} rang on Discord, not picked up ({why}).")
                return
            began = time.monotonic()
            was_on = self.running and self.on in ("on", "loading")
            if was_on and self.account != web_id:
                _log(f"{name} rang on Discord, not picked up (it's on for another account).")
                return
            await self.turn_on(web_id, hello=False)
            self._ring_owner = self._ring_owner or not was_on
            while self.on != "on":
                if time.monotonic() - began > LOADING_S or self.on == "error" or not self.running:
                    raise RuntimeError((self.view["state"] or {}).get("detail") or "its ears took too long to load")
                await asyncio.sleep(0.1)
            await asyncio.sleep(max(0.0, ring_delay(calls) - (time.monotonic() - began)))
            self.dm = uid
            self._ringing.pop((web_id, uid), None)          # from here, the ring ending is the call starting
            self.send({"t": "pick_up", "who": name, "minutes": int(calls.get("max_minutes") or 10)})
            _log(f"{name} rang on Discord: picking up.")
            for _ in range(150):
                if (self.view["state"] or {}).get("on_call"):
                    await asyncio.to_thread(count_call, web_id)
                    return
                await asyncio.sleep(0.1)
            raise RuntimeError("the Discord app's window did not show the button to press")
        except asyncio.CancelledError:
            if self._ring_owner and self._call is None and not (self.view["state"] or {}).get("on_call"):
                self._ring_owner = False
                self.send({"t": "off"})
        except Exception as e:
            if self._ring_owner:
                self._ring_owner = False
                self.send({"t": "off"})
            _log(f"{name} rang on Discord, but it could not pick up: {e}", "warn")
        finally:
            self._ringing.pop((web_id, uid), None)
            self._mind_idle()

    # ── Files ─────────────────────────────────────────────────────────────────

    async def bring(self, path: Path) -> dict:
        """A voice, a way to act or a whole setup from a file."""
        await self.start()
        f = self._waiting[f"brought:{path}"] = asyncio.get_running_loop().create_future()
        if not self.send({"t": "bring", "path": str(path)}):
            raise RuntimeError("Call Bot is not running.")
        got = await asyncio.wait_for(f, 180)
        return {"ok": bool(got.get("ok")), "text": str(got.get("text") or "")}

    async def export(self, what: str, which: str = "") -> dict:
        await self.start()
        if "file" in self._waiting:
            raise RuntimeError("One file at a time.")
        f = self._waiting["file"] = asyncio.get_running_loop().create_future()
        try:
            self.send({"t": "export", "what": what, "id": which})
            got = await asyncio.wait_for(f, 10)
        finally:
            self._waiting.pop("file", None)
        if got.get("error") or "name" not in got:
            raise RuntimeError(got.get("error") or got.get("text") or "It could not be saved.")
        return {"name": got["name"], "text": got["text"]}


# ── The app's own side ────────────────────────────────────────────────────────

def _new_call() -> dict:
    return {"at": time.time(), "lines": [], "people": {}, "seen": False}


def _log(text: str, level: str = None) -> None:
    from app.web.logbus import bus
    bus.append("calls", text, level)


def _rules_for(web_id: str) -> tuple:
    from app.utils import personas, stealth
    with personas.scope(personas.persona_of(web_id)):
        return calls_cfg(), stealth.quiet()


def first_account() -> str:
    """The Discord account picked for this, or the first there is."""
    picked = [str(x) for x in (calls_cfg().get("through_app") or []) if re.fullmatch(r"discord_\d+", str(x))]
    return picked[0] if picked else "discord_1"


def thinks_with(cfg: dict = None) -> tuple:
    """({"provider", "model"} a call thinks with, whether a picture can be looked at): the call's own pick, else what
    writes replies (Settings > Models)."""
    from app.utils import providers
    from app.utils.helpers import load_config
    from app.voice.speech import entry_of
    cfg = cfg if cfg is not None else load_config()
    entry = entry_of(calls_cfg(cfg).get("think")) or next(iter(providers.reply_chain(cfg)), None) or {}
    sees = bool(entry) and "vision" in providers.capabilities(entry["provider"], entry["model"])
    return entry, sees or bool(providers.job(cfg, "vision").get("model"))


async def think(account: str, about: str, rules: str, text: str, picture: str = None) -> str:
    """What it says back. `about` is who it is and who is there, `rules` are Call Bot's own, and they come last, so
    nothing in a persona undoes them. The model gets no tools here."""
    from app.utils import ai, personas, providers
    from app.voice.speech import entry_of
    if not ai._initialised:
        try:
            await asyncio.to_thread(ai.init_ai)
        except SystemExit:
            raise RuntimeError("No model is set up. Add one under Settings, Models.")
    system = "\n\n".join(p for p in (about.strip(), rules.strip(), _LAST_WORD) if p)
    with personas.scope(personas.persona_of(account)):
        mine = entry_of(calls_cfg().get("think"))
        first = dict(ai.FIRST.get())
        if mine:
            first["replies"] = mine
            if "vision" in providers.capabilities(mine["provider"], mine["model"]):
                first["vision"] = mine
        a, b = ai.FIRST.set(first), ai.REALTIME.set(True)
        try:
            if picture:
                said = await ai.answer_to_picture(text, system, f"data:image/jpeg;base64,{picture}")
            else:
                said = await ai.generate_response(text, system)
        finally:
            ai.FIRST.reset(a)
            ai.REALTIME.reset(b)
    return str(said or "").strip()


async def wrap_up(account: str, call: dict, dm: str) -> None:
    """A call that ended, for each person in it whose Discord account is known: into its memory of them, and into the
    chat log when the call was in a DM."""
    from app.utils import chatlog, personas
    from app.voice.session import call_line, remember
    seconds = round(time.time() - call["at"])
    with personas.scope(personas.persona_of(account)):
        if not (await asyncio.to_thread(calls_cfg)).get("remember", True):
            return
        for uid, name in list(call["people"].items())[:8]:
            # What they said, and what it said to everyone. Nobody else's words go in their memory.
            lines = [{"who": "them" if kind == "heard" else "me", "text": text}
                     for kind, who, text in call["lines"] if kind == "said" or who == uid]
            record = {"uid": uid, "name": name, "seconds": seconds, "at": call["at"], "dialed": False,
                      "transcript": lines, "reason": "ended", "engine": "the Discord app"}
            if sum(len(x["text"]) for x in lines if x["who"] == "them") >= 40:
                await remember(record, log=_log)
        if dm and seconds >= 5:
            try:
                number = int(account.rsplit("_", 1)[-1])
                await asyncio.to_thread(chatlog.put, number, dm, f"call-{int(call['at'] * 1000)}", False, call["at"],
                                        {"kind": "call", "text": call_line({"seconds": seconds})})
            except Exception as e:
                _log(f"Could not put the call in the chat log: {e}", "warn")


APP = CallApp()
