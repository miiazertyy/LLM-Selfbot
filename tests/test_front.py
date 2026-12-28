"""The Rust half in front of the panel (rust/, app/web/front.py): off unless asked for, and nothing lost on the way
through it. The parts with the real program run where cargo has built it, or LLMSELFBOT_RUST names it; with
RUST_REQUIRED=1 its absence is a failure."""
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path[:0] = [str(ROOT), str(ROOT / "tests" / "contract")]
os.environ.setdefault("LLMSELFBOT_DATA_DIR", tempfile.mkdtemp(prefix="front-"))

passed = failed = 0


def check(name, ok, extra=""):
    global passed, failed
    passed, failed = passed + bool(ok), failed + (not ok)
    print(f"  {'PASS' if ok else 'FAIL'}  {name}" + (f"  ({extra})" if extra and not ok else ""))


from app.web import front  # noqa: E402
from app.web.routes import prefs_routes  # noqa: E402

given = os.environ.pop("LLMSELFBOT_RUST", "")
check("it is off unless asked for", front.program() is None and front.start("127.0.0.1", 1) is None)
os.environ["LLMSELFBOT_RUST"] = str(ROOT / "no-such-program")
check("a program that is not there leaves the panel as it was", front.start("127.0.0.1", 1) is None and front.SECRET == "")

# The lists both halves have.
sys.path.insert(0, str(ROOT / "scripts"))
import shared_tables  # noqa: E402
for name, text in shared_tables.tables().items():
    check(f"rust/src/{name} is up to date (python scripts/shared_tables.py writes it)",
          (ROOT / "rust" / "src" / name).read_text(encoding="utf-8") == text)
rs = (ROOT / "rust" / "src" / "prefs.rs").read_text(encoding="utf-8")
names = {w.strip().strip('"') for w in rs.split("const ALLOWED", 1)[1].split("= [", 1)[1].split("];", 1)[0].split(",") if w.strip()}
check("the same panel preferences", names == set(prefs_routes.ALLOWED), str(names ^ set(prefs_routes.ALLOWED)))
import re  # noqa: E402
from app.core import ipc  # noqa: E402
from app.platforms import registry  # noqa: E402
from app.utils import chatlog  # noqa: E402
rs = (ROOT / "rust" / "src" / "accounts.rs").read_text(encoding="utf-8")
there = [(*m[:4], int(m[4])) for m in re.findall(r'^    p\(\["(\w+)", "([^"]+)", "(#\w+)", "(\w*)"\], .*, (\d+)\),$', rs, re.M)]
here_ = [(p.id, p.name, p.tone, registry.TARGETS.get(p.id, ""), chatlog.log_account(registry.TARGETS[p.id]) - 1 if p.id != "discord" else 0) for p in registry.PLATFORMS]
check("the same platforms, in the same order", there == here_, f"{there} {here_}")

if given and given != "1":
    os.environ["LLMSELFBOT_RUST"] = given
else:
    os.environ["LLMSELFBOT_RUST"] = "1"
exe = front.program()
if not exe.is_file():
    if os.environ.get("RUST_REQUIRED") == "1":
        check(f"the Rust half is at {exe}", False)
    else:
        print("  SKIP  the real program: cargo build --release in rust/ makes it")
    print(f"\n{passed} passed, {failed} failed")
    sys.exit(1 if failed else 0)

import contract  # noqa: E402

box = Path(tempfile.mkdtemp(prefix="front-real-"))
data = box / "data"
subprocess.run([sys.executable, "-c", "import sys; sys.path[:0] = sys.argv[1:3]; import cases; cases.make_data()",
                str(ROOT / "tests" / "contract"), str(ROOT)], env=contract.environment(data), check=True, cwd=ROOT,
               stdout=subprocess.DEVNULL)
on = contract.Running(data, str(exe.resolve()))


def ask(method, path, body=None, headers=None):
    got = contract.ask(on.url, method, path, body, headers)
    return got["status"], json.loads(got["raw"])


try:
    port = on.url.rsplit(":", 1)[1]
    s, got = ask("GET", "/api/_echo/a%20b/%2F?x=1&y=%C3%A9", headers={"X-Mine": "yes", "X-Forwarded-For": "8.8.8.8", "X-Front": "guess"})
    check("an address goes through as it is", got["url"] == "/api/_echo/a%20b/%2F?x=1&y=%C3%A9", got["url"])
    check("so do headers, and the page's own host", got["headers"].get("x-mine") == "yes" and got["headers"]["host"] == f"127.0.0.1:{port}")
    check("who asks can't say it is someone else", got["from"] == "127.0.0.1" and got["headers"]["x-forwarded-for"] == "127.0.0.1", str(got["from"]))
    check("nor that it is the Rust half", "x-front" not in got["headers"])
    check("telling the Python half a file changed takes the secret", ask("POST", "/api/_front/changed", {"what": "env"}, {"X-Front": "made-up-secret"})[0] == 404)
    check("every method", all(ask(m, "/api/_echo/x")[1]["method"] == m for m in ("GET", "POST", "PUT", "PATCH", "DELETE")))
    check("a big upload", ask("POST", "/api/_echo/x", "x" * 30_000_000)[1]["size"] == 30_000_000)

    # A key changed in Rust is in the Python half's environment before the answer is out.
    ask("POST", "/api/env", {"updates": {"GROQ_API_KEY_1": "gsk_made_up_key_nine_0009"}})
    check("a key changed there is known here at once", ask("GET", "/api/_echo/x")[1]["key"] == "gsk_made_up_key_nine_0009")
    ask("DELETE", "/api/env/keys/groq/1")
    check("and one taken out", ask("GET", "/api/_echo/x")[1]["key"] == "gsk_made_up_key_three_0003", ask("GET", "/api/_echo/x")[1]["key"])

    # A setting too, and the running accounts hear of it. The other way around as well: nobody restarts anything.
    def here(**more):
        return ask("POST", "/api/_echo_config", more)[1]

    def field(**more):
        ask("POST", "/api/config/field", more)
        return here(key=more["key"], persona=more.get("persona", ""))
    here(key="bot.prefix")
    got = field(key="bot.prefix", value="?!")
    check("a setting changed there is known here, and told once", got == {"value": "?!", "told": [["config_update", {"key": "bot.prefix"}, None]]}, str(got))
    got = field(key="bot.prefix", value="zoe!", persona="zoe")
    check("a persona's own too, to the ones speaking as it", got == {"value": "zoe!", "told": [["config_update", {"key": "bot.prefix"}, "zoe"]]}, str(got))
    check("and only to them", here(key="bot.prefix")["value"] == "?!")
    got = field(key="telegram.enabled", value=False)
    check("a social switched off stops its accounts", got["value"] is False and ["socials"] in got["told"], str(got))
    ask("POST", "/api/instructions", {"text": "You are Mia."})
    check("Default's text as well", here(key="bot.prefix")["told"] == [["instructions_update", {}, "default"]])
    here(set="bot.prefix", to="from here", key="bot.prefix")
    here(set="bot.prefix", to="hers", persona="zoe", key="bot.prefix")
    both = [ask("GET", f"/api/config{q}")[1]["bot"]["prefix"] for q in ("", "?persona=zoe", "?persona=max")]
    check("what this half changes is known there", both == ["from here", "hers", "from here"], str(both))

    # Someone's own provider, which is a setting and a key at once.
    def own(pid):
        got = here(key="bot.providers", provider=pid)
        return got["provider"], got["told"]
    pid = ask("POST", "/api/providers/own", {"name": "Mine", "base_url": "http://127.0.0.1:9/v1", "jobs": ["chat"], "key": "made-up-own-key"})[1]["id"]
    got = own(pid)
    check("a provider added there is known here with its key, and told once",
          got == (["Mine", ["made-up-own-key"]], [["config_update", {"key": "bot.providers"}, None]]), str(got))
    ask("DELETE", f"/api/providers/own/{pid}")
    check("and gone once it is taken away", own(pid)[0] == [None, []])
    ask("POST", "/api/models/plan?persona=zoe", {"replies": [{"provider": "openai", "model": "gpt-5.5"}]})
    got = here(key="bot.models.replies", persona="zoe")
    check("so is a model picked for a persona", got["value"] == [{"provider": "openai", "model": "gpt-5.5"}] and got["told"][-1:] == [["config_update", {"key": "bot.models"}, "zoe"]], str(got))

    # Many at once: each gets its own answer.
    wrong = []

    def many(n):
        for i in range(40):
            if ask("GET", f"/api/_echo/{n}-{i}")[1]["url"] != f"/api/_echo/{n}-{i}?":
                wrong.append((n, i))
    ts = [threading.Thread(target=many, args=(n,)) for n in range(12)]
    [t.start() for t in ts], [t.join() for t in ts]
    check("480 questions, 12 at a time, each with its own answer", not wrong, str(wrong[:3]))

    # What is sent is read before the answer, even where nothing uses it: Windows drops the answer when some is left unread.
    # Only then can a second question follow on the same connection.
    with socket.create_connection(("127.0.0.1", port), 5) as line:
        line.settimeout(5)
        host = f"Host: 127.0.0.1:{port}\r\n"
        line.sendall(f"POST /api/services/webui/stop HTTP/1.1\r\n{host}Content-Type: application/json\r\nContent-Length: 2\r\n\r\n".encode())
        time.sleep(0.2)
        try:
            line.sendall(f"{{}}GET /api/prefs HTTP/1.1\r\n{host}Connection: close\r\n\r\n".encode())
            heard = b""
            while more := line.recv(65536):
                heard += more
        except OSError as e:
            heard = str(e).encode()
    check("a body that comes late is read before the answer", heard.count(b"HTTP/1.1 ") == 2 and b"HTTP/1.1 200" in heard, str(heard[:300]))

    from websockets.sync.client import connect
    with connect(f"ws://127.0.0.1:{port}/api/_echo/ws", proxy=None) as ws:
        ws.send("hé")
        one = json.loads(ws.recv(5))
        ws.send("x" * 500_000)
        two = json.loads(ws.recv(5))
    check("a WebSocket, both ways", one == {"from": "127.0.0.1", "got": "hé"} and len(two["got"]) == 500_000, str(one))

    page = contract.ask(on.url, "GET", "/")
    if b"not built" not in page["raw"]:
        name = page["raw"].decode().split('src="/', 1)[1].split('"', 1)[0]
        js = contract.ask(on.url, "GET", f"/{name}")
        dist = ROOT / "webui" / "dist"
        check("the page and its code are the built ones", page["raw"] == (dist / "index.html").read_bytes() and js["raw"] == (dist / name).read_bytes())
        check("the code is kept, the page is not", "immutable" in js["head"]["cache-control"] and "no-store" in page["head"]["cache-control"])

    # With the Python half gone, it says so instead of hanging.
    on.procs[0].terminate()
    on.procs[0].wait(5)
    began = time.time()
    s, got = ask("GET", "/api/_echo/x")
    check("without the Python half it says so", s == 502 and "Try again" in got["detail"] and time.time() - began < 3, f"{s} {got}")
    check("and what is in Rust still answers", ask("GET", "/api/prefs")[0] == 200)
finally:
    on.stop()

# Started the way the app does it.
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
from app.web.logbus import bus  # noqa: E402
bus.append("panel", "said before it was there")
import app.version  # noqa: E402
app.version.__version__ = "1.2.3"
os.environ["LLMSELFBOT_WEB_AT"] = "http://127.0.0.1:1"      # it asks GitHub for a newer release, and nothing here goes out
# With an account of its own, a pretend one: what it says to being asked who waits, and what happens in its chats meanwhile.
from app.core import launcher  # noqa: E402
from app.utils.paths import DATA_DIR  # noqa: E402
launcher.own_argv = lambda: [sys.executable, str(ROOT / "tests" / "contract" / "worker.py")]
(DATA_DIR / "config").mkdir(parents=True, exist_ok=True)
(DATA_DIR / "ipc").mkdir(exist_ok=True)
(DATA_DIR / "play").mkdir()
(DATA_DIR / "play" / "says.json").write_text(json.dumps({"discord_1": {"reply_check": [
    {"users": [], "paused": True, "happens": [{"t": "attention", "what": "captcha"}, {"t": "msg", "uid": "5"}, {"t": "call", "uid": "5"}]}]}}))
heard = []
half = front.start("127.0.0.1", port, lambda who, what: heard.append((who, what)))
check("the app starts it, and gets a port of its own", bool(half) and half.inner != port and len(front.SECRET) > 30)
bus.append("panel", "said to it, é \ud83d half an emoji")
bus.append("panel", "a failure", "info")
tail = [(e["text"], e["level"]) for e in bus.tail(3)]
check("it keeps the log from then on, with what was there", tail == [("said before it was there", "info"), ("said to it, é ? half an emoji", "info"), ("a failure", "info")], str(tail))
check("a question it doesn't know has an answer too", half.ask("no such thing") is None and half.ask("status") == [] and half.ask("running") == [])
(DATA_DIR / "config" / ".env").write_text("DISCORD_TOKEN_1=made.up.token\n")
check("it starts an account", (half.ask("start", child="discord_1") or {}).get("ok") is True)

# The servers people run models with are its to find and start, and the pages that are still here hear of them.
import http.server  # noqa: E402
from app.utils import localai  # noqa: E402


class Llama(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        got = json.dumps({"data": [{"id": "Tiny-Q4_K_M", "owned_by": "llamacpp"}]}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(got)))
        self.end_headers()
        self.wfile.write(got)

    def log_message(self, *_a):
        pass


with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Llama) as near:
    threading.Thread(target=near.serve_forever, daemon=True).start()
    at = f"http://127.0.0.1:{near.server_port}/v1"
    (DATA_DIR / "config" / "config.yaml").write_text(f"bot:\n  local:\n    autostart: false\n    base_url: {at}\n", encoding="utf-8")
    before = localai.server_for(at)
    half.ask("local")
    got = contract.ask(f"http://127.0.0.1:{port}", "POST", "/api/local/probe", {"base_url": at})
    began = time.time()
    while localai.server_for(at) == before and time.time() - began < 5:
        time.sleep(0.02)
    check("a server it finds is known here", (before, localai.server_for(at)) == ("ollama", "llamacpp") and b'"Tiny-Q4_K_M"' in got["raw"], str(got["raw"][:300]))
    near.shutdown()

# What is wrong is its page: what is still refused here has to get there, and that a browser was found after all.
from app.utils import apihealth  # noqa: E402


def wrong():
    return json.loads(contract.ask(f"http://127.0.0.1:{port}", "GET", "/api/health/blocking")["raw"])["issues"]


check("nobody has been refused anything", [i["title"] for i in wrong() if i["route"] == "logs"] == [], str(wrong()))
apihealth.record("rate_limit", "Rate limit reached (TPM): Limit 8000, Requested 9000", model="image")
got = [i for i in wrong() if i["route"] == "logs"]
check("what is refused here is on its page", [(i["level"], i["title"], i["detail"]) for i in got] == [
    ("warn", "Groq is rate limiting the bot", apihealth.recent()[-1]["message"])], str(got))
got = json.loads(contract.ask(f"http://127.0.0.1:{port}", "GET", "/api/config/export")["raw"])
check("it says it is the version this is", json.loads(got["text"])["version"] == "1.2.3", str(got)[:200])

# The waiting list of an account that runs is there before anybody opens the page, and the tray hears it is paused.
began = time.time()
while not (half.paused and len(heard) >= 2) and time.time() - began < 15:
    time.sleep(0.05)
check("the waiting list fills by itself, and the tray hears of a pause", half.paused == {"discord_1": True}, str(half.paused))
check("a call and being needed are said to this half, the rest is not", [(who, what["t"]) for who, what in heard] == [("discord_1", "attention"), ("discord_1", "call")], str(heard))
from app.web import attention, remote  # noqa: E402
said = []
bus.event = lambda kind, what: said.append((kind, what["id"], what["what"]))
for who, what in heard:
    remote.chat_event(who, what)
check("and it tells the person", said == [("attention", "discord_1", "captcha")], str(said))
del bus.event

half.closing = True
proc = half.proc
proc.stdin.close()
try:
    proc.wait(5)
    ended = True
except subprocess.TimeoutExpired:
    ended = False
    proc.kill()
check("it ends with the app", ended)
began = time.time()
while half.proc is not None and time.time() - began < 5:
    time.sleep(0.02)
bus.append("panel", "said when it was gone")
check("the log goes on without it", [e["text"] for e in bus.tail(5)] == ["said when it was gone"] and half.ask("status") is None and time.time() - began < 2)
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    s.listen()
    began = time.time()
    check("a port somebody else has: the panel goes on without it", front.start("127.0.0.1", s.getsockname()[1]) is None, f"{time.time() - began:.1f} s")
shutil.rmtree(box, ignore_errors=True)

print(f"\n{passed} passed, {failed} failed")
sys.exit(1 if failed else 0)
