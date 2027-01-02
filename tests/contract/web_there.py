"""What the made-up sites of bridge_check.py have in common (reddit_there.py, x_there.py, insta_there.py, tiktok_there.py). A real Chrome is sent here for every
address there is (--host-resolver-rules), and nowhere else.

What is drawn is drawn by a script in the page out of `state`, and changes while it is open. What the account does there is kept in
`did`."""
import json
import ssl
import threading
import time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

import mail_there

PASSWORD, DIGITS = "made up 9", "424242"
HERE = Path(__file__).parent


def when(at):
    return datetime.fromtimestamp(at, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")


def opens(folder: Path, answers) -> tuple:
    """A server for every https:// address there is, and what has Chrome take it for all of them. `answers`: what it does when it is
    asked something."""
    mail_there.certificate(folder)
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(folder / "cert.pem")

    class Door(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def setup(self):
            self.request.settimeout(40)
            self.request.do_handshake()
            super().setup()

        def log_message(self, *_):
            pass

        def do_GET(self):
            answers(self, None)

        def do_POST(self):
            answers(self, json.loads(self.rfile.read(int(self.headers["Content-Length"]))))

    class Server(ThreadingHTTPServer):
        daemon_threads = True

        def handle_error(self, *_):     # a page that was closed
            pass

    door = Server(("127.0.0.1", 0), Door)
    door.socket = tls.wrap_socket(door.socket, server_side=True, do_handshake_on_connect=False)
    threading.Thread(target=door.serve_forever, daemon=True).start()
    return door, "\n".join(["--headless=new", f"--host-resolver-rules=MAP * 127.0.0.1:{door.server_port}", "--ignore-certificate-errors", "--no-proxy-server"])


class Site:
    #: Its script, what its pages are called, and the cookie of somebody who is signed in.
    script, title, cookie = "", "", ("", "")

    def __init__(self, folder: Path, me: str, picture: bytes, at: float):
        self.me, self.picture, self.did, self.asked, self.n = me, picture, [], [], 0
        #: What the next things that are done there are answered with, when that isn't "fine".
        self.says = []
        self.signed_in, self.captcha, self.odd = True, False, ""
        self.app = "\n".join((HERE / n).read_text(encoding="utf-8") for n in ("web_there.js", self.script)) + "\nruns();"
        self.moved = threading.Condition()
        self.begins(at)
        self.door, self.chrome = opens(folder, self.answers)
        self.port = self.door.server_port

    def message(self, who, text="", at=None, **more):
        self.n += 1
        return {"id": f"e{self.n}", "by": who, "text": text, "at": when(at or time.time()), **more}

    # ── What a story has happen ──

    def tell(self, **what):
        """`say`: {room, by, text, image, link, ago}. Everything else is set as it is."""
        with self.moved:
            for m in what.pop("say", []):
                room = m.pop("room", None) or self.with_(m["by"])
                r = self.rooms[room]
                r["messages"].append(self.message(m.pop("by"), m.pop("text", ""), time.time() - m.pop("ago", 0), **m))
                # One who is looking at it has read it.
                r["unread"] = self.open != room
            for k, v in what.items():
                if isinstance(getattr(self, k), list) and isinstance(v, list):
                    getattr(self, k).extend({**x, "at": when(time.time() - x.get("ago", 60))} if isinstance(x, dict) else x for x in v)
                else:
                    setattr(self, k, v)
            self.changed()

    open = None

    def changed(self):
        self.version += 1
        self.moved.notify_all()

    version = 0

    # ── The site ──

    def file(self, path, mine, query):
        """What isn't a page: what it is, its kind and its headers, or only what it is when that is JSON."""

    def head(self, path):
        """What is in a page before it is drawn."""
        return ""

    def answers(self, door, body):
        u = urlsplit(door.path)
        mine = f"{self.cookie[0]}=" in (door.headers.get("Cookie") or "")
        more, kind = [], "application/json"
        if u.path == "/there/wait":
            with self.moved:
                self.moved.wait_for(lambda: self.version > int(parse_qs(u.query)["n"][0]), 20)
                out = self.state(mine)
        elif u.path == "/there/do":
            with self.moved:
                out = self.done(body, more)
                self.changed()
        elif u.path.endswith((".png", ".jpg")):
            out, kind, more = self.picture, "image/png", [("Access-Control-Allow-Origin", "*")]
        elif u.path == "/favicon.ico":
            out, kind = b"", "image/x-icon"
        elif file := self.file(u.path, mine, parse_qs(u.query)):
            out, kind, more = file if isinstance(file, tuple) else (file, kind, more)
        else:
            # Google's own Chrome asks Google for things by itself, and is sent here too.
            if (door.headers.get("Host") or "").split(":")[0].endswith(self.cookie[1].lstrip(".")):
                self.asked.append(u.path)
            with self.moved:
                # Nobody who isn't the account comes in by the front door.
                if self.lets_in(u.path) and self.signed_in and not mine:
                    mine, more = True, [self.lets()]
                out, kind = f"<!doctype html><html lang=en><meta charset=utf-8><title>{self.title}</title><body>{self.head(u.path)}<script>const first = {json.dumps(self.state(mine)).replace('<', chr(92) + 'u003c')};\n{self.app}</script>", "text/html; charset=utf-8"
        data = out if isinstance(out, bytes) else (out if isinstance(out, str) else json.dumps(out)).encode()
        door.send_response(200)
        for k, v in [("Content-Type", kind), ("Content-Length", str(len(data))), *more]:
            door.send_header(k, v)
        door.end_headers()
        door.wfile.write(data)

    def lets_in(self, path):
        return path == "/"

    def lets(self):
        return "Set-Cookie", f"{self.cookie[0]}=made-up; Path=/; Domain={self.cookie[1]}; Secure; Max-Age=86400"

    def done(self, b, more):
        what = b.pop("do")
        if what == "open":          # only what it has in front of it
            self.open = b["room"]
            if b["room"] in self.rooms:
                self.rooms[b["room"]]["unread"] = False
            return {}
        if what == "login":
            return self.login(b, more)
        if self.says and what in self.says[0][0]:
            say = self.says.pop(0)[1]
            self.did.append({"did": "refused", "what": what, "says": say})
            return {"says": say}
        self.did.append({"did": what, **b})
        return self.does(what, b) or {}

    def stop(self):
        self.door.shutdown()
        self.door.server_close()
