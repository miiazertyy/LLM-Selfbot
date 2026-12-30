"""The model servers of a made-up computer, and Hugging Face, for contract.py: internet.py asks here for any address of this
computer's (127.0.0.1:11434) and for Hugging Face's. Nothing real is ever asked, started or stopped. A server is up from the
start, or once its made-up program (programs.py) says it runs, for as long as that does."""
import gzip
import json
import re
import struct
import threading
import time
import urllib.parse

GB = 1024 ** 3


def gguf(says: dict, sizes=((8, 4),), pad: int = 0) -> bytes:
    """A model file with nothing in it but what it says about itself."""
    def text(s):
        return struct.pack("<Q", len(s.encode())) + s.encode()

    def value(v):
        if isinstance(v, bool):
            return struct.pack("<I?", 7, v)
        if isinstance(v, int):
            return struct.pack("<IQ", 10, v)
        if isinstance(v, float):
            return struct.pack("<If", 6, v)
        if isinstance(v, list):
            return struct.pack("<IIQ", 9, 8, len(v)) + b"".join(map(text, v)) if v and isinstance(v[0], str) else struct.pack("<IIQ", 9, 4, len(v)) + struct.pack(f"<{len(v)}I", *v)
        return struct.pack("<I", 8) + text(v)
    out = b"GGUF" + struct.pack("<IQQ", 3, len(sizes), len(says)) + b"".join(text(k) + value(v) for k, v in says.items())
    for i, dims in enumerate(sizes):
        out += text(f"blk.{i}") + struct.pack("<I", len(dims)) + struct.pack(f"<{len(dims)}Q", *dims) + struct.pack("<IQ", 0, 0)
    return out + b"\0" * pad


WHOLE = gguf({"general.architecture": "llama", "general.name": "Made up é", "tokenizer.ggml.tokens": ["a", "bc", ""], "llama.sizes": [1, 2, 3], "llama.scale": 0.5, "x.on": True}, pad=3000)
LORA = gguf({"general.type": "adapter", "adapter.type": "lora", "general.architecture": "llama"}, pad=2000)
SEES = gguf({"general.type": "mmproj", "general.architecture": "clip"}, pad=500)
DRAFT = gguf({"general.architecture": "qwen3", "general.size_label": "27B"}, sizes=((1000, 1000),), pad=100)
SPLIT = gguf({"general.architecture": "llama", "split.count": 2, "split.no": 0}, pad=50)
FILES = {
    "telegram_env": b"TELEGRAM_SESSION_1=made-up-session\nTELEGRAM_API_ID_1=12345\nTELEGRAM_API_HASH_1=" + b"c" * 32 + b"\nTELEGRAM_PHONE_1=+15550199999\n",
    "me": b'{"id": 99, "display_name": "Sam"}',"whole": WHOLE, "lora": LORA, "sees": SEES, "draft": DRAFT, "split": SPLIT, "words": b"not a model at all", "nothing": b"", "blank": b" \n\t\n",
         "all": b"all", "browser": b"browser", "no_chrome": b"{HERE}/nowhere/chrome", "chrome": b"{HERE}/chrome.txt", "ignored": b'{"version": "v9.9.9"}', "torn": b"bot: [1, 2\nmine: {", "seen": b"GIF says so",
         # What programs.py's ffprobe says of each, and what its ffmpeg makes of it.
         **{name: json.dumps(said).encode() for name, said in {
             "film": {"streams": [{"codec_type": "audio"}, {"codec_type": "video", "duration": "9"}], "format": {"duration": "12.349"}},
             "short": {"streams": [{"codec_type": "video", "duration": "2.0", "disposition": {"attached_pic": 0}}], "format": {}},
             "first": {"streams": [{"codec_type": "video"}], "format": {"duration": 4, "is": "only at once"}},
             "song": {"streams": [{"codec_type": "video", "disposition": {"attached_pic": 1}}, {"codec_type": "audio"}], "format": {"duration": "200"}},
             "timeless": {"streams": [{"codec_type": "video", "duration": "N/A"}], "format": {"duration": "x"}},
             "unseen": {"streams": [{"codec_type": "video"}], "format": {"duration": "0.04", "is": "never"}}}.items()},
         "journal": json.dumps([{"ts": 1799980000, "title": "An old one", "url": "https://a.example/", "site": "a.example", "note": "meh"}, {"ts": 1799990000.5, "title": "\u00c9t\u00e9", "url": "https://b.example/", "site": "b.example", "note": "so warm"},
                                {"ts": "1799985000", "url": "https://c.example/", "more": [1]}, {"ts": 5, "title": "no link"}, "x"], ensure_ascii=False).encode(),
         # Nobody's account, and half of what the control bot needs.
         "nobody": b"TELEGRAM_BOT_TOKEN=123:made-up-token\n", "owner": b"TELEGRAM_OWNER_ID=55\nMINECRAFT_USERNAME_1=made_up\nIMESSAGE_SERVER_1=phone\nIMESSAGE_SERVER_2=http://192.168.1.5:1234\nINSTAGRAM_USERNAME_1=made.up\nOPENAI_API_KEY_1=sk-made-up-key-0001\n",
         "phones": b"IMESSAGE_SERVER_1= Phone \nMINECRAFT_USERNAME_1=made_up\nTELEGRAM_BOT_TOKEN=123:made-up-token\nTELEGRAM_OWNER_ID=me\nSNAP_USERNAME=made.up\nTIKTOK_USERNAME_1=made.up\n",
         "voices": "".join(f"{p}_API_KEY=made-up-{p.lower()}\n" for p in ("GROQ", "OPENAI", "DEEPGRAM", "CARTESIA", "ELEVENLABS", "GEMINI", "MISTRAL", "FISH", "RIME")).encode(),
         "only_mistral": b"MISTRAL_API_KEY=made-up\n", "limited": b"GROQ_API_KEY=limited\n",
         "voiceless": b"GROQ_API_KEY=refused\nMISTRAL_API_KEY=made-up\nDEEPGRAM_API_KEY=refused\nCARTESIA_API_KEY=broke\n",
         "came_from": json.dumps({"Draft-of-Tiny-4B-it-Q8_0": {"repo": "made/Tiny-4B-it-GGUF", "tag": "Q8_0", "file": "x", "vision": ""}}).encode()}


def repo(files, tag="text-generation", downloads=0, likes=0, more=None):
    """A repo: its files' sizes, a number or what is really in one."""
    return {"files": files, "tag": tag, "downloads": downloads, "likes": likes, "more": more or {}}


REPOS = {
    "made/Tiny-4B-it-GGUF": repo({"README.md": 10, "Tiny-4B-it-Q4_K_M.gguf": WHOLE, "Tiny-4B-it-Q8_0.gguf": 5 * GB, "Tiny-4B-it-IQ1_S.gguf": GB, "Tiny-4B-it-odd.gguf": 7}, downloads=900, likes=5,
                                 more={"gguf": {"total": 4_100_000_000, "architecture": "llama"}, "lastModified": "2026-12-01T10:00:00.000Z"}),
    "made/Sees-4B-GGUF": repo({"Sees-4B-Q4_K_M.gguf": WHOLE, "Sees-4B-Q2_K.gguf": GB, "mmproj-Sees-4B-BF16.gguf": GB, "mmproj-Sees-4B-f16.gguf": SEES}, "image-text-to-text", 800),
    # What Hugging Face hands over for "latest" is its draft.
    "made/Draft-14B-GGUF": repo({"Draft-14B-draft-Q8_0.gguf": 600_000_000, "MTP/mtp-Draft-14B-Q8_0.gguf": 500_000_000, "Draft-14B-Q4_0.gguf": 8 * GB, "Draft-14B-Q5_K_M.gguf": 9 * GB, "Draft-14B-F16.gguf": 28 * GB}, downloads=700),
    "made/Mixed-7B-GGUF": repo({"MTP/mtp-Mixed-7B-Q8_0.gguf": 500_000_000, "Mixed-7B-Q4_0.gguf": 3 * GB, "Mixed-7B-Q5_K_M.gguf": 4 * GB}, downloads=650),
    # No size of it fits. Smaller by the same maker does, and someone else's copy does.
    "made/Huge-27B-Wild-GGUF": repo({"lora/Huge-27B-Wild-LoRA-F16.gguf": LORA, "Huge-27B-Wild-Q4_K_M.gguf": 16 * GB, "Huge-27B-Wild-Q2_K.gguf": 13 * GB}, downloads=600, more={"gguf": {"total": 27_000_000_000}}),
    "made/Huge-9B-Wild-GGUF": repo({"Huge-9B-Wild-Q4_K_M.gguf": WHOLE, "Huge-9B-Wild-Q8_0.gguf": 9 * GB}, downloads=50, more={"tags": ["gguf"]}),
    "made/Huge-9B-Calm-GGUF": repo({"Huge-9B-Calm-Q4_K_M.gguf": 5 * GB}, downloads=40),
    "made/Huge-9B-Wild": repo({"model.safetensors": 9 * GB}, downloads=30, more={"tags": ["safetensors"]}),
    "other/Huge-27B-Wild-GGUF": repo({"Huge-27B-Wild-IQ2_XS.gguf": 9 * GB}, downloads=20),
    "made/Nothing-GGUF": repo({"config.json": 5, "a-lora-Q4_K_M.gguf": 4, "x-Q4_K_P.gguf": 5}, downloads=10),
    "made/Speaks-GGUF": repo({"s-Q4_K_M.gguf": 5}, "text-to-speech", 5),
    "made/Quiet-GGUF": repo({}, "", 4, more={"gguf": {"architecture": "gemma3", "total": 60_000_000_000}, "lastModified": "x"}),
    "made/Odd-GGUF": repo({}, "", 3, more={"gguf": {"architecture": "clip", "total": 5}}),
    "made/Gated-7B-GGUF": repo({}, downloads=2, more={"gated": "auto"}),
    "p.other-1/Big_800M.gguf": repo({}, "any-to-any", 1, more={"lastModified": "2026-01-02T03:04:05+00:00"}),
}
# What a name stands for when it is asked for by a tag; the rest are what their files say.
LATEST = {"made/Draft-14B-GGUF": "Draft-14B-draft-Q8_0.gguf", "made/Mixed-7B-GGUF": "MTP/mtp-Mixed-7B-Q8_0.gguf"}
OLLAMA = {"llama3.1:8b": {"size": 5 * GB, "details": {"parameter_size": "8.0B", "quantization_level": "Q4_K_M", "family": "llama"}}, "voice-of:latest": {"size": 400, "details": {"family": "omnivoice-lm"}},
          "hf.co/made/Huge-27B-Wild-GGUF:Q4_K_M": {"size": 16 * GB}, "hf.co/made/Draft-14B-GGUF:latest": {"size": 600_000_000, "info": {"general.parameter_count": 600_000_000, "general.size_label": "14B"}},
          "vision-part:latest": {"size": 9, "info": {"general.architecture": "clip"}}}


def size_of(what) -> int:
    return what if isinstance(what, int) else len(what)


class Nearby:
    def __init__(self, at: str, there):
        self.at, self.lock = at, threading.Lock()
        self.ollama = json.loads(json.dumps(OLLAMA))
        #: What the made-up programs have put up: {"127.0.0.1:8080": what it lists}.
        self.up = {}
        #: The servers that are there without one.
        self.there = set(there)
        self.times = {}

    def first(self, what: str) -> bool:
        with self.lock:
            self.times[what] = self.times.get(what, 0) + 1
            return self.times[what] == 1

    def answer(self, method: str, host: str, path: str, sent, head):
        """(status, what, headers), None for one that hangs up, or a list of what to say piece by piece."""
        path, _, query = path.partition("?")
        name, _, port = host.partition(":")
        if name in ("127.0.0.1", "localhost"):
            up = self.up.get(port)
            if up is not None and "ollama" not in up:
                return self.llama(path, sent, up["models"])
            if port not in self.there and up is None:
                # Nobody there: sent on to a port that nothing ever listens on, which says it as it is said for real.
                return 302, "", {"location": "http://127.0.0.1:1/"}
            return getattr(self, f"on_{port}", lambda *_: None)(method, path, sent, head)
        if head.get("user-agent") != "LLMSelfbot":
            return 403, "who are you?", {}
        if host == "storage.example":
            return self.file(path, head)
        if host == "cdn-avatars.huggingface.co":
            return self.face(path)
        return self.hub(path, urllib.parse.parse_qs(query), head)

    # ── The servers ──

    def on_11434(self, method, path, sent, _head):
        """Ollama."""
        with self.lock:
            has = self.ollama
            if path == "v1/models":
                return 200, {"object": "list", "data": [{"id": n, "owned_by": "library"} for n in has]}, {}
            if path == "api/tags":
                return 200, {"models": [{"name": n, "model": n, **{k: v for k, v in m.items() if k != "info"}} for n, m in has.items()] + [{"size": 1}]}, {}
            if path == "api/ps":
                return 200, {"models": [{"name": "llama3.1:8b", "size": 6 * GB, "size_vram": 5 * GB}, {"model": "x", "size": 7}]}, {}
            if path == "api/show":
                m = has.get(sent["model"])
                return (200, {"modelfile": "# x\nFROM /nowhere/blob\n", "details": m.get("details") or {}, "model_info": m.get("info") or {"general.architecture": "llama"}}, {}) if m else (404, {"error": "model not found"}, {})
            if path == "api/delete" and method == "DELETE":
                if sent["model"] == "voice-of:latest":
                    return 500, {"error": "busy"}, {}
                return (200, "", {}) if has.pop(sent["model"], None) else (404, {"error": "not found"}, {})
            if path == "v1/chat/completions":
                return self.chat(sent, sent["model"] in has)
        return self.pull(sent) if path == "api/pull" else (404, "404 page not found", {})

    def pull(self, sent):
        name = sent["model"]

        def says():
            yield {"status": "pulling manifest"}
            if name == "broken":
                yield {"error": "pull model manifest: file does not exist"}
                return
            n = 0
            while name.startswith("slow") and n < 400:
                yield {"status": "pulling abc", "total": 1000, "completed": min(n, 900)}
                n += 1
                time.sleep(0.02)
            yield "\nnot json"
            yield {"status": "pulling abc", "total": 1000, "completed": 1000}
            with self.lock:
                self.ollama[name] = {"size": 1000}
            yield {"status": "success"}
        return says()

    @staticmethod
    def chat(sent, has):
        if not has:
            return 404, {"error": {"message": f"model '{sent['model']}' not found"}}, {}
        if "Draft" in sent["model"] or "lora" in sent["model"].lower():
            return 500, {"error": {"message": f"model name={sent['model']} failed to load"}}, {}
        if "Huge" in sent["model"]:
            return 500, {"error": {"message": "llama runner process has terminated: error loading model: unable to allocate"}}, {}
        return 200, {"choices": [{"message": {"role": "assistant", "content": " ok "}}]}, {}

    @staticmethod
    def on_1234(_method, path, _sent, head):
        """LM Studio, with a key set."""
        if head.get("authorization") != "Bearer k-studio":
            return 401, {"error": "no key"}, {}
        return (200, {"data": [{"id": "qwen/qwen3-8b", "owned_by": "organization_owner"}, {"id": "C:\\models\\a b.gguf"}, 5, {"id": ""}]}, {}) if path == "v1/models" else (404, {}, {})

    @staticmethod
    def on_8080(_method, path, _sent, _head):
        """LocalAI, where llama.cpp would be: its models don't say whose they are."""
        return {"v1/models": (200, {"data": [{"id": "phi-4", "owned_by": ""}]}, {}), "version": (200, {"version": "v3"}, {})}.get(path, (404, {"error": "no"}, {}))

    @staticmethod
    def on_5000(_method, _path, _sent, _head):
        """A Mac's AirPlay."""
        return 403, "", {}

    @staticmethod
    def on_1337(_method, _path, _sent, _head):
        return 200, ["not", "a", "list"], {}

    @staticmethod
    def on_12434(_method, path, _sent, _head):
        return (200, {"data": [{"id": "ai/smollm2:360M", "owned_by": "docker"}, {"id": "docker.io/ai/qwen3"}]}, {}) if path == "engines/v1/models" else (500, {}, {})

    def llama(self, path, sent, models):
        if path == "v1/models":
            return 200, {"data": [{"id": m, "owned_by": "llamacpp", "status": {"value": "unloaded", "args": ["llama", "--model", f]}} for m, f in models.items()]}, {}
        if path == "v1/chat/completions":
            return self.chat(sent, sent["model"] in models)
        return (200, {}, {}) if path == "props" else (404, {"error": {"message": "File Not Found"}}, {})

    # ── Hugging Face ──

    def hub(self, path, query, head):
        if path == "api/models":
            return self.search({k: v[-1] if k != "expand[]" else v for k, v in query.items()}, head)
        if path.startswith("api/models/"):
            name = path.removeprefix("api/models/")
            if name == "made/Old-Name":
                return 307, "", {"location": "/api/models/made/Tiny-4B-it-GGUF?blobs=true"}
            if name == "made/Flaky-4B-GGUF":
                return None if self.first(name) else self.siblings("made/Tiny-4B-it-GGUF")
            return self.siblings(name) if name in REPOS else (404, {"error": "Repository not found"}, {})
        if m := re.fullmatch(r"v2/([^/]+/[^/]+)/manifests/([^/]+)", path):
            name, tag = m[1], m[2]
            files = REPOS.get(name, repo({}))["files"]
            f = LATEST.get(name) if tag == "latest" else None
            f = f or next((f for f in files if f.endswith(".gguf") and (tag == "latest" or f"-{tag}." in f)), None)
            if not f or "manifest" not in head.get("accept", ""):
                return 400, {"error": "The specified tag is not a valid quantization scheme."}, {}
            return 200, {"layers": [{"mediaType": "application/vnd.ollama.image.template", "size": 5}, {"mediaType": "application/vnd.ollama.image.model", "size": size_of(files[f])}]}, {}
        if m := re.fullmatch(r"([^/]+/[^/]+)/resolve/main/(.+)", path):
            if m[1] not in REPOS or isinstance(REPOS[m[1]]["files"].get(m[2]), (int, type(None))):
                return 404, "Entry not found", {}
            return 302, "", {"location": f"http://{self.at}/storage.example/{m[1]}/{m[2]}"}
        if m := re.fullmatch(r"api/(organizations|users)/([^/]+)/avatar", path):
            kind, who = m[1], m[2]
            if who == "made" and kind == "organizations":
                return 200, {"avatarUrl": "https://cdn-avatars.huggingface.co/v1/made.png"}, {}
            if who == "other" and kind == "users":
                return 200, {"avatarUrl": "/avatars/other.svg"}, {}
            if who == "busy" and self.first(who):
                return 503, {"error": "later"}, {}
            if who == "busy" and kind == "organizations":
                return 200, {"avatarUrl": "https://cdn-avatars.huggingface.co/v1/busy.webp?x=1"}, {}
            if who == "away" and kind == "organizations":
                return 200, {"avatarUrl": "https://elsewhere.example/x.png"}, {}
            return 404, {"error": "no such one"}, {}
        return (200, "<svg/>", {"content-type": "image/svg+xml"}) if path.startswith("avatars/") else (404, {"error": "?"}, {})

    @staticmethod
    def siblings(name):
        return 200, {"id": name, "siblings": [{"rfilename": f, "size": size_of(s)} for f, s in REPOS[name]["files"].items()] + [{"size": 5}]}, {}

    @staticmethod
    def search(q, head):
        low = q.get("search", "").lower()
        if low == "nothing answers":
            return 500, {"error": "broken"}, {}
        found = [{"id": n, "modelId": n, "downloads": r["downloads"], "likes": r["likes"], **({"pipeline_tag": r["tag"]} if r["tag"] else {}), **r["more"]} for n, r in REPOS.items()
                 if (not low or low in n.lower()) and q.get("author", n.split("/")[0]) == n.split("/")[0] and q.get("pipeline_tag", r["tag"]) == r["tag"]]
        found.sort(key=lambda m: m["likes" if q.get("sort") == "createdAt" else "downloads"], reverse=True)
        raw, more = json.dumps(found[5:] if q.get("cursor") else found[:9] if q.get("sort") else found).encode(), {}
        if q.get("sort") and not q.get("cursor") and len(found) > 9:
            more["link"] = '<https://huggingface.co/api/models?filter=gguf&cursor=abc%3D%3D>; rel="next"'
        # A list is what it packs.
        if "gzip" in head.get("accept-encoding", ""):
            raw, more["content-encoding"] = gzip.compress(raw), "gzip"
        return 200, raw, {"content-type": "application/json", **more}

    def file(self, path, head):
        name, file = "/".join(path.split("/")[:2]), "/".join(path.split("/")[2:])
        raw = REPOS[name]["files"][file]
        if m := re.fullmatch(r"bytes=(\d+)-", head.get("range", "")):
            if int(m[1]) >= len(raw):
                return 416, "", {}
            return 206, raw[int(m[1]):], {"content-type": "application/octet-stream", "content-range": f"bytes {m[1]}-{len(raw) - 1}/{len(raw)}"}
        # Cut half way the first time.
        whole = {"content-type": "application/octet-stream", "content-length": str(len(raw))}
        return 200, raw[:1000] if "Sees" in file and self.first(file) else raw, whole

    @staticmethod
    def face(path):
        return {"v1/made.png": (200, b"\x89PNG made up", {"content-type": "image/png"}), "v1/busy.webp": (200, b"RIFF made up", {"content-type": "image/webp; x=1"})}.get(path, (404, "", {}))
