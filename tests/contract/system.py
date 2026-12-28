"""The questions of the System page for contract.py: what is missing, new versions, backups and what can be fetched."""
import io
import json
import zipfile

RELEASE = "api.github.com/repos/miiazertyy/LLM-Selfbot/releases/latest"
#: Of one run and one computer.
HERE = ["port", "ip", "local_url", "lan_url", "qr", "qr_target"]


def get(path, **k):
    return {"path": f"/api/system/{path}", **k}


def post(path, send=None, **k):
    return {"method": "POST", "path": f"/api/system/{path}", "send": send, **k}


def config(key, value):
    return {"method": "POST", "path": "/api/config/field", "send": {"key": key, "value": value}}


def pack(files, damage=False, cut=0) -> bytes:
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        for name, text in files.items():
            z.writestr(zipfile.ZipInfo(name), text)
    raw = out.getvalue()
    if damage:
        raw = raw.replace(b"to be damaged", b"to be DAMAGED", 1)
    return raw[:-cut] if cut else raw


def release(name="v9.9.9", files=(), **more):
    return {RELEASE: [200, {"tag_name": name, "html_url": "https://github.com/x/y/releases/tag/" + name, "body": "Notes \u00e9 " + "n" * 5000, "published_at": "2027-01-01T00:00:00Z",
                            "assets": [{"name": n, "size": 1000 + i, "browser_download_url": "https://github.com/x/" + n} for i, n in enumerate(files)], **more}]}


ALL = ("LLMSelfbotSetup.exe", "LLMSelfbot-portable.exe", "LLMSelfbot-linux-x86_64", "selfbot-linux-aarch64", "LLMSelfbot-macos-arm64", "LLMSelfbot-android.apk", "LLMSelfbot-ios.ipa")
DOCTOR = get("doctor", leave=["webui"])
SOCIALS = {"path": "/api/snapchat/status"}
KEPT = {"config/config.yaml": "bot:\n  prefix: '!'\n", "config/.env": "X=1\n", "logs/old.txt": "left out", "config/pictures/a.txt": "a"}
CHECK = [get("device"), get("update/check", changes=["current"]), DOCTOR]


def device(name, near=(), **more):
    """One kind of device: what doesn't work there, and what it is told to do."""
    return {"near": {"programs": list(near), "there": []}, "env": {"LLMSELFBOT_DEVICE": name}, "sites": release(files=ALL), "cases": CHECK, **more}


def lines(source, last):
    return {"path": f"/api/logs?source={source}", "changes": ["lines.*.ts", "lines.*.time"], "until": lambda v: any(last in one["text"] for one in v["lines"])}


GROUPS = {
    "system": {"files": ["config/update_ignored.json"], "sites": release(files=ALL), "cases": [
        get("info", changes=["python", "os", "boot"]), get("device"), get("network", changes=HERE), config("services.webui.bind", "0.0.0.0"), get("network", changes=[*HERE, "reachable"]), config("services.webui.enabled", False), get("network", changes=[*HERE, "reachable"]),
        get("update/check", changes=["current"]), *[post("update/ignore", {"version": v}) for v in ("", " ", None, "v9.9.9 ")], get("update/check", changes=["current"]), post("update/ignore", {"version": "v1"}), post("update/ignore", {}),
        *[post("open", {"target": t}) for t in ("nowhere", "logs")], post("open", {"target": "pictures", "persona": "nobody"}), post("link", {"name": "nothing"}), post("link", {}), post("open-url", {"url": "https://example.com"}),
    ]},
    "no_release": {"sites": {RELEASE: [403, {"message": "API rate limit exceeded"}]}, "cases": [get("update/check", changes=["current"])]},
    "empty_release": {"sites": {RELEASE: [200, {}]}, "cases": [get("update/check", changes=["current"])]},
    "older_release": {"sites": release("v0.0.0", ["other"], html_url="", body=None, published_at=None, assets=None), "cases": [get("update/check", changes=["current"])]},
    # Everything out, and in again.
    "kept": {"files": ["config/update_ignored.json", "restore-pending/**/*", "backups/*", "cache/convert/*", "zip:backups/*.zip"],
             "has": {"config/github_auth.json": "nothing", "config/x.log": "words", "cache/x.txt": "words", "snapchat/node_modules/x/index.js": "words", "snapchat/chrome/linux/chrome": "words", "snapchat/package.json": "words", "restore-pending/config/old.txt": "words",
                     "config/personas/.trash/x.txt": "words", "config/personas/zoe/x.part": "words", "config/pictures/one.txt": "words", "models/x.gguf": "words"},
             "cases": [
        get("storage", changes=["size"]), get("backup", body="zip", heads=["content-disposition"]),
        *[post("export", b, changes=["size"]) for b in ({"folder": "/no/such/folder"}, {})], post("export", b"not json", changes=["size"]),
        *[post("import", b) for b in ({}, {"path": ""}, {"path": "/no/such.zip"})],
        *[post("restore", ("file", "x.zip", raw)) for raw in (b"", b"no zip", pack({"notes.txt": "x"}), pack({"selfbot-export.json": "{}", "../out.txt": "x"}), pack({"config/a": "x", "/out.txt": "x"}), pack({"config/a": "x", "C:\\out.txt": "x"}),
                                                              pack(KEPT, cut=30), pack({**KEPT, "config/b.txt": "to be damaged"}, damage=True), pack({"a\\": "", "selfbot-export.json": "{}"}))],
        get("storage", changes=["size"]), post("restore", ("other", "x.zip", b"x")),
        post("restore", ("file", "x.zip", pack({**KEPT, "selfbot-export.json": "{}", "config/personas/": "", "config\\sub\\b.txt": "b", "./config//c.txt": "c"}))),
        lines("system", "finish restoring"),
    ]},
    # What it would take to run each of them, on each kind of computer.
    "doctor": {"near": {"programs": [], "there": []}, "cases": [DOCTOR, SOCIALS, get("ffmpeg"), get("opus"), {"method": "POST", "path": "/api/snapchat/install"}, config("snapchat.enabled", False), DOCTOR,
               *[config(f"{s}.enabled", False) for s in ("tiktok", "instagram", "x", "reddit")], DOCTOR, config("whatsapp.enabled", False), DOCTOR, *[config(f"{s}.enabled", False) for s in ("minecraft", "imessage")], DOCTOR,
               config("bot.careful.enabled", False), DOCTOR]},
    "doctor_nobody": {"near": {"programs": ["node", "npm"], "there": []}, "has": {"config/.env": "nobody"}, "cases": [DOCTOR, SOCIALS]},
    "doctor_well": {"near": {"programs": ["node", "npm", "ffmpeg", "ffprobe", "google-chrome-stable"], "there": []}, "has": {"config/.env": "phones", "snapchat/node_modules/x": "nothing", "bin/opus.dll": "nothing"}, "cases": [DOCTOR, SOCIALS, get("ffmpeg"), get("opus")]},
    "doctor_local": {"web": True, "near": {"programs": ["llama"], "there": ["11434", "1234"]}, "cases": [
        {"method": "POST", "path": "/api/models/plan", "send": {"replies": [{"provider": "local", "model": "llama3.1:8b"}], "small": {"provider": "local", "model": "gone"}}}, DOCTOR,
        *[x for at in ("http://127.0.0.1:1234", "http://127.0.0.1:8080", "http://127.0.0.1:4891", "http://127.0.0.1:9/v1") for x in (config("bot.local.base_url", at), DOCTOR)],
        {"method": "POST", "path": "/api/models/plan", "send": {"replies": [{"provider": "groq", "model": "x"}], "small": {"provider": "local", "model": "gone"}}}, DOCTOR]},
    "on_windows": device("windows-x64", ["node"]), "on_windows_arm": device("windows-arm64"), "on_a_mac": device("macos-arm64", ["node", "npm"]), "on_an_old_mac": device("macos-x64"), "on_a_pi": device("linux-arm64"),
    "on_android": device("android"), "on_an_iphone": device("ios"),
    "opens": {"web": True, "opened": 6, "only": "linux", "near": {"programs": [], "there": []}, "env": {"DISPLAY": ":9"}, "files": ["config/personas/max/pictures"], "cases": [post("open", {}), *[post("open", {"target": t}) for t in ("data", "pictures")], post("open", {"target": "pictures", "persona": "max"}),
              *[post("link", {"name": n}) for n in ("project", "lifeisstrange", "nothing")]]},
    # The packages and the browser of the socials that run in one, fetched by a made-up npm.
    "packages": {"web": True, "near": {"programs": ["node", "npm", "npx"], "there": []}, "files": ["snapchat/node_modules"], "cases": [SOCIALS, {"method": "POST", "path": "/api/snapchat/install"}, {"method": "POST", "path": "/api/snapchat/install"},
                 {**SOCIALS, "until": lambda v: not v["installing"]}, lines("snapchat-install", "Install complete"), DOCTOR]},
    "packages_had": {"web": True, "near": {"programs": ["node", "npm", "google-chrome-stable"], "there": []}, "cases": [{"method": "POST", "path": "/api/snapchat/install"}, lines("snapchat-install", "Install complete"), SOCIALS]},
    "packages_broken": {"web": True, "near": {"programs": ["node", "npm"], "there": []}, "has": {"snapchat/breaks": "browser"}, "cases": [{"method": "POST", "path": "/api/snapchat/install"}, lines("snapchat-install", "then retry"), SOCIALS]},
    "packages_none": {"web": True, "near": {"programs": ["node", "npm"], "there": []}, "has": {"snapchat/breaks": "all"}, "cases": [{"method": "POST", "path": "/api/snapchat/install"}, lines("snapchat-install", "failed with code"), {**SOCIALS, "until": lambda v: not v["installing"]}]},
    "fetches": {"only": "linux", "cases": [post("ffmpeg/install"), lines("ffmpeg-install", "failed"), post("opus/install"), lines("opus-install", "failed")]},
    # What an account that runs is told and asked.
    "commands": {"says": {"discord_1": {"mood_set": [{"ok": True, "mood": "flirty"}], "ping": [{"ok": True, "pong": 1}, None], "get_leaderboard": [{"rows": [{"username": "a"}], "filter_label": "mine"}, {}]}}, "files": ["play/asked.jsonl"], "cases": [
        *[{"method": "POST", "path": f"/api/accounts/{who}/mood", "send": {"mood": m}} for who, m in (("discord_1", " flirty "), ("discord_1", " "), ("discord_1", None), ("discord_9", "x"), ("discord_9", ""), ("discord_2", "x"), ("nobody", "x"))],
        *[{"method": "POST", "path": "/api/command", "send": s} for s in ({}, {"target": "discord_1"}, {"cmd": "ping"}, {"target": "discord_1", "cmd": "ping", "payload": {"a": "\u00e9"}}, {"target": "1", "cmd": "ping", "timeout": 0.5}, {"target": "discord_9", "cmd": "ping", "timeout": 0.1})],
        *[{"path": f"/api/stats/leaderboard?target={t}"} for t in ("discord_1", "discord_1&filter=7d", "discord_2", "discord_9", "nobody")],
    ]},
}
if __name__ == "__main__":
    print(json.dumps(list(GROUPS)))
