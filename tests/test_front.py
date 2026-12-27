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

    # Many at once: each gets its own answer.
    wrong = []

    def many(n):
        for i in range(40):
            if ask("GET", f"/api/_echo/{n}-{i}")[1]["url"] != f"/api/_echo/{n}-{i}?":
                wrong.append((n, i))
    ts = [threading.Thread(target=many, args=(n,)) for n in range(12)]
    [t.start() for t in ts], [t.join() for t in ts]
    check("480 questions, 12 at a time, each with its own answer", not wrong, str(wrong[:3]))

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
    s, got = ask("GET", "/api/status")
    check("without the Python half it says so", s == 502 and "Try again" in got["detail"] and time.time() - began < 3, f"{s} {got}")
    check("and what is in Rust still answers", ask("GET", "/api/prefs")[0] == 200)
finally:
    on.stop()

# Started the way the app does it.
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
inner = front.start("127.0.0.1", port)
check("the app starts it, and gets a port of its own", bool(inner) and inner != port and len(front.SECRET) > 30)
front.start.proc.stdin.close()
try:
    front.start.proc.wait(5)
    ended = True
except subprocess.TimeoutExpired:
    ended = False
    front.start.proc.kill()
check("it ends with the app", ended)
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    s.listen()
    began = time.time()
    check("a port somebody else has: the panel goes on without it", front.start("127.0.0.1", s.getsockname()[1]) is None, f"{time.time() - began:.1f} s")
shutil.rmtree(box, ignore_errors=True)

print(f"\n{passed} passed, {failed} failed")
sys.exit(1 if failed else 0)
