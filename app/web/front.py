"""The Rust half of the app (rust/, docs/RUST_PORT.md) in front of this one.

It has the panel's address, answers the page and the routes that are in Rust already, and passes the rest here, to a
port only this computer can reach. The log and the accounts' processes are its to look after as well (app/web/remote.py).
Off unless LLMSELFBOT_RUST says so: "1" for the one cargo built in rust/, or the path of the program. If it does not
start, the panel is served from here as always.
"""
import hmac
import itertools
import json
import os
import queue
import secrets
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

from fastapi import APIRouter, HTTPException, Request

from app.utils.procs import quiet_kwargs
from app.web.envfile import reload_into_process
from app.web.logbus import bus

router = APIRouter()

#: What the two halves know each other by. Empty while there is only this one.
SECRET = ""
_half: "Front | None" = None
#: How long it may take to say it has the port. It waits three seconds itself for one that is being let go of.
READY = 6.0


def program() -> Path | None:
    given = os.environ.get("LLMSELFBOT_RUST", "").strip()
    if not given:
        return None
    if given != "1":
        return Path(given)
    from app.utils.paths import APP_DIR
    return APP_DIR / "rust" / "target" / "release" / ("llmselfbot.exe" if sys.platform == "win32" else "llmselfbot")


def start(bind: str, port: int, chat=None) -> "Front | None":
    """In front of this one, or None when there is no Rust half. `chat` is given what the accounts say happened in a
    chat: which one, and what."""
    exe = program()
    if exe is None:
        return None
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        inner = s.getsockname()[1]
    front = Front([str(exe), "--with-parent", "--bind", bind, "--port", str(port), "--backend", f"http://127.0.0.1:{inner}"],
                  inner, chat)
    if front.open():
        return front
    bus.append("panel", "The Rust half did not start, so the panel runs without it.", "warn")
    return None


def tell(what: dict) -> None:
    """Said to the Rust half, when there is one to hear it."""
    try:
        if _half:
            _half.say(what)
    except (OSError, ValueError):
        pass


def _environment(secret: str) -> dict:
    """It reads .env itself: what came from there into this process would still count in its own after being taken out
    of the file."""
    from app.core.launcher import own_argv
    from app.version import __version__
    from app.web.envfile import read_env
    from app.web.routes.system_routes import told
    kept = read_env()
    return {**{k: v for k, v in os.environ.items() if k not in kept}, "LLMSELFBOT_FRONT": secret,
            "LLMSELFBOT_ARGV": json.dumps(own_argv()), "LLMSELFBOT_VERSION": __version__,
            "LLMSELFBOT_TOLD": json.dumps(told())}


class Front:
    """The Rust half as it runs. The two talk over its input and output, a line of JSON for each thing
    (rust/src/link.rs). Its input stays open for as long as this process lives, however that ends: it closing is what
    ends the other."""

    def __init__(self, cmd: list, inner: int, chat):
        #: The port it passes on to what it doesn't answer itself.
        self.inner = inner
        self.proc: subprocess.Popen | None = None
        #: The accounts stopped on purpose, as it last said.
        self.down: list = []
        #: Whether each account is paused, as it last heard.
        self.paused: dict = {}
        #: The app is ending: it is not started again when it does.
        self.closing = False
        #: Called once it runs again after it stopped by itself.
        self.back = lambda: None
        self._cmd, self._chat = cmd, chat
        self._numbers, self._asked, self._write = itertools.count(1), {}, threading.Lock()
        self._chats: queue.SimpleQueue = queue.SimpleQueue()
        if chat:
            threading.Thread(target=self._tell_chats, daemon=True, name="front-chats").start()

    def open(self) -> bool:
        global SECRET, _half
        from app.core import ipc
        from app.utils import apihealth
        from app.utils.paths import APP_DIR
        secret = secrets.token_urlsafe(32)
        try:
            # In a session of its own: Ctrl+C in a terminal is for this process, which then asks the accounts to log out.
            proc = subprocess.Popen(self._cmd, env=_environment(secret), cwd=str(APP_DIR), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                    stderr=subprocess.PIPE, start_new_session=sys.platform != "win32", **quiet_kwargs())
        except OSError as e:
            bus.append("panel", f"The Rust half could not be started: {e}", "warn")
            return False
        said: queue.SimpleQueue = queue.SimpleQueue()
        for what, args in ((self._errors, (proc,)), (self._read, (proc, said))):
            threading.Thread(target=what, args=args, daemon=True, name="front-" + what.__name__.strip("_")).start()
        try:
            ready = said.get(timeout=READY)
        except queue.Empty:
            ready = False
        if not ready:
            proc.kill()
            return False
        SECRET, self.proc, _half, apihealth.tell = secret, proc, self, tell
        ipc.left = lambda target: tell({"left": str(target)})
        try:
            bus.hand_over(self)
        except (OSError, ValueError):       # gone again already
            self.proc = None
            proc.kill()
            return False
        threading.Thread(target=self._watch, args=(proc,), daemon=True, name="front-watch").start()
        return True

    def say(self, what: dict) -> None:
        """OSError when it isn't there to hear it."""
        # Half of an emoji, cut off somewhere, would make it no JSON at all.
        line = json.dumps(what, ensure_ascii=False).encode("utf-8", "replace") + b"\n"
        with self._write:
            if self.proc is None:
                raise BrokenPipeError("the Rust half is not running")
            self.proc.stdin.write(line)
            self.proc.stdin.flush()

    def ask(self, what: str, wait: float = 30.0, **more):
        """Its answer, or None when it isn't there to give one."""
        n, got = next(self._numbers), queue.SimpleQueue()
        self._asked[n] = got
        try:
            self.say({"id": n, "do": what, **more})
            return got.get(timeout=wait)
        except (OSError, ValueError, queue.Empty):
            return None
        finally:
            self._asked.pop(n, None)

    def _read(self, proc, said) -> None:
        said.put(proc.stdout.readline().strip() == b"ready")
        for line in proc.stdout:
            try:
                v = json.loads(line)
            except ValueError:
                continue
            if "chat" in v:
                self._chats.put(v["chat"])
            elif "paused" in v:
                self.paused[v["paused"][0]] = v["paused"][1]
            elif "down" in v:
                self.down = v["down"]
            elif "local" in v:
                from app.utils import localai
                localai.told(v["local"])
            elif waiting := self._asked.get(v.get("id")):
                waiting.put(v.get("got"))

    def _tell_chats(self) -> None:
        """On a thread of its own: what hears of them may ask something, and _read has to be there for the answer."""
        while True:
            who, what = self._chats.get()
            try:
                self._chat(who, what)
            except Exception as e:
                bus.append("panel", f"{who}: something that happened in a chat was lost: {type(e).__name__}: {e}", "warn")

    @staticmethod
    def _errors(proc) -> None:
        for line in proc.stderr:
            bus.append("panel", line.decode("utf-8", "replace").rstrip(), "warn")

    def _watch(self, proc) -> None:
        proc.wait()
        self.proc = None
        bus.hand_over(None)
        for waiting in list(self._asked.values()):
            waiting.put(None)
        pause = 1.0
        while not self.closing:
            bus.append("panel", "The Rust half stopped by itself. It is started again, and the accounts with it.", "error")
            if self.open():
                return self.back()
            time.sleep(pause)
            pause = min(pause * 2, 60.0)


@router.post("/api/_front/changed")
async def changed(request: Request):
    """It wrote a file this half keeps in memory as well."""
    if not SECRET or not hmac.compare_digest(request.headers.get("x-front", "").encode(), SECRET.encode()):
        raise HTTPException(status_code=404, detail="not found")
    body = await request.json()
    if body.get("what") == "env":
        reload_into_process()
        if body.get("keys"):
            from app.utils import providers
            providers.forget(body["keys"])
    elif body.get("what") == "models":
        from app.utils import providers
        providers.forget(body.get("id"))
    elif body.get("what") == "providers":
        from app.utils import providers
        from app.utils.helpers import invalidate_config_cache, load_base_config
        from app.web import live
        reload_into_process()
        invalidate_config_cache()
        load_base_config()
        providers.forget(body.get("id"))
        live.push(request, "config_update", {"key": "bot.providers"}, platforms=("discord",))
    elif body.get("what") == "config":
        from app.utils.helpers import invalidate_config_cache
        from app.web.routes import config_routes
        invalidate_config_cache()
        if body.get("key"):
            await config_routes._live_apply(body["key"], None, body.get("persona"), request)
        if body.get("socials"):
            config_routes._apply_socials(request)
    elif body.get("what") == "instructions":
        from app.web import live
        live.push(request, "instructions_update", {}, persona=body.get("persona") or "default", platforms=("discord",))
        if body.get("settings"):
            # A community profile that was updated brings its settings along.
            live.push(request, "config_update", {"key": "bot"}, persona=body.get("persona") or "default", platforms=("discord",))
    return {"ok": True}
