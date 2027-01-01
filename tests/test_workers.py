"""The accounts' processes and the log, looked after by the app (app/web/supervisor.py) and by its Rust half
(rust/src/workers.rs, logs.rs): the same story with both, asked over the panel's own routes, and the same answers.
With no Rust half built, only the first; with RUST_REQUIRED=1 that is a failure."""
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path[:0] = [str(ROOT), str(ROOT / "tests" / "contract")]
import contract  # noqa: E402
import yaml  # noqa: E402

WINDOWS = os.name == "nt"
passed = failed = 0


def check(name, ok, extra=""):
    global passed, failed
    passed, failed = passed + bool(ok), failed + (not ok)
    print(f"  {'PASS' if ok else 'FAIL'}  {name}" + (f"  ({str(extra)[:700]})" if extra != "" and not ok else ""), flush=True)


def until(what, seconds=15.0):
    """What it says once it says something, or what it says at the end."""
    end = time.monotonic() + seconds
    while True:
        got = what()
        if got or time.monotonic() > end:
            return got
        time.sleep(0.05)


def alive(pid) -> bool:
    if not pid:
        return False
    if WINDOWS:
        return f'"{pid}"' in subprocess.run(["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"], capture_output=True, text=True).stdout
    try:
        os.kill(pid, 0)
        return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] != "Z" if Path("/proc/self").exists() else True
    except OSError:
        return False


def kill(pid):
    if WINDOWS:
        subprocess.run(["taskkill", "/PID", str(pid), "/F"], capture_output=True)
    else:
        os.kill(pid, signal.SIGKILL)


class App:
    def __init__(self, rust: str, accounts: str = "", more: dict | None = None):
        self.data = Path(tempfile.mkdtemp(prefix="workers-")) / "data"
        (self.data / "play").mkdir(parents=True)
        (self.data / "config").mkdir()
        (self.data / "ipc").mkdir()
        (self.data / "config" / ".env").write_text(
            "DISCORD_TOKEN_1=made.up.token-one\nDISCORD_TOKEN_2=made.up.token-two\nSNAP_USERNAME_1=made_up_snap\nSNAP_PASSWORD_1=made-up-pass\n"
            "TIKTOK_USERNAME_1=made.up.tok\nTELEGRAM_BOT_TOKEN=12345:made-up-bot-token\nTELEGRAM_OWNER_ID=4242\n" + accounts, encoding="utf-8")
        (self.data / "needs_sign_in.json").write_text('["snapchat_1"]', encoding="utf-8")
        # Left behind by a run that was killed: one of the app's, and a program that has the number of one that is gone.
        wait = "import time; time.sleep(120)"
        self.stale = subprocess.Popen([sys.executable, "-c", wait, "--role", "discord"])
        (self.data / "ipc" / "pid_discord_1").write_text(str(self.stale.pid))
        self.other = None if WINDOWS else subprocess.Popen(["sleep", "120"])
        if self.other:
            (self.data / "ipc" / "pid_discord_9").write_text(str(self.other.pid))
        port = contract.free_port()
        self.url = f"http://127.0.0.1:{port}"
        env = {k: v for k, v in contract.environment(self.data, "127.0.0.1:1").items() if k not in ("LLMSELFBOT_NOW", "LLMSELFBOT_FRONT", "TZ", "LLMSELFBOT_AHEAD")}
        env["LLMSELFBOT_PACE"] = "0.1,0.4,1.5,3,2"
        # An account is waited for as long as it takes, and only asked what somebody asks.
        env["LLMSELFBOT_PATIENCE"] = "60"
        env.update({k: v.replace("{data}", self.data.as_posix()) for k, v in (more or {}).items()})
        if rust:
            env["LLMSELFBOT_RUST"] = rust
        self.out = open(self.data.parent / "out.log", "wb")
        self.proc = subprocess.Popen([sys.executable, str(ROOT / "tests" / "contract" / "whole.py"), str(port)], env=env, cwd=ROOT,
                                     stdin=subprocess.PIPE, stdout=self.out, stderr=self.out)
        self.heard, self.port = [], port

    def ask(self, method, path, body=None):
        try:
            got = contract.ask(self.url, method, path, body)
        except OSError:
            return 0, {}
        try:
            return got["status"], json.loads(got["raw"])
        except ValueError:
            return got["status"], {}

    def play(self, who, what=""):
        (self.data / "play" / f"{who}.txt").write_text(what, encoding="utf-8")

    def children(self) -> dict:
        return {c["id"]: c for c in self.ask("GET", "/api/status")[1].get("children", [])}

    def child(self, who) -> dict:
        return self.children().get(who, {})

    def lines(self, source="") -> list:
        return self.ask("GET", f"/api/logs?n=2000&source={source}")[1].get("lines", [])

    def said(self, text, source="supervisor") -> list:
        return [e for e in self.lines(source) if text in e["text"]]

    def act(self, who, what):
        return self.ask("POST", f"/api/accounts/{who}/{what}")[1]

    def listen(self):
        from websockets.sync.client import connect
        ws = connect(f"ws://127.0.0.1:{self.port}/api/ws", proxy=None)

        def run():
            try:
                for text in ws:
                    self.heard.append(json.loads(text))
            except Exception:
                pass
        threading.Thread(target=run, daemon=True).start()
        return ws

    def end(self):
        for p in (self.proc, self.stale, self.other):
            if p and p.poll() is None:
                p.kill()
        for p in (self.proc, self.stale, self.other):
            if p:
                p.wait()
        self.out.close()


def story(rust: str):
    a = App(rust)
    try:
        up = until(lambda: a.child("telegram").get("state") in ("starting", "running") and a.ask("GET", "/api/_nothing")[0] == 404, 40)
        check("the app is up with its accounts", up, (a.data.parent / "out.log").read_text(encoding="utf-8", errors="replace")[-1500:])
        if not up:
            return
        ws = a.listen()
        now = a.children()
        check("each account that is on, in order", list(now) == ["discord_1", "discord_2", "snapchat_1", "tiktok_1", "telegram"], list(now))
        check("one waiting for a sign-in stays stopped, and it says so", now["snapchat_1"]["state"] == "stopped" and now["snapchat_1"]["pid"] is None
              and [e["level"] for e in a.said("Snapchat #1 was left stopped: it needs you to sign it in again on Accounts, then start it.")] == ["warn"], now["snapchat_1"])
        check("a process a killed run left behind is ended", until(lambda: a.stale.poll() is not None) and a.said(f"Killed stale worker from a previous run (pid {a.stale.pid})"))
        if a.other:
            check("a program that only has its number is left alone", a.other.poll() is None and not (a.data / "ipc" / "pid_discord_9").exists())
        check("its number is on the disk", (a.data / "ipc" / "pid_discord_1").read_text() == str(now["discord_1"]["pid"])
              and (a.data / "ipc" / "pid_telegram_x").exists())
        check("steady for a while, it is running", until(lambda: all(c["state"] == "running" for i, c in a.children().items() if i != "snapchat_1")), a.children())
        c = a.child("discord_1")
        check("what the page is told of it", {**c, "pid": 0, "uptime": 0} == {
            "id": "discord_1", "role": "discord", "account": 1, "label": "Discord #1", "state": "running", "pid": 0, "restarts": 0,
            "uptime": 0, "retry_in": None, "gave_up": False} and c["uptime"] >= 1, c)

        print("  -- what it says")
        own = [(e["level"], e["text"]) for e in a.lines("discord_1")]
        check("its lines, without the colours, each with its kind", ("recv", "← hello, é 🙂, from discord_1") in own and ("info", "discord_1 has a complaint") in own, own)
        check("it knows whose it is, and not the secret of the two halves", ("info", "child 1, secret None, here True") in own, own)
        check("its thinking is one entry", ("think", "Thinking (made-up)\none\ntwo") in own, own)
        check("what it says to the app is no line", not any("MODEL" in t or "CHAT" in t or not t for _, t in own), own)
        both = a.lines()
        check("the app's own lines are among them, once", len([e for e in both if e["text"] == f"Web UI on {a.url}"]) == 1, [e["text"] for e in both if e["source"] == "supervisor"])
        check("in the order they came", [e["ts"] for e in both] == sorted(e["ts"] for e in both) and set(both[0]) == {"ts", "time", "source", "level", "text"})
        kept = [json.loads(x) for x in (a.data / "logs" / "app.jsonl").read_text(encoding="utf-8").splitlines()]
        check("and all of them are on the disk", sorted((e["source"], e["text"]) for e in kept)[:len(both)] and
              {(e["source"], e["text"]) for e in both} <= {(e["source"], e["text"]) for e in kept} and len(kept) - len(both) < 5, (len(kept), len(both)))
        check("the last few of them", a.ask("GET", "/api/logs?n=2")[1]["lines"] == a.lines()[-2:] and a.ask("GET", "/api/logs?n=x")[0] == 422)

        print("  -- stopping and starting")
        old = a.child("discord_1")["pid"]
        check("asked to stop, it logs out", a.act("discord_1", "stop") == {"ok": True, "clean": True} and not alive(old))
        check("and it says so", a.said("Discord #1 stopped (logged out cleanly)") and a.child("discord_1")["state"] == "stopped" and a.child("discord_1")["uptime"] == 0)
        check("its number is gone from the disk", not (a.data / "ipc" / "pid_discord_1").exists())
        time.sleep(0.8)
        check("it stays stopped", a.child("discord_1")["state"] == "stopped")
        a.heard.clear()
        check("started again", a.act("discord_1", "start") == {"ok": True, "state": "starting"} and a.child("discord_1")["pid"] not in (old, None))
        check("twice is no matter", a.act("discord_1", "start") == {"ok": True, "state": "running"})
        events = lambda: {e["kind"]: e["event"] for e in list(a.heard) if e["source"] == "_event" and e["event"].get("target") == "discord_1"}  # noqa: E731
        until(lambda: len(events()) == 4)
        check("an open page hears what happens as it does", events() == {
            "model": {"model": "made-up", "target": "discord_1"}, "work": {"on": True, "target": "discord_1"},
            "use": {"key": "bot.prefix", "target": "discord_1"}, "chat": {"t": "typing", "uid": "42", "at": 1, "target": "discord_1"}}, events())
        check("and the log as it is written", any(e["text"].startswith("Discord #1 started (pid ") for e in list(a.heard)))
        a.play("discord_2", "deaf")
        a.act("discord_2", "restart")
        until(lambda: a.child("discord_2")["state"] == "running")
        old = a.child("discord_2")["pid"]
        began = time.monotonic()
        check("one that won't log out is ended", a.act("discord_2", "stop") == {"ok": True, "clean": False} and not alive(old) and a.said("Discord #2 stopped (forced)"))
        check("after the time it had for it", 2.8 < time.monotonic() - began < 7, time.monotonic() - began)
        wrong = lambda page: [(i["level"], i["title"]) for i in a.ask("GET", "/api/health/blocking")[1].get("issues", []) if i["route"] == page]  # noqa: E731
        check("nothing is wrong with the accounts", wrong("accounts") == [] and wrong("logs") == [], (wrong("accounts"), wrong("logs")))
        a.play("discord_2", "limited")
        a.act("discord_2", "start")
        check("one whose provider refuses it says so in its own words, and Health hears of it", until(lambda: wrong("logs") == [("warn", "Groq is rate limiting an account")]), wrong("logs"))
        check("an account there is not", a.act("discord_7", "start") == {"ok": False, "reason": "unknown child discord_7"}
              == a.act("discord_7", "stop"), a.act("discord_7", "stop"))
        check("the services' own names", a.ask("POST", "/api/services/telegram/restart")[1] == {"ok": True, "state": "starting"}
              and a.ask("POST", "/api/services/webui/stop")[1]["ok"] is False and a.ask("POST", "/api/services/telegram/dance") == (400, {"detail": "unknown action dance"}))

        print("  -- asking it something")
        check("it answers", a.act("discord_1", "pause") == {"ok": True, "did": "pause", "who": "discord_1"})
        check("and how it is", a.ask("GET", "/api/accounts/tiktok_1/details")[1] == {"live": True, "ok": True, "did": "get_status", "who": "tiktok_1"})
        got = a.ask("GET", "/api/people/42")[1]
        check("who someone is, when nothing here says", [got.get(k) for k in ("cached", "avatar", "username", "display_name")] == [True, "https://example.com/42.png", "made.up", "Made Up"], got)
        check("one that isn't there", a.ask("POST", "/api/accounts/tiktok_5/wipe") == (404, {"detail": "unknown account"}))
        told = lambda: sorted((json.loads(x) for x in (a.data / "play" / "told.jsonl").read_text(encoding="utf-8").splitlines()), key=str) if (a.data / "play" / "told.jsonl").exists() else []  # noqa: E731
        a.ask("PUT", "/api/memory/42", {"key": "likes", "value": "tea"})
        check("what is written about someone reaches every account that runs, on every platform", until(lambda: told() == [
            [w, "memory_changed", {"user_id": "42"}] for w in ("discord_1", "discord_2", "tiktok_1")]), told())
        (a.data / "play" / "told.jsonl").unlink()
        a.ask("POST", "/api/memory/link", {"user_id": "42", "other_id": "tt_made-up"})
        until(lambda: len(told()) == 6)
        (a.data / "play" / "told.jsonl").unlink()
        a.ask("DELETE", "/api/memory/tt_made-up", {"key": "likes"})
        check("and of someone linked, under each of their names", until(lambda: told() == [
            [w, "memory_changed", {"user_id": i}] for w in ("discord_1", "discord_2", "tiktok_1") for i in ("42", "tt_made-up")]), told())
        check("it is gone from both", a.ask("GET", "/api/memory/42")[1] == {"facts": {}, "persona": None}, a.ask("GET", "/api/memory/42"))
        (a.data / "play" / "told.jsonl").unlink()
        got = a.ask("GET", "/api/memory/tt_made-up/summary")[1]
        check("what they talked about, by an account of that platform", {**got, "generated_at": 0} == {
            "ok": True, "enabled": True, "summary": "By tiktok_1, é.", "generated_at": 0, "count": 7, "source": "live", "cached": False, "stale": False,
            "recent": [{"mine": i % 2 == 0, "text": (f"{i} " + "x" * 400)[:300]} for i in range(2, 6)]} and told() == [
            ["tiktok_1", "summarize_user", {"user_id": "tt_made-up", "count": 20, "length": "medium", "language": "auto", "include_mine": True}]], (got, told()))
        check("kept, and not written again", a.ask("GET", "/api/memory/tt_made-up/summary")[1] == {**got, "cached": True} and len(told()) == 1)
        with ThreadPoolExecutor(4) as pool:
            four = list(pool.map(lambda _: a.ask("GET", "/api/memory/42/summary")[1], range(4)))
        check("asked four times at once, it is written once", [f["summary"] for f in four] == ["By discord_1, é."] * 4 and len({f["generated_at"] for f in four}) == 1 and len(told()) == 2
              and told()[0][2]["user_id"] == 42, (four, told()))
        a.play("tiktok_1", "speechless")
        a.act("tiktok_1", "restart")
        got = a.ask("GET", "/api/memory/tt_made-up/summary?force=1")[1]
        check("one that can't write a new one: the old one, and why", (got.get("summary"), got.get("stale"), got.get("reason")) == ("By tiktok_1, é.", True, "The model returned nothing."), got)
        a.play("tiktok_1")
        a.act("tiktok_1", "stop")
        began = time.monotonic()
        got = a.ask("GET", "/api/memory/tt_other/summary")[1]
        check("one that is stopped is not waited for", got == {"ok": False, "enabled": True, "reason": "No account is running to read this conversation."} and time.monotonic() - began < 3, (got, time.monotonic() - began))
        a.act("tiktok_1", "start")
        got = a.ask("POST", "/api/services/kill_switch/now")[1]
        check("all of them at once", sorted(r["who"] for r in got["results"]) == ["discord_1", "discord_2", "tiktok_1"], got)

        print("  -- crashing")
        old = a.child("discord_1")["pid"]
        kill(old)
        check("killed from outside, it starts again by itself", until(lambda: a.child("discord_1")["pid"] not in (old, None) and a.child("discord_1")["state"] in ("starting", "running"))
              and a.said(f"Discord #1 exited (code {1 if WINDOWS else -9}), restart #1/10 in 0s"), [e["text"] for e in a.said("exited")])
        a.play("tiktok_1", "crash 3")
        a.act("tiktok_1", "restart")
        seen = until(lambda: (lambda c: c if c["state"] == "crashing" else None)(a.child("tiktok_1")))
        check("one that crashes says when it is tried again", bool(seen) and seen["retry_in"] in (0, 1) and seen["restarts"] >= 1 and seen["gave_up"] is False, seen)
        check("Health says so", until(lambda: wrong("accounts") == [("error", "TikTok #1 keeps crashing")]), wrong("accounts"))
        gone = until(lambda: (lambda c: c if c["gave_up"] else None)(a.child("tiktok_1")), 30)
        check("and after it was left stopped", wrong("accounts") == [("warn", "TikTok #1 has restarted 11 times")], wrong("accounts"))
        check("eleven in a row and it is left stopped", bool(gone) and gone["state"] == "stopped" and gone["restarts"] == 11 and a.said("TikTok #1 crashed 11 times, giving up."), gone)
        check("it was counted", len(a.said("TikTok #1 exited (code 3), restart #")) == 10)
        card = next(c for c in a.ask("GET", "/api/accounts")[1]["accounts"] if c["id"] == "tiktok_1")
        check("its card has the error itself", card["last_error"]["text"] == "ValueError: made up", card)
        check("a last line with no end is not lost", a.said("and no end to the last line", "tiktok_1"))
        a.play("tiktok_1")
        a.act("tiktok_1", "start")
        alerts = until(lambda: (lambda f: f.exists() and [json.loads(x) for x in f.read_text(encoding="utf-8").splitlines()])(a.data / "play" / "alerts.jsonl"))
        check("the control bot has something to tell, twice", [p["title"] for w, p in alerts or [] if w == "tiktok_1"] == ["TikTok #1 keeps restarting", "TikTok #1 stopped"]
              and alerts[0][1]["kind"] == "crash", alerts)
        kill(a.child("tiktok_1")["pid"])
        check("started by hand, its crashes are counted afresh", until(lambda: a.child("tiktok_1")["restarts"] == 1), a.child("tiktok_1"))
        a.play("discord_2", "crash 4")
        a.act("discord_2", "restart")
        until(lambda: a.child("discord_2")["state"] == "stopped")
        time.sleep(1)
        check("one whose login is refused is not tried again", a.child("discord_2")["state"] == "stopped" and a.child("discord_2")["gave_up"] is False and len(a.said("Discord #2 needs you to sign it in again.")) == 1)
        marked = lambda: json.loads((a.data / "needs_sign_in.json").read_text(encoding="utf-8"))  # noqa: E731
        check("and that is remembered", marked() == ["discord_2", "snapchat_1"], marked())
        a.play("discord_2")
        a.act("discord_2", "start")
        check("until a person starts it", marked() == ["snapchat_1"], marked())

        print("  -- the socials' switches")
        a.ask("POST", "/api/config/field", {"key": "tiktok.enabled", "value": False})
        check("one switched off stops its accounts", until(lambda: "tiktok_1" not in a.children() and a.said("Socials switched: stopped tiktok_1")), list(a.children()))
        check("which are shown nowhere", not any(c["platform"] == "tiktok" for c in a.ask("GET", "/api/accounts")[1]["accounts"]))
        before = a.child("telegram")["pid"]
        a.ask("POST", "/api/config/field", {"key": "tiktok.enabled", "value": True})
        check("switched on again, they are back", until(lambda: a.child("tiktok_1").get("state") in ("starting", "running") and a.said("Socials switched: started tiktok_1")), a.child("tiktok_1"))
        check("and the control bot starts again, to count them", until(lambda: a.child("telegram")["pid"] not in (before, None)))
        check("the settings are as they were", yaml.safe_load((a.data / "config" / "config.yaml").read_text(encoding="utf-8"))["tiktok"]["enabled"] is True)

        print("  -- an account with a new name")
        old, folder = a.child("tiktok_1")["pid"], a.data / "config" / "tiktok-made.up.tok-profile"
        folder.mkdir()
        (folder / "Cookies").write_text("signed in")
        got = a.ask("POST", "/api/accounts/slots/tiktok/1", {"username": "@New.Tok"})
        check("its sign-in goes along", got[0] == 200 and (folder.parent / "tiktok-new.tok-profile" / "Cookies").read_text() == "signed in" and not folder.exists(), got)
        check("it was stopped for that, and runs again", not alive(old) and until(lambda: a.child("tiktok_1")["state"] in ("starting", "running") and a.child("tiktok_1")["pid"] != old), a.child("tiktok_1"))
        folder.mkdir()
        old = a.child("tiktok_1")["pid"]
        got = a.ask("POST", "/api/accounts/slots/tiktok/1", {"username": "made.up.tok"})
        check("one that is taken is said no to, and it runs on as before", got == (409, {"detail": "There is already a TikTok profile for @made.up.tok, so neither was touched."})
              and until(lambda: a.child("tiktok_1")["state"] in ("starting", "running") and a.child("tiktok_1")["pid"] != old) and [r["username"] for r in a.ask("GET", "/api/accounts/slots")[1]["slots"]
                                                                                                                              if r["platform"] == "tiktok"] == ["new.tok"], got)

        print("  -- an account taken out")
        a.ask("DELETE", "/api/accounts/slots/discord/2")
        check("it stops", until(lambda: a.child("discord_2")["state"] == "stopped"))
        check("and is not there any more", a.act("discord_2", "pause") == {"detail": "unknown account"} and [c["id"] for c in a.ask("GET", "/api/accounts")[1]["accounts"]]
              == ["discord_1", "snapchat_1", "tiktok_1", "telegram"], a.ask("GET", "/api/accounts")[1])

        if rust:
            print("  -- the Rust half killed")
            a.act("tiktok_1", "stop")
            until(lambda: a.child("telegram")["state"] == "running")
            half = next(int(p.name) for p in Path("/proc").iterdir() if p.name.isdigit() and (p / "cmdline").exists()
                        and (p / "cmdline").read_bytes().split(b"\0")[0] == rust.encode() and f"\0{a.port}\0".encode() in (p / "cmdline").read_bytes()) if not WINDOWS else \
                int(subprocess.run(["powershell", "-NoProfile", "-Command", f"(Get-CimInstance Win32_Process -Filter \"Name='llmselfbot.exe'\" | Where-Object CommandLine -like '*{a.port}*').ProcessId"],
                                   capture_output=True, text=True).stdout.split()[0])
            old = a.child("discord_1")["pid"]
            kill(half)
            check("it is started again, and the accounts with it", until(lambda: a.child("discord_1").get("state") in ("starting", "running") and a.child("discord_1")["pid"] != old, 30), a.children())
            check("the ones from before are gone, not there twice", until(lambda: not alive(old)))
            check("one that was stopped stays stopped", a.child("tiktok_1").get("state", "stopped") == "stopped" and a.child("snapchat_1")["state"] == "stopped", a.child("tiktok_1"))
            check("the panel is whole again", a.ask("GET", "/api/prefs")[0] == 200 and a.ask("GET", "/api/_nothing")[0] == 404
                  and a.said("The Rust half stopped by itself.", "panel"), [e["text"] for e in a.lines("panel")])
        ws.close()

        print("  -- the end")
        pids = [c["pid"] for c in a.children().values() if c["state"] != "stopped"]
        check("some are running", len(pids) >= 2 and all(alive(p) for p in pids), pids)
        if rust:
            # Not even asked: the app itself is killed. (Without a Rust half they are left behind for the next run to end.)
            a.proc.kill()
            a.proc.wait()
        else:
            a.proc.stdin.write(b"quit\n")
            a.proc.stdin.flush()
            check("the app ends", until(lambda: a.proc.poll() is not None, 20))
        check("and its accounts with it", until(lambda: not any(alive(p) for p in pids), 15))
        with socket.socket() as s:
            check("and its port is free", until(lambda: s.connect_ex(("127.0.0.1", a.port)) != 0, 5))
        if rust:
            last = (a.data / "logs" / "app.jsonl").read_text(encoding="utf-8")
            check("they logged out first", until(lambda: "Discord #1 stopped (logged out cleanly)" in (a.data / "logs" / "app.jsonl").read_text(encoding="utf-8").rsplit("stopped by itself", 1)[-1], 5), last[-500:])
    finally:
        a.end()


# In the place of Reddit's runner, which needs a browser: it talks to the app as that does, and ends when it is told to, as of an
# account whose login was refused, or one that crashes.
ENDS = """import fs from "fs"; import net from "net";
if ((process.argv[1] || "").endsWith("reddit_runner.js")) {
  fs.appendFileSync("{data}/play/nodes.txt", process.pid + "\\n");
  let how = ""; try { how = fs.readFileSync("{data}/play/runner.txt", "utf8").trim() } catch {}
  if (how) setTimeout(() => process.exit(Number(how)), 300);
  const s = net.connect(Number(fs.readFileSync("{data}/ipc/reddit_port", "utf8")), "127.0.0.1", () => console.log("[Reddit] Ready as u/made_up"));
  const say = (what) => s.write(JSON.stringify(what) + "\\n");
  let had = "";
  s.on("data", (d) => {
    const all = (had + d).split("\\n"); had = all.pop();
    for (const m of all.map((l) => JSON.parse(l))) if (m.kind === "panel") say({ kind: "panel_result", id: m.id, ok: true, post: { title: "made up", author: "zoe" }, comments: [] });
  });
  s.on("error", () => process.exit(1)); s.on("close", () => process.exit(1));
  await new Promise(() => {});      // the real one is never begun
}"""


def in_here(rust: str):
    """An account that runs in the Rust half itself, with a runner of its own beside it."""
    if not shutil.which("node"):
        print("  SKIP  needs Node")
        return
    a = App(rust, "REDDIT_USERNAME_1=made_up\nREDDIT_PASSWORD_1=made-up-pass\n", {"LLMSELFBOT_OURS": "reddit", "PUPPETEER_EXECUTABLE_PATH": "{data}/config/.env", "NODE_OPTIONS": "--import=file:///{data}/play/ends.mjs".replace("file:////", "file:///")})
    try:
        (a.data / "play" / "ends.mjs").write_text(ENDS.replace("{data}", a.data.as_posix()), encoding="utf-8")
        (a.data / "snapchat" / "node_modules").mkdir(parents=True)
        nodes = lambda: [int(n) for n in (a.data / "play" / "nodes.txt").read_text().split()] if (a.data / "play" / "nodes.txt").exists() else []  # noqa: E731
        who = "reddit_1"
        up = until(lambda: a.child("telegram").get("state") in ("starting", "running") and a.ask("GET", "/api/_nothing")[0] == 404, 40)
        a.ask("POST", "/api/config/field", {"key": "reddit.enabled", "value": True})
        check("one that is switched on starts in here", up and until(lambda: a.child(who).get("state") == "running" and a.said("Ready as u/made_up", who)), (a.child(who), a.lines(who)))
        c = a.child(who)
        check("it has no process of its own, and its runner has", c["pid"] is None and c["uptime"] >= 1 and len(nodes()) == 1 and alive(nodes()[0]) and a.said("Reddit #1 started"), (c, nodes()))
        began = time.monotonic()
        got = a.act(who, "pause")
        check("it answers at once", got.get("paused") is True and time.monotonic() - began < 1, (got, time.monotonic() - began))
        got = a.ask("GET", f"/api/reddit/thread?target={who}&url=https://www.reddit.com/r/cooking/comments/1abcde/soup/")[1]
        check("and so does its runner", got.get("post", {}).get("title") == "made up" and time.monotonic() - began < 2, (got, time.monotonic() - began))
        a.act(who, "pause")

        print("  -- stopping and starting")
        check("asked to stop, it logs out, and its runner is gone", a.act(who, "stop") == {"ok": True, "clean": True} and until(lambda: not alive(nodes()[0])) and a.said("Reddit #1 stopped (logged out cleanly)"), a.lines("supervisor")[-3:])
        time.sleep(0.6)
        check("it stays stopped", a.child(who)["state"] == "stopped" and len(nodes()) == 1)
        check("started again", a.act(who, "start") == {"ok": True, "state": "starting"} and until(lambda: len(nodes()) == 2 and a.child(who)["state"] == "running"), a.child(who))
        a.act(who, "restart")
        check("and stopped and started", until(lambda: len(nodes()) == 3 and a.child(who)["state"] == "running") and not alive(nodes()[1]) and a.child(who)["restarts"] == 0, (a.child(who), nodes()))

        print("  -- its runner ending")
        kill(nodes()[2])
        check("killed from outside, both start again by themselves", until(lambda: len(nodes()) == 4 and a.child(who)["state"] == "running") and len(a.said("Reddit #1 exited (code 3), restart #1/10")) == 1, [e["text"] for e in a.said("Reddit")])
        (a.data / "play" / "runner.txt").write_text("4")
        a.act(who, "restart")
        check("its login refused, it is not tried again", until(lambda: a.child(who)["state"] == "stopped" and a.said("Reddit #1 needs you to sign it in again.")) and who in json.loads((a.data / "needs_sign_in.json").read_text()), a.child(who))
        time.sleep(0.6)
        check("really not", len(nodes()) == 5 and not alive(nodes()[4]), nodes())
        (a.data / "play" / "runner.txt").write_text("")
        a.act(who, "start")
        check("until a person starts it", until(lambda: a.child(who)["state"] == "running" and len(nodes()) == 6) and who not in json.loads((a.data / "needs_sign_in.json").read_text()), a.child(who))

        print("  -- the end")
        a.proc.kill()
        a.proc.wait()
        check("the app killed, its runner goes too", until(lambda: not alive(nodes()[5]), 15))
    finally:
        a.end()


def whatsapp_in_here(rust: str):
    """A WhatsApp account from the first link to the last, with a made-up WhatsApp that speaks the real one's protocol."""
    from whatsapp_there import There
    there = There(Path(rust).parent / "examples" / ("whatsapp_there" + Path(rust).suffix), [("447711111111", "Zoe", "9000"), ("447700900123", "Theo", "9001")])
    a = App(rust, "", {"LLMSELFBOT_OURS": "whatsapp", "LLMSELFBOT_WHATSAPP": there.at, "WHATSAPP_ACCEPT_UNKNOWN": "1", "WHATSAPP_QUIET_HOURS": "0-0", "WHATSAPP_BURST_MS": "0"})
    who, link = "whatsapp_1", "/api/accounts/whatsapp/link/"
    folders = lambda: sorted(p.name for p in (a.data / "config").glob("whatsapp-*"))  # noqa: E731

    def comes(*states):
        """What the page is shown once it is one of these."""
        last = {}

        def there_yet():
            last.update(now := a.ask("GET", link + "status")[1])
            return now if now.get("state") in states else None
        return until(there_yet) or last

    def links():
        a.ask("POST", link + "start", {"way": "qr"})
        qr = comes("qr")
        there.tell(agree=qr.get("qr", ""))
        got = comes("linked", "failed")
        return qr, {**got, "slots": [x for x in got.get("slots", []) if x["platform"] == "whatsapp"]}

    try:
        up = until(lambda: a.child("telegram").get("state") in ("starting", "running") and a.ask("GET", "/api/_nothing")[0] == 404, 40)
        got = a.ask("POST", link + "start", {"way": "code", "number": "12"})[1]
        check("a number that is none is refused", up and got.get("state") == "failed" and "country code" in got.get("reason", ""), got)
        a.ask("POST", link + "start", {"way": "qr", "proxy": "127.0.0.1:1"})
        got = comes("qr", "linked", "failed")
        check("with no way to WhatsApp it says so", got.get("state") == "failed" and "can't be reached" in got.get("reason", ""), got)
        a.ask("POST", link + "start", {"way": "code", "number": "+44 7711 111111"})
        got = comes("code", "failed")
        check("WhatsApp gives a code for the phone", got.get("state") == "code" and len(got["code"].replace("-", "")) == 8 and there.wait(did="asked for a code"), (got, there.said))
        got = a.ask("POST", link + "cancel")[1]
        check("given up on, nothing is left of it", got.get("state") == "idle" and until(lambda: not folders()), (got, folders()))
        qr, got = links()
        check("linked with the phone's camera", "<svg" in qr.get("qr_svg", "") and got.get("state") == "linked" and got.get("number") == "447711111111" and len(got.get("slots", [])) == 1 and folders() == ["whatsapp-447711111111-auth"], (got, folders()))
        check("and only its number is in .env", "447711111111" in (env := (a.data / "config" / ".env").read_text(encoding="utf-8")) and env.count("WHATSAPP_") == 1, env.splitlines()[-3:])
        a.act(who, "start")     # as the page does after a link
        check("it goes online, with no process of its own", until(lambda: a.child(who).get("state") == "running" and a.said("Ready as +447711111111", who)) and a.child(who)["pid"] is None, (a.child(who), a.lines(who)))
        there.tell(say={"key": {"remoteJid": "447700900123@s.whatsapp.net", "id": "A1"}, "message": {"conversation": "hey you"}})
        check("what is written to it is on the Chats page", until(lambda: [(c["id"], c["text"]) for c in a.ask("GET", f"/api/chats?target={who}")[1].get("users", [])] == [("wa_447700900123", "hey you")]), (a.ask("GET", f"/api/chats?target={who}"), a.lines(who)[-4:]))
        was = len(there.wait(did="came in"))
        qr, got = links()
        check("linked again while it runs, it goes on with the new link", got.get("state") == "linked" and len(got.get("slots", [])) == 1 and until(lambda: a.child(who).get("state") == "running" and len(a.said("Ready as +447711111111", who)) == 2)
              and len(there.wait(was + 2, did="came in")) >= was + 2 and folders() == ["whatsapp-447711111111-auth"] and a.child(who)["restarts"] == 0, (got, a.child(who), folders(), a.lines(who)[-4:]))
        there.tell(unlink=True)
        check("unlinked on the phone, it is not tried again", until(lambda: a.child(who)["state"] == "stopped" and a.said("WhatsApp #1 needs you to sign it in again.")), (a.child(who), a.lines("supervisor")[-3:]))
        qr, got = links()
        a.act(who, "start")
        check("until it is linked again", got.get("state") == "linked" and until(lambda: a.child(who)["state"] == "running" and len(a.said("Ready as +447711111111", who)) == 3), (got, a.child(who)))
        left = len(there.wait(0, 0, did="left"))
        check("asked to stop, it says goodbye", a.act(who, "stop") == {"ok": True, "clean": True} and len(there.wait(left + 1, did="left")) == left + 1 and a.said("WhatsApp #1 stopped (logged out cleanly)"), (there.said[-3:], a.lines("supervisor")[-3:]))
    finally:
        a.end()
        there.stop()


def bot_in_here(rust: str):
    """The Telegram control bot in the Rust half itself, on a made-up Telegram."""
    from bot_there import Bot
    bot = Bot("12345:made-up-bot-token")
    a = App(rust, "", {"LLMSELFBOT_OURS": "control", "LLMSELFBOT_WEB_AT": bot.url})
    heard = lambda text: until(lambda: next((s for s in bot.said if text in s.get("text", "")), None))  # noqa: E731
    try:
        up = until(lambda: a.child("telegram").get("state") == "running" and a.child("discord_1").get("state") == "running" and bot.polls, 40)
        check("the control bot runs in here, with no process of its own", up and a.child("telegram")["pid"] is None and bot.menu, a.child("telegram"))
        bot.says("/ping")
        check("it answers", heard("Latency: "), bot.said)
        for n in (1, 2):
            kill(until(lambda n=n: (c := a.child("discord_1"))["restarts"] == n - 1 and alive(c["pid"]) and c["pid"]))
        check("an account that keeps crashing is told of", heard("Discord #1 keeps restarting"), bot.said)
        check("stopped from the page", a.act("telegram", "stop").get("ok") is True and until(lambda: a.child("telegram")["state"] == "stopped"), a.child("telegram"))
        polls, said = bot.polls, len(bot.said)
        bot.says("/account snap")
        time.sleep(0.5)
        check("it is quiet", bot.polls <= polls + 1 and len(bot.said) == said, bot.said[said:])
        a.act("telegram", "start")
        check("and reads what came meanwhile once it is back", heard("Switched to Snapchat") and a.child("telegram")["restarts"] == 0, bot.said[said:])
        until(lambda: a.child("telegram")["state"] == "running")
        got = a.ask("GET", "/api/telegram")[1]
        check("the page knows how it does", got.get("state") == "running" and got.get("token_hint") == "…oken" and got.get("owner_id") == "4242", got)
        log = (a.data / "logs" / "app.jsonl").read_text(encoding="utf-8")
        check("its token is in no log", "made-up-bot-token" not in log and "Telegram stopped" in log, log[-600:])
        bot.token = "12345:another-made-up-token"
        bot.says("/ping")
        check("a token Telegram doesn't take any more stops it, and it says so", until(lambda: a.child("telegram")["state"] == "stopped" and any("token" in e["text"].lower() for e in a.lines("telegram"))),
              (a.child("telegram"), a.lines("telegram")[-3:]))
    finally:
        a.end()
        bot.stop()


def quit_with(rust: str):
    """Quit the way the tray does it, with the Rust half there."""
    a = App(rust)
    try:
        until(lambda: a.child("telegram").get("state") == "running", 40)
        pids = [c["pid"] for c in a.children().values() if c["state"] != "stopped"]
        began = time.monotonic()
        a.proc.stdin.write(b"quit\n")
        a.proc.stdin.flush()
        check("the app ends", len(pids) == 4 and until(lambda: a.proc.poll() is not None, 20), pids)
        check("all at once, not one after another", time.monotonic() - began < 4, time.monotonic() - began)
        check("and its accounts with it", until(lambda: not any(alive(p) for p in pids), 5))
        with socket.socket() as s:
            check("and its port is free", until(lambda: s.connect_ex(("127.0.0.1", a.port)) != 0, 5))
        log = (a.data / "logs" / "app.jsonl").read_text(encoding="utf-8")
        check("each stopped once, and logged out", log.count("(logged out cleanly)") == 3 and log.count("Telegram stopped (forced)") == 1, log[-900:])
    finally:
        a.end()


exe = os.environ.get("LLMSELFBOT_RUST", "")
exe = str(ROOT / "rust" / "target" / "release" / ("llmselfbot.exe" if WINDOWS else "llmselfbot")) if exe in ("", "1") else exe
which = sys.argv[1:] or ["python", "rust", "here"]
if "python" in which:
    print("== looked after by Python ==")
    story("")
if "rust" in which or "here" in which:
    if Path(exe).is_file():
        if "rust" in which:
            print("== looked after by the Rust half ==")
            story(exe)
            quit_with(exe)
        if "here" in which:
            print("== an account that runs in the Rust half ==")
            in_here(exe)
            print("== WhatsApp in it ==")
            whatsapp_in_here(exe)
            print("== the control bot in it ==")
            bot_in_here(exe)
    elif os.environ.get("RUST_REQUIRED") == "1":
        check(f"the Rust half is at {exe}", False)
    else:
        print("  SKIP  the Rust half: cargo build --release in rust/ makes it")
print(f"\n{passed} passed, {failed} failed")
sys.exit(1 if failed else 0)
