"""Telegram's Bot API, made up, for control_check.py and contract.py: a bot's token, its messages, and the files in them. It reads
Markdown as Telegram does and turns away what Telegram would, and keeps what a person would see of each answer."""
import hashlib
import json
import re
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qsl, unquote

import yaml

TOKEN = "123456789:AAmade-up_tokenThatIsLongEnough0"
OWNER = 4242
SPECIAL = "_*[]()~`>#+-=|{}.!"


class Unread(Exception):
    pass


def shown(text: str, mode: str | None) -> tuple[str, list]:
    """What a person sees of it: the words, and which of them are bold, code and so on."""
    if not mode:
        return text, []
    two, out, found, open_, i = mode == "MarkdownV2", [], [], [], 0
    marks = {"*": "bold", "_": "italic", "`": "code", **({"~": "strikethrough"} if two else {})}
    while i < len(text):
        c = text[i]
        inside = open_[-1][0] if open_ else ""
        if c == "\\" and i + 1 < len(text) and (text[i + 1] in SPECIAL + "\\" if two else text[i + 1] in "_*`[") and (two or not inside.startswith("`")):
            out.append(text[i + 1])
            i += 2
            continue
        if text.startswith("```", i) and inside in ("", "```"):
            if inside:
                _, at = open_.pop()
                found.append(["pre", "".join(out[at:])])
            else:
                open_.append(("```", len(out)))
            i += 3
            continue
        if inside.startswith("`"):
            if inside == "`" and c == "`":
                _, at = open_.pop()
                found.append(["code", "".join(out[at:])])
            else:
                out.append(c)
            i += 1
            continue
        if c in marks and (two or inside in ("", c)):
            if inside == c:
                _, at = open_.pop()
                found.append([marks[c], "".join(out[at:])])
            else:
                open_.append((c, len(out)))
            i += 1
            continue
        if two and c in SPECIAL:
            raise Unread(f"Character '{c}' is reserved and must be escaped with the preceding '\\'")
        if not two and c == "[" and not inside:
            link = re.match(r"\[([^\]]*)\]\(([^)]*)\)", text[i:])
            if "]" not in text[i:]:
                raise Unread(f"Can't find end of the entity starting at byte offset {len(text[:i].encode())}")
            if link:
                out.append(link[1])
                found.append(["text_link", link[1]])
                i += link.end()
                continue
        out.append(c)
        i += 1
    if open_:
        raise Unread(f"Can't find end of the entity starting at byte offset {open_[-1][1]}")
    return "".join(out), [f for f in found if f[1]]


def form(body: bytes, edge: str) -> tuple[dict, dict]:
    """The fields of one, and its files: what each is called and what is in it."""
    fields, files = {}, {}
    for part in body.split(b"--" + edge.encode())[1:-1]:
        head, _, data = part[2:-2].partition(b"\r\n\r\n")
        head = head.decode()
        name, called = re.search(r'name="([^"]*)"', head)[1], re.search(r'filename="([^"]*)"', head)
        if called:
            files[name] = (called[1], data)
        else:
            fields[name] = data.decode()
    return fields, files


class Bot:
    """It, with one person on the other side. `said`: what the bot did that a person could see, in order."""

    def __init__(self, token: str = TOKEN):
        self.token, self.said, self.turned_away, self.menu, self.updates, self.files = token, [], [], None, [], {}
        self.more, self.number, self.message, self.at, self.quiet, self.polls = threading.Condition(), 0, 100, 1800000000, 0, 0
        #: What a method answers instead: [(method, status, description, more)], each once.
        self.instead = []
        there = self

        class Site(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            disable_nagle_algorithm = True

            def log_message(self, *_):
                pass

            def answer(self):
                body, kind = self.rfile.read(int(self.headers.get("content-length") or 0)), self.headers.get("content-type") or ""
                path, _, also = self.path.partition("?")
                path = unquote(path)
                got = re.fullmatch(r"/api\.telegram\.org/(file/)?bot([^/]+)/(.+)", path)
                if not got or got[2] != there.token:
                    return self.gives(404 if got else 500, {"ok": False, "error_code": 404, "description": "Not Found"})
                if got[1]:
                    data = there.files.get(got[3].removeprefix("photos/"))
                    return self.gives(200, data[1]) if data else self.gives(404, {"ok": False, "error_code": 404, "description": "Not Found"})
                sent, files = form(body, kind.split("boundary=")[1]) if "multipart" in kind else (dict(parse_qsl(body.decode(), keep_blank_values=True)) if "urlencoded" in kind else json.loads(body or b"{}"), {})
                status, value = there.asked(got[3], {k: loose(v) for k, v in {**dict(parse_qsl(also)), **sent}.items()}, files)
                self.gives(status, {"ok": True, "result": value} if status == 200 else {"ok": False, "error_code": status, **value})

            def gives(self, status, value):
                raw = value if isinstance(value, bytes) else json.dumps(value).encode()
                try:
                    self.send_response(status)
                    self.send_header("content-type", "application/json")
                    self.send_header("content-length", str(len(raw)))
                    self.end_headers()
                    self.wfile.write(raw)
                except OSError:
                    pass        # it went away meanwhile

            do_GET = do_POST = answer

        self._server = ThreadingHTTPServer(("127.0.0.1", 0), Site)
        self._server.daemon_threads = True
        self.url = f"http://127.0.0.1:{self._server.server_port}"
        threading.Thread(target=self._server.serve_forever, args=(0.05,), daemon=True).start()

    def stop(self):
        with self.more:
            self.token = ""
            self.more.notify_all()
        self._server.shutdown()
        self._server.server_close()

    # ── What is said to it ─────────────────────────────────────────────────────────────────────
    def update(self, **what) -> None:
        with self.more:
            self.number += 1
            self.updates.append({"update_id": self.number, **what})
            self.more.notify_all()

    def says(self, text: str = "", who: int = OWNER, **more) -> int:
        self.message += 1
        person = {"id": who, "is_bot": False, "first_name": "Zoe" if who == OWNER else "Sam"}
        m = {"message_id": self.message, "date": self.at, "chat": {"id": who, "type": "private", "first_name": person["first_name"]}, "from": person, **({"text": text} if text else {}), **more}
        if text.startswith("/"):
            m["entities"] = [{"type": "bot_command", "offset": 0, "length": len(text.split()[0])}]
        self.update(message=m)
        return self.message

    def file(self, data: bytes, name: str) -> dict:
        got = f"file{len(self.files) + 1}"
        self.files[got] = (name, data)
        return {"file_id": got, "file_unique_id": f"u{got}", "file_size": len(data)}

    def picture(self, data: bytes, **more) -> int:
        """In three sizes, as Telegram makes them: the last is the biggest."""
        small, one = self.file(b"a small one", "small.jpg"), self.file(data, "photo.jpg")
        return self.says(photo=[{**small, "width": 90, "height": 60}, {**one, "width": 900, "height": 600}], **more)

    def document(self, data: bytes, name: str, kind: str = "application/octet-stream", **more) -> int:
        return self.says(document={**self.file(data, name), "file_name": name, "mime_type": kind}, **more)

    def presses(self, data: str, under: int, who: int = OWNER) -> None:
        self.update(callback_query={"id": str(self.number + 1), "from": {"id": who, "is_bot": False, "first_name": "Zoe"}, "chat_instance": "1", "data": data,
                                    "message": {"message_id": under, "date": self.at, "chat": {"id": OWNER, "type": "private"}, "from": {"id": 1, "is_bot": True, "first_name": "Bot"}, "text": "x"}})

    # ── What it is asked ───────────────────────────────────────────────────────────────────────
    def asked(self, method: str, sent: dict, files: dict) -> tuple[int, dict]:
        with self.more:
            for i, (which, status, why, more) in enumerate(self.instead):
                if which == method:
                    del self.instead[i]
                    self.turned_away.append([method, why])
                    return status, {"description": why, **more}
        if method == "getMe":
            return 200, {"id": 1, "is_bot": True, "first_name": "Made up", "username": "made_up_bot"}
        if method == "getUpdates":
            return self.polled(sent)
        if method == "setMyCommands":
            self.menu = sent["commands"]
        if method in ("setMyCommands", "deleteWebhook"):
            return 200, True
        if method == "getFile":
            known = self.files.get(sent["file_id"])
            return (200, {"file_id": sent["file_id"], "file_unique_id": "u", "file_path": f"photos/{sent['file_id']}"}) if known else (400, {"description": "Bad Request: invalid file_id"})
        return self.does(method, sent, files)

    def polled(self, sent: dict) -> tuple[int, list]:
        until = time.monotonic() + min(float(sent.get("timeout") or 0), 30)
        with self.more:
            self.polls += 1
            offset = int(sent.get("offset") or 0)
            if offset > 0:
                self.updates = [u for u in self.updates if u["update_id"] >= offset]
            while not self.updates and self.token and time.monotonic() < until:
                self.more.wait(until - time.monotonic())
            return 200, self.updates[:int(sent.get("limit") or 100)]

    def does(self, method: str, sent: dict, files: dict) -> tuple[int, dict]:
        did, new = {"does": method}, None
        mode = sent.get("parse_mode")
        for field in ("text", "caption"):
            if field in sent:
                try:
                    words, marks = shown(str(sent[field]), mode)
                except Unread as e:
                    with self.more:
                        self.turned_away.append([method, str(e)])
                    return 400, {"description": f"Bad Request: can't parse entities: {e}"}
                if len(words) > (4096 if field == "text" else 1024):
                    return 400, {"description": "Bad Request: message is too long"}
                did[field] = words.strip()
                if not did[field] and field == "text":
                    return 400, {"description": "Bad Request: message text is empty"}
                if marks:
                    did["marks"] = marks
        media = sent.get("media")
        if isinstance(media, dict):
            did["media"] = {"type": media["type"], "caption": media.get("caption", "")}
        if sent.get("reply_markup"):
            did["buttons"] = [[b["text"], b["callback_data"]] for row in sent["reply_markup"]["inline_keyboard"] for b in row]
        if files:
            did["file"] = [[name, len(data), hashlib.sha256(data).hexdigest()[:10]] if not name.endswith(".yaml") else [name, yaml.safe_load(data)] for name, data in files.values()]
        with self.more:
            if method.startswith("send"):
                self.message += 1
                new = self.message
                did["to"] = str(sent["chat_id"])
                if str(sent.get("disable_notification", "")).lower() == "true":
                    did["quiet"] = True
            elif "message_id" in sent:
                did["message"] = int(sent["message_id"])
                new = did["message"]
            if new:
                did["number"] = new
            self.said.append(did)
            self.more.notify_all()
        if method.startswith("send") or method.startswith("edit"):
            return 200, {"message_id": new, "date": self.at, "chat": {"id": int(sent["chat_id"]), "type": "private"}, "text": did.get("text", "")}
        return 200, True


def loose(v):
    """A form's are all words: those that were something else are that again."""
    if isinstance(v, str) and v[:1] in "[{":
        try:
            return json.loads(v)
        except ValueError:
            return v
    return v


if __name__ == "__main__":
    for text, mode, want in [("*a* _b_ `c_d`", "Markdown", ("a b c_d", [["bold", "a"], ["italic", "b"], ["code", "c_d"]])), ("a\\_b", "Markdown", ("a_b", [])),
                             ("x\\.y *z*", "MarkdownV2", ("x.y z", [["bold", "z"]])), ("*a _b_*", "MarkdownV2", ("a b", [["italic", "b"], ["bold", "a b"]]))]:
        assert shown(text, mode) == want, (text, shown(text, mode))
    for text, mode in [("my_name", "Markdown"), ("a.b", "MarkdownV2"), ("a [b", "Markdown"), ("```\nx", "Markdown")]:
        try:
            shown(text, mode)
            raise AssertionError(text)
        except Unread:
            pass
    print("ok")
