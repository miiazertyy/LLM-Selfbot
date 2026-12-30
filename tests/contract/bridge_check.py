"""One account that runs in the Rust app (rust/src/bridge) against the Python one (app/platforms/snapchat_bridge.py): the same
things come in from the same pretended runner, and the same is asked of both.

    python tests/contract/bridge_check.py <rust/target/debug/examples/bridge> [story ...] [--show]

What is left for the runner, what it is told, the answers to commands, what the pages hear, what is kept in the database, what
the models are asked and what is in the log have to be the same.
"""
import base64
import difflib
import io
import json
import os
import re
import shutil
import socket
import sqlite3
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
sys.path.insert(0, str(HERE))
from contract import environment  # noqa: E402
from internet import Internet, alike  # noqa: E402

show = "--show" in sys.argv
EXE, *only = [a for a in sys.argv[1:] if a != "--show"]
NOW = 1_800_000_000


def picture(colour=(9, 99, 200)):
    from PIL import Image
    out = io.BytesIO()
    Image.new("RGB", (4, 4), colour).save(out, "PNG")
    return out.getvalue()


# ── The stories ───────────────────────────────────────────────────────────────
# A story: settings, more in .env, and what happens, one after the other. "come": something came in. "ask": a command, and its answer.
# "begin" and "end": the same, with something else in between. "tell": the runner says something. "wait": until there is so much.

M = {"provider": "mistral", "model": "talk-parrot"}
KEYS = {"MISTRAL_API_KEY": "mistral-one", "GROQ_API_KEY_1": "groq-one", "WHATSAPP_NUMBER_1": "33612345678", "WHATSAPP_SPAWN_NODE": "false"}
BASE = {"bot": {"mood": {"enabled": False}, "typo_chance": 0, "reactions": {"enabled": False}, "trigger": "zoé", "groq_models": ["talk-a"], "models": {"replies": [M], "small": [{**M, "model": "talk-small-jobs"}]}},
        "whatsapp": {"enabled": True}, "notifications": {"telegram_error_notifications": True}}
SAM, LOU, US = "wa_33600000001", "wa_33600000002", "wag_1203630000@g.us"


def come(n, text, who=SAM, name="Sam", chat=None, at=-5, **more):
    return ["come", {"id": f"{chat or who}:{n}", "user_id": who, "user_name": name, "channel_id": chat or who, "content": text, "ts": NOW + at, "group": False, "photo": False, **more}]


def said(mid, text, mine=False, at=-60, **more):
    return {"mid": mid, "mine": mine, "ts": NOW + at, "text": text, **more}


def ask(cmd, **with_):
    return ["ask", cmd, with_]


def tell(kind, **more):
    return ["tell", {"kind": kind, **more}]


TALK = [said("a1", "yo", at=-400), said("a2", "hey there", True, at=-390), said("a3", "you ok?", at=-380), said("a4", "say:all good", at=-370)]
B64 = base64.b64encode(picture()).decode()
STORIES = {
    "hello": ({}, {}, [come(1, "say:hi there é"), come(2, "say:and you?"), ask("get_status"), ask("get_leaderboard"), ask("reply_check")]),
    "some": ({}, {}, [come(1, "say:one"), come(2, "say:two", LOU, "Lou"), come(3, "say:three", chat=US, group=True), come(4, "", LOU, "Lou"), come(5, "say:late", at=-900), come(6, "hi", "0", "WhatsApp"),
                      ["come?", come(1, "say:again")[1]], ask("mood_get"), come("call", "[they tried to call, and you could not pick up]"), ["come", {"id": "odd"}], ["come", {"id": "5", "user_id": 7, "content": " say:a number "}], ask("reply_check"),
                      ask("get_leaderboard", filter="1h"), ask("get_leaderboard", filter="nonsense"), ask("get_leaderboard", filter=" 2D ")]),
    "media": ({"bot": {"groq_whisper_model": "ears", "groq_image_model": "talk-eyes"}}, {}, [come(1, "look say:nice", image_url="file://{here}/one.png"), come(2, "", image_url="file://{here}/one.png"), come(3, "", audio_url="file://{here}/voice.ogg"),
                      come(4, "say:hm", audio_url="file://{here}/gone.ogg"), come(5, "", image_url="file://{here}/gone.png")]),
    "paused": ({}, {}, [ask("pause"), come(1, "say:later"), come(2, "x", LOU, "Lou"), ask("get_status"), ask("reply_check"), ask("reply_user", user_id=SAM), ask("pause"), ask("reply_all"), ask("reply_user", user_id="wa_nobody"),
                        ask("pauseuser", user_id=SAM), come(3, "say:quiet"), ask("reply_check"), ask("unpauseuser", user_id=SAM), come(4, "say:back")]),
    "ignored": ({}, {}, [come(1, "say:hi"), ask("ignore_toggle", user_id=SAM), come(2, "say:no"), ask("get_status"), ask("reply_check"), ask("ignore_toggle", user_id=SAM), come(3, "say:yes"), ask("ignore_add", user_id=LOU),
                         ask("ignore_add", user_id=LOU), come(4, "say:no", LOU, "Lou"), ask("ignore_remove", user_id=LOU), ask("reply_all")]),
    "dropped": ({}, {}, [come(1, "say:hi"), ["quiet", "responses"], ask("cancel_reply", user_id=SAM), ask("cancel_reply", user_id=SAM), ask("cancel_reply", user_id=LOU), come(2, "say:again"), ask("ignore_add", user_id=SAM)]),
    "stopped": ({}, {"slow": 0.3}, [["come?", come(1, "say:hi")[1]], ["until", "cooldown"], ask("reply_check"), ask("cancel_reply", user_id=SAM), ["done", f"{SAM}:1"],
                                 ["come?", come(2, "say:hi")[1]], ["until", "cooldown"], ask("send_message", user_id=SAM, text="me"), ["done", f"{SAM}:2"],
                                 ["come?", come(3, "say:hi")[1]], ["until", "cooldown"], ask("ignore_add", user_id=SAM), ["done", f"{SAM}:3"]]),
    "panel": ({}, {}, [come(1, "say:hi"), ask("chat_history", user_id=SAM, limit=3), ask("chat_history", user_id=LOU), ask("send_message", user_id=SAM, text="  from me  "), ask("reply_check"),
                       ask("send_message", user_id=SAM, text=""), ask("send_message", user_id=SAM, files=[{"name": "a.txt", "data": B64}]), ask("send_message", user_id=SAM, files=[{"name": "../b.PNG", "data": "?"}]),
                       ask("send_message", user_id=SAM, files=[{"name": "c.png", "data": ""}]), ask("send_message", user_id=SAM, text="with", files=[{"name": "d.png", "data": B64}, {"name": "e.jpg", "data": B64}], reply_to="a3"),
                       ask("send_message", user_id=LOU, text="no"), ask("react", user_id=SAM, mid="a3", emoji="👍"), ask("react", user_id=SAM, mid="a3", emoji=""), ask("react", user_id=LOU, mid="a3", emoji="🦀"), ask("react", user_id=SAM, mid="zz", emoji="🦀", remove=True)]),
    "friends": ({}, {}, [ask("friends_pending"), ask("friend_accept", user_id="Kim"), ask("friends_pending"), ask("friend_decline", user_id="Ash"), ask("friend_accept"), ask("friend_add", username=" @kim.b ", text="yo"), ask("friend_add", username="@"),
                         ask("friend_add", username="no")]),
    "whatsapp": ({}, {}, [ask("wa_state"), ask("wa_groups"), ask("wa_group", chat=US), ask("wa_group", user_id=US), ask("wa_status", user_id=SAM), ask("wa_post_status", text="hello " * 200), ask("wa_post_status", text="x", dry_run=True), ask("wa_presence", online=1),
                          ask("wa_fetch", url="https://x.example/a", key="k")]),
    "others": ({}, {}, [*(ask(c, user_id=SAM) for c in ("toggle_dm", "voice_join", "set_pfp", "add_friend", "mc_state", "mc_tell", "relay", "tiktok_action", "insta_fetch", "guilds", "reload", "instructions_update", "memory_changed", "config_update",
                                                       "nonsense", "x_post", "reddit_subs", "", "image_dance"))]),
    "tone": ({}, {}, [ask("persona_get", user_id=SAM), ask("persona_set", user_id=SAM, persona="be very posh"), ask("persona_get", user_id=SAM), come(1, "say:good evening"), ask("persona_clear", user_id=SAM), ask("persona_get", user_id=SAM), ask("mood_get"),
                      ask("mood_set", mood="tired"), ask("mood_get"), come(2, "say:yo"), ask("wipe"), come(3, "say:new"), ask("get_status")]),
    "mood": ({"bot": {"mood": {"enabled": True, "shift_interval_min": 7200, "shift_interval_max": 7200, "moods": {"chill": "Be relaxed.", "tired": "Low energy.", "flirty": "Be nice."}}}}, {}, [come(1, "say:hi"), ask("mood_get"), ask("get_status")]),
    "reacts": ({"bot": {"reactions": {"enabled": True, "chance": 1, "react_only_max_ratio": 1, "emojis": ["😂", "👍"]}}}, {"luck": [0.0]}, [come(1, "say:lol"), come(2, "say:nice", react_to="m2"), come(3, "say:ok", LOU, "Lou")]),
    "skips": ({"bot": {"ignore_chance": 1}}, {}, [come(1, "say:hi"), come(2, "say:hi", chat=US, group=True), ask("reply_check"), ask("reply_user", user_id=SAM)]),
    "typos": ({"bot": {"typo_chance": 1}}, {"luck": [0.3]}, [["come", {**come(1, "say:the weather is nice today")[1]}]]),
    "breaks": ({"bot": {"models": {"replies": [{**M, "model": "missing"}]}, "groq_models": ["missing"]}}, {}, [come(1, "say:hi"), ask("reply_check"), ask("reply_user", user_id=SAM), ask("summarize_user", user_id=SAM), ask("analyse_user", user_id=SAM)]),
    "refuses": ({}, {}, [come(1, "say:I'm sorry, but I can't help with that."), come(2, "say:I cannot assist with that request."), come(3, "say:")]),
    "wont-load": ({"bot": {"models": {"replies": [{"provider": "local", "model": "wont-load"}]}, "local": {"base_url": "https://mine.example/v1", "enabled": True}}}, {}, [come(1, "say:hi"), ask("reply_check")]),
    "heard": ({}, {}, [tell("transcript", chat=SAM, name="Sam", messages=TALK), tell("transcript", chat=SAM, name="Sam", messages=[*TALK, said("a5", "new", at=-2), said("a6", "", at=-1, media=[{"kind": "photo", "url": "x"}])]), tell("typing", chat=SAM), tell("typing"),
                       tell("edited", key="a3", text="you okay?"), tell("edited", key="zz", text="?"), tell("unsent", key="a1"), tell("unsent", key="a1"), tell("unsent", key="zz"), tell("call", chat=SAM, state="ringing"), tell("call", chat=SAM, state="in_call"),
                       tell("call", chat=SAM, state="ended"), tell("call", chat=LOU, state="ringing"), tell("posts", chat=SAM, newest="p1", fresh=True), tell("posts", chat=SAM, newest="p1", fresh=False), tell("posts", chat=SAM, fresh=True), tell("reaction", chat=SAM), tell("left"),
                       tell("attention", what="captcha"), tell("attention", what="code"), tell("attention", what="verify"), tell("attention", what="?"), ["raw", "not json"], ask("chat_history", user_id=SAM), come(9, "say:after all that"), ask("summarize_user", user_id=SAM)]),
    "sums": ({}, {}, [ask("summarize_user", user_id=SAM), ask("analyse_user", user_id=SAM), tell("transcript", chat=SAM, name="Sam", messages=TALK), ask("summarize_user", user_id=SAM, count=2, length="short", language="fr"), ask("summarize_user", user_id=SAM, count=500, include_mine=False),
                      ask("analyse_user", user_id=SAM), come(1, "say:hi"), come(2, "say:hm"), ask("analyse_user", user_id=SAM), ask("summarize_user", user_id=SAM)]),
    "seeds": ({}, {}, [tell("transcript", chat=SAM, name="Sam", messages=TALK[:2]), ask("mood_get"), come(1, "say:we go on")]),
    "pictures": ({"bot": {"groq_image_model": "talk-eyes"}}, {}, [ask("image_analyse", name="IMG_7.png", b64=B64, ext=".png"), ask("image_analyse", name="gone.png"), ask("image_setdesc", name="1", description=" me at the beach "), ask("image_setdesc", name="99", description="x"),
                           ask("image_setdesc", name="1", description=" "), ask("image_delete", name="99"), ask("image_delete", name="1"), ask("image_delete_multi", names=["1", "44"]), ask("image_delete_all"), ask("image_delete_all")]),
    "sends-one": ({"bot": {"pictures": {"enabled": True}}}, {"luck": [0.0]}, [ask("image_setdesc", name="1", description="me at the beach"), come(1, "send me a pic of you say:here"), come(2, "say:hm")]),
    "nudges": ({"bot": {"nudge": {"enabled": True, "threshold_days": 0.0001, "send_during_hours": [0, 24], "check_interval_hours": 1}}}, {"slow": 0.001}, [come(1, "say:hi"), ["wait", "outgoing", 1], ask("reply_check")]),
    "night": ({"whatsapp": {"quiet_hours": "0-23"}}, {}, [ask("get_status"), come(1, "say:in the morning")]),
    "by-itself": ({}, {"told": False}, [ask("mood_get"), ask("persona_get", user_id=SAM)]),
    "restarts": ({}, {}, [come(1, "say:hi"), ["ask", "restart", {}], ["gone"]]),
    "shuts": ({}, {}, [["ask", "shutdown", {}], ["gone"]]),
    # The real runner, with its stand-in for WhatsApp, started by the bridge itself.
    "real": ({"whatsapp": {"quiet_hours": "0-0"}}, {"real": True, "env": {
        "NODE_OPTIONS": "--import=data:text/javascript,Math.random=()=>0.5",     # it drifts off for minutes now and then
        "WHATSAPP_SPAWN_NODE": "true", "WHATSAPP_NUMBER_1": "447711111111", "WHATSAPP_FAKE": "1", "WHATSAPP_FAKE_EVENTS": str(ROOT / "tests" / "fixtures" / "whatsapp_events.json"), "WHATSAPP_FAKE_SENT": "{here}/sent.jsonl",
        "WHATSAPP_TRIGGER": "Alicia, Ali", "WHATSAPP_BURST_MS": "400", "WHATSAPP_POLL_INTERVAL_MS": "300", "WHATSAPP_TYPING": "0", "WHATSAPP_MIN_SEND_GAP_MS": "0", "WHATSAPP_MAX_SEND_GAP_MS": "0", "WHATSAPP_MAX_SENDS_PER_HOUR": "50"}},
        [["wait", "processed", 3], ["sent", 4], ask("chat_history", user_id="wa_447700900123"), ask("send_message", user_id="wa_447700900123", text="me myself"), ask("react", user_id="wa_447700900123", mid="WA1", emoji="👍"), ask("wa_state"), ask("wa_groups")]),
}


# ── The pretended runner ──────────────────────────────────────────────────────

def runs(op, a):
    """What it says to whatever the panel wants done."""
    who = a.get("chat") or a.get("name") or a.get("username") or ""
    if LOU in who or who == "no":
        return {"ok": False, "reason": "" if op == "send" else "made up, and it can't"}
    if op == "history":
        return {"ok": True, "messages": TALK}
    if op == "send":
        n = len(a["text"])
        return {"ok": True, "sent": f"s{n}", "messages": [*TALK, said(f"s{n}", a["text"], True, at=-1)], **({"replied": True} if a.get("reply_to") else {})}
    if op == "react":
        return {"ok": True, "reactions": [{"emoji": a["emoji"], "who": "me", "mine": True}] if not a["remove"] else []}
    if op == "friends":
        return {"ok": True, "requests": [{"name": "Kim", "username": "kim.b", "avatar": "https://faces.example/kim"}, {"name": "Ash"}, {"name": ""}]}
    if op == "state":
        return {"ok": True, "linked": True, "number": "33612345678", "name": "Zoé", "live": True, "since": NOW - 100, "more": 1}
    return {"ok": True, "op": op, "groups": [{"id": US, "name": "Us"}], **({"dry": True} if a.get("dry_run") else {})}


class Account:
    def __init__(self, folder: Path, cmd: list, settings: dict, how: dict):
        self.web, self.folder, self.ipc, self.heard, self.how = Internet(), folder, folder / "ipc", [], how
        env = {**environment(folder, self.web.at), "LLMSELFBOT_OURS": "whatsapp", "LLMSELFBOT_WAITS": str(how.get("slow", 0.01))}
        if how.get("real"):     # Node has the real time
            env["LLMSELFBOT_NOW"] = str(int(time.time()))
            people = folder / "cache" / "whatsapp_people"
            people.mkdir(parents=True)
            (folder / "snapchat" / "node_modules").mkdir(parents=True)      # the stand-in needs none of them
            (people / "contacts_1.json").write_text('{"wa_447700900123": {"name": "Theo", "seen": 1}}')
        subprocess.run([sys.executable, "-c", f"import sys; sys.path[:0] = [{str(HERE)!r}, {str(ROOT)!r}]; import cases; cases.make_data()"], env=env, check=True, stdout=subprocess.DEVNULL)
        shutil.rmtree(self.ipc, ignore_errors=True)
        self.ipc.mkdir()
        (folder / "one.png").write_bytes(picture())
        (folder / "voice.ogg").write_bytes(b"OggS made up")
        more = {k: v.replace("{here}", folder.as_posix()) for k, v in {**KEYS, **how.get("env", {})}.items()}
        (folder / "config" / "config.yaml").write_text(yaml.safe_dump(settings, allow_unicode=True, sort_keys=False), encoding="utf-8")
        (folder / "config" / ".env").write_text("".join(f"{k}={v}\n" for k, v in more.items()), encoding="utf-8")
        (self.ipc / "wa_incoming.json").write_text("[]")
        self.err = open(folder.parent / f"{folder.name}.log", "w+b")
        self.p = subprocess.Popen([*cmd, "whatsapp", "1", json.dumps(how.get("luck", [0.5]))], env={**env, **more}, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.err)
        self.lines, self.events, self.answers, self.moved = [], [], [], threading.Condition()
        self.reads = threading.Thread(target=self._read, daemon=True)
        self.reads.start()
        self.until(lambda: (self.ipc / "wa_port").exists() and (self.ipc / "wa_port").read_text().strip(), "its port")
        if how.get("real"):
            return
        self.s = socket.create_connection(("127.0.0.1", int((self.ipc / "wa_port").read_text())))
        threading.Thread(target=self._runner, daemon=True).start()

    def _read(self):
        for line in self.p.stdout:
            line = line.decode("utf-8", "replace").rstrip("\r\n")
            with self.moved:
                (self.events if line.startswith("\x1eCHAT ") else self.lines).append(json.loads(line[6:]) if line.startswith("\x1eCHAT ") else line)
                self.moved.notify_all()

    def _runner(self):
        for line in self.s.makefile("rb"):
            v = json.loads(line)
            n = v.pop("id", None)
            self.heard.append(v)
            if v["kind"] == "panel":
                for f in v.get("images") or []:
                    v["had"] = v.get("had", []) + [len(Path(f).read_bytes())]
                self.say({"kind": "panel_result", "id": n, **runs(v["op"], v)})

    def say(self, v):
        self.s.sendall((v if isinstance(v, str) else json.dumps(v)).encode() + b"\n")

    def until(self, there, what, secs=20):
        end = time.monotonic() + secs
        while not (got := there()):
            if time.monotonic() > end or self.p.poll() is not None and what != "its end":
                left = {f.name: f.read_text(encoding="utf-8")[:600] for f in self.ipc.iterdir()}
                self.p.stdin.close()        # the Rust one says its log at the end
                time.sleep(1)
                self.err.seek(0)
                raise RuntimeError(f"no {what}: {left}\n" + "\n".join(line for line in self.lines[-40:] if "WORK {" not in line and "MODEL {" not in line) + self.err.read().decode(errors="replace")[-3000:])
            time.sleep(0.01)
        return got

    def file(self, name, other=None):
        for _ in range(50):
            try:
                return json.loads((self.ipc / name).read_text(encoding="utf-8"))
            except FileNotFoundError:
                return other
            except (ValueError, OSError):      # being written
                time.sleep(0.01)
        return other

    def write(self, name, v):
        to = self.ipc / f"{name}.mine"
        to.write_text(json.dumps(v), encoding="utf-8")
        for _ in range(50):
            try:
                return to.replace(self.ipc / name)
            except OSError:                     # Windows, while the other one reads it
                time.sleep(0.01)

    def done(self, n):
        self.until(lambda: n in (self.file("wa_processed.json") or []) and not any(m.get("id") == n for m in self.file("wa_incoming.json") or []), f"end of {n}")

    def leave(self, cmd, with_):
        self.n = getattr(self, "n", 0) + 1
        self.write("tg_commands_wa.json", [*(self.file("tg_commands_wa.json") or []), {"id": f"c{self.n}", "cmd": cmd, "payload": with_, "ts": NOW}])
        if self.how.get("told", True):
            try:
                self.p.stdin.write(b"look\n")
                self.p.stdin.flush()
            except OSError:
                pass
        return f"c{self.n}"

    def answer(self, n):
        return self.until(lambda: (self.file("tg_results_wa.json") or {}).get(n) or None, f"answer to {n}")

    def step(self, what, *a):
        if what in ("come", "come?"):
            e = json.loads(json.dumps(a[0]).replace("{here}", self.folder.as_posix()))
            self.write("wa_incoming.json", [*(self.file("wa_incoming.json") or []), e])
            self.say({"kind": "incoming"})
            if what == "come":
                self.done(e["id"])
        elif what == "done":
            self.done(a[0])
        elif what == "ask":
            self.answers.append([a[0], self.answer(self.leave(*a))])
        elif what == "tell":
            self.say(a[0])
        elif what == "raw":
            self.say(a[0])
        elif what == "until":
            self.until(lambda: next((True for e in reversed(self.events) if e["t"] == "state" and e["state"]), None) and self.events[-1].get("state", {}) and self.events[-1]["state"]["state"] == a[0], a[0])
        elif what == "wait":
            self.until(lambda: len(self.file(f"wa_{a[0]}.json") or []) >= a[1], a[0])
        elif what == "sent":
            self.until(lambda: len(self.sent()) >= a[0], f"{a[0]} sent, only {self.sent()}")
        elif what == "gone":
            self.until(lambda: self.p.poll() is not None, "its end")

    def sent(self):
        """What the stand-in for WhatsApp was told."""
        f = self.folder / "sent.jsonl"
        return [json.loads(line) for line in f.read_text(encoding="utf-8").splitlines() if line.strip()] if f.exists() else []

    def end(self):
        """Everything there is to see of it afterwards."""
        time.sleep(0.3)         # what it still writes down about someone
        if self.p.poll() is None:
            self.answer(self.leave("mood_get", {}))
            self.leave("shutdown", {})
        code = self.p.wait(20)
        self.reads.join(5)
        self.web.stop()
        return {"code": code, "answers": self.answers, "events": self.events, "runner": self.heard, "sent": self.sent(), "log": self.log(), **self.kept(),
                **{n: self.file(f"wa_{n}.json") for n in ("incoming", "responses", "outgoing", "processed", "unanswered")}, "notes": self.file("tg_commands_wa.json") or [],
                "asked": sorted((alike(a) for a in self.web.told()), key=lambda a: json.dumps(a, sort_keys=True))}

    def log(self):
        rust = [json.loads(line[5:])["text"] for line in self.lines if line.startswith("\x1eLOG ")]
        all_ = [re.sub(r"^\d\d:\d\d:\d\d ", "", re.sub(r"\x1b\[[0-9;]*m", "", line)) for line in rust or self.lines]
        # From where it starts: Python has a banner.
        return [line.strip("⚙✗ ") for line in all_[next((i for i, line in enumerate(all_) if "Initialising" in line), 0):] if line.strip("─▸ \n")]

    def kept(self):
        c = sqlite3.connect(self.folder / "config" / "bot_data.db")
        try:
            tables = {t for t, in c.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
            rows = lambda t, what, more="": c.execute(f"SELECT {what} FROM {t} {more}").fetchall() if t in tables else []
            return {"chats": rows("chat_log", "uid, mid, mine, ts, body", f"WHERE account = {9000 + 1} ORDER BY uid, ts, mid"), "counted": rows("user_stats_whatsapp", "chat_id, username, message_count", "ORDER BY chat_id"),
                    "log rows": rows("message_log_whatsapp", "chat_id, username, account", "ORDER BY chat_id, username"), "ignored": rows("ignored_users_whatsapp", "id", "ORDER BY id"), "memory": rows("user_memory", "*", "ORDER BY 1, 2, 3"),
                    "pictures": rows("pictures", "*", "ORDER BY 1, 2"), "files": sorted(p.name for p in (self.folder / "config").rglob("*") if p.suffix in (".png", ".jpg", ".webp", ".gif"))}
        finally:
            c.close()


# ── The same? ─────────────────────────────────────────────────────────────────

def tidy(v, folder):
    if isinstance(v, dict):
        return {k: tidy(x, folder) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [tidy(x, folder) for x in v]
    if isinstance(v, float) and NOW - 0.5 <= v < NOW + 7200 or isinstance(v, (int, float)) and min(abs(v - time.time()), abs(v / 1000 - time.time())) < 100:
        return "now"
    if isinstance(v, str):
        if v[:1] in "{[" and v[-1:] in "}]":
            try:
                return tidy(json.loads(v), folder)
            except ValueError:
                pass
        v = re.sub(r"Error code: \d+ - \{.*\}|[A-Z]\w+ · \S+ answered \d+: .*", "NOT ANSWERED", v)
        v = v.replace(str(folder), "HERE").replace(folder.as_posix(), "HERE")
        v = re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|\b[0-9a-f]{32}\b|panel_[0-9a-f]{10}|(err|info)_1[78]\d{8}\.?\d*", "ID", v)
        return re.sub(r"\(\d+s old\)|PID \d+|127\.0\.0\.1:\d+|\bin \d+s\b|_1[78]\d{8}(\.\d+)?", "N", v)
    return v


# What only one of them says, and needn't.
# What a provider's error is called, and that another one is asked, is ai_check.py's to look at.
ONE = ("Remembered for", "AI Error: ", "AI error: ", "Model fallback", "using Groq instead", "Telegram IPC bridge started", "Hourly cleanup", "wake channel listening", " Groq API key(s), ", "\x1e", "Replies: ", "Also: ")


def alike_all(got: dict, folder: Path, how: dict):
    got = tidy(got, folder)
    if how.get("real"):         # what the runner says comes in between
        got["log"].sort()
    # Asked to start again, Python does so itself, and the Rust app's keeper does it for this one.
    if again := next((i for i, line in enumerate(got["log"]) if line.startswith("Restart requested")), 0):
        got["log"], got["code"] = got["log"][:again + 1], 0
    # A computer's own model is asked twice by Python's library, and only the Rust app says on the page why one won't load.
    got["asked"] = [a for i, a in enumerate(got["asked"]) if not (i and a == got["asked"][i - 1] and "mine.example" in a["ask"])]
    got = json.loads(re.sub(r'"reason": "[^"]*will not load: [^"]*"', '"reason": "no reply was generated, see the log"', json.dumps(got)))
    # When it had it remembered is up to the two models.
    got["remembered"] = [line for line in got["log"] if line.startswith("Remembered for")]
    got["log"] = [line.replace("Snap AI Error", "WhatsApp AI Error").replace("Snap voice read error", "WhatsApp voice read error").replace("Snap image read error", "WhatsApp image read error")
                  for line in got["log"] if not any(o in line for o in ONE)]
    return got


def play(name):
    settings, how, steps = STORIES[name]
    whole = json.loads(json.dumps(BASE))
    for k, v in settings.items():
        whole[k] = {**whole.get(k, {}), **v} if isinstance(v, dict) and k in whole else v
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        def one(who, cmd):
            folder = Path(t).resolve() / who
            a = Account(folder, cmd, whole, how)
            try:
                for i, s in enumerate(steps):
                    try:
                        a.step(*s)
                    except RuntimeError as e:
                        raise RuntimeError(f"{who}, step {i + 1} {json.dumps(s, ensure_ascii=False)[:200]}: {e}") from None
                return alike_all(a.end(), folder, how)
            finally:
                a.p.kill()
        with ThreadPoolExecutor(2) as both:
            theirs, ours = both.submit(one, "python", [sys.executable, str(HERE / "bridge_python.py")]), both.submit(one, "rust", [EXE])
            try:
                theirs, ours = theirs.result(), ours.result()
            except (RuntimeError, subprocess.TimeoutExpired, OSError) as e:
                return name, [str(e)], 0, True
    out, seen, failed = [], 0, False
    for part in theirs:
        a, b = theirs[part], ours[part]
        seen += len(a) if isinstance(a, list) else 1
        if show:
            out.append(f"  {part}: {json.dumps(a, ensure_ascii=False)[:3000]}")
        if a != b:
            failed = True
            text = [json.dumps(x, ensure_ascii=False, indent=1, sort_keys=True).splitlines() for x in (a, b)]
            out += [f"  {part}:"] + [f"    {line[:400]}" for line in list(difflib.unified_diff(*text, "Python", "Rust", lineterm="", n=2))[2:60]]
    return name, out, seen, failed


bad = 0
names = [n for n in STORIES if not only or n in only]
with ThreadPoolExecutor(min(4, os.cpu_count() or 2)) as lanes:
    for name, wrong, n, failed in lanes.map(play, names):
        bad += failed
        print(f"{'FAIL' if failed else 'PASS'} {name}" + (f" ({n} things)" if n else ""), *wrong, sep="\n", flush=True)
print(f"{len(names) - bad} of {len(names)} the same")
sys.exit(bool(bad))
