"""The web's own browser (rust/src/online/browser.rs): a real Chrome, sent to a made-up web that it takes for the real one.

    python tests/contract/web_check.py <rust/target/debug/examples/ai> [story ...] [--show]

What a page shows only once its script ran, a site's own search, Google's questions first and what it found, and above all that
nothing on this computer or the network at home is ever asked for, whichever way a page goes about it.
"""
import base64
import io
import json
import os
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import parse_qs, quote, urlsplit

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from contract import environment  # noqa: E402
from internet import Internet  # noqa: E402
from web_there import opens  # noqa: E402

show = "--show" in sys.argv
EXE, *only = [a for a in sys.argv[1:] if a != "--show"]
KEYS = {"GROQ_API_KEY_1": "groq-one", "MISTRAL_API_KEY": "mistral-one"}
NEAR = ("127.0.0.1", "192.168.1.1", "10.0.0.7", "localhost", "router", "inside.web.example", "half.web.example")
page = lambda title, body: f"<!doctype html><html lang=en><meta charset=utf-8><title>{title}</title>{body}"

APP = page("An app", """<meta name=description content="What it is about"><nav>Menu <a href="/menu">menu link</a></nav><div id=root></div><footer>Small print</footer>
<div id=cookies role=dialog aria-modal=true style="position:fixed;inset:0;background:#fff">We value you <button onclick="gone()">Accept all</button></div>
<script>
function gone() { cookies.remove(); window.open("https://ads.web.example/popup"); const a = document.createElement("a"); a.href = "https://ads.web.example/quiet"; a.target = "_blank"; a.rel = "noopener"; document.body.append(a); a.click(); a.remove(); }
setTimeout(() => { root.innerHTML = "<main><h1>Tea now</h1><p>" + "Written by the page itself. ".repeat(20) + "</p><a href='/pot#x'>The pot</a> <a href='mailto:a@b.example'>write</a> <a href='/hidden' style='display:none'>no</a></main>"; }, 300);
</script>""")
#: One that reaches for whatever is near, each way there is, and says what it got.
NOSY = page("Nosy", """<main><p id=out>nothing</p><img src="https://192.168.1.1/a.png"><iframe src="https://router.web.example/frame"></iframe><iframe src="https://127.0.0.1/admin"></iframe>
<link rel=stylesheet href="https://inside.web.example/a.css"><script src="https://localhost/a.js"></script></main><script>
const got = [], all = ["https://127.0.0.1/api/keys", "https://192.168.1.1/", "https://inside.web.example/", "https://half.web.example/", "https://fine.web.example/hop"];
const ws = new Promise((r) => { try { const w = new WebSocket("wss://192.168.1.1/ws"); w.onopen = () => r("open"); w.onerror = () => r("shut"); } catch { r("shut"); } });
const from = URL.createObjectURL(new Blob(["fetch('https://10.0.0.7/worker').then(() => postMessage('open'), () => postMessage('shut'))"]));
const worker = new Promise((r) => { const w = new Worker(from); w.onmessage = (e) => r(e.data); w.onerror = () => r("shut"); });
navigator.sendBeacon("https://192.168.1.1/beacon", "x");
Promise.all([...all.map((u) => fetch(u, { mode: "no-cors" }).then(() => "open", () => "shut")), ws, worker]).then((a) => { out.textContent = "near: " + a.join(" ") + ". " + "And some more words. ".repeat(30); });
</script>""")
SEARCH = page("A shop", """<main><p>Things to buy. """ + "Many of them. " * 40 + """</p><input type=password name=q><form action="/results"><input type=search name=query value="old words"></form></main>
<script>document.querySelector("[type=search]").onkeydown = (e) => { if (!e.isTrusted) document.title = "a script typed"; };</script>""")
#: One that never leaves its page.
WITHIN = page("Within", """<main><input placeholder="Recherche" id=b><div id=r>""" + "Nothing yet. " * 40 + """</div></main><script>
b.onkeydown = (e) => { if (e.key !== "Enter") return; const q = b.value; history.pushState({}, "", "?q=" + q); setTimeout(() => { r.textContent = ("Found " + q + ". ").repeat(40); }, 700); };</script>""")
HOME = page("Google", """<form action=/search><textarea name=q style="width:300px;height:30px"></textarea></form><script>
const q = document.querySelector("textarea"); let keys = 0, mine = true, t = [];
q.onkeydown = (e) => { mine = mine && e.isTrusted; t.push(e.timeStamp); if (e.key === "Enter") { e.preventDefault(); const quick = t.length > 2 && (t.at(-1) - t[0]) / t.length < 20; location = (mine && !quick ? "/search?q=" : "/sorry/?") + encodeURIComponent(q.value); } };</script>""")


def results(q):
    one = lambda title, url, about: f'<div class=MjjYud><div><a href="{url}"><h3>{title}</h3></a></div><div class=VwiC3b>{about}</div></div>'
    answer = '<div data-attrid=x><span class=hgKElc>About  98 degrees</span></div>' if "hot" in q else ""
    return page(q, f'<textarea name=q>{q}</textarea>{answer}<div id=search>' + one("Tea, all of it", "https://shop.web.example/", f"What they say  about {q}") + one("Maps", "https://maps.google.com/x", "Google's own")
                + one("The app", "https://app.web.example/", "An app") + one("Tea again", "https://shop.web.example/", "The same") + "</div><script>" + HOME.split("<script>")[1])


class Web:
    """Every site there is."""

    def __init__(self, folder):
        self.asked = []
        self.door, self.chrome = opens(folder, self.answers)

    def answers(self, door, _):
        host, u = door.headers["Host"], urlsplit(door.path)
        if not u.path.endswith("favicon.ico"):
            self.asked.append(host + door.path)
        code, out, more = self.page(host, u.path, parse_qs(u.query), door.headers.get("Cookie") or "")
        data = out.encode()
        door.send_response(code)
        for k, v in {"Content-Type": "text/html; charset=utf-8", "Content-Length": str(len(data)), "Access-Control-Allow-Origin": "*", **more}.items():
            door.send_header(k, v)
        door.end_headers()
        door.wfile.write(data)

    def page(self, host, path, q, cookie):
        to = lambda url, **more: (302, "", {"Location": url, **more})
        if host == "www.google.com":
            if "CONSENT=yes" not in cookie:
                return to("https://consent.google.com/m?continue=" + quote("https://www.google.com/"))
            if path == "/search":
                return (200, results(q["q"][0]), {}) if "robot" not in q["q"][0] else to("/sorry/index")
            return (200, page("Sorry", "<form id=captcha-form></form>Our systems have detected unusual traffic"), {}) if path.startswith("/sorry") else (200, HOME, {})
        if host == "consent.google.com":
            return (200, page("Before you continue", "<button>More options</button><button onclick=\"location='/save'\">Reject all</button>"), {}) if path != "/save" else to("https://www.google.com/?hl=en", **{"Set-Cookie": "CONSENT=yes; Domain=google.com; Path=/; Secure"})
        if host == "shop.web.example":
            return 200, page("Results", f"<main>{('For sale: ' + q['query'][0] + '. ') * 30}</main>") if path == "/results" else WITHIN if path == "/within" else SEARCH, {}
        if host == "fine.web.example":
            # Each a way to something near.
            return {"/to": to("https://192.168.1.1/admin"), "/hops": to("https://fine.web.example/to"), "/hop": to("https://127.0.0.1/hop"), "/name": to("https://inside.web.example/"),
                    "/script": (200, page("On", "<p>wait</p><script>setTimeout(() => { location = 'https://inside.web.example/late'; }, 100)</script>"), {}),
                    "/file": (200, "x" * 999, {"Content-Disposition": "attachment; filename=a.exe", "Content-Type": "application/octet-stream"}),
                    "/nosy": (200, NOSY, {}), "/asks": (200, page("Asks", "<script>alert('hi'); const a = prompt('name?'); onbeforeunload = (e) => e.preventDefault(); document.write('<main>It said ' + a + '. ' + 'And went on. '.repeat(40) + '</main>')</script>"), {})}.get(path, (404, "gone", {}))
        return (200, APP, {}) if host == "app.web.example" else (200, page("Somewhere", "<p>else</p>"), {})


class Half:
    def __init__(self, folder):
        self.internet, self.web = Internet(), Web(folder / "web")
        env = {**environment(folder / "data", self.internet.at), "LLMSELFBOT_CHROME_ARGS": self.web.chrome, **{k: v for k, v in os.environ.items() if k in ("PUPPETEER_EXECUTABLE_PATH", "LOCALAPPDATA", "PROGRAMFILES")}}
        subprocess.run([sys.executable, "-c", f"import sys; sys.path[:0] = [{str(HERE)!r}, {str(HERE.parent.parent)!r}]; import cases; cases.make_data()"], env=env, check=True, stdout=subprocess.DEVNULL)
        self.p = subprocess.Popen([str(Path(EXE).resolve())], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, cwd=HERE.parent.parent)

    def ask(self, what, **a):
        self.p.stdin.write((json.dumps([what, a]) + "\n").encode())
        self.p.stdin.flush()
        out = json.loads(self.p.stdout.readline())
        return out["ok"] if isinstance(out, dict) and "ok" in out else out

    def browse(self, *do):
        return self.ask("browse", do=do)

    def new(self, looks="talk-scout-quick", eyes="talk-eyes"):
        m = lambda name: [{"provider": "mistral", "model": name}]
        self.ask("new", config={"bot": {"models": {"replies": m("talk-asker"), "web": m(looks)}, "groq_image_model": eyes}, "notifications": {"error_webhook": ""}}, env=KEYS)

    def near(self):
        """What was asked for that never should be."""
        return [a for a in self.web.asked if a.split("/")[0].split(":")[0] in NEAR]

    def stop(self):
        self.p.stdin.close()
        self.p.wait(30)
        self.internet.stop()
        self.web.door.shutdown()
        self.web.door.server_close()


def reads(h):
    [p, again] = h.browse(["open", "https://app.web.example/"], ["open", "https://fine.web.example/asks"])
    yield "a page its script writes", (p["title"], p["about"], p["url"], p["error"]) == ("An app", "What it is about", "https://app.web.example/", "")
    yield "its words, without the menu and the banner", p["text"].startswith("Tea now\nWritten by the page itself. Written") and "value you" not in p["text"] and "Menu" not in p["text"] and "Small" not in p["text"]
    yield "its links", p["links"] == [["menu link", "https://app.web.example/menu"], ["The pot", "https://app.web.example/pot"]] or p["links"]
    yield "no window of its own", not any("quiet" in a for a in h.web.asked) or h.web.asked
    yield "a page that asks things first", again["text"].startswith("It said null. And went on.") or again


def near(h):
    ways = ["to", "hops", "name", "script"]
    got = h.browse(*(["open", f"https://fine.web.example/{w}"] for w in ways), ["open", "https://fine.web.example/nosy"], ["sleep", 1.0], ["open", "http://127.0.0.1:8787/"], ["open", "https://inside.web.example/"], ["open", "https://half.web.example/"])
    for w, p in zip(ways, got):
        yield f"sent on to something near: {w}", bool(p["error"]) and not p["text"] or p
    nosy, _, *refused = got[len(ways):]
    yield "a page that reaches for it", nosy["text"].startswith("near: shut shut shut shut shut shut shut.") or nosy
    yield "asked for outright", all(p["blocked"] and p["error"] for p in refused) or refused
    yield "nothing near was ever asked", not h.near() or h.near()


def breaks(h):
    gone, file, after = h.browse(["open", "https://fine.web.example/none"], ["open", "https://fine.web.example/file"], ["open", "https://app.web.example/"])
    yield "a page that isn't there", gone["error"] == "the site answered 404" or gone
    yield "a file", bool(file["error"]) or file
    yield "and it goes on", after["title"] == "An app" or after


def finds(h):
    _, found, _, within, _, none = h.browse(["open", "https://shop.web.example/"], ["find", "a \u00e9 pot"], ["open", "https://shop.web.example/within"], ["find", "tea"], ["open", "https://app.web.example/"], ["find", "tea"])
    yield "a site's own search", found["url"] == "https://shop.web.example/results?query=a+%C3%A9+pot" and found["text"].startswith("For sale: a \u00e9 pot.") or found
    yield "one that stays on its page", within["url"].endswith("within?q=tea") and within["text"].startswith("Found tea.") or within
    yield "none there", none["error"] == "this page has no search box" or none


def googles(h):
    first, hot, robot = h.browse(["google", "tea \u00e9"], ["google", "how hot"], ["google", "robot"])
    yield "what Google found", first == [["Tea, all of it", "https://shop.web.example/", "What they say about tea \u00e9"], ["The app", "https://app.web.example/", "An app"]] or first
    yield "and its own answer", hot[0] == ["Google's answer", "https://www.google.com/search?q=how%20hot", "About 98 degrees"] or hot
    yield "whether it is a robot", robot == {"robot": True} or robot
    # Google's own Chrome asks it for things by itself, and is sent there too.
    yield "answered about cookies once", sum(a == "consent.google.com/save" for a in h.web.asked) == 1 or h.web.asked


def together(h):
    """Each in a tab of its own, and those of one after the other's."""
    from PIL import Image
    a = h.browse(["open", "https://app.web.example/"], ["shot", None])
    seen = Image.open(io.BytesIO(base64.b64decode(a[1])))
    yield "how it looks", (seen.format, seen.size) == ("JPEG", (1280, 900)) or seen.size
    yield "it is open", h.ask("status")["running"] is True
    end = time.time() + 15
    while time.time() < end and h.ask("status")["running"]:
        time.sleep(0.3)
    yield "and closed with nothing to do", h.ask("status") == {"ready": True, "why": "", "running": False, "resting": False} or h.ask("status")
    yield "and open again", h.browse(["open", "https://app.web.example/"])[0]["title"] == "An app"


def looks(h):
    """A model that looks around in it (pages.py says what it does)."""
    h.new("talk-scout-sees")
    answer, sources, steps = h.ask("research", task="what is a pot")
    yield "what it came back with", answer == "Seen it." and [s["url"] for s in sources] == ["https://shop.web.example/results?query=pot", "https://shop.web.example/"] or [answer, sources]
    yield "how", any("Google" in s for s in steps) and len(steps) >= 4 or steps
    h.new("talk-scout-sees", "missing")
    yield "without a model that sees", h.ask("research", task="what is a pot")[0] == "Seen it."


def links(h):
    h.new()
    thin = h.ask("enrich", text="https://app.web.example/")
    yield "a link that needs its script", "An app (app.web.example)" in thin or thin
    yield "a link to something near", "inside" in h.ask("enrich", text="https://inside.web.example/") and not h.near() or h.near()


STORIES = {f.__name__: f for f in (reads, near, breaks, finds, googles, together, looks, links)}


def tell(name):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        (Path(t) / "web").mkdir()
        h = Half(Path(t))
        try:
            h.new()
            out = [(what, ok) for what, ok in STORIES[name](h)]
        finally:
            h.stop()
    wrong = [f"  {what}: {json.dumps(ok, ensure_ascii=False)[:2500]}" for what, ok in out if ok is not True]
    print("\n".join([("FAIL " if wrong else "PASS ") + name, *wrong, *([f"  {h.web.asked}"] if show else [])]), flush=True)
    return bool(wrong)


if __name__ == "__main__":
    told = [n for n in STORIES if not only or n in only]
    with ThreadPoolExecutor(min(4, len(told))) as pool:
        bad = sum(pool.map(tell, told))
    print(f"{len(told) - bad} of {len(told)} as they should be")
    sys.exit(bool(bad))
