"""The Rust half of the app (rust/, docs/RUST_PORT.md) in front of this one.

It has the panel's address, answers the page and the routes that are in Rust already, and passes the rest here, to a
port only this computer can reach. Off unless LLMSELFBOT_RUST says so: "1" for the one cargo built in rust/, or the path
of the program. If it does not start, the panel is served from here as always.
"""
import hmac
import os
import queue
import secrets
import socket
import subprocess
import sys
import threading
from pathlib import Path

from fastapi import APIRouter, HTTPException, Request

from app.web.envfile import reload_into_process
from app.web.logbus import bus

router = APIRouter()

#: What the two halves know each other by. Empty while there is only this one.
SECRET = ""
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


def start(bind: str, port: int) -> int | None:
    """The port to answer it on, or None when there is no Rust half."""
    global SECRET
    exe = program()
    if exe is None:
        return None
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        inner = s.getsockname()[1]
    secret = secrets.token_urlsafe(32)
    try:
        proc = subprocess.Popen(
            [str(exe), "--with-parent", "--bind", bind, "--port", str(port), "--backend", f"http://127.0.0.1:{inner}"],
            env={**os.environ, "LLMSELFBOT_FRONT": secret}, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    except OSError as e:
        bus.append("panel", f"The Rust half did not start, so the panel runs without it: {e}", "warn")
        return None
    threading.Thread(target=_say, args=(proc,), daemon=True, name="front-log").start()
    said: queue.Queue = queue.Queue()
    threading.Thread(target=lambda: said.put(proc.stdout.readline()), daemon=True, name="front-ready").start()
    try:
        ready = said.get(timeout=READY).strip() == b"ready"
    except queue.Empty:
        ready = False
    if not ready:
        proc.kill()
        bus.append("panel", "The Rust half did not start, so the panel runs without it.", "warn")
        return None
    SECRET = secret
    # Its input stays open for as long as this process lives, however that ends: it closing is what ends the other.
    start.proc = proc
    return inner


def _say(proc) -> None:
    for line in proc.stderr:
        bus.append("panel", line.decode("utf-8", "replace").rstrip(), "warn")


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
        live.push(request, "instructions_update", {}, persona="default", platforms=("discord",))
    return {"ok": True}
