"""A made-up Reddit for bridge_check.py: its chats, inbox, threads, profiles, the page to post from and the one to sign in on, in
the shape Reddit's have. A real Chrome is sent here for every address there is (--host-resolver-rules), and nowhere else.

What is drawn is drawn by a script in the page out of `state`, in shadow roots where Reddit has them, and changes while it is
open. What the account does there is kept in `did`."""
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
APP = (Path(__file__).with_name("reddit_there.js")).read_text(encoding="utf-8")


def when(at):
    return datetime.fromtimestamp(at, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")


class Site:
    def __init__(self, folder: Path, me: str, picture: bytes, at: float):
        self.me, self.picture, self.did, self.asked, self.n = me, picture, [], [], 0
        #: What the next things that are done there are answered with, when that isn't "fine".
        self.says = []
        #: `hidden`: nobody else sees the account at all, or ("said") only not what it says.
        self.signed_in, self.hidden, self.asks_digits, self.last = True, False, False, at
        self.rooms = {"!lou": self.room("lou_l", "See you then", at - 90000), "!grp": {**self.room("bea_b", "hi all", at - 80000), "name": "Soup club", "people": ["bea_b", "lou_l"]}, "!red": {**self.room("reddit", "Welcome to Reddit", at - 70000), "name": "Reddit"}}
        self.posts, self.comments, self.inbox, self.follows, self.captcha, self.odd = [], [], [], [], False, ""
        self.moved = threading.Condition()
        mail_there.certificate(folder)
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(folder / "cert.pem")
        site = self

        class Door(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def setup(self):
                self.request.settimeout(40)
                self.request.do_handshake()
                super().setup()

            def log_message(self, *_):
                pass

            def do_GET(self):
                site.answers(self, None)

            def do_POST(self):
                site.answers(self, json.loads(self.rfile.read(int(self.headers["Content-Length"]))))

        class Server(ThreadingHTTPServer):
            daemon_threads = True

            def handle_error(self, *_):     # a page that was closed
                pass

        self.door = Server(("127.0.0.1", 0), Door)
        self.door.socket = tls.wrap_socket(self.door.socket, server_side=True, do_handshake_on_connect=False)
        self.port = self.door.server_port
        threading.Thread(target=self.door.serve_forever, daemon=True).start()
        self.chrome = "\n".join(["--headless=new", f"--host-resolver-rules=MAP * 127.0.0.1:{self.port}", "--ignore-certificate-errors", "--no-proxy-server"])

    def room(self, who, first="", at=0):
        return {"name": who, "people": [who], "unread": False, "invite": False, "messages": [self.message(who, first, at)] if first else []}

    def message(self, who, text="", at=None, **more):
        self.n += 1
        return {"id": f"e{self.n}", "by": who, "text": text, "at": when(at or time.time()), **more}

    # ── What a story has happen ──

    def tell(self, **what):
        """`say`: {room, by, text, image, link, ago}. Everything else is set as it is."""
        with self.moved:
            for m in what.pop("say", []):
                room = m.pop("room", None) or next((k for k, r in self.rooms.items() if r["people"] == [m["by"]]), None)
                if room is None:
                    room = f"!{m['by'][:3]}"
                    self.rooms[room] = self.room(m["by"])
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

    def state(self, mine):
        hide = self.hidden and not mine
        return {"me": self.me if mine else "", "version": self.version, "rooms": self.rooms, "posts": [p for p in self.posts if not (hide and p["author"] == self.me)], "comments": [c for c in self.comments if not (hide and c["author"] == self.me)],
                "inbox": self.inbox, "follows": self.follows, "captcha": self.captcha, "odd": self.odd}

    # ── The site ──

    def answers(self, door, body):
        u = urlsplit(door.path)
        mine = "reddit_session=" in (door.headers.get("Cookie") or "")
        more, kind = [], "application/json"
        if u.path == "/there/wait":
            with self.moved:
                self.moved.wait_for(lambda: self.version > int(parse_qs(u.query)["n"][0]), 20)
                out = self.state(mine)
        elif u.path == "/there/do":
            with self.moved:
                out = self.does(body, more)
                self.changed()
        elif u.path.endswith(".png"):
            out, kind, more = self.picture, "image/png", [("Access-Control-Allow-Origin", "*")]
        elif u.path.endswith("/about.json"):
            out = {"message": "Not Found", "error": 404} if self.hidden is True and not mine else {"kind": "t2", "data": {"name": self.me}}
        elif u.path == "/favicon.ico":
            out, kind = b"", "image/x-icon"
        else:
            self.asked.append(u.path)
            with self.moved:
                # Nobody who isn't the account comes in by the front door.
                if u.path == "/" and self.signed_in and not mine:
                    mine, more = True, [self.cookie()]
                out, kind = f"<!doctype html><html lang=en><meta charset=utf-8><title>Reddit</title><body><script>const first = {json.dumps(self.state(mine)).replace('<', chr(92) + 'u003c')};\n{APP}</script>", "text/html; charset=utf-8"
        data = out if isinstance(out, bytes) else (out if isinstance(out, str) else json.dumps(out)).encode()
        door.send_response(200)
        for k, v in [("Content-Type", kind), ("Content-Length", str(len(data))), *more]:
            door.send_header(k, v)
        door.end_headers()
        door.wfile.write(data)

    def cookie(self):
        return "Set-Cookie", "reddit_session=made-up; Path=/; Domain=reddit.com; Secure; Max-Age=86400"

    def does(self, b, more):
        what = b.pop("do")
        if what == "open":          # only what it has in front of it
            self.open = b["room"]
            if b["room"] in self.rooms:
                self.rooms[b["room"]]["unread"] = False
            return {}
        if what == "login":
            self.did.append({"did": "login", "name": b["name"], "right": b["password"] == PASSWORD, **({"digits": b["digits"]} if b.get("digits") else {})})
            if b["password"] != PASSWORD:
                return {"error": "Invalid username or password."}
            if self.asks_digits and not b.get("digits"):
                return {"digits": True}
            if self.asks_digits and self.asks_digits is not True and b["digits"] != self.asks_digits:
                return {"error": "That code is not right."}
            more.append(self.cookie())
            return {"in": True}
        if self.says and what in self.says[0][0]:
            say = self.says.pop(0)[1]
            self.did.append({"did": "refused", "what": what, "says": say})
            return {"says": say}
        self.did.append({"did": what, **b})
        if what == "send":
            room = b["room"]
            if room.startswith("new:"):
                who = room[4:]
                room = f"!{who[:3]}"
                self.rooms[room] = self.room(who)
            self.rooms[room]["messages"].append(self.message(self.me, b["text"], image="https://i.redd.it/sent.png" if b.get("file") else ""))
            return {"room": room}
        if what == "invite":
            if b["yes"]:
                self.rooms[b["room"]]["invite"] = False
            else:
                del self.rooms[b["room"]]
        if what == "comment":
            self.n += 1
            self.comments.append({"id": f"mine{self.n}", "post": b["post"], "under": b.get("under", ""), "author": self.me, "text": b["text"], "at": when(time.time())})
        if what == "post":
            self.n += 1
            sub = b["to"] or f"u_{self.me}"
            self.posts.append({"id": f"new{self.n}", "sub": sub, "author": self.me, "title": b["title"], "text": b["text"], "at": when(time.time())})
            return {"at": f"/r/{sub}/comments/new{self.n}/made_up/"}
        if what in ("follow", "join"):
            self.follows = [f for f in self.follows if f != b["who"]] if b["who"] in self.follows else [*self.follows, b["who"]]
        return {}

    def stop(self):
        self.door.shutdown()
        self.door.server_close()
