"""The Python panel alone on a port, with no account and nothing going out to the internet, for contract.py."""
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
from app import cli  # noqa: E402

cli.bootstrap()
import uvicorn  # noqa: E402
from app.web import server  # noqa: E402


async def _nothing(*_a, **_k):
    return None

server._warm_ai = server.chat_routes.warm_chats = _nothing
from app.utils.web import freetime  # noqa: E402
freetime.loop = _nothing
# What the Rust half in front of this one shares with it.
server.front.SECRET = os.environ["LLMSELFBOT_FRONT"]
from app.web.supervisor import Supervisor  # noqa: E402
app = server.create_app(Supervisor(port=int(sys.argv[1]), no_web=True))
from app.utils import configstore  # noqa: E402
from app.web import live  # noqa: E402
from app.web.routes import config_routes  # noqa: E402
from app.web.routes import people_routes  # noqa: E402


async def _nobody(_uid):
    """No account runs here, and Python waits six seconds for each of them to say so."""

people_routes._fetch_profile = _nobody
# What the running accounts would have been told, for tests/test_front.py.
told = []
live.push = lambda _request, what, data, persona=None, platforms=(): told.append([what, data, persona])
config_routes._apply_socials = lambda _request, before=None: told.append(["socials"])


@app.post("/api/_echo_config")
async def echo_config(request: server.front.Request):
    """What this half has in memory, after setting something itself when asked to."""
    ask = await request.json()
    if "set" in ask:
        configstore.set_value(ask["set"], ask["to"], ask.get("persona", ""))
    out = {"value": configstore.get_nested(configstore.effective(ask.get("persona", "")), ask["key"]), "told": told[:]}
    told.clear()
    return out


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
app.router.routes[:0] = [app.router.routes.pop() for _ in range(3)]
uvicorn.run(app, host="127.0.0.1", port=int(sys.argv[1]), log_level="warning")
