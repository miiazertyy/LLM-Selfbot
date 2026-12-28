"""The made-up internet's pages, its searches, its Chrome, and the models that look around in it (internet.py)."""
import base64
import gzip
import io
import re
from urllib.parse import parse_qs

SITES = {"html.duckduckgo.com", "api.search.brave.com", "api.tavily.com"}


def who(host: str) -> tuple:
    """What says something about who asks for a page. One with a key says who it is with that."""
    return ("x-subscription-token", "authorization", "content-type") if host.startswith("api.") else ("user-agent", "accept", "accept-language", "cookie", "referer", "content-type")


def is_page(host: str) -> bool:
    return host in SITES or host.endswith((".web.example", ".site.example"))


ARTICLE = """<!doctype html><html><head><title>Tea &amp; pots | The Tea Page</title><meta property="og:title" content="Tea and its  pots">
<meta property='og:site_name' content='The Tea Page'><meta name=description content="All about tea &eacute;t pots.">
<script>var a = "<p>never</p>";</script></head><body><nav><a href="/">Home</a> <a href="/shop">Shop</a></nav>
<main><h1>Tea and its pots</h1><p>Tea is a <b>drink</b> made from leaves.<br>It is old.</p>
<p>Read <a href="/pot?x=1#top">about the pot</a>, <a href="https://moved.web.example/a">a page that moved</a>, or <a href="https://shut.web.example/">what they said</a>.</p>
""" + "".join(f"<p>Line {i} of it: water at {60 + i} degrees, for {i} minutes, and then some more words to read.</p>\n" for i in range(60)) + """
<p>The winner of the great tea contest of Austin was Antonelli, with 98 points.</p>
<ul><li><a href="mailto:a@b.example">Write</a><li><a href="/contest">The contest, year by year</a></ul></main><footer>&copy; nobody</footer></body></html>"""
POT = "<html><head><title>The pot</title></head><body><article><p>" + "A pot is round, and it holds the tea. " * 12 + "</p><a href='/'>Back to tea</a></article></body></html>"
PLAIN = {
    "text.web.example/a.txt": ("just  some\n words \u00e9".encode(), {"content-type": "text/plain; charset=utf-8"}),
    "text.web.example/latin": ("<html><title>Caf\u00e9</title><p>D\u00e9j\u00e0 vu</p></html>".encode("latin-1"), {"content-type": "text/html; charset=ISO-8859-1"}),
    "text.web.example/meta": ("<html><head><meta charset='windows-1252'><title>\u201cQuotes\u201d</title></head><p>It\u2019s \u20ac5</p></html>".encode("cp1252"), {"content-type": "text/html"}),
    "text.web.example/japan": ("<html><title>\u304a\u8336</title><p>\u7dd1\u8336\u306f\u7f8e\u5473\u3057\u3044</p></html>".encode("shift_jis"), {"content-type": "text/html; charset=Shift_JIS"}),
    "text.web.example/odd": (b"<html><title>odd</title><p>a \xff b</p></html>", {"content-type": "text/html; charset=made-up"}),
    "text.web.example/data.json": (b'{"tea":  1,\n "pot": [2]}', {"content-type": "application/json"}),
    "text.web.example/a.pdf": (b"%PDF-1.7", {"content-type": "application/pdf; x=1"}),
    "text.web.example/empty": (b"", {"content-type": "text/html"}),
    "text.web.example/thin": (b"<html><title>An app</title><body><div id=root></div><script src=a.js></script></body></html>", {"content-type": "text/html"}),
    "text.web.example/cut": (b"<html><p>half of", {"content-type": "text/html", "content-length": "900"}),
    "text.web.example/packed": (gzip.compress(POT.encode(), mtime=0), {"content-type": "text/html", "content-encoding": "gzip"}),
    "text.web.example/long": (("<html><title>Long</title><p>" + "word " * 700_000 + "</p></html>").encode(), {"content-type": "text/html"}),
}


def page(host, path, sent, asks):
    """What is there, by whom it is asked: (status, what, headers), or None for a site that hangs up."""
    html, at = {"content-type": "text/html; charset=utf-8"}, f"{host}/{path}"
    if host == "html.duckduckgo.com":
        return duck(sent["q"])
    if host in SITES:
        return api(host, path, sent, asks)
    if at in PLAIN:
        what, more = PLAIN[at]
        return 200, what, more
    if host == "tea.web.example":
        if path.startswith("pot"):
            return 200, POT, html
        return (200, ARTICLE, html) if path in ("", "contest") else (404, "gone", html)
    if host == "moved.web.example":
        to = {"a": "https://tea.web.example/pot", "home": "/a", "in": "http://192.168.1.1/admin", "half": "https://half.site.example/", "loop": "loop", "odd": "ftp://tea.web.example/x", "cookie": "jar", "cookies": "/deep/er/jar"}.get(path)
        if to:
            return 302, "", {"location": to, **({"set-cookie": "seen=yes; Path=/; HttpOnly"} if path == "cookie" else {"set-cookie": "deep=1; Path=/deep"} if path == "cookies" else {})}
        return 200, f"<html><title>Jar</title><p>You have: {asks.get('cookie') or 'nothing'}</p></html>", html
    if host == "shut.web.example":
        honest = (asks.get("user-agent") or "").startswith("LLMSelfbot/")
        code = 200 if honest and not path else {"limits": 429, "gone": 410, "broken": 500}.get(path, 403)
        return code, "<html><title>Opened</title><p>Since you ask so nicely.</p></html>" if code == 200 else "no", html
    if host == "down.web.example":
        return None
    return 404, "nothing", html


def duck(q):
    if "robot" in q:
        return 200, "<html>Unfortunately, bots use DuckDuckGo too.</html>", {}
    if "broken" in q:
        return 503, "", {}
    if "nothing" in q:
        return 200, "<html><div class='no-results'>No results.</div></html>", {}
    one = lambda title, url, about, kind="": f"""<div class="result results_links {kind}"><h2 class="result__title"><a rel="nofollow" class="result__a" href="{url}">{title}</a></h2>
        <a class="result__snippet" href="{url}">{about}</a><div class="clear"></div></div>"""
    to = lambda url: "//duckduckgo.com/l/?uddg=" + url.replace(":", "%3A").replace("/", "%2F") + "&amp;rut=1"
    return 200, "<html><body>" + one("Buy tea", "https://duckduckgo.com/y.js?ad=1", "An ad", "result--ad") + one(f"All about <b>{q}</b>", to("https://tea.web.example/"), "Tea, <b>pots</b>\n and more &amp; more") \
        + one("The pot", to("https://moved.web.example/home"), "") + one("Again", to("https://tea.web.example/"), "The same") + one("What they said", "https://shut.web.example/", "Said " + "very " * 90) \
        + one("In here", "/settings", "x") + "</body></html>", {}


def api(host, path, sent, asks):
    key = asks.get("x-subscription-token") or asks.get("authorization") or ""
    if "refused" in key:
        return 401, {"error": "no"}, {}
    q = str(sent["query"] if sent else parse_qs(path.partition("?")[2])["q"][0])
    if "nothing" in q:
        return 200, {"web": None, "results": None}, {}
    rows = [{"title": f"{host} on {q}", "url": "https://tea.web.example/", "description": "Tea,\n that is " + "x" * 300, "content": "Tea  and more"}, {"title": None, "url": "https://tea.web.example/pot"}, {"title": "nowhere"}]
    return 200, {"web": {"results": rows}} if "brave" in host else {"results": rows}, {}


#: What a model that looks around says, one after the other: talk-scout-<name>.
SCOUTS = {
    "tea": ['{"do": "search", "q": "tea contest winner"}', '```json\n{"do": "open", "n": 1}\n```', '{"do": "more"}', '{"do": "open", "n": 2}', '{"do": "back"}', '{"do": "answer", "text": "Antonelli won,  with 98 points."}'],
    "quick": ['{"do": "search", "q": "tea"} and then I will open one', '{"do": "answer", "text": "It is a drink."}'],
    "words": ["Tea is a drink made from leaves, I think."],
    "lost": ["hm", '{"do": "dance"}', '{"do": "search"}', '{"do": "open"}', '{"do": "open", "n": 9}', '{"do": "search", "q": "nothing"}', '{"do": "answer"}'],
    "blocked": ['{"action": "open", "url": "http://127.0.0.1:8787/api/keys"}', '{"do": "open", "url": "https://moved.web.example/in"}', '{"do": "open", "url": "https://down.web.example/"}', '{"do": "back"}', '{"do": "more"}', "I could not open any of that at all."],
    "tools": ['{"name": "browser.search", "arguments": {"query": "tea", "topn": 5}}', '{"name": "browser.open", "arguments": "{\\"id\\": \\"2\\"}"}', '{"name": "browser.open", "arguments": {"loc": 40}}', '{"name": "browser.find", "arguments": {"pattern": "round"}}',
              '{"do": "look"}', '{"do": "finish", "answer": "Round."}'],
    "long": ['{"do": "open", "url": "https://tea.web.example/"}', *['{"do": "more"}'] * 9],
    "sees": ['{"do": "search", "q": "tea"}', '{"do": "open", "n": 1}', '{"do": "find", "q": "pot"}', '{"do": "look"}', '{"do": "find"}', '{"do": "answer", "text": "Seen it."}'],
    "free": ['{"do": "search", "q": "tea \\u00e9"}', '{"do": "open", "n": 1}', '{"do": "open", "url": "https://tea.web.example/pot?a=1"}',
             '{"do": "done", "saw": [{"p": 1, "note": "tea is so  old lol"}, {"p": 2, "note": "a round pot"}, {"p": 2, "note": "again"}, {"p": 7, "note": "x"}, {"p": "1", "note": ""}, "x"]}'],
    "bored": ['{"do": "done", "saw": []}'],
}


def scout(name, sent):
    said = SCOUTS[name]
    return said[min(sum(m["role"] == "assistant" for m in sent["messages"]), len(said) - 1)]


def asker(sent):
    """One that wants to know something first: "ask:<this> then:<that> last:<and that>" is what it says when it may look, when it
    is told what was found (or not), and when it is told once more."""
    told, said = str(sent["messages"][0]["content"]), str(sent["messages"][-1]["content"])
    parts = dict(re.findall(r"(ask|then|last):(.*?)(?= (?:then|last):|\n|$)", said))
    if "[LOOKING THINGS UP" in told:
        return parts.get("ask") or "nothing to ask"
    if "[You cannot check" in told and ("[WHAT YOU FOUND" in told or "[You tried" in told or told.count("[You cannot check") > 1):
        return parts.get("last") or "fine"
    return parts.get("then") or "ok"


def chrome(cmd, a):
    """app/platforms/snapchat/webbrowser.js, as programs.py's `node` runs it."""
    from PIL import Image
    ok = lambda **more: {"ok": True, **more}
    shown = lambda url, **more: ok(page={"url": url, "title": "Shown: " + url.rpartition("/")[2], "description": "By the browser", "text": "The pot is round, says the browser. " * 9, "links": [{"text": "More " * 30, "url": "https://tea.web.example/pot"}, {"text": "x", "url": "javascript:x"}], **more})
    if cmd in ("start", "close"):
        return ok()
    if cmd == "tab":
        return ok(tab=4)
    if cmd == "open":
        if "down" in a["url"]:
            return {"ok": False, "error": "net::ERR_CONNECTION_RESET"}
        return {"ok": False} if "shut" in a["url"] else shown(a["url"])
    if cmd == "google":
        if "robot" in a["q"]:
            return {"ok": False, "error": "captcha"}
        return ok(results=[] if "nothing" in a["q"] else [{"title": "Googled " + a["q"], "url": "https://tea.web.example/", "snippet": "a\n b"}, {"title": "x", "url": "/x"}, {"url": "https://down.web.example/x"}])
    if cmd == "find":
        return shown("https://tea.web.example/find") if a["q"] == "pot" else {"ok": False, "error": "no search box on this page"}
    if cmd == "shot":
        out = io.BytesIO()
        Image.new("RGB", (64, 36), (9, 160, 90)).save(out, "JPEG")
        return ok(jpeg=base64.b64encode(out.getvalue()).decode())
    return {"ok": False, "error": "?"}
