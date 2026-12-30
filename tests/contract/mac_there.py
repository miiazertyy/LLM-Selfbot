"""A made-up Mac with a made-up BlueBubbles Server on it, for bridge_check.py: its HTTP and its live feed on one port, the way
BlueBubbles 1.9 answers (what app/platforms/snapchat/bluebubbles.js was read off). Whoever talks to it can't tell: Python with
the real Node runner, and the Rust app."""
import base64
import hashlib
import json
import re
import struct
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlsplit

from internet import form

ZOE, TOM, KIM, LOU, STRANGER = "zoe@made.up", "+447700900111", "kim@made.up", "+33 6 12 34 56 70", "+15550100"
TO_TOM, TO_KIM, TO_LOU, TO_STRANGER, US, TEXTS = (f"iMessage;-;{TOM}", f"iMessage;-;{KIM}", "iMessage;-;+33612345670", f"SMS;-;{STRANGER}", "iMessage;+;chat123456789", f"SMS;-;{TOM}")
#: With characters that mean something in an address, where it goes.
PASSWORD = "pass word&1#é"
#: Asked for over and over, how often being up to how long a story took.
READS = re.compile(r"GET (ping|server/info|contact|icloud/contact|chat/[^/]+/message|chat/[^/]+|message/[^/]+)$|POST message/query$")


class Mac:
    def __init__(self, at: int, picture: bytes = b""):
        #: The moment it all is at, in seconds: the same for both of the ones it is compared for.
        self.at, self.picture = at, picture
        self.info = {"os_version": "15.1", "server_version": "1.9.9", "private_api": True, "helper_connected": True, "detected_icloud": ZOE, "detected_imessage": ZOE}
        self.card = {"name": "Zoé Made-Up", "avatar": base64.b64encode(picture).decode()}
        self.book = [{"displayName": "Tom Made", "phoneNumbers": [{"address": "+44 7700 900111"}], "emails": [], "avatar": base64.b64encode(picture * 3).decode()},
                     {"firstName": "Kim", "lastName": "", "phoneNumbers": [], "emails": [{"address": "Kim@made.up"}]}, {"displayName": "Nobody", "phoneNumbers": []}, {"nickname": "Lou", "phoneNumbers": [LOU]}]
        self.groups = {US: {"displayName": "", "participants": [{"address": a} for a in (TOM, KIM, "+33612345670")]}}
        self.kept, self.files, self.mid, self.lock = {}, {}, 0, threading.RLock()
        #: What it won't do: {the start of what is asked: [status, why, how often, and only with these words]}. And who has no iMessage.
        self.refuse, self.only_sms = {}, {STRANGER}
        self._did, self.feeds, self.taken, self.looked, self.password, self.echoes = [], [], 0, 0, PASSWORD, True
        mac = self

        class Site(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            disable_nagle_algorithm = True

            def log_message(self, *_):
                pass

            def asked(self):
                mac.answers(self)

            do_GET = do_POST = do_DELETE = asked

        class Server(ThreadingHTTPServer):
            daemon_threads, request_queue_size = True, 64

            def handle_error(self, *_):     # gone in the middle
                pass

        self.server = Server(("127.0.0.1", 0), Site)
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
        self.env = {"IMESSAGE_SERVER_1": f"http://127.0.0.1:{self.port}", "IMESSAGE_PASSWORD_1": PASSWORD}

    # ── What is in its Messages ──

    def message(self, chat: str, text: str = "", who: str = "", mine: bool = False, ago: float | None = None, media=(), **more) -> dict:
        """One, by its chat's other person unless it says who."""
        with self.lock:
            self.mid += 1
            guid = more.pop("guid", f"{'S' if mine else 'M'}-{self.mid}")
            files = []
            for i, (name, kind, data) in enumerate(media):
                self.files[f"at-{guid}-{i}"] = (kind, data)
                files.append({"guid": f"at-{guid}-{i}", "mimeType": kind, "transferName": name, "totalBytes": len(data)})
            when = int(time.time() * 1000) if ago is None else int((self.at - ago) * 1000)
            by = who or chat.split(";")[2]
            m = {"guid": guid, "chat": chat, "text": text, "isFromMe": mine, "dateCreated": when, "handle": None if mine else {"address": by, "service": chat.split(";")[0]}, "attachments": files, "itemType": 0, "error": 0, **more}
            self.kept[guid] = m
            return m

    def knew(self, guids: list, ago: float, chats: dict):
        """It was here before: how far it had come, and whom it knew."""
        self.people.mkdir(parents=True)
        (self.people / "seen_1.json").write_text(json.dumps({"at": (self.at - ago) * 1000, "guids": guids}))
        (self.people / "contacts_1.json").write_text(json.dumps(chats))

    def chat(self, guid: str, people: bool) -> dict:
        c = {"guid": guid, "chatIdentifier": guid.split(";")[2], "style": 43 if ";+;" in guid else 45, "displayName": ""}
        if guid in self.groups:
            c.update(self.groups[guid])
        elif people:
            c["participants"] = [{"address": c["chatIdentifier"]}]
        if not people:
            c.pop("participants", None)
        return c

    def shown(self, m: dict, people: bool = False, chat: bool = True) -> dict:
        """As BlueBubbles gives it: where it was asked for of one chat it doesn't say of which."""
        out = {k: v for k, v in m.items() if k != "chat"}
        if chat:
            out["chats"] = [self.chat(m["chat"], people)]
        return out

    def comes(self, m: dict, **more):
        """Somebody wrote it, and it says so at once."""
        self.says("new-message", {**self.shown(m), **more})

    # ── Its live feed ──

    def says(self, name: str, what):
        # Nobody may be listening yet: they look for themselves then.
        for feed in list(self.feeds):
            self._frame(feed, "42" + json.dumps([name, what]))

    def _frame(self, sock, text: str, kind: int = 1):
        raw = text.encode()
        head = bytes([0x80 | kind]) + (bytes([len(raw)]) if len(raw) < 126 else struct.pack(">BH", 126, len(raw)) if len(raw) < 65536 else struct.pack(">BQ", 127, len(raw)))
        with self.lock:
            try:
                sock.sendall(head + raw)
            except OSError:
                pass

    def hangs_up(self):
        """Every connection breaks off, with no goodbye."""
        with self.lock:
            feeds, self.feeds = self.feeds, []
        for sock in feeds:
            try:
                sock.shutdown(2)
            except OSError:
                pass

    def _feed(self, r, right: bool):
        key = r.headers["sec-websocket-key"]
        yes = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        r.wfile.write(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {yes}\r\n\r\n".encode())
        r.close_connection = True
        self._frame(r.connection, "0" + json.dumps({"sid": "made-up", "upgrades": [], "pingInterval": 9_000_000, "pingTimeout": 20000}))
        try:
            while True:
                one, two = r.rfile.read(2)
                n = two & 127
                n = struct.unpack(">H", r.rfile.read(2))[0] if n == 126 else struct.unpack(">Q", r.rfile.read(8))[0] if n == 127 else n
                mask = r.rfile.read(4)
                said = bytes(b ^ mask[i % 4] for i, b in enumerate(r.rfile.read(n))).decode("utf-8", "replace")
                if one & 15 == 8:
                    return self._frame(r.connection, "", 8)
                if said == "40":
                    # It takes everybody in and only then looks at the password.
                    self._frame(r.connection, '40{"sid":"made-up"}')
                    self._frame(r.connection, "2")
                    if not right:
                        return self._frame(r.connection, "41")
                    with self.lock:
                        self.feeds.append(r.connection)
                        self.taken += 1
                elif said == "3":
                    self.pongs = getattr(self, "pongs", 0) + 1
        except (OSError, ValueError, struct.error):
            pass
        finally:
            with self.lock:
                self.feeds = [f for f in self.feeds if f is not r.connection]

    # ── What it is asked ──

    def did(self) -> list:
        with self.lock:
            return json.loads(json.dumps(self._did))

    def answers(self, r):
        at = urlsplit(r.path)
        q = {k: v[0] for k, v in parse_qs(at.query, keep_blank_values=True).items()}
        right = q.pop("password", None) == self.password
        if at.path == "/socket.io/":
            return self._feed(r, right)
        raw = r.rfile.read(int(r.headers.get("content-length") or 0))
        kind = r.headers.get("content-type") or ""
        body = form(raw) if "multipart" in kind else json.loads(raw) if raw else {}
        path = unquote(at.path.removeprefix("/api/v1/"))
        # A chat's own name has none, and what it is asked for has.
        parts = at.path.removeprefix("/api/v1/").split("/")
        status, said, why = (401, None, "Unauthorized") if not right else self._refused(path, body) or (200, *self._does(r.command, [unquote(p) for p in parts], q, body))
        with self.lock:
            asked = f"{r.command} {at.path.removeprefix('/api/v1/')}"
            self.looked += right and path == "message/query"
            if right and not READS.match(asked):
                self._did.append({"_": path if path in ("message/text", "message/attachment", "chat/new") else parts[-1], "ask": f"{r.command} {path}", "with": {**q, **body, **({"tempGuid": body["tempGuid"][:5]} if "tempGuid" in body else {})}, **({"no": status} if status != 200 else {})})
        if isinstance(said, tuple):
            return self._reply(r, 200, *said)
        out = {"status": status, "message": why or "Success", **({"data": said} if status == 200 else {"error": {"type": "Made up", "error": why}})}
        self._reply(r, status, "application/json", json.dumps(out).encode())

    def _reply(self, r, status, kind, raw):
        r.send_response(status)
        r.send_header("content-type", kind)
        r.send_header("content-length", str(len(raw)))
        r.end_headers()
        r.wfile.write(raw)

    def _refused(self, path, body):
        with self.lock:
            for start, left in self.refuse.items():
                if path.startswith(start) and left[2] and left[3:] in ([], [body.get("message")]):
                    left[2] -= 1
                    return left[0], None, left[1]
        return None

    def _does(self, how: str, p: list, q: dict, body: dict) -> tuple:
        mine = lambda chat, text, **more: self._sent(self.message(chat, text, mine=True, **more))
        match [how, *p]:
            case ["GET", "ping"]:
                return "pong", ""
            case ["GET", "server", "info"]:
                return self.info, ""
            case ["GET", "contact"]:
                return ([b if q.get("extraProperties") else {k: v for k, v in b.items() if k != "avatar"} for b in self.book]), ""
            case ["GET", "icloud", "contact"]:
                return self.card, ""
            case ["GET", "handle", "availability", "imessage"]:
                return {"available": q["address"] not in self.only_sms}, ""
            case ["POST", "message", "query"]:
                with self.lock:
                    all_ = sorted((m for m in self.kept.values() if m["dateCreated"] >= body["after"]), key=lambda m: m["dateCreated"])
                return [self.shown(m, True) for m in all_[: body["limit"]]], ""
            case ["GET", "chat", chat, "message"]:
                with self.lock:
                    all_ = sorted((m for m in self.kept.values() if m["chat"] == chat), key=lambda m: -m["dateCreated"])
                return [self.shown(m, chat=False) for m in all_[: int(q["limit"])]], ""
            case ["GET", "chat", chat]:
                return self.chat(chat, True), ""
            case ["GET", "message", guid]:
                return self.shown(self.kept[guid]), ""
            case ["GET", "attachment", guid, "download"]:
                return self.files[guid], ""
            case ["POST", "message", "text"]:
                more = {"threadOriginatorGuid": body["selectedMessageGuid"]} if body.get("selectedMessageGuid") else {}
                return mine(body["chatGuid"], body["message"], **more), ""
            case ["POST", "message", "attachment"]:
                return mine(body["chatGuid"], "\ufffc", media=[(body["name"], "audio/mpeg" if body["name"].endswith("mp3") else "image/png", b"x")]), ""
            case ["POST", "chat", "new"]:
                chat = f"{body['service']};-;{body['addresses'][0]}"
                return {**self.chat(chat, True), "messages": [mine(chat, body["message"])] if body.get("message") else []}, ""
            case ["POST", "message", "react"]:
                return {"guid": "reacted"}, ""
            case ["POST", "message", guid, "edit"]:
                with self.lock:
                    m = self.kept[guid]
                    m.update(text=body["editedMessage"], dateEdited=int(time.time() * 1000))
                self.says("updated-message", self.shown(m))
                return self.shown(m), ""
            case ["POST", "message", guid, "unsend"]:
                with self.lock:
                    m = self.kept[guid]
                    m.update(text="", dateRetracted=int(time.time() * 1000))
                self.says("updated-message", self.shown(m))
                return self.shown(m), ""
        return None, ""

    def _sent(self, m: dict) -> dict:
        """It went, which it says to everybody listening before it answers."""
        if self.echoes:
            self.comes(m)
        return self.shown(m, True)

    def stop(self):
        self.hangs_up()
        self.server.shutdown()
        self.server.server_close()
