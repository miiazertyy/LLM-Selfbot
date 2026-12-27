"""The Calls page: calls through the real Discord app (app/voice/discordapp.py), as they happen.

One WebSocket. It sends what the page shows, a snapshot first and then each change as it comes, and takes what the page
asks for. Files (a voice, a way to act, a whole setup) come and go over plain requests.
"""
import asyncio
import json
import re
import shutil
import uuid
from urllib.parse import urlparse

from fastapi import APIRouter, File, HTTPException, Request, UploadFile, WebSocket, WebSocketDisconnect

from app.voice.discordapp import APP

router = APIRouter(tags=["calls"])

# What a page may tell the program itself. Everything else it is told (its models, who it is, who is there, picking up)
# comes from the app.
_PASSED_ON = {"cmd", "set", "person", "forget", "hang_up", "try_model", "load_models", "devices", "preview",
              "get_voice", "drop_voice", "put_back"}
_MOST = 200_000_000          # a Piper voice is about 60 MB


def _same_site(origin: str, host: str) -> bool:
    return not origin or urlparse(origin).netloc == host


def _guard(request: Request) -> None:
    """Only the panel itself: its own header, and no other site's page."""
    if request.headers.get("x-llmselfbot") != "1" \
            or not _same_site(request.headers.get("origin", ""), request.headers.get("host", "")):
        raise HTTPException(status_code=403, detail="Refused.")


@router.get("/api/callapp")
def status():
    """Whether this PC can do it, and what is going on, without starting anything."""
    from app.voice.session import calls_cfg
    return {"why_not": APP.problem(), "running": APP.running, "state": APP.on, "account": APP.account,
            "picked": [str(x) for x in calls_cfg().get("through_app") or []]}


@router.websocket("/api/callapp/ws")
async def live(ws: WebSocket):
    # Any website can open a WebSocket to this address, and this one can speak in a call.
    if not _same_site(ws.headers.get("origin", ""), ws.headers.get("host", "")):
        await ws.close(code=1008)
        return
    await ws.accept()
    q: asyncio.Queue = asyncio.Queue()
    APP.watch(q)

    async def begin():
        try:
            await APP.start()
        except Exception as e:
            APP.error = str(e)
        q.put_nowait(APP.snapshot())

    async def send_out():
        while True:
            await ws.send_text(json.dumps(await q.get(), ensure_ascii=False))

    q.put_nowait(APP.snapshot())
    tasks = [asyncio.ensure_future(begin()), asyncio.ensure_future(send_out())]
    try:
        while True:
            msg = json.loads(await ws.receive_text())
            if not isinstance(msg, dict):
                continue
            t = msg.get("t")
            try:
                if t == "on":
                    account = str(msg.get("account") or "")
                    await APP.turn_on(account if re.fullmatch(r"discord_\d+", account) else "",
                                      bool(msg.get("hello", True)))
                elif t == "off":
                    await APP.turn_off()
                elif t == "refresh":
                    await APP.tell_all()
                elif t == "look":
                    APP.look(q, bool(msg.get("on")), bool(msg.get("picture")))
                elif t in _PASSED_ON:
                    await APP.start()
                    APP.send(msg)
            except Exception as e:
                q.put_nowait({"t": "error", "of": t, "text": str(e)[:300]})
    except (WebSocketDisconnect, RuntimeError, ValueError):
        pass
    finally:
        for t in tasks:
            t.cancel()
        APP.unwatch(q)


def _keep(folder, files: list) -> list:
    """The files put side by side under their own names, as a Piper voice needs. Reads and writes: off the loop."""
    folder.mkdir(parents=True)
    out, total = [], 0
    for name, src in files:
        clean = re.sub(r"[^\w.() -]+", "_", (name or "").replace("\\", "/").rsplit("/", 1)[-1]).strip(". ")[-120:]
        if not clean.lower().endswith((".json", ".onnx")):
            raise ValueError("It takes .json files, and .onnx voices with their .onnx.json.")
        with open(folder / clean, "wb") as f:
            while chunk := src.read(1 << 20):
                total += len(chunk)
                if total > _MOST:
                    raise ValueError("That file is too big to be a voice.")
                f.write(chunk)
        out.append(folder / clean)
    return out


@router.post("/api/callapp/bring")
async def bring(request: Request, files: list[UploadFile] = File(...)):
    _guard(request)
    from app.utils.paths import DATA_DIR
    folder = DATA_DIR / "callbot" / "incoming" / uuid.uuid4().hex
    try:
        paths = await asyncio.to_thread(_keep, folder, [(f.filename, f.file) for f in files[:4]])
        # A Piper voice is two files brought as one: its .onnx, with the .onnx.json beside it.
        voices = [p for p in paths if p.name.lower().endswith(".onnx")]
        results = [await APP.bring(p) for p in (voices or paths)]
    except asyncio.TimeoutError:
        raise HTTPException(status_code=504, detail="It took too long to open.")
    except (ValueError, RuntimeError, OSError) as e:
        raise HTTPException(status_code=409, detail=str(e)[:300])
    finally:
        await asyncio.to_thread(shutil.rmtree, folder, True)
    bad = next((r for r in results if not r["ok"]), None)
    if bad:
        raise HTTPException(status_code=409, detail=bad["text"] or "That file could not be used.")
    return {"ok": True, "text": " ".join(r["text"] for r in results)}


@router.post("/api/callapp/export")
async def export(request: Request):
    _guard(request)
    body = await request.json()
    try:
        return await APP.export(str(body.get("what") or ""), str(body.get("id") or ""))
    except asyncio.TimeoutError:
        raise HTTPException(status_code=504, detail="It took too long.")
    except RuntimeError as e:
        raise HTTPException(status_code=409, detail=str(e)[:300])
