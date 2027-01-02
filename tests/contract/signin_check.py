"""Adding an X, Reddit, Instagram or TikTok account by signing in, the way the page does it: the Rust half with the Python one
behind it, a real Chrome, and made-up sites (web_there.py) where somebody signs in to the window that opened.

    python tests/contract/signin_check.py <rust/target/debug/llmselfbot>
"""
import contextlib
import json
import os
import sys
import tempfile
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import contract
from web_there import Site

ME = "Theo_Wav"
IDLE = {"running": False, "state": "idle", "detail": "", "reason": ""}
#: How the page asks for it, and where the site sends somebody who signed in.
SITES = {"x": ("sign-in", ("auth_token", "x.com"), "/home"), "reddit": ("browser-login", ("reddit_session", "reddit.com"), "/"),
         "instagram": ("sign-in", ("sessionid", "instagram.com"), "/accounts/onetap/"), "tiktok": ("browser-login", ("sessionid", "tiktok.com"), "/foryou")}


class There(Site):
    script, title = "signin_there.js", "Made up"

    def begins(self, at):
        #: `comes`: where to, once somebody signs in. `tells`: whether the site says who that is. `visitors`: whether those
        #: who aren't signed in have the cookie as well.
        self.comes, self.tells, self.visitors, self.inside = "", True, False, False

    def state(self, mine):
        return {"me": self.me if mine and (self.inside or not self.visitors) else "", "version": self.version, "comes": self.comes, "says": self.tells}

    def lets_in(self, path):
        return self.visitors

    def login(self, b, more):
        self.inside = True
        more.append(self.lets())
        return {}

    def file(self, path, mine, query):
        who = self.me if mine and self.tells and (self.inside or not self.visitors) else None
        return {"/api/me.json": {"data": {"name": who}}, "/api/v1/accounts/edit/web_form_data/": {"form_data": {"username": who}},
                "/passport/web/account/info/": {"data": {"username": who}}}.get(path)


class Panel:
    def __init__(self, folder: Path, rust: str, on: str, cookie: str):
        self.on, self.data, self.way = on, folder / "data", SITES[on][0]
        (self.data / "config").mkdir(parents=True)
        (self.data / "config" / "config.yaml").write_text("bot:\n  locale: de-DE\n", encoding="utf-8")
        self.site = type("Here", (There,), {"cookie": SITES[on][1]})(folder / "site", ME, b"", time.time())
        if cookie:
            self.site.cookie = (cookie, SITES[on][1][1])
        self.app = contract.Running(self.data, rust, more={"LLMSELFBOT_OURS": ",".join(SITES), "LLMSELFBOT_CHROME_ARGS": self.site.chrome, **chrome()})

    def ask(self, method, path, body=None):
        r = contract.ask(self.app.url, method, f"/api/accounts/{path}", body)
        return r["status"], json.loads(r["raw"])

    def start(self, body=None):
        return self.ask("POST", f"{self.on}/{self.way}/start", body)

    def how(self):
        return self.ask("GET", f"{self.on}/{self.way}/status")[1]

    def until(self, *states):
        for _ in range(900):
            now = self.how()
            if now["state"] in states:
                return now
            time.sleep(0.05)
        raise AssertionError(f"still {now}, and not {states}; {self.app.said()}")

    def folders(self):
        return sorted(p.name for p in (self.data / "config").glob(f"{self.on}-*-profile"))

    def until_folders(self, are):
        for _ in range(200):
            if self.folders() == are:
                return True
            time.sleep(0.05)
        return False

    def end(self):
        self.app.stop()
        self.site.stop()


def chrome():
    return {k: os.environ[k] for k in ("PUPPETEER_EXECUTABLE_PATH", "LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)", "APPDATA") if k in os.environ}


def signs_in(a: Panel, is_):
    name, at = ME.lower(), "@" if a.on in ("x", "tiktok") else ""
    is_("nothing at first", a.how(), IDLE)
    is_("a proxy that is none", a.start({"proxy": "what?"})[0], 400)
    code, now = a.start({"proxy": "http://one.example:1"})
    is_("it starts", (code, now["running"], now["state"]), (200, True, "opening"))
    now = a.until("waiting")
    is_("it waits for somebody", now["detail"], f"Sign in to {({'x': 'X', 'reddit': 'Reddit', 'instagram': 'Instagram', 'tiktok': 'TikTok'})[a.on]} in the window that opened")
    is_("one at a time", (a.start()[1]["state"], len(a.folders())), ("waiting", 1))
    a.site.tell(comes=SITES[a.on][2])
    now = a.until("done", "failed")
    is_("somebody signed in", {k: now.get(k) for k in (*IDLE, "index")}, {**IDLE, "state": "done", "detail": f"Signed in as {at}{name}", "index": 1})
    row = next((s for s in now.get("slots") or [] if s["platform"] == a.on), {})
    is_("the account is there, with its proxy", (row.get("username"), row.get("proxy")), (name, "http://one.example:1"))
    is_("it has what the window had", a.until_folders([f"{a.on}-{name}-profile"]), True)
    is_("it is told once", "index" in a.how(), False)
    # The same one again, which says something else this time.
    (a.data / "config" / f"{a.on}-{name}-profile" / "from-before").write_text("x", encoding="utf-8")
    a.start({})
    now = a.until("done", "failed")
    is_("the same one again is the same account", (now["state"], now.get("index"), [s["username"] for s in now.get("slots") or []]), ("done", 1, [name]))
    is_("and has the new sign-in", (a.until_folders([f"{a.on}-{name}-profile"]), (a.data / "config" / f"{a.on}-{name}-profile" / "from-before").exists()), (True, False))


def is_left(a: Panel, is_):
    """Cancelled, closed, and one that doesn't say who it is."""
    a.start({})
    a.until("waiting")
    is_("cancelled", (a.ask("POST", f"{a.on}/{a.way}/cancel")[1], a.how()), (IDLE, IDLE))
    is_("nothing of it is left", a.until_folders([]), True)
    a.start({})
    a.until("waiting")
    port = (a.data / "config" / a.folders()[0] / "DevToolsActivePort").read_text(encoding="utf-8").split()[0]
    web = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    for t in json.loads(web.open(f"http://127.0.0.1:{port}/json/list", timeout=10).read()):
        with contextlib.suppress(OSError):      # Google's own Chrome has more in its list than its pages, and those go with the first
            web.open(f"http://127.0.0.1:{port}/json/close/{t['id']}", timeout=10).read()
    now = a.until("failed")
    is_("the window was closed", now, {**IDLE, "state": "failed", "reason": "The browser was closed before the sign-in finished."})
    is_("nothing of that one either", a.until_folders([]), True)
    a.site.tell(tells=False, comes=SITES[a.on][2])
    a.start({})
    now = a.until("done", "failed")
    if a.on == "reddit":
        is_("Reddit sends its own page on to whoever it is", now["detail"], f"Signed in as {ME.lower()}")
    else:
        is_("the site doesn't say who it is, and nobody is made up", now["reason"].endswith("would not say which account it is. Try again."), True)
        is_("no account of that", ([s for s in a.ask("GET", "slots")[1]["slots"]], a.until_folders([])), ([], True))
    if a.on != "tiktok":
        for body, want in (({"code": "--"}, 400), ({"code": "123456"}, 400), ({"code": "12 34-56", "index": 1}, 200)):
            is_(f"a code: {body}", a.ask("POST", f"{a.on}/sign-in/code", body)[0], want)


def a_visitor(a: Panel, is_):
    """What may be a visitor's as well isn't taken for somebody who signed in."""
    a.site.tell(visitors=True)
    a.start({})
    a.until("waiting")
    time.sleep(2)
    is_("it still waits, on the page to sign in", (a.how()["state"], a.site.asked), ("waiting", ["/login/"]))
    a.site.tell(comes="/")
    is_("until somebody did", a.until("done", "failed")["detail"], f"Signed in as {ME.lower()}")


def plays(one):
    what, on = one
    wrong = []
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        folder = Path(t).resolve()
        (folder / "site").mkdir()
        a = Panel(folder, sys.argv[1], on, "token_v2" if what is a_visitor else "")
        try:
            what(a, lambda name, got, want: got == want or wrong.append(f"{name}: {got!r} and not {want!r}"))
        except Exception as e:      # noqa: BLE001
            wrong.append(f"{type(e).__name__}: {e}")
        finally:
            a.end()
    return f"{what.__name__} {on}", wrong


if __name__ == "__main__":
    sys.argv[1] = str(Path(sys.argv[1]).resolve())
    bad = 0
    with ThreadPoolExecutor(4) as lanes:
        for name, wrong in lanes.map(plays, [*((what, on) for on in SITES for what in (signs_in, is_left)), (a_visitor, "reddit")]):
            print("FAIL" if wrong else "PASS", name, *wrong, sep="\n     " if wrong else " ")
            bad += bool(wrong)
    print("the sign-in window:", f"{bad} went wrong" if bad else "all of it is right")
    sys.exit(bool(bad))
