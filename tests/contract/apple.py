"""What contract.py asks of iMessage's pages: an iPhone's address, what its Shortcuts sends there, and the Mac's test."""
import json

from nearby import FILES

SECRET, OTHER, MACS = "made-up-secret-0123456789abcdef", "another-made-up-secret-01234567", "a-secret-a-mac-has-no-use-for-00"
FILES["apple_env"] = f"""GROQ_API_KEY_1=made-up
IMESSAGE_SERVER_1= Phone
IMESSAGE_RELAY_1={SECRET}
IMESSAGE_SERVER_2=https://mac.example
IMESSAGE_PASSWORD_2=p&sswörd
IMESSAGE_RELAY_2={MACS}
IMESSAGE_SERVER_3=phone
IMESSAGE_RELAY_3={OTHER}
IMESSAGE_SERVER_5=phone
IMESSAGE_RELAY_5=beyond-a-gap-0123456789abcdef
""".encode()
FILES["apple_here"] = json.dumps({"state": "ready", "phone": True, "at": 1_800_000_000}).encode()
FILES["apple_gone"] = json.dumps({"state": "ready", "phone": True, "at": 1_799_999_000}).encode()


def send(body=None, token=SECRET, query="", kind=None):
    return {"method": "POST", "path": f"/relay/imessage/{token}{query}", "send": body, **({"headers": {"content-type": kind}} if kind else {})}


def opened(token):
    return {"path": f"/relay/imessage/{token}"}


def given(n, base=""):
    return {"path": f"/api/imessage/relay/{n}{base and '?base=' + base}", "changes": ["addresses", "qr", *([] if "192.0.2.7" in base else ["url"]), "heard.at"]}


def mac(server=None, password=None, **more):
    return {"method": "POST", "path": "/api/accounts/imessage/connection/test", "send": {k: v for k, v in {"server": server, "password": password, **more}.items() if v is not None}}


STATUS = {"path": "/api/imessage/relay/status", "changes": ["addresses", "heard.*.at"]}
FORM = "application/x-www-form-urlencoded"
WELL = {"status": 200, "message": "pong"}


def server(host, ping, info=None, password="x"):
    return {f"{host}/api/v1/ping?password={password}": ping, f"{host}/api/v1/server/info?password={password}": info or [200, {"data": {}}]}


GROUPS = {
    "iphone": {"has": {"config/.env": "apple_env", "ipc/imsg_state.json": "apple_here", "ipc/imsg_state_3.json": "apple_gone"}, "files": ["play/asked.jsonl"],
               "says": {"imessage_1": {"relay": [{"ok": True, "reply": "hi é"}, {"ok": True, "reply": "", "why": "nothing to answer"}, {"ok": False, "reason": "no"}]}}, "cases": [
        STATUS, *[opened(t) for t in (SECRET, OTHER, MACS, "short", SECRET[:-1] + "0", "beyond-a-gap-0123456789abcdef")], STATUS,
        # However a shortcut sends it.
        send({"from": "Tom", "text": "hey"}), send({"Sender": " Kim ", "MESSAGE": "yo\nyou", "from": ""}), send({"who": 5, "content": 7.5}), send({"name": "n" * 300, "body": "b" * 5000}),
        send("from=Tom&text=a+b%26c&text=second&who=", kind=FORM), send("name=Tom&message=%C3%A9", kind=FORM), send("", query="?from=Tom&text=in%20the%20address"), send({"text": "from the body"}, query="?from=Tom&text=not%20this"),
        send('{"from": "Tom", "text": "no kind"}', kind="text/plain"), send("from=Tom&text=not+a+form", kind="text/plain"),
        # Nothing to answer, and not let in.
        send({"from": "Tom"}), send({"from": "Tom", "text": "  "}), send({"text": "x"}), send({}), send("[1]", kind="application/json"), send("{broken", kind="application/json"), send(""),
        send({"from": "Tom", "text": "off"}, token=OTHER), send({"from": "Tom", "text": "x"}, token=MACS), send({"from": "Tom", "text": "x"}, token="short"), STATUS,
        given(1), given(1, "http%3A%2F%2F192.0.2.7%3A8787%2F"), given(3, "http%3A%2F%2F127.0.0.1%3A5"), given(3, "nonsense"), given(2), given(4), given(5), given(0), given("x"), given("-1"),
        {"method": "POST", "path": "/api/config/field", "send": {"key": "services.webui.bind", "value": "0.0.0.0"}}, STATUS]},
    "mac": {"web": True, "has": {"config/.env": "apple_env"}, "sites": {
        **server("mac.example", [200, WELL], [200, {"data": {"detected_imessage": "me@made.up", "os_version": "15.1", "server_version": "1.9.9", "private_api": True, "helper_connected": 0}}], "p%26ssw%C3%B6rd"),
        **server("cloud.example", [200, WELL], [200, {"data": {"detected_icloud": "cloud@made.up", "os_version": 14}}]), **server("nobody.example", [200, WELL]), **server("old.example", [200, WELL], [404, {"message": "no"}]),
        **server("locked.example", [401, {}]), **server("broken.example", [500, {}]), **server("page.example", [200, "<html>hi"]), **server("other.example", [200, {"ok": True}]), **server("list.example", [200, [1]]),
        **server("under.example/bb", [200, WELL], [200, {}])}, "cases": [
        mac("mac.example", "", index=2), mac("https://mac.example/api/v1/ping", index="2"), mac("mac.example", index=1), mac("mac.example", index="x"), mac("mac.example", index=9), mac("mac.example"), mac("", "x"), mac(), mac("ftp://a", "x"), mac("a b", "x"),
        *[mac(f"{h}.example", "x") for h in ("cloud", "nobody", "old", "locked", "broken", "page", "other", "list")], mac("https://under.example/bb/", "x"), mac("http://127.0.0.1:1", "x")]},
}
