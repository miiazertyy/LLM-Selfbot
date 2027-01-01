"""What an AI app gets from `--mcp`, by the Rust half against the Python one: the same lines in, a made-up panel behind them,
and every line that comes out has to be the same, as does what the panel was asked.

    python tests/contract/mcp_check.py <rust/target/debug/llmselfbot>
"""
import json
import os
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
V, CAN, WHO = ("io.modelcontextprotocol/" + k for k in ("protocolVersion", "clientCapabilities", "clientInfo"))
META = {V: "2026-07-28", CAN: {}, WHO: {"name": "new", "title": "New Client " + "é" * 50, "version": "1"}}
#: What the made-up panel does with each tool: the code, the body, and whether it comes in pieces.
PANEL = {"get_setting": (200, {"ok": True, "result": {"key": "bot.x", "note": "café 😀", "n": [1, 2.5, None, True], "deep": {"a": {}}}}, False),
         "search_settings": (200, {"ok": True, "result": {"settings": ["x" * 3000] * 4}}, True),
         "change_setting": (200, {"ok": False, "error": "That one is locked."}, False),
         "undo_change": (200, {"ok": False}, False),
         "recent_changes": (500, {"detail": "x"}, False),
         "list_personas": (404, {"detail": "not found"}, False),
         "read_persona": (200, b"<html>", False),
         "write_persona": (200, {"ok": True, "result": None}, True),
         "edit_persona": (403, {"detail": "Refused."}, False)}


def ask(method, n=1, **params):
    return {"jsonrpc": "2.0", "id": n, "method": method, "params": params}


def new(method, n=1, **params):
    return ask(method, n, _meta=META, **params)


CALLS = [new("tools/call", f"c-{name}", name=name, arguments={"key": "ünï", "value": "b"}) for name in PANEL]
OLD = [ask("initialize", 0, protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "old-client", "version": "1"}),
       {"jsonrpc": "2.0", "method": "notifications/initialized"}, ask("ping", 2), ask("tools/list", 3),
       ask("tools/call", 4, name="get_setting", arguments={"key": "a"}), ask("tools/call", 5, name="get_setting"), new("tools/list", 6), ask("server/discover", 7)]
WRONG = [b"not json", b"", b"   ", b"[1,2]", b"3", b"null", b'{"id":3,"method":"tools/list"}', b'{"jsonrpc":"1.0","id":"x","method":"ping"}', {"jsonrpc": "2.0", "id": 5, "result": {}},
         {"jsonrpc": "2.0", "id": None, "method": "ping"}, {"jsonrpc": "2.0", "id": 1.5, "method": "ping"}, {"jsonrpc": "2.0", "id": 8, "method": "ping", "params": [1]}, {"jsonrpc": "2.0", "id": 8, "method": "ping", "params": None},
         {"jsonrpc": "2.0", "id": 8, "method": 7}, {"jsonrpc": "2.0", "id": 8, "method": None}, ask("tools/list"), new("resources/list"), new("tools/call", name="send_message"), new("tools/call"), new("tools/call", name="get_setting", arguments="x"),
         new("tools/call", name="get_setting", arguments=None), ask("tools/list", _meta={**META, V: "1900-01-01"}), ask("tools/list", _meta={**META, V: 7}), ask("tools/list", _meta={V: "2026-07-28"}), ask("tools/list", _meta=[1]),
         new("server/discover"), new("tools/list")]
NAMES = [line for i, info in enumerate(({"name": "x", "title": ""}, {"title": "No Name"}, {"name": 12}, "text", None, {"name": ""})) for line in (ask("initialize", i, clientInfo=info), ask("tools/call", i, name="change_setting", arguments={}))]
#: The lines, and where the app said it is: "open", "gone" (nothing answers there), or what the file holds.
STORIES = {"a current one": (CALLS, "open"), "an older one": (OLD, "open"), "what goes wrong": (WRONG, "open"), "who it is": (NAMES, "open"), "the app was closed": (CALLS[:2], "gone"), "it was never open": (CALLS[:2], None),
           "a file cut short": (CALLS[:1], '{"host": "127.'), "a port that is none": (CALLS[:1], '{"port": "x"}'), "no host": (CALLS[:1], "no host")}

asked = []


class Panel(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_POST(self):
        b = json.loads(self.rfile.read(int(self.headers["content-length"])))
        asked.append([self.path, self.headers["x-llmselfbot"], self.headers["content-type"], self.headers["host"], b])
        code, body, pieces = PANEL[b["tool"]]
        body = body if isinstance(body, bytes) else json.dumps(body, ensure_ascii=len(body) > 1).encode()
        self.send_response(code)
        self.send_header(*(("Transfer-Encoding", "chunked") if pieces else ("Content-Length", str(len(body)))))
        self.end_headers()
        for at in range(0, len(body), 1000) if pieces else ():
            self.wfile.write(b"%x\r\n%s\r\n" % (len(body[at:at + 1000]), body[at:at + 1000]))
        self.wfile.write(b"0\r\n\r\n" if pieces else body)

    def log_message(self, *a):
        pass


def play(cmd, lines, where, port):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        if where:
            (Path(t) / "cache").mkdir()
            # 1 is nobody's.
            said = {"open": {"host": "127.0.0.1", "port": port, "pid": 1}, "gone": {"host": "127.0.0.1", "port": 1}, "no host": {"port": port}}.get(where)
            (Path(t) / "cache" / "panel.json").write_text(json.dumps(said) if said else where, encoding="utf-8")
        asked.clear()
        # A proxy for the web isn't asked for this computer.
        env = {**os.environ, "LLMSELFBOT_DATA_DIR": t, "LLMSELFBOT_VERSION": "0.0.0-dev", "http_proxy": "http://127.0.0.1:1", "HTTP_PROXY": "http://127.0.0.1:1", "no_proxy": "", "NO_PROXY": ""}
        typed = b"".join((x if isinstance(x, bytes) else json.dumps(x, ensure_ascii=i % 2 == 0).encode()) + b"\n" for i, x in enumerate(lines))
        p = subprocess.run([*cmd, "--mcp"], input=typed, capture_output=True, env=env, cwd=t, timeout=60)
        # Nothing of its own in the data folder, and only the protocol on its output.
        left = sorted(str(f.relative_to(t)) for f in Path(t).rglob("*") if f.is_file() and "panel.json" not in f.name)
        return {"out": p.stdout.replace(b"\r\n", b"\n").decode().split("\n"), "code": p.returncode, "asked": json.loads(json.dumps(asked)), "left": left}


server = ThreadingHTTPServer(("127.0.0.1", 0), Panel)
threading.Thread(target=server.serve_forever, daemon=True).start()
bad = 0
for name, (lines, where) in STORIES.items():
    theirs, ours = (play(cmd, lines, where, server.server_port) for cmd in ([sys.executable, str(ROOT / "main.py")], [str(Path(sys.argv[1]).resolve())]))
    wrong = [f"  {k}:\n    Python {json.dumps(a, ensure_ascii=False)[:700]}\n    Rust   {json.dumps(b, ensure_ascii=False)[:700]}"
             for part in theirs for k, a, b in ([(part, theirs[part], ours[part])] if not isinstance(theirs[part], list) or len(theirs[part]) != len(ours[part]) else [(f"{part} {i + 1}", *ab) for i, ab in enumerate(zip(theirs[part], ours[part]))]) if a != b]
    bad += bool(wrong)
    print(("FAIL " if wrong else "PASS ") + f"{name} ({len(theirs['out']) - 1} answers, {len(theirs['asked'])} asked)", *wrong, sep="\n")
print("the same" if not bad else f"{bad} of {len(STORIES)} are not the same")
sys.exit(bool(bad))
