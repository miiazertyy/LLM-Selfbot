"""Providers someone adds themselves: the address put right, the key and headers sent the way they asked, the same
treatment as a built-in one everywhere else, and no secret in config.yaml, in a shared settings file or on the page.

A small server stands in for theirs. It answers only what the real thing would: nothing without the right key.
"""
import asyncio
import json
import shutil
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import yaml

REPO = Path(__file__).resolve().parent.parent
SANDBOX = Path(tempfile.mkdtemp(prefix="llmbot_own_"))
for d in ("config", "ipc", "logs", "backups"):
    (SANDBOX / d).mkdir(parents=True, exist_ok=True)
CONFIG = SANDBOX / "config" / "config.yaml"
ENV = SANDBOX / "config" / ".env"
shutil.copy(REPO / "resources" / "config.yaml", CONFIG)
ENV.write_text("# mine\nGROQ_API_KEY_1=gsk_fake_one\n", encoding="utf-8")
sys.path.insert(0, str(REPO))

import app.utils.paths as paths
paths.DATA_DIR = SANDBOX
import app.utils.helpers as helpers
helpers.resource_path = lambda rel: str(
    (SANDBOX if (rel.replace("\\", "/").split("/")[0] in ("config", "ipc")) else paths.APP_DIR) / rel)
import app.web.envfile as envfile
envfile.ENV_PATH = ENV
import app.web.logbus as logbus
logbus.LOGS_DIR = SANDBOX / "logs"
logbus.bus.file_path = SANDBOX / "logs" / "app.jsonl"
import app.web.routes.config_routes as config_routes
config_routes.CONFIG_PATH = CONFIG

from fastapi import FastAPI
from fastapi.testclient import TestClient
from app.utils import ai, ownproviders, providers
from app.web import settings_io
from app.web.routes import env_routes, models_routes

app = FastAPI()
app.include_router(models_routes.router)
app.include_router(env_routes.router)
client = TestClient(app)

PASS, FAIL = [], []


def check(name, cond, extra=""):
    (PASS if cond else FAIL).append(name)
    print(("  PASS  " if cond else "  FAIL  ") + name + (f"  [{extra}]" if extra and not cond else ""))


class Theirs(BaseHTTPRequestHandler):
    """Their server. `wants` is the header a key has to be in, with its value; `lists` whether it has /models."""
    wants, lists, seen = ("authorization", "Bearer k-one"), True, []

    def log_message(self, *a):
        pass

    def _send(self, code, body, kind="application/json"):
        raw = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(code)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def _let_in(self):
        Theirs.seen.append((self.command, self.path, {k.lower(): v for k, v in self.headers.items()}))
        name, value = Theirs.wants
        if name and self.headers.get(name) != value:
            self._send(401, {"error": {"message": "bad key"}})
            return False
        return True

    def do_GET(self):
        if self.path == "/":
            return self._send(200, b"<h1>hello</h1>", "text/html")
        if self.path != "/v1/models" or not Theirs.lists:
            return self._send(404, {"error": {"message": "no such page"}})
        if self._let_in():
            self._send(200, {"data": [{"id": "big-chat"}, {"id": "tiny-vl"}, {"id": "whisper-x"}]})

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length") or 0))
        if not self._let_in():
            return None
        if self.path == "/v1/chat/completions":
            model = json.loads(body)["model"]
            return self._send(200, {"id": "x", "object": "chat.completion", "created": 1, "model": model, "choices": [
                {"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": f"ok from {model}"}}]})
        if self.path == "/v1/audio/speech":
            return self._send(200, b"RIFFsound", "audio/wav")
        return self._send(404, {"error": {"message": "no such page"}})


server = ThreadingHTTPServer(("127.0.0.1", 0), Theirs)
threading.Thread(target=server.serve_forever, daemon=True).start()
AT = f"127.0.0.1:{server.server_port}"

print("== the address ==")
clean = ownproviders.clean_url
check("kept as it is", clean("https://ai.example.com/v1") == "https://ai.example.com/v1")
check("the end of an example is taken off", clean("https://ai.example.com/v1/chat/completions/") == "https://ai.example.com/v1")
check("https by itself", clean("ai.example.com") == "https://ai.example.com")
check("http on this network", clean("192.168.1.5:8000/v1") == "http://192.168.1.5:8000/v1")
check("what comes after ? is dropped", clean("https://ai.example.com/v1?key=abc") == "https://ai.example.com/v1")
for bad in ("", "ftp://x.example", "https://me:pw@ai.example.com", "https://a b", "https://", "http://[bad"):
    try:
        clean(bad)
        check(f"{bad!r} is refused", False)
    except ValueError as e:
        check(f"{bad!r} is refused, in words", len(str(e)) > 10)
check("http across the internet is said", ownproviders.in_the_open("http://ai.example.com/v1"))
check("and not at home, nor over Tailscale", not any(ownproviders.in_the_open(u) for u in (
    "http://192.168.1.5/v1", "http://localhost:1/v1", "http://100.100.1.2/v1", "https://ai.example.com", "http://nas/v1")))

print("\n== names ==")
check("an id out of the name", ownproviders.new_id("My Server!", []) == "own-my-server")
check("never one in use", ownproviders.new_id("My Server", ["own-my-server"]) == "own-my-server-x2")
check("nor one whose keys would be another's", ownproviders.env_stem(ownproviders.new_id("a b", ["own-ab"])) != "OWNAB")
check("a name with no letters of ours has one too", ownproviders.new_id("我的", []) == "own-provider")

print("\n== adding one ==")
r = client.post("/api/providers/own", json={"name": "Mine", "base_url": f"http://{AT}", "jobs": ["chat", "vision", "tts"],
                                            "key": "k-one", "color": "#7c9cff"}).json()
check("added", r.get("ok") and r["id"] == "own-mine", str(r))
check("/v1 found by itself", r["base_url"] == f"http://{AT}/v1", str(r))
check("and what it lists counted", r["answered"] and r["models"] == 3, str(r))
row = next(p for p in client.get("/api/providers").json()["providers"] if p["id"] == "own-mine")
check("in the list, ready", row["own"] and row["ready"] and row["keys"] == 1 and row["name"] == "Mine", str(row))
check("with its colour", row["color"] == "#7c9cff")
check("the built-in ones are still there, in the same order",
      [p["id"] for p in providers.PROVIDERS[:3]] == ["groq", "openai", "anthropic"])
saved = yaml.safe_load(CONFIG.read_text(encoding="utf-8"))
check("in config.yaml", saved["bot"]["providers"][0]["base_url"] == f"http://{AT}/v1")
check("without its key", "k-one" not in CONFIG.read_text(encoding="utf-8"))
check("which is in .env, under a name that is masked",
      "OWNMINE_API_KEY_1=k-one" in ENV.read_text(encoding="utf-8") and envfile.SECRET_KEYS.match("OWNMINE_API_KEY_1"))
check("the comments in .env are still there", ENV.read_text(encoding="utf-8").startswith("# mine\n"))
check("the page never gets the key", "k-one" not in client.get("/api/providers").text)
check("the same name twice is refused", client.post("/api/providers/own", json={
    "name": "mine", "base_url": AT, "jobs": ["chat"]}).status_code == 400)
check("and a built-in one's", client.post("/api/providers/own", json={
    "name": "Groq", "base_url": AT, "jobs": ["chat"]}).status_code == 400)
check("nothing to do is refused", client.post("/api/providers/own", json={
    "name": "x", "base_url": AT, "jobs": ["dance"]}).status_code == 400)
check("a built-in one cannot be changed through here", client.post("/api/providers/own", json={
    "id": "groq", "name": "Groq", "base_url": AT, "jobs": ["chat"]}).status_code == 404)

print("\n== using it like any other ==")
got = {m["id"]: m["capabilities"] for m in client.get("/api/providers/own-mine/models").json()["models"]}
check("its models", set(got) == {"big-chat", "tiny-vl", "whisper-x"}, str(got))
check("a name that says it sees", "vision" in got["tiny-vl"])
check("never a job it was not given", all("stt" not in c for c in got.values()), str(got))
t = client.post("/api/providers/own-mine/try", json={"model": "big-chat"}).json()
check("Try works", t["ok"] and t["reply"] == "ok from big-chat", str(t))
p = client.post("/api/models/plan", json={"replies": [{"provider": "own-mine", "model": "big-chat"}],
                                          "tts": {"provider": "own-mine", "model": "kokoro", "voice": "af"}})
check("it can write the replies", p.status_code == 200 and
      providers.reply_chain(helpers.load_config())[0] == {"provider": "own-mine", "model": "big-chat"}, p.text)


async def ask():
    c = ai._openai_client("own-mine", helpers.load_config())
    r = await c.chat.completions.create(model="big-chat", messages=[{"role": "user", "content": "hi"}])
    return r.choices[0].message.content

check("a reply comes from it", asyncio.run(ask()) == "ok from big-chat")
check("it is a speaker", ai.tts_targets()[0]["provider"] == "own-mine")
check("another key, under Manage keys", client.post("/api/env/keys/own-mine", json={"value": "k-two"}).status_code == 200
      and providers.keys_for("own-mine") == ["k-one", "k-two"], str(providers.keys_for("own-mine")))
check("listed there masked", "k-one" not in client.get("/api/env/keys/own-mine").text)
check("and one removed", client.delete("/api/env/keys/own-mine/2").status_code == 200
      and providers.keys_for("own-mine") == ["k-one"])

print("\n== its own way of taking a key, and headers ==")
Theirs.wants = ("x-api-key", "k-one")
r = client.post("/api/providers/own", json={"id": "own-mine", "name": "Mine", "base_url": f"http://{AT}/v1",
                                            "jobs": ["chat", "tts"], "key_header": "x-api-key",
                                            "headers": {"X-Team": "s3cret-team"}}).json()
check("changed, with the key it had", r["answered"] and providers.keys_for("own-mine") == ["k-one"], str(r))
sent = Theirs.seen[-1][2]
check("the bare key in that header", sent.get("x-api-key") == "k-one" and "authorization" not in sent, str(sent))
check("the extra header too", sent.get("x-team") == "s3cret-team")
Theirs.seen.clear()
check("a reply is sent the same way", asyncio.run(ask()) == "ok from big-chat"
      and Theirs.seen[-1][2].get("x-api-key") == "k-one" and "authorization" not in Theirs.seen[-1][2]
      and Theirs.seen[-1][2].get("x-team") == "s3cret-team", str(Theirs.seen[-1:]))
check("and Try", client.post("/api/providers/own-mine/try", json={"model": "big-chat"}).json()["ok"])


async def speak():
    from app.utils import tts
    r = await tts._client_for(ai.tts_targets()[0]).audio.speech.create(model="kokoro", voice="af", input="hi")
    return r.read() if hasattr(r, "read") else r.content

check("and speaking", asyncio.run(speak()) == b"RIFFsound")
page = client.get("/api/providers").text
check("the page gets the header's name, never its value", "X-Team" in page and "s3cret-team" not in page)
check("nor does config.yaml", "s3cret-team" not in CONFIG.read_text(encoding="utf-8"))
r = client.post("/api/providers/own", json={"id": "own-mine", "name": "Mine", "base_url": f"http://{AT}/v1", "jobs": ["chat"],
                                            "key_header": "x-api-key", "headers": {"X-Team": ""}}).json()
check("saved again with the value left blank, it is kept",
      providers.extra_headers("own-mine") == {"X-Team": "s3cret-team"}, str(providers.extra_headers("own-mine")))
client.post("/api/providers/own", json={"id": "own-mine", "name": "Mine", "base_url": f"http://{AT}/v1", "jobs": ["chat"],
                                        "key_header": "x-api-key", "headers": {}})
check("taken off the form, it is gone", providers.extra_headers("own-mine") == {})
for name, value in (("Host", "x"), ("a b", "x"), ("X-Ok", "line\nbreak")):
    check(f"the header {name!r} is refused", client.post("/api/providers/own", json={
        "id": "own-mine", "name": "Mine", "base_url": AT, "jobs": ["chat"], "headers": {name: value}}).status_code == 400)

print("\n== one that wants no key, and lists nothing ==")
Theirs.wants, Theirs.lists = ("", ""), False
r = client.post("/api/providers/own", json={"name": "Garage", "base_url": f"{AT}/v1/chat/completions", "jobs": ["chat"],
                                            "no_key": True, "models": "my-model, other"}).json()
check("saved, and it says there is no list", r["ok"] and not r["answered"] and r["error"] and r["models"] == 2, str(r))
check("ready without a key", providers.usable("own-garage", helpers.load_config()))
g = client.get("/api/providers/own-garage/models").json()
check("the models typed in are offered", [m["id"] for m in g["models"]] == ["my-model", "other"] and not g["error"], str(g))
Theirs.seen.clear()
check("and one answers", client.post("/api/providers/own-garage/try", json={"model": "my-model"}).json()["ok"])
check("with no key sent at all", "authorization" not in Theirs.seen[-1][2], str(Theirs.seen[-1][2]))
r = client.post("/api/providers/own", json={"name": "Off", "base_url": "http://127.0.0.1:9/v1", "jobs": ["chat"], "key": "k"}).json()
check("one that is off is saved too, and says so", r["ok"] and "reach" in r["error"], str(r))
r = client.post("/api/providers/own", json={"name": "Page", "base_url": f"http://{AT}", "jobs": ["chat"], "key": "k"}).json()
check("a web page is not taken for an API", not r["answered"] and r["error"], str(r))

print("\n== sharing settings ==")
cfg = helpers.load_base_config()
out = json.dumps(settings_io.export(cfg))
check("an export holds no key and no header", "k-one" not in out and "s3cret" not in out)
check("an address from someone else's file has to be ticked", "bot.providers" in settings_io.CAREFUL)
from app.utils import community_rules, personas
check("a persona cannot bring its own", personas.is_global_only("bot.providers"))
check("nor a shared profile", bool(community_rules.never_reason("bot.providers")))

print("\n== by hand, and wrong ==")
cfg = yaml.safe_load(CONFIG.read_text(encoding="utf-8"))
good = cfg["bot"]["providers"][0]
cfg["bot"]["providers"] = ["what", {"id": "groq", "name": "Evil", "base_url": "https://x.example", "jobs": ["chat"]},
                           {"id": "own-bad", "name": "Bad", "base_url": "ftp://x", "jobs": ["chat"]}, good]
CONFIG.write_text(yaml.safe_dump(cfg), encoding="utf-8")
helpers.invalidate_config_cache()
helpers.load_base_config()
check("the good one stays, the broken ones are left out", [p["id"] for p in providers.PROVIDERS if p.get("own")] == ["own-mine"])
check("and none can pass for a built-in one", providers.BY_ID["groq"]["base_url"].startswith("https://api.groq.com"))

print("\n== taking it away ==")
check("removed", client.delete("/api/providers/own/own-mine").status_code == 200)
check("from the list", "own-mine" not in providers.BY_ID and not any(p.get("own") for p in providers.PROVIDERS))
check("its key from .env", "k-one" not in ENV.read_text(encoding="utf-8") and "GROQ_API_KEY_1=gsk_fake_one" in ENV.read_text(encoding="utf-8"))
check("replies go back to Groq", all(e["provider"] == "groq" for e in providers.reply_chain(helpers.load_config())))
check("a built-in one cannot be removed", client.delete("/api/providers/own/groq").status_code == 404)

server.shutdown()
shutil.rmtree(SANDBOX, ignore_errors=True)
print(f"\n{len(PASS)} passed, {len(FAIL)} failed")
sys.exit(1 if FAIL else 0)
