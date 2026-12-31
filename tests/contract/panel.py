"""The Python panel alone on a port, with no account and nothing going out to the internet, for contract.py."""
import json
import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT))
import datetime  # noqa: E402
import time  # noqa: E402

# The clock contract.py sets, going on from there (rust/src/clock.rs).
_began, _set = time.monotonic(), float(os.environ["LLMSELFBOT_NOW"])
time.time = lambda: _set + time.monotonic() - _began
_gmtime, _localtime, _strftime = time.gmtime, time.localtime, time.strftime
time.gmtime = lambda at=None: _gmtime(time.time() if at is None else at)
time.localtime = lambda at=None: _localtime(time.time() if at is None else at)
time.strftime = lambda how, at=None: _strftime(how, time.localtime() if at is None else at)


class _Date(datetime.date):
    @classmethod
    def today(cls):
        return cls.fromtimestamp(time.time())


datetime.date = _Date
# The internet is contract.py's (internet.py), and rust/src/http.rs goes there the same way.
import urllib.request  # noqa: E402

import httpx  # noqa: E402
import requests  # noqa: E402

_web, _open, _get = os.environ.get("LLMSELFBOT_WEB_AT", ""), urllib.request.urlopen, requests.get
_httpx_get = httpx.get


_near = bool(os.environ.get("LLMSELFBOT_MACHINE"))


def _there(url):
    if _web and (url.startswith("https://") or _near and url.startswith(("http://127.0.0.1:", "http://localhost:")) and not url.startswith(_web)):
        return f"{_web}/{url.partition('://')[2]}"
    return url


def _urlopen(req, *a, **k):
    if isinstance(req, str):
        return _open(_there(req), *a, **k)
    req.full_url = _there(req.full_url)
    return _open(req, *a, **k)


_opener = urllib.request.build_opener


def _build_opener(*handlers):
    made = _opener(*handlers)
    _own = made.open

    def open_(req, *a, **k):
        # urlopen has one too, and comes here with what is there already.
        if not isinstance(req, str) and req.full_url.startswith("https://"):
            req.full_url = _there(req.full_url)
        return _own(req, *a, **k)
    made.open = open_
    return made


urllib.request.urlopen = _urlopen
urllib.request.build_opener = _build_opener
requests.get = lambda url, **k: _get(_there(url), **k)
httpx.get = lambda url, **k: _httpx_get(_there(url), **k)
if _web:
    import elsewhere  # noqa: E402,F401
if os.environ.get("LLMSELFBOT_TELEGRAM"):
    # Telegram is contract.py's too: who signs in there for the first time finds it with the key the two have already.
    import telethon.sessions  # noqa: E402

    class _New(telethon.sessions.StringSession):
        def __init__(self, string=None):
            super().__init__(string or os.environ["LLMSELFBOT_TELEGRAM"])
    telethon.sessions.StringSession = _New
from app import cli  # noqa: E402

cli.bootstrap()
import uvicorn  # noqa: E402
from app.web import server  # noqa: E402


async def _nothing(*_a, **_k):
    return None

server._warm_ai = server.chat_routes.warm_chats = _nothing
if _near:
    # The browsers in this computer's own folders are not the made-up one's.
    from app.web.routes import system_routes  # noqa: E402
    system_routes._BROWSER_CANDIDATES = {}
from app.utils.web import agent, freetime  # noqa: E402
freetime.loop = _nothing


class _Then(datetime.datetime):
    @classmethod
    def now(cls, tz=None):
        return cls.fromtimestamp(time.time(), tz)

agent.datetime = freetime.datetime = _Then
# What the Rust half in front of this one shares with it.
server.front.SECRET = os.environ["LLMSELFBOT_FRONT"]
from app.core import ipc, launcher  # noqa: E402
from app.web import supervisor  # noqa: E402
from app.web.supervisor import Supervisor  # noqa: E402

# Never a real account.
supervisor.own_argv = launcher.own_argv = lambda: json.loads(os.environ["LLMSELFBOT_ARGV"])
_wait = ipc.wait_for_result
ipc.wait_for_result = lambda target, cmd_id, timeout=10.0: _wait(target, cmd_id, min(timeout, float(os.environ["LLMSELFBOT_PATIENCE"])))
app = server.create_app(Supervisor(port=int(sys.argv[1]), no_web=True))
from app.utils import appchat, configstore, providers  # noqa: E402
if _near:
    import computer  # noqa: E402,F401
from app.web import live  # noqa: E402
from app.web.routes import config_routes  # noqa: E402
from app.web.routes import media_routes, people_routes  # noqa: E402


async def _nobody(_uid):
    """No account runs here, and Python waits six seconds for each of them to say so."""

people_routes._fetch_profile = _nobody
media_routes._PACE = 0.01
# What the running accounts would have been told, for tests/test_front.py.
told = []
live.push = lambda _request, what, data, persona=None, platforms=(): told.append([what, data, persona]) or []
appchat.PAUSE = 0.05
from app.utils import github_signin  # noqa: E402
_typed = github_signin._stop.wait
github_signin._stop.wait = lambda secs: _typed(secs * float(os.environ["LLMSELFBOT_WAITS"]))
config_routes._apply_socials = lambda _request, before=None: told.append(["socials"])


@app.post("/api/_echo_config")
async def echo_config(request: server.front.Request):
    """What this half has in memory, after setting something itself when asked to."""
    ask = await request.json()
    if "set" in ask:
        configstore.set_value(ask["set"], ask["to"], ask.get("persona", ""))
    out = {"value": configstore.get_nested(configstore.effective(ask.get("persona", "")), ask["key"]), "told": told[:],
           **({"provider": [providers.BY_ID.get(ask["provider"], {}).get("name"), providers.keys_for(ask["provider"])]} if "provider" in ask else {})}
    told.clear()
    return out


@app.get("/api/_told")
def told_of_this() -> dict:
    """What the Rust half is told as it starts."""
    from app.web.routes.system_routes import told as of_this
    return of_this()


@app.websocket("/api/_echo/ws")
async def echo_ws(ws: server.WebSocket):
    """For tests/test_front.py: what reaches this side of a WebSocket."""
    await ws.accept()
    async for text in ws.iter_text():
        await ws.send_json({"from": ws.client.host, "got": text})


@app.api_route("/api/_echo/{rest:path}", methods=["GET", "POST", "PUT", "PATCH", "DELETE"])
async def echo(rest: str, request: server.front.Request):
    size = 0
    async for piece in request.stream():
        size += len(piece)
    return {"method": request.method, "url": request.scope["raw_path"].decode() + "?" + request.url.query, "from": request.client.host, "size": size,
            "headers": dict(request.headers), "key": os.environ.get("GROQ_API_KEY_1")}

# Before the page, which takes every address that is left.
app.router.routes[:0] = [app.router.routes.pop() for _ in range(4)]


async def heard(scope, receive, send):
    """Says what it was asked: behind the Rust half, that is what the Rust half doesn't answer itself yet."""
    if scope["type"] == "http" and not scope["path"].startswith(("/api/_front/", "/api/_told")):
        print("asked:", scope["method"], scope["path"], flush=True)
    await app(scope, receive, send)

# uvloop looks names up in a way of its own, past elsewhere.py.
uvicorn.run(heard, host="127.0.0.1", port=int(sys.argv[1]), log_level="warning", loop="asyncio")
