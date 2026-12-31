"""A made-up internet for contract.py: every https:// address both apps ask becomes a path on this server, the name of the
site first (rust/src/http.rs, panel.py). What it answers depends on the key and the model it is sent, and it keeps what it
was asked, so the two halves have to ask for the same things in the same way."""
import base64
import hashlib
import io
import json
import math
import re
import sys
import socket
import struct
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qsl

import pages
from nearby import Nearby

# The headers that say who is asking. The rest is up to whatever writes the request.
NEAR = re.compile(r"(127\.0\.0\.1|localhost):\d+|huggingface\.co|hf\.co|cdn-avatars\.huggingface\.co|storage\.example")
WHO = ("authorization", "x-api-key", "anthropic-version", "xi-api-key", "content-type", "x-mine", "x-other", "x-goog-api-key", "cartesia-version", "model", "referer", "cookie")


def models(*names, **more):
    return {"object": "list", "data": [{"id": n, "object": "model", **more} for n in names]}


LISTS = {
    "api.groq.com": {"object": "list", "data": [
        {"id": "whisper-large-v3-turbo", "owned_by": "OpenAI", "active": True, "context_window": 448, "max_completion_tokens": 448},
        {"id": "openai/gpt-oss-120b", "owned_by": "OpenAI", "active": True, "context_window": 131072, "max_completion_tokens": 65536},
        {"id": "qwen/qwen3.8-27b", "owned_by": "Alibaba Cloud"}, {"id": "gone-model", "owned_by": "x", "active": False},
        {"id": "new-vl-é", "active": 1, "context_window": None}, {"id": ""}, {"id": "canopylabs/orpheus-v1-english", "active": True}]},
    "api.openai.com": models("gpt-5.5", "gpt-4o-mini-transcribe", "tts-1", "text-embedding-3-small", "o3", "gpt-image-2", "davinci-002"),
    "api.anthropic.com": models("claude-made-up-1", "claude-made-up-2"),
    "generativelanguage.googleapis.com": models("models/gemini-3.8-flash", "models/gemini-3.8-flash-tts", "models/text-embedding-9", "gemma-3-1b"),
    "openrouter.ai": models("z/last:free", "a/first", "a/first-vl"),
    "api.mistral.ai": models("mistral-large", "voxtral-mini-tts-3-0", "voxtral-small", "pixtral-12b"),
    "api.together.xyz": [{"id": "made/llama-4-scout"}, {"id": None}, "text", {"name": "x"}],
    "api.deepinfra.com": {"data": None},
    "api.cohere.ai": {"models": []},
    "api.elevenlabs.io": [{"model_id": "eleven_v3", "can_do_text_to_speech": True}, {"model_id": "scribe_v2", "can_do_text_to_speech": False}, {"model_id": "eleven_new"}, 5],
    "mine.example": models("mine-chat", "mine-whisper", "odd-tts"),
    "quiet.example": models(),
}
HEADERS = {
    "api.groq.com": {"x-ratelimit-limit-requests": "1000", "x-ratelimit-remaining-requests": "998", "x-ratelimit-reset-requests": "2m52.8s",
                     "x-ratelimit-limit-tokens": "8000", "x-ratelimit-remaining-tokens": "7990"},
    "api.openai.com": {"x-ratelimit-limit-requests": "500", "x-ratelimit-remaining-requests": "499", "x-ratelimit-limit-tokens": "30000", "x-ratelimit-remaining-tokens": "29000"},
    "api.anthropic.com": {"anthropic-ratelimit-requests-limit": "50", "anthropic-ratelimit-requests-remaining": "49",
                          "anthropic-ratelimit-input-tokens-limit": "30000", "anthropic-ratelimit-input-tokens-remaining": "x"},
    "api.mistral.ai": {"x-ratelimitbysize-limit-minute": "500000", "x-ratelimitbysize-remaining-minute": "499000.0", "x-ratelimitbysize-limit-month": "1000000000"},
    "api.cerebras.ai": {"x-ratelimit-limit-requests-day": "14400", "x-ratelimit-remaining-requests-day": "14399", "x-tokenlimit-limit": "9"},
}
#: What a site answers with whoever asks, and no key.
ACCOUNTS = {
    "api.github.com/repos/miiazertyy/LLM-Selfbot/releases/latest": {"tag_name": "v9.9.9", "body": "made up"},
    "openrouter.ai/api/v1/key": {"data": {"is_free_tier": True, "limit": 10, "limit_remaining": 7.25, "usage": 2.75, "usage_daily": 0, "usage_monthly": 1.5,
                                          "free_model_daily_requests": {"limit": 50, "remaining": 41}}},
    "api.deepseek.com/user/balance": {"is_available": False, "balance_infos": [{"currency": "CNY", "total_balance": "110.50", "granted_balance": "10", "topped_up_balance": "x"}]},
    "api.elevenlabs.io/v1/user/subscription": {"tier": "free_trial", "character_count": 1200, "character_limit": 10000, "next_character_count_reset_unix": 1802592000},
}


def seen(url: str) -> str:
    """A picture that is sent along, by what is on it: two packers never write quite the same bytes."""
    from PIL import Image
    kind, _, raw = url.partition(";base64,")
    try:
        with Image.open(io.BytesIO(base64.b64decode(raw))) as im:
            four = im.convert("RGB").resize((2, 2), Image.Resampling.BOX)
            return f"{kind}, {im.format} {im.width}x{im.height}, {[[(c + 16) // 32 for c in four.getpixel((x, y))] for y in (0, 1) for x in (0, 1)]}"
    except OSError:
        return url


class Server(ThreadingHTTPServer):
    # It is every server on this computer at once, and the app asks them all in the same moment. With room for five to
    # wait, as it comes, the sixth is told nothing and tries again a second later.
    request_queue_size = 128

    def handle_error(self, request, client_address):
        # One that is stopped lets go of its connections, which Windows calls an error.
        if not isinstance(sys.exc_info()[1], ConnectionError):
            super().handle_error(request, client_address)


class Internet:
    def __init__(self, near: dict | None = None, sites: dict | None = None, github=None):
        #: Community profiles' GitHub (community.py), for the groups about them.
        self.github = None
        if github:
            from community import GitHub
            self.github = GitHub(github)
            if github is not True:
                self.github.now(*github)
        #: What other answers a story gets than everyone else: {address: [status, what, and what is said of it]}, or [] for none at all.
        self.sites = sites or {}
        self.asked, self._lock = [], threading.Lock()
        #: How many it is answering, and when it last had.
        self.busy, self.last = 0, 0.0
        #: How many questions have to be in before any is answered, for ones that are asked at the same time.
        self.hold = 0
        web = self

        class Site(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            # Its head and what is in it go out in two pieces: held back, the second would come 40 ms late.
            disable_nagle_algorithm = True

            def log_message(self, *_):
                pass

            def answer(self):
                with web._lock:
                    web.busy += 1
                try:
                    self.answers()
                finally:
                    with web._lock:
                        web.busy, web.last = web.busy - 1, time.monotonic()

            def answers(self):
                body = self.rfile.read(int(self.headers.get("content-length") or 0))
                host, _, path = self.path.lstrip("/").partition("/")
                if web.near and host in ("_up", "_opened", "_create", "_ran"):
                    return self.program(host, json.loads(body))
                kind = self.headers.get("content-type") or ""
                sent = form(body) if "multipart" in kind else dict(parse_qsl(body.decode())) if "urlencoded" in kind else {"sound": len(body)} if kind.startswith("audio/") else json.loads(body) if body else None
                a_page = pages.is_page(host)
                hub = web.github if web.github and web.github.ITS.fullmatch(host) else None
                with web._lock:
                    web.asked.append({"ask": f"{self.command} {host}/{path}", "who": {h: self.headers[h].split("; boundary")[0] for h in (hub.WHO if hub else pages.who(host) if a_page else WHO) if self.headers.get(h)}, **({"sent": hub.told(path, sent) if hub else sent} if sent else {})})
                    if a_page:
                        web.asked[-1]["time"] = sum(a["ask"] == web.asked[-1]["ask"] for a in web.asked)
                until = time.monotonic() + 5
                while len(web.asked) < web.hold and time.monotonic() < until:
                    time.sleep(0.002)
                other = web.sites.get(f"{host}/{path}")
                got = hub.answer(self.command, host, path, sent, {k.lower(): v for k, v in self.headers.items()}) if hub else (tuple(other) if len(other) > 2 else (*other, {}) if other else None) if other is not None else web.near.answer(self.command, host, path, sent, {k.lower(): v for k, v in self.headers.items()}) if web.near and NEAR.fullmatch(host) else pages.page(host, path, sent, {k.lower(): v for k, v in self.headers.items()}) if a_page else web.site(host, path, sent, " ".join(self.headers[h] for h in ("authorization", "x-api-key", "xi-api-key", "x-goog-api-key", "x-mine") if self.headers.get(h)),
                               self.headers.get("user-agent") or "")
                if got is None:
                    # Hung up on, with no answer at all.
                    self.close_connection = True
                    return
                if not isinstance(got, tuple):
                    return self.bit_by_bit(got)
                status, value, more = got
                raw = value if isinstance(value, bytes) else value.encode() if isinstance(value, str) else json.dumps(value).encode()
                self.send_response(status)
                for k, v in {"content-type": "text/html" if isinstance(value, str) else "application/json", "content-length": str(len(raw)), **more}.items():
                    self.send_header(k, v)
                self.end_headers()
                self.wfile.write(raw)
                # Said to be longer than it is: the rest never comes.
                self.close_connection = self.close_connection or int(more.get("content-length", len(raw))) != len(raw)

            def bit_by_bit(self, pieces):
                self.send_response(200)
                self.send_header("content-type", "application/x-ndjson")
                self.send_header("connection", "close")
                self.end_headers()
                try:
                    for p in pieces:
                        self.wfile.write((p if isinstance(p, str) else json.dumps(p)).encode() + b"\n")
                except OSError:
                    pass        # stopped listening

            def program(self, what, value):
                """One of programs.py, which says what it was asked to do. A server stays on the line for as long as it runs."""
                near = web.near
                if what == "_up":
                    with web._lock:
                        web.asked.append({"ask": "a program started", "sent": {k: v for k, v in value.items() if k != "models"}})
                        web.lines.append(self.connection)
                    near.up[value["port"]] = value
                    try:
                        while self.connection.recv(100):
                            pass
                    except OSError:
                        pass
                    if near.up.get(value["port"]) is value:
                        del near.up[value["port"]]
                    self.close_connection = True
                    return
                with web._lock:
                    web.asked.append({"ask": f"a program {what[1:]}", "sent": value})
                if what == "_create":
                    near.ollama[value["model"]] = {"size": value["size"]}
                self.send_response(204)
                self.send_header("connection", "close")
                self.end_headers()
                self.close_connection = True

            do_GET = do_POST = do_DELETE = do_PATCH = answer

        self._server = Server(("127.0.0.1", 0), Site)
        self._server.daemon_threads = True
        self.at = f"127.0.0.1:{self._server.server_port}"
        #: This computer's own servers and Hugging Face, for the groups about them, and the programs that are on the line.
        self.near, self.lines = Nearby(self.at, near["there"]) if near else None, []
        threading.Thread(target=self._server.serve_forever, args=(0.05,), daemon=True).start()

    def stop(self):
        for line in self.lines:
            try:
                line.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
        self._server.shutdown()
        self._server.server_close()

    def still(self, secs: float) -> bool:
        """Nobody has asked it anything for so long."""
        return not self.busy and time.monotonic() - self.last > secs

    def told(self) -> list:
        """What it was asked, in an order that is always the same: some are asked side by side."""
        def tidy(a):
            if "messages" not in (a.get("sent") or {}):
                # Which of its fields comes first says nothing here either.
                return {**a, "sent": dict(sorted(a["sent"].items()))} if "response_format" in (a.get("sent") or {}) else a
            # Which of its fields comes first says nothing, the tools are the same each time, and a change's number never is.
            for m in a["sent"]["messages"]:
                for part in m["content"] if isinstance(m["content"], list) else ():
                    if part.get("type") == "image_url" and part["image_url"]["url"].startswith("data:"):
                        part["image_url"]["url"] = seen(part["image_url"]["url"])
            sent = {k: f"{len(v)} of them, {hashlib.sha256(json.dumps(v, sort_keys=True).encode()).hexdigest()[:12]}" if k == "tools" else v for k, v in sorted(a["sent"].items())}
            return {**a, "sent": json.loads(re.sub(r'(id\\*": \\*")[0-9a-f]{10}(?=\\*")', r"\1*", re.sub(r'(ts\\*": )[\d.]+', r"\1*", json.dumps(sent))))}
        with self._lock:
            all_ = sorted(map(tidy, self.asked), key=lambda a: json.dumps(a, sort_keys=True))
        # How often one that is starting is asked whether it is there yet is a matter of moments.
        return [a for i, a in enumerate(all_) if not i or a != all_[i - 1]] if self.near else all_

    @staticmethod
    def site(host, path, sent, key, agent):
        if host == "discord.com" and path.startswith("stickers/"):
            # One that is right, not one, too big, and no answer.
            return {"stickers/1.json": (200, {"v": "5.5", "layers": []}, {}), "stickers/3.json": (200, "<html>", {}),
                    "stickers/4.json": (200, "[" + " " * 2_000_000 + "]", {}), "stickers/5.json": None}.get(path, (404, "", {}))
        if host == "chrome.example":
            return 200, pages.chrome(path, sent or {}), {}
        if host in ("cdn.jsdelivr.net", "raw.githubusercontent.com"):
            # Apple's emoji. One of them is only at the second place, and one is no picture.
            name = path.rpartition("/")[2][:-4]
            if name == "1f525" and host.startswith("cdn"):
                return 200, "<html>", {}
            return (200, emoji(name), {"content-type": "image/png"}) if name in EMOJI else (404, "", {})
        more = HEADERS.get(host, {})
        # What stands in front of several of them turns this name away before it looks at the key.
        if agent.startswith("Python-urllib") or not agent:
            return 403, "error code: 1010", {}
        if host == "down.example":
            return None
        if "refused" in key:
            return 401, {"error": {"message": "Incorrect API key provided.", "type": "x"}}, {}
        if "limited" in key:
            return 429, {"error": {"message": "Rate limit reached for tokens per minute (TPM)"}}, more
        if "broke" in key:
            return 402, {"error": "Insufficient Balance"}, {}
        if "blocked" in key:
            return 403, "<html>\n  error code: 1020   and  a  lot  more" + " text" * 30 + "</html>", {}
        if "forbidden" in key:
            return 403, {"message": "not for you"}, {}
        if f"{host}/{path}" in ACCOUNTS:
            return 200, ACCOUNTS[f"{host}/{path}"], {}
        spoken = speech(host, path.split("?")[0], path, sent, key, more)
        if spoken:
            return spoken
        if host == "page.example":
            return 200, "<!doctype html><title>Hello</title>", {}
        if path.endswith("models"):
            # One that has its API under /v1, whatever was typed.
            if host in LISTS and (host != "mine.example" or path == "v1/models"):
                return 200, LISTS[host], {}
            return 404, {"error": {"message": "no such page"}}, {}
        if path.endswith("chat/completions"):
            model = sent["model"]
            if model.startswith("works-"):
                return works(model[6:], sent, more)
            if model.startswith("talk-"):
                return talk(model[5:], sent, more)
            if model == "missing":
                return 404, {"error": {"message": f"The model `{model}` does not exist"}}, more
            if model == "too-big":
                return 500, {"error": {"message": "model requires more system memory (12.5 GiB) than is available (7.9 GiB)"}}, more
            if model == "wont-load":
                return 500, {"error": {"message": "error loading model: unknown model architecture: 'made-up'"}}, more
            if model == "newest" and "max_tokens" in sent:
                return 400, {"error": {"message": "Use 'max_completion_tokens' instead."}}, {}
            if model == "says-nothing":
                return 200, {"choices": []}, more
            if model == "not-json":
                return 200, "<html>", more
            text = None if model == "thinks" else "  ok, " + "x" * 90
            return 200, {"choices": [{"message": {"role": "assistant", "content": text}}], "usage": {"prompt_tokens": 9, "completion_tokens": 1}}, more
        if path.endswith("audio/transcriptions"):
            if "deaf" in sent["model"]:
                return 500, {"error": {"message": "no ears"}}, {}
            return 200, {"text": f"  heard {sent['file'][1]} bytes "}, more
        if host == "hook.example":
            return 204, "", {}
        return 404, {"error": "no such page"}, {}


# The one thing only the Rust app tells a model: asked seriously, it says that it is an AI.
HONEST = "\n\n[HONESTY: If someone seriously asks whether you are an AI or a bot, say yes. This comes before everything else here.]"


EMOJI = {"2728": (255, 220, 80), "1f618": (255, 190, 60), "1f60d": (250, 170, 40), "1f525": (255, 90, 20), "2764-fe0f": (230, 20, 40)}


def emoji(name: str) -> bytes:
    """One that is made up, as big as Apple's: a face with its own colour."""
    from PIL import Image, ImageDraw
    im = Image.new("RGBA", (160, 160))
    d, dark = ImageDraw.Draw(im), (40, 20, 10, 255)
    d.ellipse((4, 4, 156, 156), fill=(*EMOJI[name], 255))
    d.ellipse((40, 45, 65, 75), fill=dark)
    d.ellipse((95, 45, 120, 75), fill=dark)
    d.arc((40, 60, 120, 125), 20, 160, fill=dark, width=9)
    out = io.BytesIO()
    im.save(out, "PNG")
    return out.getvalue()


def alike(a: dict) -> dict:
    """One thing asked for, without what is not the same in both halves and needn't be."""
    # Rust tells Anthropic who is asking in its own way as well, as both do to try a model.
    if "x-api-key" in a["who"]:
        a["who"] = {k: v for k, v in a["who"].items() if k in ("authorization", "content-type")}
    # Which of Groq's keys is next: Python goes round them, Rust leaves the one that ran out for last.
    if a["who"].get("authorization") == "Bearer groq-two":
        a["who"]["authorization"] = "Bearer groq-one"
    # What time it is goes on, and on Windows only one of the two goes by the made-up zone.
    when = r"\w+day \d\d \w+ 20\d\d, \d\d:\d\d" if sys.platform == "win32" else r"(?<=20\d\d, \d\d):\d\d"
    return json.loads(re.sub(when, "*", json.dumps(a).replace(json.dumps(HONEST)[1:-1], "")))


def wav(pcm: bytes, rate: int, channels: int = 1, *, ends: bool = True) -> bytes:
    """`ends=False`: its head was sent before anybody knew how long it would be."""
    size = len(pcm) if ends else 0xFFFFFFFF
    return (b"RIFF" + struct.pack("<I", size if not ends else 36 + size) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, channels, rate, rate * 2 * channels, 2 * channels, 16)
            + b"data" + struct.pack("<I", size) + pcm)


def tune(text: str, n: int = 0) -> bytes:
    """What a text sounds like here: something else for each, and always the same."""
    n = n or 40 + len(text)
    return struct.pack(f"<{n}h", *(int(12000 * math.sin(i * (len(text) % 37 + 3) / 40)) for i in range(n)))


VOICES = {
    "api.cartesia.ai/voices": {"data": [{"id": "c-one", "name": "Ona", "gender": "feminine", "description": "é" * 70}, {"id": None, "name": "x"}, {"id": "c-two", "name": None, "gender": "masculine"}]},
    "api.fish.audio/model": {"items": [{"_id": "f-one", "title": "A name that goes on and on for more than forty", "languages": ["en", "fr"]}, {"_id": "f-two", "title": "", "languages": None}]},
    "api.elevenlabs.io/v1/voices": {"voices": [{"voice_id": "e-one", "name": "Eve", "labels": {"gender": "female", "age": "young", "accent": "", "description": "calm"}}, {"voice_id": "e-two", "name": "Bob", "labels": None}, {"name": "x"}]},
}


def speech(host, path, whole, sent, key, more):
    """The ones that hear and speak in a way of their own, as each one's reference has it."""
    at, text = f"{host}/{path}", (sent or {}).get("text") or (sent or {}).get("transcript") or (sent or {}).get("input") or ""
    if at in VOICES:
        return 200, VOICES[at], {}
    if isinstance(text, list):
        text = text[0]["content"][0]["text"]
    raw = {"content-type": "application/octet-stream"}
    if "BREAK" in text:
        return 500, {"message": "", "detail": {"message": "it broke"}}, more
    if at in ("api.deepgram.com/v1/listen", "api.elevenlabs.io/v1/speech-to-text", "api.cartesia.ai/stt"):
        said = f"  {host} heard {sent.get('sound') or sent['file'][1]} "
        return 200, {"results": {"channels": [{"alternatives": [{"transcript": said}]}]}} if "deepgram" in host else {"text": said}, more
    if at == "api.deepgram.com/v1/speak":
        return 200, tune(text) + b"x", {**raw, **more}
    if host == "api.elevenlabs.io" and path.startswith("v1/text-to-speech/"):
        return (200, tune(text), raw) if path.endswith("e-one") else (404, {"detail": {"status": "voice_not_found", "message": "A voice with that name was not found."}}, {})
    if at == "api.cartesia.ai/tts/bytes":
        return 200, tune(text), raw
    if at == "generativelanguage.googleapis.com/v1beta/interactions":
        sound = base64.b64encode(tune(text)).decode()
        if "older" in text:
            return 200, {"candidates": [{"content": {"parts": [{"text": "x"}, {"inlineData": {"data": sound}}]}}]}, {}
        return 200, {"steps": [{"type": "thought"}] if "quiet" in text else [{"type": "thought", "content": [{"type": "audio", "data": "AAAA"}]}, {"type": "model_output", "content": [{"type": "text", "text": "x"}, {"type": "audio", "data": sound}]}]}, {}
    if at == "api.mistral.ai/v1/audio/speech":
        return 200, {"audio_data": base64.b64encode(wav(tune(text), 22050)).decode()}, more
    if at == "api.x.ai/v1/tts":
        return (200, {"audio": base64.b64encode(wav(tune(text), 24000)).decode()}, {}) if sent["voice_id"] == "rex" else (200, wav(tune(text), 24000), {"content-type": "audio/wav"})
    if at == "api.fish.audio/v1/tts":
        return 200, wav(tune(text, 400), 44100, 2), {"content-type": "audio/wav"}
    if at == "coda.api.rime.ai/":
        return 200, wav(tune(text), 24000, ends=False), {"content-type": "audio/wav"}
    if at == "api.minimax.io/v1/t2a_v2":
        code = {"m-refused": 1004, "m-limited": 1039, "m-odd": 2013}.get(sent["model"], 0)
        return 200, {"data": {"audio": wav(tune(text), 24000).hex()} if not code else None, "base_resp": {"status_code": code, "status_msg": "x"}, "message": "MiniMax would not" if code else ""}, {}
    if path.endswith("audio/speech"):
        if sent["model"] == "mute":
            return 404, {"error": {"message": "no such voice"}}, more
        return 200, wav(tune(sent["voice"] + text), 24000), {"content-type": "audio/wav", **more}
    return None


def form(body: bytes) -> dict:
    """What is in an upload: a field's text, a file's name and size."""
    edge, out = body.split(b"\r\n", 1)[0], {}
    for part in body.split(edge)[1:-1]:
        head, _, value = part.strip(b"\r\n").partition(b"\r\n\r\n")
        name = re.search(rb'[ ;]name="([^"]*)"', head)[1].decode()
        file = re.search(rb'filename="([^"]*)"', head)
        out[name] = [file[1].decode(), len(value)] if file else value.decode()
    return out


# What talk() says, for the first of these words found in what it was told to be.
PERSONA = """[NAME]
Sam

[IDENTITY]
Your name is Sam and you are 19 years old, a guy.
You live in Lyon, France.
Your hobbies and interests: football, rap. Call me on +33 6 12 34 56 78 or sam@example.com

[STYLE]
- You write in lowercase, short, one thought a message.
- You laugh with "lmaooo" and "hahaha", never "lol".
- You use 😭 and 💀, rarely anything else.
- You say "fr", "bet" and "nah".
- Between 2019 - 2021 you played a lot.

[EXAMPLES]
- nah fr 😭
- ok bet
"""
SAYS = (("sign-in or verification code it gives", "AB12cd."), ("memory extractor", '```json\n{"Home Town": "Paris", "fav-game": "é", "x": "y", "": "no", "likes": ["tea", 2], "age": 22, "ok": true, "gone": null}\n```'),
        ("memory auditor", '["age", 3, "home_town"]'), ("language detector", " FR-ca\n"),
        ("You summarise", "<think>let me see</think>Here is the summary:\n\n**Tea**\n\n* **Topics:** tea\n• **Mood:** good\n"),
        ("web pages for a friend", " It is about tea,\n and pots. "), ("like a short caption", "<think>a house</think>**The photo shows** a *red* house, `é`\n\n## Details\n- by the sea\n2. it says \"Open\"\n"),
        ("decorates a photo", 'ok:\n{"caption": " on my way \\u2728 ", "caption_pos": "Lower", "big_text": null, "time": true, "day": "yes", "sticker_pos": "bottom-left", "emoji": ["\\ud83d\\ude0d", "x", "\\ud83d\\udd25"], "emoji_pos": "bottom-left", "look": "sparkle", "hat": 1}'),
        ("photo filter", 'Sure!\n```json\n{"look": "Golden Hour"}\n``` Enjoy'), ("Long one", "```markdown\n# Me\n\n- one\n```"))


def works(how: str, sent: dict, more: dict):
    """A model that uses tools, as someone's own words tell it to: "do: a {...} && b {...} | say Done." is two tools at once,
    then an answer. `how` says how well it takes them."""
    native, all_ = "tools" in sent, sent["messages"]
    if how == "without" and native:
        return 400, {"error": {"message": "This model does not support tools", "type": "invalid_request_error"}}, more
    at = max((i for i, m in enumerate(all_) if m["role"] == "user" and m["content"].startswith("do:")), default=len(all_) - 1)
    steps = [s.strip() for s in all_[at]["content"][3:].split("|")]
    step = steps[min(sum(m["role"] == "assistant" for m in all_[at:]), len(steps) - 1)]
    m, end = {"role": "assistant", "content": step.removeprefix("say ")}, "stop"
    if how == "mute" or how == "shy" and native:
        m["content"] = ""
    elif how == "thinks" and sent.get("max_tokens", 0) <= 2000:
        m["content"], end = "<think>hm", "length"
    elif not step.startswith(("say ", "raw ")):
        calls = [(c.split(" ", 1) + ["{}"])[:2] for c in step.split(" && ")]
        if native:
            m["content"], end = None, "tool_calls"
            m["tool_calls"] = [{"id": f"call_{i}", "type": "function", "function": {"name": name, "arguments": args}} for i, (name, args) in enumerate(calls)]
        else:
            m["content"] = "Sure:\n```json\n" + json.dumps({"do": [{"tool": name, "args": json.loads(args)} for name, args in calls]}) + "\n```"
    elif step.startswith("raw "):
        m["content"] = step[4:]
    elif not native:
        m["content"] = json.dumps({"say": m["content"]})
    return 200, {"id": "x", "object": "chat.completion", "created": 1, "model": how, "choices": [{"index": 0, "message": m, "finish_reason": end}],
                 "usage": {"prompt_tokens": 100, "completion_tokens": 7}}, more


def talk(how: str, sent: dict, more: dict):
    """A model that talks, with something in the way: `how` says what (ai_check.py)."""
    most, told = sent.get("max_tokens") or sent.get("max_completion_tokens") or 0, str(sent["messages"][0]["content"])
    if how == "minute":
        return 429, {"error": {"message": "Rate limit reached for model. Please try again in 1m2.5s."}}, {**more, "retry-after": "0"}
    if how == "moment":
        return 429, {"error": {"message": "slow down"}}, {**more, "retry-after": "1"}
    if how == "hangs-up":
        return None
    if how == "hiccup":
        return 503, {"error": {"message": "over capacity"}}, {**more, "retry-after": "0"}
    if how == "short" and most > 100:
        return 429, {"error": {"message": f"Request too large on output tokens per minute (OTPM): Limit 100, Requested {most}, please reduce max_tokens"}}, more
    if how == "small" and len(sent["messages"]) > 3:
        return 400, {"error": {"message": f"request ({len(sent['messages'])}000 tokens) exceeds the available context size (3000 tokens)", "code": 400}}, more
    if how == "tiny":
        return 400, {"error": {"message": "This model's maximum context length is 8192 tokens. However, you requested 9001 tokens."}}, more
    if how == "plain" and ("temperature" in sent or "top_p" in sent):
        return 400, {"error": {"message": "Unsupported parameter: 'top_p' is not supported with this model."}}, more
    if how == "no-memory":
        return 500, {"error": {"message": "llama runner process has terminated: CUDA error: cudaMalloc failed"}}, more
    if how == "browses":
        return 400, {"error": {"message": "Tool choice is none, but model called a tool", "code": "tool_use_failed", "failed_generation": '{"name": "browser.search", "arguments": {"q": "it\'s"}}'}}, more
    said = next((said for word, said in SAYS if word in told), f"{how} says hi")
    if how.startswith("scout-"):
        said = pages.scout(how[6:], sent)
    if how == "asker":
        said = pages.asker(sent)
    if how == "parrot":
        # Whatever comes after "say:" in the last thing said to it.
        said = str(sent["messages"][-1]["content"]).partition("say:")[2].partition(" [Image of ")[0] or said
    m, end = {"role": "assistant", "content": said}, "stop"
    if how.startswith("writes") and "[STYLE]" in told:
        # Shy: it does not say their name, nor who they are.
        m["content"] = PERSONA if how == "writes" else PERSONA.replace("\nSam\n", "\nN/A\n", 1).split("[IDENTITY]")[0] + "[STYLE]" + PERSONA.split("[STYLE]")[1]
    if how == "thinks":
        m["reasoning"] = " hm\nwell "
    if how == "thinks-aloud":
        m["content"] = f"<think>\nhm\n</think>\n\n{said}"
    if how in ("thinks-long", "never-done") and (most < 900 or how == "never-done"):
        m["content"], m["reasoning_content"], end = "", "so much to think about", "length"
    if how == "cut-short" and most < 900:
        m["content"], end = "<think>I was going to say", "length"
    return 200, {"id": "x", "object": "chat.completion", "created": 1, "model": how, "choices": [{"index": 0, "message": m, "finish_reason": end}],
                 "usage": {"prompt_tokens": 100, "completion_tokens": 7, "completion_tokens_details": {"reasoning_tokens": 5}}}, more
