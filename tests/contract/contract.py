"""What the panel's routes answer, written down, so the Rust app can be checked against the Python one (docs/RUST_PORT.md).

    python tests/contract/contract.py record               ask the Python app, keep the answers in answers/
    python tests/contract/contract.py check                ask the Python app, compare with the kept ones
    python tests/contract/contract.py check --rust <exe>   the same questions to the Rust app, with the Python one behind it

Each group (cases.py) is a list of questions asked in order on a made-up data folder of its own, so a write and what is
read after it are one story. An answer is its status, its type and its body, keys in their order: the page shows some
lists in it. What can't be the same twice, folders and times, is replaced by a word.
"""
import argparse
import difflib
import http.client
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
ANSWERS = HERE / "answers"
sys.path.insert(0, str(HERE))
from cases import GROUPS, make_data  # noqa: E402
from internet import Internet  # noqa: E402
from nearby import FILES  # noqa: E402


_given, _giving = set(), threading.Lock()


def free_port() -> int:
    """One nobody has, and never the same twice: groups run side by side, and one of them would talk to another's app."""
    with _giving:
        while True:
            with socket.socket() as s:
                s.bind(("127.0.0.1", 0))
                port = s.getsockname()[1]
            if port not in _given:
                _given.add(port)
                return port


#: What the made-up computer of the groups about this computer's own models has, in GB: memory, a graphics card's, and room.
MACHINE = "16,0,100"


def programs(box: Path, names) -> None:
    """A folder with every program there is on it (programs.py)."""
    on = box / "programs"
    on.mkdir()
    for name in (*names, "pgrep", "xdg-open", "open"):
        (on / name).write_text(f"#!{sys.executable}\n" + (HERE / "programs.py").read_text(encoding="utf-8"), encoding="utf-8")
        (on / name).chmod(0o755)


def environment(data: Path, web: str = "", near: bool = False, device: str = "linux-x64") -> dict:
    """The same on every computer: one made-up device, no keys of whoever runs this. `web`: where the internet is. `near`:
    this computer's own programs, servers and memory are made up as well."""
    keep = {k: v for k, v in os.environ.items()
            if k.upper() in ("PATH", "SYSTEMROOT", "TEMP", "TMP", "TMPDIR", "HOME", "USERPROFILE", "COMSPEC", "PATHEXT", "LANG")}
    return {**keep, "LLMSELFBOT_DATA_DIR": str(data), "LLMSELFBOT_DEVICE": device, "PYTHONIOENCODING": "utf-8",
            "PYTHONDONTWRITEBYTECODE": "1", "LLMSELFBOT_FRONT": "made-up-secret",
            # A Friday, three in the morning on a computer five hours behind UTC: the days of the two are not the same.
            "LLMSELFBOT_NOW": "1800000000", "TZ": "EST5", **({"LLMSELFBOT_AHEAD": "-18000"} if sys.platform == "win32" else {}), "LLMSELFBOT_WAITS": "0.01",
            # How long an account is waited for that says nothing.
            "LLMSELFBOT_PATIENCE": "2", **({"LLMSELFBOT_WEB_AT": f"http://{web}"} if web else {}),
            # Never a real account, nor one that runs in the Rust app itself (bridge_check.py has those).
            "LLMSELFBOT_OURS": "", "LLMSELFBOT_ARGV": json.dumps([sys.executable, str(HERE / "worker.py")]),
            **({"LLMSELFBOT_MACHINE": MACHINE, "PATH": str(data.parent / "programs"), "HOME": str(data.parent / "home"),
                "USERPROFILE": str(data.parent / "home")} if near else {})}


class Running:
    """A panel on a data folder: Python's, or Rust's with Python's behind it."""

    def __init__(self, data: Path, rust: str = "", web: str = "", near: bool = False, begin: bool = False, more: dict | None = None):
        self.data, self.procs, self.logs = data, [], []
        port = free_port()
        env = {**environment(data, web, near), **(more or {}), **({"LLMSELFBOT_BEGIN": "1"} if begin and not rust else {})}
        self._start([sys.executable, str(HERE / "panel.py"), str(port)], env, port)
        if rust:
            front = free_port()
            # What only Python knows of this copy: app/web/front.py says it to the Rust half as it starts it.
            env["LLMSELFBOT_TOLD"] = json.dumps({**json.loads(ask(f"http://127.0.0.1:{port}", "GET", "/api/_told")["raw"]), "boot": "of the one before"})
            self._start([rust, "--with-parent", "--port", str(front), "--backend", f"http://127.0.0.1:{port}"], env, front)
            port = front
            if begin:
                self.procs[-1].stdin.write(b'{"id": 1, "do": "local"}\n')
                self.procs[-1].stdin.flush()
        if begin:       # it may move to another server's address first: not asked anything before that
            time.sleep(0.5)
        self.url = f"http://127.0.0.1:{port}"

    def _start(self, cmd, env, port):
        log = open(self.data.parent / f"{self.data.name}-{len(self.procs)}.log", "wb")
        self.logs.append(Path(log.name))
        p = subprocess.Popen(cmd, env=env, cwd=ROOT, stdout=log, stderr=log, stdin=subprocess.PIPE)
        self.procs.append(p)
        for _ in range(600):
            if p.poll() is not None:
                break
            try:
                socket.create_connection(("127.0.0.1", port), 0.2).close()
                return
            except OSError:
                time.sleep(0.05)
        self.stop()
        raise SystemExit(f"{cmd[0]} did not start: {Path(log.name).read_text(encoding='utf-8', errors='replace')[-1500:]}")

    def said(self) -> str:
        """Whether each still runs, and the end of what it wrote."""
        return "\n".join(f"{log.name}, {'running' if p.poll() is None else f'ended with {p.poll()}'}: "
                         + log.read_text(encoding="utf-8", errors="replace")[-1500:] for p, log in zip(self.procs, self.logs))

    def stop(self):
        for p in reversed(self.procs):
            p.terminate()
            try:
                p.wait(5)
            except subprocess.TimeoutExpired:
                p.kill()


def ask(url: str, method: str, path: str, body=None, headers=None) -> dict:
    data = None
    headers = dict(headers or {})
    if isinstance(body, bytes):
        data = body
    elif isinstance(body, (dict, list)):
        data, headers["content-type"] = json.dumps(body).encode(), "application/json"
    elif isinstance(body, tuple):
        # A form with one file in it: its field, its name, what is in it.
        data = (f'--made-up-edge\r\nContent-Disposition: form-data; name="{body[0]}"; filename="{body[1]}"\r\n'
                "Content-Type: application/octet-stream\r\n\r\n").encode() + (body[2] if isinstance(body[2], bytes) else body[2].encode()) + b"\r\n--made-up-edge--\r\n"
        headers["content-type"] = "multipart/form-data; boundary=made-up-edge"
    elif body is not None:
        data = body.encode()
    # One that stays open, not urllib's: a server that answers without reading what it was sent closes that one with the
    # rest still on its way, and Windows then throws the answer away as well (WinError 10053).
    c = http.client.HTTPConnection(url.removeprefix("http://"), timeout=30)
    try:
        c.request(method, path, body=data, headers=headers)
        r = c.getresponse()
        return {"status": r.status, "head": r.headers, "raw": r.read()}
    finally:
        c.close()


def packed(raw: bytes) -> dict:
    """What is in a zip: each file by its name, with what it says, or how long it is and what is in it."""
    import hashlib
    import io
    import sqlite3
    import zipfile

    def one(name, data):
        if name.endswith(".db"):
            with tempfile.TemporaryDirectory() as d:
                (Path(d) / "x.db").write_bytes(data)
                db = sqlite3.connect(Path(d) / "x.db")
                try:
                    return {t: db.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0] for (t,) in db.execute("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name").fetchall()}
                finally:
                    db.close()
        if name == "selfbot-export.json":
            return {**json.loads(data), "created": "*"}
        if name.endswith("wide.PNG"):
            # Each system packs one its own way.
            return picture(data)
        # Git writes them with other line ends on Windows, and a persona says when it was made.
        return [len(data := re.sub(rb"created: [\d.]+", b"created: *", data.replace(b"\r\n", b"\n"))), hashlib.sha256(data).hexdigest()[:16]]
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        assert z.testzip() is None
        return {n: one(n, z.read(n)) for n in sorted(z.namelist())}


def there_yet(value, until):
    """`until`: a key of the answer that has to be true, or a question about the whole of it."""
    return until(value) if callable(until) else value[until]


def setting(data: Path, key: str, value) -> None:
    """One of everyone's settings, before the app starts."""
    path = data / "config" / "config.yaml"
    all_ = yaml.safe_load(path.read_text(encoding="utf-8"))
    at = all_
    *on, last = key.split(".")
    for k in on:
        at = at.setdefault(k, {})
    at[last] = value
    path.write_text(yaml.safe_dump(all_, allow_unicode=True, sort_keys=False), encoding="utf-8")


def picture(raw: bytes) -> dict:
    """What a picture is, whoever packed it: its size, and the colour of each quarter."""
    import io

    from PIL import Image
    with Image.open(io.BytesIO(raw)) as im:
        four = im.convert("RGB").resize((2, 2), Image.Resampling.BOX)
        return {"kind": im.format, "size": list(im.size), "quarters": [list(four.getpixel((x, y))) for y in (0, 1) for x in (0, 1)]}


# Made up on the spot: a change's number, a question's, when something was made, and the time in the address of a face.
ON_THE_SPOT = (re.compile(r'(\\*"(?:change_)?id\\*": ?\\*")[0-9a-f]{10}(?:[0-9a-f]{2})?(?=\\*")'), re.compile(r'("(?:ts|started|created)": ?)[1-9][\d.]*'), re.compile(r"(avatar\?v=)[1-9]\d*"))


def settled(text: str) -> str:
    for made_up in ON_THE_SPOT:
        text = made_up.sub(r'\1*' if "avatar" in made_up.pattern or "change_" in made_up.pattern else r'\1"*"', text)
    return text


def answer(got: dict, data: Path, case: dict, web: str = "\0") -> dict:
    """An answer as it is kept."""
    # Windows has a name of its own for a zip.
    kind = (got["head"].get("content-type") or "").split(";")[0].replace("x-zip-compressed", "zip")
    out = {"status": got["status"], "type": kind}
    for h in case.get("heads", ()):
        out.setdefault("heads", {})[h] = re.sub(r"-\d{8}-\d{6}", "-*", got["head"].get(h) or "") or None
    text = got["raw"].decode("utf-8", "replace").replace(json.dumps(str(data))[1:-1], "{DATA}").replace(str(data), "{DATA}").replace(str(data.parent), "{BOX}").replace(json.dumps(str(ROOT))[1:-1], "{APP}").replace(web, "{WEB}")
    # The one of this run, and when a backup was made.
    text = re.sub(r"(selfbot-export|backup)-\d{8}-\d{6}", r"\1-*", re.sub(r'"Port \d+"', '"Port *"', text))
    # A length that was looked for and not found is the same nothing.
    text = re.sub(r'(?<="duration":)( ?)0\.0(?=[,}])', r"\g<1>0", text)
    # Each system has its own number for the same thing.
    text = re.sub(r"\[(?:Errno (?:61|111)|WinError 10061)\] ", "[Errno 111] ", text)
    if case.get("when"):
        # By this computer's own clock, which on Windows is not to be moved for one program.
        text = re.sub(r"\[\d{4}-\d\d-\d\d \d\d:\d\d\] ", "[when] ", text)
    # A folder is a folder, whichever way its slashes lean.
    text = re.sub(r'(?:\{(?:DATA|APP|BOX)\}|(?<=archive: )\w:)(?:\\\\|[^"\s\\])*', lambda m: m[0].replace("\\\\", "/"), text)
    # The seconds a story has been running for.
    text = re.sub(r"(T\d\d:\d\d:)\d\dZ", r"\1--Z", text)
    text = re.sub(r'(?<="reset_at":)\s*(\d[\d.]*)', lambda m: str(round(float(m[1]) / 60) * 60), text)
    if case.get("body") == "status":
        # What is in it is a matter of moments.
        return out
    if kind == "application/json":
        value = json.loads(settled(text) if case.get("settled") else text)
        if case.get("leave"):
            # Of what is on this computer, not of the story.
            value["checks"] = [c for c in value["checks"] if c["id"] not in case["leave"]]
        for path in case.get("changes", ()):
            blank(value, path.split("."))
        out["json"] = value
    elif case.get("body") == "picture":
        out["picture"] = picture(got["raw"])
    elif case.get("body") == "zip" and got["status"] == 200:
        out["zip"] = packed(got["raw"])
    elif kind == "audio/wav":
        import hashlib
        # How fast it goes, how long it is, and what is in it.
        out["sound"] = [int.from_bytes(got["raw"][24:28], "little"), len(got["raw"]), hashlib.sha256(got["raw"]).hexdigest()[:16]]
    elif case.get("body") != "length":
        out["text"] = text
    else:
        out["length"] = len(got["raw"])
    return out


def blank(value, path) -> None:
    """The value at a.b.* replaced by "*"."""
    if not path:
        return
    head, rest = path[0], path[1:]
    keys = (list(value) if isinstance(value, dict) else range(len(value))) if head == "*" else [head]
    for k in keys:
        if isinstance(value, dict) and k in value or isinstance(value, list) and isinstance(k, int):
            if rest:
                blank(value[k], rest)
            else:
                value[k] = "*"


def files(data: Path, names, web: str = "\0") -> dict:
    """What a story left in the data folder. A file that is not there is None."""
    out = {}
    for n in names:
        if n.startswith("zip:"):
            # Two of a kind have one name when they were made in the same second: the newest is looked at.
            newest = {re.sub(r"-\d{8}-\d{6}", "", p.name): p for p in sorted(data.glob(n[4:]))}
            out[n] = [packed(p.read_bytes()) for p in newest.values()]
            continue
        if "*" in n:
            seen = set if n.startswith("backups/") else list
            # A backup is called after when it was made, a small copy after the file it was made from, and an original after what is in it.
            out[n] = sorted(seen(re.sub(r"-\d{10}(?=\.)|(?:-\d{8}-\d{6})(?=\.zip)|(?<=thumbs/)\w{12}(?=_)|(?<=posters/)\w{12}(?=\.)|(?<=originals/)[0-9a-f]{24}(?=\.)|(?<=from_chats/)[0-9a-f]{16}(?=/)", lambda m: "-*" if m[0][0] == "-" else "*", p.relative_to(data).as_posix()) for p in data.glob(n)))
            continue
        p = data / n
        text = p.read_text(encoding="utf-8") if p.is_file() else None
        # Made up on the spot.
        text = text and re.sub(r"(IMESSAGE_RELAY_\d+=)[\w-]{32}(?![\w-])", r"\1*", text).replace(web, "{WEB}")
        text = text and re.sub(r'"at": [\d.]+', '"at": "*"', text)
        text = settled(text) if text and n.endswith(("ai_changes.json", "web_journal.json")) else text
        # The two write YAML with their own line breaks and quotes: what it says is what counts.
        out[n] = yaml.safe_load(text) if text and n.endswith(".yaml") else text.splitlines() if text and n.startswith("play/") else text
        if n.endswith("persona.yaml") and out[n] and out[n].get("created"):
            out[n]["created"] = "*"
    return out


def tell(group: str, rust: str = "") -> tuple:
    """One group's story, start to end, and which of it the Rust app left to Python."""
    # Where it really is: a Mac's folder for these is a link, and what is started in there says the other name.
    box = Path(tempfile.mkdtemp(prefix=f"contract-{group}-"))
    box = box if os.name == "nt" else box.resolve()
    near = "near" in GROUPS[group]
    data, sites, mail = box / "data", GROUPS[group].get("sites"), None
    if GROUPS[group].get("mail"):
        from mail_there import Mail
        mail = Mail(box / "mail", [])
        sites = json.loads(json.dumps(sites).replace("{MAILPORT}", mail.server.split(":")[1]))
    web = Internet(GROUPS[group].get("near"), sites, GROUPS[group].get("github"))
    tg = way = None
    if GROUPS[group].get("telegram"):
        from telegram_there import Telegram, Way
        tg, way = Telegram(now=float(environment(data)["LLMSELFBOT_NOW"])), Way("socks5")
    try:
        if near:
            (box / "home").mkdir()
            programs(box, GROUPS[group]["near"]["programs"])
        subprocess.run([sys.executable, "-c", "import sys; sys.path[:0] = sys.argv[1:3]; import cases; cases.make_data(); [getattr(__import__(m.partition(':')[0]), m.partition(':')[2] or 'fill')() for m in sys.argv[3:]]",
                        str(HERE), str(ROOT), *([GROUPS[group]["filled"]] if "filled" in GROUPS[group] else [])], env=environment(data), check=True, cwd=ROOT, stdout=subprocess.DEVNULL)
        for name, what in GROUPS[group].get("has", {}).items():
            (data / name).parent.mkdir(parents=True, exist_ok=True)
            (data / name).write_bytes(FILES[what])
        if "album" in GROUPS[group]:
            from album import fill
            fill(data / GROUPS[group]["album"])
        for key, value in GROUPS[group].get("set", {}).items():
            setting(data, key, value)
        says = GROUPS[group].get("says", {})
        if says:
            (data / "play").mkdir()
            (data / "play" / "says.json").write_text(json.dumps(says), encoding="utf-8")
        on = Running(data, rust, web.at, near, bool(GROUPS[group].get("begin")), {**GROUPS[group].get("env", {}), **({"LLMSELFBOT_TELEGRAM": tg.session} if tg else {}), **({"SSL_CERT_FILE": str(mail.trusts)} if mail else {})})
        try:
            out, kept = [], {"{WEB}": web.at, **({"{PROXY}": way.url} if way else {}), **({"{MAIL}": mail.server, "{MAILPORT}": mail.server.split(":")[1]} if mail else {})}
            for who in says:
                ask(on.url, "POST", f"/api/accounts/{who}/start")

            def filled(text):
                for name, value in kept.items():
                    text = text.replace(name, value)
                return text
            for c in GROUPS[group]["cases"]:
                sent = c.get("send")
                if "then" in c:
                    web.github.now(*c["then"])
                if isinstance(sent, dict):
                    sent = json.loads(filled(json.dumps(sent)))
                try:
                    got = ask(on.url, c.get("method", "GET"), filled(c["path"]), sent, c.get("headers"))
                    until = time.monotonic() + 20
                    while "until" in c and got["status"] == 200 and not there_yet(json.loads(got["raw"]), c["until"]) and time.monotonic() < until:
                        time.sleep(0.03)
                        got = ask(on.url, c.get("method", "GET"), filled(c["path"]), sent, c.get("headers"))
                    # What a later question needs: {name: where it is in this answer}.
                    for name, path in c.get("keep", {}).items():
                        value = json.loads(got["raw"])
                        for k in path.split("."):
                            if not (k.isdigit() and int(k) < len(value) if isinstance(value, list) else isinstance(value, dict) and k in value):
                                raise SystemExit(f"{group}: {c['path']} has no {path}: {got['raw'][:300]}")
                            value = value[int(k) if isinstance(value, list) else k]
                        kept[f"<{name}>"] = value
                except OSError as e:
                    raise SystemExit(f"{group}: {c.get('method', 'GET')} {c['path']} got no answer ({e!r})\n{on.said()}") from e
                # What is made is listed by when, and Windows' clock moves every 16 ms: two made in between have no order.
                made = time.time()
                while c.get("settled") and "send" in c and time.time() == made:
                    time.sleep(0.001)
                out.append({"ask": f"{c.get('method', 'GET')} {c['path']}", **({"send": f"{len(sent)} bytes" if isinstance(sent, bytes) else list(sent[:2]) if isinstance(sent, tuple) and isinstance(sent[2], bytes) else c["send"]} if "send" in c else {}),
                            **answer(got, data, c, web.at)})
            # Programs that are opened are not waited for by the app, but have to have said so by the end.
            until = time.monotonic() + 20
            while sum(a["ask"] == "a program opened" for a in list(web.asked)) < GROUPS[group].get("opened", 0) and time.monotonic() < until:
                time.sleep(0.03)
        finally:
            if says:
                with ThreadPoolExecutor(len(says)) as each:
                    list(each.map(lambda who: ask(on.url, "POST", f"/api/accounts/{who}/stop"), says))
            on.stop()
        left = re.findall(r"^asked: (.+)$", on.logs[0].read_text(encoding="utf-8", errors="replace"), re.M) if rust else []
        out.append({"ask": "files", "files": files(data, GROUPS[group].get("files", ()), web.at)})
        if GROUPS[group].get("web"):
            out.append({"ask": "the internet", "asked": json.loads(json.dumps(web.told()).replace(json.dumps(str(box))[1:-1], "{BOX}"))})
        if tg:
            out.append({"ask": "Telegram", "through the proxy": len(way.went)})
            out = json.loads(json.dumps(out).replace(tg.session, "{SESSION}").replace(way.url, "{PROXY}"))
        if mail:
            out.append({"ask": "the mail server", "asked": mail.asked})
            out = json.loads(json.dumps(out).replace(mail.server, "{MAIL}").replace("localhost:" + mail.server.split(":")[1], "localhost:{MAILPORT}"))
        return out, left
    finally:
        web.stop()
        if mail:
            mail.door.close()
        if tg:
            tg.stop()
            way.s.close()
        shutil.rmtree(box, ignore_errors=True)


def show(value) -> list:
    return json.dumps(value, indent=1, ensure_ascii=False).split("\n")


def alike(a: str, b: str) -> bool:
    """The same picture for a model, by its colours in eighths: one that is right between two of them can go either way."""
    if ": \"data:image/" not in a or re.sub(r"\d", "", a) != re.sub(r"\d", "", b):
        return False
    x, y = re.findall(r"\d+", a), re.findall(r"\d+", b)
    return x[:-12] == y[:-12] and all(abs(int(m) - int(n)) <= 1 for m, n in zip(x[-12:], y[-12:]))


def compare(group: str, got: list) -> list:
    kept = json.loads((ANSWERS / f"{group}.json").read_text(encoding="utf-8"))
    wrong = []
    if [k["ask"] for k in kept] != [g["ask"] for g in got]:
        return ["the questions changed: record them again"]
    for k, g in zip(kept, got):
        a, b = ([c for q in x.get("picture", {}).get("quarters", ()) for c in q] for x in (k, g))
        # Two packers never make quite the same of a picture.
        if len(a) == len(b) and all(abs(x - y) <= 12 for x, y in zip(a, b)) and a:
            g["picture"]["quarters"] = k["picture"]["quarters"]
        was, now = show(k), show(g)
        if len(was) == len(now):
            now = [x if alike(x, y) else y for x, y in zip(was, now)]
        # As text, so that the order of keys counts too.
        if was != now:
            d = [x for x in difflib.unified_diff(was, now, "kept", "got", lineterm="", n=1)][2:26]
            wrong.append(k["ask"] + "\n      " + "\n      ".join(d))
    return wrong


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("what", choices=("record", "check"))
    ap.add_argument("groups", nargs="*")
    ap.add_argument("--rust", default="")
    a = ap.parse_args()
    # The made-up programs are scripts, which only the others can start.
    names = a.groups or [g for g in GROUPS if not (sys.platform == "win32" and GROUPS[g].get("near")) and GROUPS[g].get("only", sys.platform) == sys.platform]
    bad = 0
    with ThreadPoolExecutor(4) as pool:
        for name, (got, left) in zip(names, pool.map(lambda n: tell(n, a.rust and str(Path(a.rust).resolve())), names)):
            if a.what == "record":
                (ANSWERS / f"{name}.json").write_text(json.dumps(got, indent=1, ensure_ascii=False) + "\n", encoding="utf-8",
                                                      newline="\n")
                print(f"  kept  {name}: {len(got) - 1} answers")
                continue
            wrong = compare(name, got)
            bad += len(wrong)
            print(f"  {'FAIL' if wrong else 'PASS'}  {name}: {len(got) - 1} answers" + (f", {len(wrong)} not the same" if wrong else "")
                  + (f", {len(left)} by Python: {', '.join(sorted(set(left)))}" if left else ""))
            for w in wrong:
                print("    " + w)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
