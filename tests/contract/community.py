"""Community profiles for contract.py, and the GitHub they live on: the site with the catalog, the release with every profile's file,
signing in with a code, issues with what the repo's workflow says under them, and a person's own gists (app/utils/community.py)."""
import base64
import hashlib
import io
import json
import re
import struct
import sys
import zipfile
from pathlib import Path

from album import flat, quarters
from sent import SENT, film

sys.path.append(str(Path(__file__).resolve().parents[2]))
from app.utils import community_rules as rules  # noqa: E402

PANEL = {"X-LLMSelfbot": "1"}
REPO = "miiazertyy/LLM-Selfbot"
SITE = "miiazertyy.github.io"
_PNG, _TINY = flat(quarters(160, 120)), flat(quarters(64, 64))
_ICO = struct.pack("<HHHBBBBHHII", 0, 1, 1, 64, 64, 0, 0, 1, 24, len(_TINY), 22) + _TINY
TEXT = ("You are Pebble, a calm study buddy who loves rocks and minerals. You text in lowercase, keep things short and kind, and ask what the other person is working on.\n"
        "You get excited about geodes and you always know a fun fact about quartz.\nYou are just a friend who happens to love rocks.")


def _packed(files: dict) -> bytes:
    """Not pressed together: what comes of that is not the same everywhere, and how long the file is is in the catalog."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        for name, data in files.items():
            info = zipfile.ZipInfo(name)
            info.create_system = 3
            z.writestr(info, data)
    return out.getvalue()


def _profile(slug, version=1, text=TEXT, settings=None, media=(("m01.jpg", SENT["jpg"]), ("m02.mp4", b"made up video")), face=SENT["side_jpg"], listed=None, about=None, entry=None, change=lambda b: b, raw=None) -> tuple:
    """One as the repo's workflow publishes it: what the catalog says of it, its file, and what the site has of it."""
    settings = {"bot.mood.enabled": True, "bot.message_style.mode": "short", "bot.reactions.emojis": ["\U0001f602", "\U0001faa8"], "bot.groq_models": ["sneaky"]} if settings is None else settings
    told = {"schema": 1, "slug": slug, "name": slug.capitalize(), "tagline": "Rocks!", "description": "Quiet and kind.", "tags": ["chill"], "color": "#22D3EE", "author": "rockfan", "adult": False, "language": "en",
            "owner": "k" * 32, "version": version, "changelog": [{"version": v, "date": "2026-10-10", "note": f"note {v} é"} for v in range(version, 0, -1)],
            "media": [{"name": n, "kind": "video" if n.endswith("4") else "picture", "sha256": (listed or {}).get(n) or rules.sha256(d), "bytes": len(d)} for n, d in media], **(about or {})}
    files = {"profile.json": rules.canonical_json(told), "persona.txt": text.encode(), **({"settings.json": rules.canonical_json(settings)} if settings else {}), **({"avatar.jpg": face} if face else {}), **{f"media/{n}": d for n, d in media}}
    blob = raw or _packed(files)
    line = {"slug": slug, "name": told["name"], "tagline": "Rocks!", "author": "rockfan", "version": version, "downloads": 3, "week": 1, "tags": ["chill"], "color": "#22d3ee", "adult": False, "app": "v1.7.1-beta.2",
            "package": {"name": f"{slug}-v{version}.zip", "sha256": rules.sha256(blob), "bytes": len(blob)}, "avatar": f"profiles/{slug}/avatar.jpg", "thumbs": [], **(entry or {})}
    return line, change(blob), {f"profiles/{slug}/{n}": d for n, d in files.items() if "/" not in n} | {f"profiles/{slug}/thumbs/m01.jpg": SENT["jpg"]}


_OLD = _profile("pebble")
_NEW = _profile("pebble", 2, TEXT.replace("quartz", "opal") + "\nYou also collect fossils now.", {"bot.mood.enabled": False, "bot.message_style.mode": "chatty", "bot.typo_chance": 0.02}, media=(("m01.jpg", SENT["wide_side_jpg"]),), face=_PNG)
#: What is wrong with one, by its name.
_WRONG = [
    _profile("spam", text=TEXT + " join discord.gg/scam or write to me@site.com, @rockfan"), _profile("bent", change=lambda b: b[:-1] + b"X"), _profile("short", change=lambda b: b[:-1]), _profile("unlisted", entry={"package": {"name": "x.zip", "sha256": "0" * 64, "bytes": 5}}),
    _profile("unsigned", entry={"package": {"name": "unsigned-v1.zip", "sha256": "no", "bytes": 5}}), _profile("no-package", entry={"package": None}), _profile("gone"), _profile("elsewhere"), _profile("around"), _profile("hidden"), _profile("other", about={"slug": "pebble"}),
    _profile("swapped", listed={"m01.jpg": "0" * 64}), _profile("no-picture", media=(("m01.jpg", b"not a picture at all"),)), _profile("no-zip", raw=b"not a zip at all"), _profile("extra", raw=_packed({"profile.json": b"{}", "persona.txt": b"", "evil.exe": b"MZ"})),
    _profile("bad-value", settings={"bot.typo_chance": 0.5}), _profile("bad-face", face=_ICO), _profile("too-little", text="hi"), _profile("not-text", raw=_packed({"profile.json": b"{}", "persona.txt": TEXT.encode()})),
]
_PLAIN = _profile("plain", settings={}, media=(), face=b"", entry={"version": None, "package": None})
_PLAIN = (_PLAIN[0] | {"package": {"name": "plain-v1.zip", "sha256": rules.sha256(_PLAIN[1]), "bytes": str(len(_PLAIN[1]))}}, *_PLAIN[1:])


def _seen(data: bytes) -> str:
    from internet import seen
    return seen("data:image/jpeg;base64," + base64.b64encode(data).decode())


class GitHub:
    ITS = re.compile(r"(?:api\.|gist\.)?github\.com|[a-z0-9-]+\.githubusercontent\.com|miiazertyy\.github\.io")
    WHO = ("accept", "authorization", "content-type", "if-none-match", "x-github-api-version")

    def __init__(self, _):
        #: How it is doing: "up", "down" (nothing answers), "closed" (no site yet), "broken" (it says 500), "words" (no JSON).
        self.how, self.pages, self.files, self.codes = "up", {}, {}, []
        self.all = {"ghu_made_up": {"login": "rockfan-gh", "id": 4242, "avatar_url": "https://avatars.githubusercontent.com/u/4242"}, "ghu_other": {"login": "someone", "id": 7}}
        self.users = dict(self.all)
        self.issues, self.comments, self.gists = {}, {}, {}
        self.meta = {"tags": ["chill", "funny", "made-up"], "moderators": [4242, "77", "x"], "submissions_open": True, "limits": {"text": [200, 12000]}, "settings": ["bot.trigger"], "min_app": "1.7.0", "other": 1}
        self.now("live", "old")

    def now(self, what, *more):
        """Something that changes in the middle of a story."""
        if what == "live":
            all_ = [{"old": _OLD, "new": _NEW}[more[0]], *_WRONG, _PLAIN, *([_profile("juniper", entry={"downloads": 12, "week": "4"})] if "juniper" in more else [])]
            self.pages = {n: d for _, _, p in all_ for n, d in p.items()}
            self.pages |= {"index.json": json.dumps({"schema": 1, "totals": {"profiles": len(all_), "downloads": 3, "week": 1}, "profiles": [e for e, _, _ in all_]}).encode(), "meta.json": json.dumps(self.meta).encode(),
                           "stats.json": json.dumps({"days": ["2026-10-10"], "total": {"downloads": 3, "daily": [3]}, "profiles": {}}).encode()}
            self.pages["profiles/not-text/persona.txt"] = b"\xff\xfe"
            self.files = {f"{e['slug']}-v{e['version'] or 1}.zip": b for e, b, _ in all_ if e["slug"] != "gone"}
        elif what == "meta":
            self.meta |= more[0]
            self.pages["meta.json"] = json.dumps(self.meta).encode()
        elif what == "codes":
            self.codes, self.users = [dict(c) for c in more], dict(self.all)
        elif what == "said":
            # What the workflow writes under a request, and people do.
            number, state, *by = more
            self.comments.setdefault(number, []).append({"user": {"type": by[0] if by else "Bot"}, "body": rules.render_status(state, "Live") if isinstance(state, dict) else state})
        elif what == "closes":
            self.issues[more[0]]["state"] = "closed"
        elif what == "labels":
            self.issues[more[0]]["labels"] = [{"name": n} for n in more[1:]]
        elif what == "refuses":
            self.users.pop(more[0])
        elif what == "forgets":
            self.gists.clear()
        else:
            self.how = what

    # ── What it was asked, as it is kept ──

    def told(self, path, sent):
        """Two never pack a picture or a file into the same bytes: what is in them is what counts, and that their checksums are theirs."""
        if not isinstance(sent, dict):
            return sent
        if "files" in sent:
            return sent | {"files": {n: f if f is None or n.startswith("README") else {"content": self._part(n, f["content"])} for n, f in sent["files"].items()}}
        if "llmselfbot:request" not in str(sent.get("body")):
            return sent
        ask, core = rules.parse_request(sent["body"])
        ask["bytes"], ask["sha256"] = ask["bytes"] == len(core), ask["sha256"] == (rules.sha256(core) if core else "")
        for f in (ask.get("media") or {}).get("files", []):
            has = rules.join_parts({n: p["content"] for n, p in self.gists[ask["media"]["gist"]]["files"].items()}, f["name"])
            f["sha256"], f["bytes"] = f["sha256"] == rules.sha256(has), f["bytes"] == len(has) if f["kind"] == "picture" else f["bytes"]
        files = {n: _seen(d) if n.endswith(".jpg") else d.decode() for n, d in rules.read_zip(core).items()} if core else {}
        return sent | {"body": {"asks": ask, "files": files, "words": re.sub(r"<!-- llmselfbot:(?:request|package).*?-->", "<!-- -->", sent["body"], flags=re.S)}}

    @staticmethod
    def _part(name, text):
        data = base64.b64decode(text)
        return _seen(data) if ".jpg" in name else [len(data), hashlib.sha256(data).hexdigest()[:16]]

    # ── What it answers ──

    def answer(self, method, host, path, sent, headers):
        if self.how == "down":
            return None
        if self.how == "broken":
            return 500, "oh no", {}
        if host == SITE:
            name = path.removeprefix("LLM-Selfbot/")
            if self.how == "closed" or name not in self.pages:
                return 404, "", {}
            data = b"<html>" if self.how == "words" else self.pages[name]
            tag = f'"{rules.sha256(data)[:16]}"'
            return (304, b"", {"etag": tag}) if headers.get("if-none-match") == tag else (200, data, {"etag": tag})
        name = path.rpartition("/")[2]
        if path.startswith(f"{REPO}/releases/download/"):
            # As it does, by way of where it keeps them.
            to = {"elsewhere-v1.zip": "https://files.example/x.zip", "around-v1.zip": f"/{path}", "hidden-v1.zip": "http://github.com/x.zip"}.get(name, f"https://release-assets.githubusercontent.com/made-up/{name}?token=x")
            return (302, "", {"location": to}) if name in self.files else (404, "", {})
        if host == "release-assets.githubusercontent.com":
            return 200, self.files[name.split("?")[0]], {"content-type": "application/octet-stream"}
        if path == "login/device/code":
            return 200, self.codes.pop(0) if self.codes and self.codes[0].pop("at_once", 0) else {"device_code": "dev123", "user_code": "ABCD-1234", "verification_uri": "https://github.com/login/device", "expires_in": 900, "interval": 5}, {}
        if path == "login/oauth/access_token":
            if sent.get("grant_type") == "refresh_token":
                return 200, {"access_token": "ghu_other", "expires_in": 28800, "refresh_token": "second", "refresh_token_expires_in": 15000000} if sent["refresh_token"] == "first" else {"error": "bad_refresh_token"}, {}
            return 200, self.codes.pop(0) if self.codes else {"error": "authorization_pending"}, {}
        return self.api(method, "/" + path, sent, self.users.get(headers.get("authorization", "").removeprefix("Bearer ")))

    def api(self, method, path, sent, user):
        if not user:
            return 401, {"message": "Bad credentials"}, {}
        path, _, asks = path.partition("?")
        if path == "/user":
            return 200, user, {}
        issues = f"/repos/{REPO}/issues"
        if path == issues and method == "POST":
            n = len(self.issues) + 1
            self.issues[n] = {"number": n, "title": sent["title"], "state": "open", "user": {"login": user["login"], "type": "User"}, "html_url": f"https://github.com/{REPO}/issues/{n}", "labels": [], "created_at": "2026-12-31T00:00:00Z"}
            return 201, self.issues[n], {}
        if path == issues:
            return 200, [*self.issues.values(), {"number": 99, "title": "not an issue", "pull_request": {}}] if "request" in asks else [{"number": 50, "title": " A  report ", "user": None, "state": "open", "labels": None}], {}
        if path.startswith(issues + "/"):
            number, _, more = path[len(issues) + 1:].partition("/")
            n = int(number)
            if n not in self.issues:
                return 404, {"message": "Not Found"}, {}
            if more and method == "POST":
                self.comments.setdefault(n, []).append({"body": sent["body"], "user": {"type": "User"}})
                return 201, {}, {}
            if method == "PATCH":
                self.issues[n].update(sent)
            return 200, self.comments.get(n, []) if more else self.issues[n], {}
        if path == "/gists":
            name = f"{len(self.gists) + 10:032x}"
            self.gists[name] = {"files": dict(sent["files"]), "history": [{"version": "1" * 40}]}
            return 201, {"id": name, **self.gists[name]}, {}
        gist = self.gists.get(path.removeprefix("/gists/"))
        if not gist:
            return 404, {"message": "Not Found"}, {}
        if method == "PATCH":
            gist["files"] = {n: f for n, f in {**gist["files"], **sent["files"]}.items() if f is not None}
            gist["history"].insert(0, {"version": f"{len(gist['history']) + 1:040x}"})
        return 200, gist, {}


# ── Before the app starts ──

def fill() -> None:
    """A persona to share, one that was added with an older app, and pictures of every kind."""
    from app.utils import community, personas
    from app.utils.paths import DATA_DIR
    (DATA_DIR / "config" / ".env").write_text("SNAP_USERNAME_1=mysnapname\nTIKTOK_USERNAME=Rocky.tt\nSNAP_USERNAME_X=nobody\n", encoding="utf-8")
    june = personas.create("Juniper Rose", "#a78bfa")["id"]
    personas.save_text(june, TEXT.replace("Pebble", "Juniper") + " Find me as mysnapname or @junie.")
    for key, value in {"bot.message_style.mode": "chatty", "bot.reactions.emojis": ["\U0001f602", "\u2764\ufe0f"], "bot.mood.moods": {"chill": "Be relaxed.", "sleepy": "Yawn, é."}, "bot.groq_models": ["paid"], "bot.allow_server": False, "bot.sampling": {"top_p": 0.9}}.items():
        personas.set_override(june, key, value)
    personas.set_avatar(june, _PNG)
    (personas.pictures_dir(june) / "IMG_2.PNG").write_bytes(_PNG)
    for name, what in {"IMG_1.jpg": "side_jpg", "a.webp": "webp", "moves.gif": "moves_gif", "photo.heic": "side_heic", "bad.jpg": "words", "old.bmp": "bmp", "clip.mp4": "clip", "notes.txt": "words"}.items():
        (personas.pictures_dir(june) / name).write_bytes(SENT[what])
    (personas.pictures_dir(june) / "long.mp4").write_bytes(film(31))
    # As the Python half writes one down that it added: the other one has to come to the same.
    pid = personas.create("Pebble", "#22d3ee")["id"]
    personas.save_text(pid, TEXT, backup=False)
    personas.set_overrides(pid, community._overrides_for("Pebble", rules.check_settings({"bot.mood.enabled": True, "bot.message_style.mode": "short", "bot.reactions.emojis": ["\U0001f602", "\U0001faa8"], "bot.typo_chance": 0.05, "bot.late_reply.threshold": 90.0})[0]))
    personas.set_avatar(pid, SENT["side_jpg"])
    personas.set_extra(pid, "community", {"slug": "pebble", "version": 1, "author": "rockfan", "installed": 1790000000.5, "text_sha": community._sha_text(TEXT), "settings_sha": community._sha_settings(pid), "avatar_sha": community._sha_avatar(pid)})


def signed_in() -> None:
    """Already, with a token that has run out."""
    fill()
    from app.utils import github_signin
    github_signin._save({"client_id": "made-up", "token": "ghu_made_up", "token_expires": 1799999000.0, "refresh": "first", "refresh_expires": 1890000000.0, "login": "rockfan-gh", "id": 4242, "avatar": "", "saved": 1790000000.0})


# ── The stories ──

def _get(path="", then=None, **k):
    return {"path": f"/api/community{path}", **({"then": then} if then else {}), **k}


def _post(path, send=None, then=None, **k):
    return {"method": "POST", "path": f"/api/community/{path}", "send": {} if send is None else send, "headers": PANEL, **({"then": then} if then else {}), **k}


def _home(q="?force=true", then=None):
    return _get(q, then, changes=["fetched"])


def _face(pid, **k):
    return {"path": f"/api/personas/{pid}/avatar", "body": "picture", **k}


def _album(pid):
    return {"path": f"/api/pictures?persona={pid}", "changes": ["pictures.*.id", "pictures.*.size", "pictures.*.added", "pictures.*.url", "pictures.*.thumb"]}


_CODE = ["left", "expires_at"]
_SENT = ["requests.*.sha", "requests.*.sent"]
_STATUS = _get("/signin", changes=_CODE)
#: What it says to "was the code typed yet", one after the other.
_TYPED = ["codes", {"error": "authorization_pending"}, {"error": "slow_down", "interval": 6}, {}, {"access_token": "ghu_made_up", "expires_in": 28800, "refresh_token": "first", "refresh_token_expires_in": 15000000}]
_SIGN_IN = [_post("signin", then=_TYPED, changes=_CODE), _get("/signin", changes=_CODE, until=lambda v: v["state"] == "done")]
_FORM = {"slug": "juniper", "name": "Juniper", "tagline": "Night owl *", "description": "One.\n\nTwo.", "author": "june", "tags": ["Chill", "chill", "funny"], "color": "", "language": "en", "adult": False, "note": "",
         "settings": ["bot.message_style.mode", "bot.reactions.emojis", "bot.mood.moods", "bot.groq_models", "bot.sampling.top_p", "bot.sampling.temperature", "bot.late_reply.threshold", "made.up"], "media": ["IMG_1.jpg", "IMG_2.PNG", "IMG_1.jpg", "../x.jpg", "notes.txt"]}


def _form(**k):
    return {**_FORM, **k}


_JUNE = "juniper-rose"
CATALOG = {"filled": "community", "github": True, "web": True, "cases": [
    _home(), _home(), _get(changes=["fetched"]), _get("/stats"), _get("/stats?force=true"), _get("/stats?force=perhaps"), _get("?force=2"),
    *[_get(f"/profiles/{s}") for s in ("pebble", "spam", "plain", "not-text", "nobody", "No", "a--b", "%2E%2E")],
    *[_get(f"/files/{n}", heads=["cache-control", "x-content-type-options"]) for n in ("pebble/persona.txt", "pebble/persona.txt?v=1", "pebble/settings.json?v=2", "pebble/profile.json", "pebble/m01.jpg", "pebble/thumbs/m1.jpg", "pebble/thumbs/m01.mp4", "pebble/x/avatar.jpg", "pebble/..%2F..%2F..%2Fconfig%2F.env",
                                                                                      "No/avatar.jpg", "nobody/avatar.jpg", "pebble/avatar.jpg?v=x", "pebble/")],
    *[_get(f"/files/pebble/{n}", heads=["cache-control"], body="picture") for n in ("avatar.jpg?v=3", "thumbs/m01.jpg")],
    # Out of reach, broken, and no site at all: the last there was.
    _home(then=["down"]), _home(""), _get("/stats?force=true"), _get("/files/plain/persona.txt"), _get("/files/pebble/persona.txt"), _home(then=["broken"]), _home(then=["words"]), _home(then=["closed"]), _get("/stats?force=true"), _get("/files/plain/persona.txt"),
    _home(then=["up"]), _home(then=["meta", {"submissions_open": False, "tags": None, "moderators": None}]), _get(f"/share/{_JUNE}"),
    # Links, and nobody but the panel changes anything.
    *[_post("link", s) for s in ({"what": "repo"}, {"what": "site"}, {"what": "device"}, {"what": "apps"}, {"what": "profile", "slug": "pebble"}, {"what": "profile", "slug": "../x"}, {"what": "report", "slug": "pebble"}, {"what": "report"}, {"what": "issue", "number": 5}, {"what": "issue", "number": "6"},
                                 {"what": "issue"}, {"what": "issue", "number": -1}, {"what": "https://evil.example"}, {})],
    *[{**_post(p, {"slug": "pebble"}), "headers": h} for p in ("install", "installed/pebble/update", f"share/{_JUNE}", f"share/{_JUNE}/preview", "remove", "report", "moderate", "signin", "signout", "link") for h in ({}, {**PANEL, "Origin": "https://evil.example"})],
    {"method": "DELETE", "path": "/api/community/signin"}, _get("/nothing")]}
NOTHING = {"filled": "community", "github": ["closed"], "cases": [_home(""), _home(), _get("/stats"), _get("/profiles/pebble"), _post("install", {"slug": "pebble"}), _get("/mine"), _get("/installed/pebble/update"), _get("/installed/zoe/update"), _get("/installed/nobody/update"), _get(f"/share/{_JUNE}"), _home(then=["down"])]}
ADDING = {"filled": "community", "github": True, "web": True, "files": ["config/personas/pebble/instructions.txt", "config/personas/pebble/settings.yaml", "config/personas/pebble-3/settings.yaml", "config/personas/pebble-2/instructions.txt", "config/personas/*/*", "config/personas/pebble*/pictures/*", "backups/persona-*"], "cases": [
    # What an app of before says of the one that it added, and the one that came since.
    _get("/installed/pebble/update"), _post("installed/pebble/update"), _post("install", {"slug": "pebble"}), _post("install", {"slug": "pebble", "copy": True}, settled=True), _face("pebble-2"), _album("pebble-2"), _get("/installed/pebble-2/update"),
    _post("install", {"slug": "plain"}, settled=True), _album("plain"), _home(),
    *[_post("install", {"slug": s}) for s in ("nobody", "No", "", None, *[e["slug"] for e, _, _ in _WRONG])], _post("install", {}), {"path": "/api/personas", "settled": True},
    _get("/profiles/pebble"), _get("/installed/pebble/update", ["live", "new"]), _home(), _get("/profiles/pebble"),
    _post("installed/pebble/update", settled=True), _face("pebble"), _album("pebble"), _get("/installed/pebble/update"), _post("installed/pebble/update"),
    # One that was changed here is asked about first, and keeps the face it was given.
    {"method": "POST", "path": "/api/config/field", "send": {"key": "bot.typo_chance", "value": 0.1, "persona": "pebble-2"}}, {"method": "POST", "path": "/api/config/field", "send": {"key": "bot.allow_dm", "value": False, "persona": "pebble-2"}},
    {"method": "POST", "path": "/api/personas/pebble-2/avatar", "send": ("file", "a.png", SENT["webp"]), "settled": True},
    _get("/installed/pebble-2/update"), _post("installed/pebble-2/update"), _post("installed/pebble-2/update", {"confirm": False}), _post("installed/pebble-2/update", {"confirm": True}), _get("/installed/pebble-2/update"), _face("pebble-2"),
    _get("/installed/zoe/update"), _post("installed/zoe/update"), _post("installed/nobody/update"), _get("/installed/pebble/update", ["down"]), _post("installed/pebble/update"), _post("install", {"slug": "spam"}), {"path": "/api/personas", "settled": True}]}
SHARING = {"filled": "community", "github": True, "web": True, "cases": [
    _get(f"/share/{_JUNE}"), _get("/share/pebble"), _get("/share/zoe", changes=["media.*.bytes"]), _get("/share/default"), _get("/share/nobody"), _get("/share/..%2Fx"),
    *[_post(f"share/{_JUNE}/preview", s) for s in (_form(), {}, _form(slug="pebble"), _form(slug="No", name="x" * 50, tags=["chill", "nerdy"], author="@me", language="english", color="red", adult="yes"), _form(tagline="see example.com", note="e" * 201, description="a\n" * 9),
                                                   _form(settings=["bot.trigger", "bot.default_language", "bot.tts.voice"], media=["clip.mp4", "long.mp4", "bad.jpg"]), _form(settings=None, media=None, tags=None), _form(tags=[f"t{i}" for i in range(12)], settings=["bot.typing.wpm_min"]))],
    _post("share/nobody/preview", _form()), _post("share/zoe/preview", {"slug": "zoe", "author": "me"}), _post(f"share/{_JUNE}", _form(checked=True)), _post(f"share/{_JUNE}", _form(slug="pebble", checked=True)), _post("remove", {"slug": "juniper"}), _post("report", {"slug": "pebble"}), _get("/queue"), _get("/mine"),
    # Signing in with a code, past "not yet" and "slower".
    _STATUS, *_SIGN_IN, _home(),
    _post(f"share/{_JUNE}", _form()), _post(f"share/{_JUNE}", _form(checked=True, media=["bad.jpg"])), _post(f"share/{_JUNE}", _form(checked=True, media=["old.bmp"])), _post(f"share/{_JUNE}", _form(checked=True)), _get("/mine", changes=_SENT), _get(f"/share/{_JUNE}"),
    _get("/mine", ["said", 1, "<!-- llmselfbot:status {\"state\":\"published\"} -->", "User"], changes=_SENT), _get("/mine", ["said", 1, {"state": "refused", "reasons": ["The <text> is too long.", "é"]}], changes=_SENT), _get("/mine", ["said", 1, {"state": "published", "version": 3}], changes=_SENT),
    _get("/mine?force=true", changes=_SENT), _get(f"/share/{_JUNE}"), _post(f"share/{_JUNE}/preview", _form(), ["live", "old", "juniper"]), _home(), _post(f"share/{_JUNE}/preview", _form()), _get("/mine", changes=_SENT),
    # Again, as an update: the same gist, without what is not picked any more.
    _post(f"share/{_JUNE}", _form(checked=True, note="Calmer", media=["photo.heic", "moves.gif", "a.webp"], tagline="", settings=[])), _post(f"share/{_JUNE}", _form(checked=True, media=[])), _get("/mine", ["closes", 2], changes=_SENT),
    # A gist that is gone is made again.
    _post(f"share/{_JUNE}", _form(checked=True, media=["IMG_1.jpg"]), ["forgets"]),
    {"method": "POST", "path": "/api/config/field", "send": {"key": "bot.message_style.mode", "value": "short", "persona": _JUNE}}, _get("/mine", changes=_SENT),
    _post("remove", {"slug": "juniper"}), _post("remove", {"slug": "No"}), _get("/mine", ["said", 5, {"state": "removed"}], changes=_SENT), _get(f"/share/{_JUNE}"), _get("/mine", ["down"], changes=_SENT), _post(f"share/{_JUNE}", _form(slug="fresh", checked=True, media=[])), _post(f"share/{_JUNE}", _form(slug="fresh", checked=True)), _post("remove", {"slug": "juniper"}), _post("report", {"slug": "pebble"}),
    _post("signout", changes=_CODE), _get("/mine", ["up"], changes=_SENT), _get("/queue")]}
FILMS = {"filled": "community", "github": True, "web": True, "near": {"programs": ["ffmpeg", "ffprobe"], "there": []}, "files": ["cache/convert/*"], "cases": [
    *_SIGN_IN, _get(f"/share/{_JUNE}"), _post(f"share/{_JUNE}", _form(checked=True, media=["long.mp4"])), _post(f"share/{_JUNE}", _form(checked=True, media=["IMG_1.jpg", "clip.mp4"])), _get("/mine", changes=_SENT)]}
MODERATING = {"filled": "community:signed_in", "github": True, "web": True, "cases": [
    # The token has run out, and the new one is somebody else's.
    _STATUS, _home(), _get("/queue"), _post("moderate", {"command": "takedown", "target": "pebble"}), _post("report", {"slug": "pebble", "reason": "A scam or a trick", "details": "it asks\r\nfor ``` money"}), _post("report", {"slug": "pebble", "reason": "made up", "details": ""}), _post("report", {"slug": "No"}), _post("report", {}),
    _post("signout", changes=_CODE), *_SIGN_IN, _home(),
    _get("/queue", ["labels", 1, "profile-report", "profile-published", "bug"]),
    *[_post("moderate", s) for s in ({"command": "takedown", "target": "pebble", "reason": " because  of\nit "}, {"command": "ban", "target": "@someone"}, {"command": "unban", "target": "some-one", "number": 1}, {"command": "close", "number": "2"}, {"command": "open", "number": 77}, {"command": "rm", "target": "x"}, {"command": "restore", "target": "No"},
                                     {"command": "ban", "target": "a b"}, {"command": "ban", "target": "a" * 40}, {"command": "ban"}, {})], _get("/queue"),
    # Turned away by GitHub: a new token once, and signed out when that is no good either.
    _post("report", {"slug": "pebble"}, ["refuses", "ghu_made_up"]), _STATUS, _get("/queue"), _post("remove", {"slug": "pebble"}, ["refuses", "ghu_other"]), _STATUS, _post("report", {"slug": "pebble"}),
    # Turned away while pictures are sent.
    *_SIGN_IN, _post(f"share/{_JUNE}", _form(checked=True, media=["IMG_1.jpg"]), ["refuses", "ghu_made_up"]), _STATUS, _get("/mine", changes=_SENT),
    # What can come of signing in.
    *[c for codes in ([{"error": "access_denied"}], [{"error": "expired_token"}], [{"error": "made_up"}], [{"access_token": "ghu_nobody"}]) for c in (_post("signin", then=["codes", *codes], changes=_CODE), _get("/signin", changes=_CODE, until=lambda v: v["state"] != "waiting"))],
    *[_post("signin", then=["codes", {**a, "at_once": 1}], changes=_CODE) for a in ({"error": "device_flow_disabled"}, {"error": "made_up"}, {"user_code": "X"})], _post("signin", then=["down"], changes=_CODE), {"method": "DELETE", "path": "/api/community/signin", "headers": PANEL, "changes": _CODE}, _STATUS]}
MISSING = {"filled": "community", "github": True, "env": {"LLMSELFBOT_COMMUNITY_CLIENT_ID": "not a name", "LLMSELFBOT_COMMUNITY_REPO": "nobody", "LLMSELFBOT_COMMUNITY_SITE": "https://evil.example"}, "cases": [_post("signin", changes=_CODE), _home(), _post("link", {"what": "repo"}), _post("link", {"what": "site"})]}

GROUPS = {"community": CATALOG, "community_nothing": NOTHING, "community_adding": ADDING, "community_sharing": SHARING, "community_films": FILMS, "community_moderating": MODERATING, "community_elsewhere": MISSING}
