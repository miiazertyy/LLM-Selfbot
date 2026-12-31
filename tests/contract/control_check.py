"""The control bot, both of them: app/telegram_bot/telegram_controller.py and rust/src/control/ are sent the same messages by the
same person, on a Telegram that is made up (bot_there.py), with pretend accounts behind them. What each says, what it asks of the
accounts and what it leaves on the disk have to be the same.

    python tests/contract/control_check.py <examples/control> [story ...] [--show]
"""
import difflib
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path[:0] = [str(HERE), str(ROOT)]
import yaml  # noqa: E402
from app.utils.atomic import held, write_json_atomic  # noqa: E402
from bot_there import OWNER, TOKEN, Bot  # noqa: E402
from contract import environment  # noqa: E402

show = "--show" in sys.argv
EXE, *only = [a for a in sys.argv[1:] if a != "--show"]
SET = {"TELEGRAM_BOT_TOKEN": TOKEN, "TELEGRAM_OWNER_ID": str(OWNER)}
ONE = {**SET, "DISCORD_TOKEN": "made-up-one"}
ALL = {**SET, "DISCORD_TOKEN_1": "made-up-one", "DISCORD_TOKEN_2": "made-up-two", "SNAP_USERNAME_1": "a", "SNAP_USERNAME_2": "b", "TIKTOK_USERNAME_1": "a", "INSTAGRAM_USERNAME_1": "a",
       "X_USERNAME_1": "a", "X_USERNAME_2": "b", "REDDIT_USERNAME_1": "a", "WHATSAPP_NUMBER_1": "33612345678", "MINECRAFT_USERNAME_1": "a", "IMESSAGE_SERVER_1": "http://192.168.1.9:1234", "TELEGRAM_SESSION_1": "a"}
ON = {name: {"enabled": True} for name in ("snapchat", "tiktok", "instagram", "x", "reddit", "whatsapp", "minecraft", "imessage", "telegram")}


def picture(colour=(9, 99, 200), kind="JPEG"):
    from PIL import Image
    out = io.BytesIO()
    Image.new("RGB", (60, 40), colour).save(out, kind)
    return out.getvalue()


# ── What the accounts say ────────────────────────────────────────────────────────────────────
ROWS = [{"username": f"zoe_{i}.x", "message_count": 40 - i, "first_seen_fmt": f"2026-0{i % 9 + 1}-01"} for i in range(23)]
FINE = {
    "get_status": {"paused": True, "mood": "chill", "active_channels": 3, "ignored_users": 1}, "pause": {"paused": True}, "wipe": {"ok": True},
    "ignore_toggle": {"ignored": True}, "persona_get": {"persona": "calm"}, "analyse_user": {"ok": True, "profile": "Kind.\n" * 900},
    "reply_check": {"users": [{"name": "Sam", "id": 5, "count": 1, "snippet": "hey"}, {"name": "my_name", "id": "u_7", "count": 3, "snippet": "a *star* [x"}]},
    "reply_all": {"total": 2, "results": [{"name": "Sam", "id": 5, "success": True}, {"name": "my_name", "id": 6, "success": False, "reason": "no_dms open"}]},
    "reply_user": {"success": True}, "toggle_dm": {"allow_dm": True}, "toggle_gc": {"allow_gc": False}, "toggle_server": {"allow_server": True}, "toggle_active": {"active": False},
    "voice_join": {"ok": True, "channel": "Lounge", "guild": "The Place"}, "voice_leave": {"ok": True, "channel": "Lounge", "guild": "The Place"},
    "voice_autojoin": lambda w: {"ok": True, "disabled": True} if w["args"] == "off" else {"ok": True, "channel": "Lounge", "guild": "The Place"},
    "call_start": lambda w: {"ok": True, "channel": "DM", "guild": "Sam", **({"hearing": False, "reason": "no way to hear"} if w["args"] == "deaf" else {})}, "call_hangup": {"ok": True},
    "set_status": {"ok": True}, "set_bio": {"ok": True}, "set_pfp": {"ok": True}, "set_banner": {"ok": True}, "add_friend": {"ok": True}, "reload": {"ok": True},
    "image_delete": {"ok": True}, "image_delete_multi": {"ok": True, "deleted": ["1", "2"], "failed": ["9"]}, "image_setdesc": lambda w: {"ok": True, "description": w["description"]},
    "image_delete_all": {"count": 4}, "image_analyse": {"ok": True, "description": "A blue *square*, with nothing_else on it at all, and more words than there is room for here."},
    "mood_get": {"mood": "chill"}, "get_leaderboard": lambda w: {"rows": ROWS, "filter_label": w["filter"] or "all time"},
    "tiktok_visit": {"ok": True}, "tiktok_leave": {"ok": True}, "tiktok_foryou": {"ok": True}, "insta_reels": {"ok": True}, "insta_story": {"ok": True}, "insta_note": {"ok": True},
    "mc_state": {"ok": True, "in_game": True, "state": {"action": {"current": "digging"}, "gameplay": {"health": 18, "hunger": 20, "timeLabel": "Night", "weather": "Rain", "biome": "dark_forest",
                 "position": {"x": 10.5, "y": 64.2, "z": -3.5}}, "nearby": {"humanPlayers": ["Sam", "Lou"]}}},
    "send_message": {"ok": True}, "mc_tell": {"ok": True}, "mc_leave": {"ok": True}, "mc_join": {"ok": True}, "mc_join_server": {"ok": True},
}
NO = {k: {"ok": False, "reason": "it said_no"} for k in FINE}
ROUND = ["/status", "/pause", "/wipe", "/mood", "/ignore 42", "/pauseuser 42", "/unpauseuser 42", "/persona 42 show", "/persona 42 off", "/persona 42 be kind_and calm", "/analyse 42", "/reply check", "/reply all",
         "/reply 42", "/response 42", "/toggledm", "/togglegc", "/toggleserver", "/toggleactive 77", "/join 123", "/leave", "/leave 55", "/autojoin 123", "/autojoin off", "/call", "/call deaf", "/hangup",
         "/setstatus 🎮 playing a game", "/setstatus hello there", "/setstatus", "/bio I am here", "/bio", "/pfp https://pic.example/a.png", "/banner https://pic.example/b.png", "/addfriend 99", "/reload",
         "/restart", "/shutdown", "/imagedelete 3", "/imagedelete 1 2,9", "/imagedesc 3 me at the beach", "/imagedeleteall", "/leaderboard 7d"]
WRONG = ["/ignore", "/pauseuser", "/unpauseuser zoe", "/persona", "/persona 42", "/persona zoe x", "/analyse", "/analyse zoe", "/reply", "/reply zoe", "/toggleactive", "/toggleactive zoe", "/join", "/leave zoe",
         "/autojoin", "/pfp", "/banner", "/addfriend", "/addfriend zoe", "/imagedelete", "/imagedelete zoe", "/imagedesc", "/imagedesc 3", "/imagedesc zoe x", "/imagedownload", "/imageupload",
         "/leaderboard soon", "/config bot", "/mood nosuch", "/visit a", "/reels", "/story x", "/note x", "/mc", "/foryou"]


def says(*all_):
    return lambda p: [p.step(t) for t in all_]


def basics(p):
    for t in ("/start", "/help", "/ping", "/ping@made_up_bot", "/PING", "/ping@another_bot", "hello there", "/nosuch", "/account", "/account 2", "/account 0", "/account snap", "/account tiktok", "/account x2",
              "/account abc", "/account discord", "/help snap", "/help discord", "/help nosuch"):
        p.step(t)
    for t in ("/start", "/pause", "/config", "/imageupload"):
        p.step(t, who=777)
    p.does("a picture of a stranger's", lambda: p.bot.picture(picture(), who=777))
    p.does("a stranger's button", lambda: p.bot.presses("imgdel:0", 90, who=777))
    p.does("a stranger's file", lambda: p.bot.document(b"evil: true", "config.yaml", who=777))


def switching(p):
    for t in ("", "2", "snap", "snap2", "snap3", "tiktok", "tt", "tiktok2", "insta", "ig", "x", "x2", "twitter", "reddit", "wa", "mc", "imsg", "tg", "tg0", "discord"):
        p.step(f"/account {t}".strip())
        p.step("/pause")
    for t in ("snap", "snap2", "tiktok", "insta", "mc", "x", "reddit", "discord"):
        p.step(f"/start {t}")
        p.step("/account")


def everywhere(p):
    for t in ("tiktok", "imsg", "wa"):
        p.step(f"/account {t}")
        for c in ("/toggledm", "/togglegc", "/toggleserver", "/toggleactive 7", "/join 1", "/leave", "/autojoin 1", "/call", "/hangup", "/setstatus x", "/bio x", "/pfp x", "/banner x", "/addfriend 1",
                  "/ignore tt_sam-b", "/persona tt_sam show", "/analyse tt_sam", "/reply tt_sam", "/status"):
            p.step(c)


def theirs(p):
    p.step("/account tiktok")
    for c in ("/visit", "/visit @Sam.B", "/visit leave", "/visit x!", "/foryou", "/reels"):
        p.step(c)
    p.step("/account insta")
    for c in ("/reels", "/story", "/story @Sam.B", "/story ig_sam hello you", "/note " + "word " * 20, "/note", "/visit sam"):
        p.step(c)
    p.step("/account mc")
    for c in ("/mc", "/mc status", "/mc say", "/mc say hello all", "/mc do", "/mc do build a house", "/mc leave", "/mc join", "/mc go", "/mc go play.example.net", "/mc home", "/mc nosuch"):
        p.step(c)


def settings(p):
    for t in ("/config", "/config typo_chance 0.2", "/config allow_dm TRUE", "/config mood.enabled false", "/config tts.tones calm, loud,,", "/config trigger zoé, z", "/config nosuch.key 5", "/config prefix",
              "/config telegram_quiet true", "/config", "/getconfig", "/setconfig", "/prompt", "/prompt be kind_and *calm*", "/prompt", "/prompt clear", "/prompt", "/getinstructions", "/mood", "/mood flirty", "/mood CHILL"):
        p.step(t)
    p.does("a text", lambda: p.bot.document("Someone new é.\nWith two lines.".encode(), "New Text.txt", "text/plain"))
    p.step("/prompt")
    p.does("a long text", lambda: p.bot.document(("0123456789" * 900).encode(), "long.txt", "text/plain"))
    p.step("/prompt")
    p.does("no text", lambda: p.bot.document(b"\xff\xfe\x00", "bad.txt", "text/plain"))
    p.does("no yaml", lambda: p.bot.document(b"bot: [1, 2", "config.yaml"))
    p.does("not utf-8", lambda: p.bot.document(b"bot: \xff\xfe", "config.yaml"))
    p.does("no settings", lambda: p.bot.document(b"- just\n- a list", "config.yaml"))
    p.does("new settings", lambda: p.bot.document(b"bot:\n  trigger: new\n  allow_dm: true\n  groq_models: [a, b]\nnotifications: {}\n", "config.yaml"))
    p.step("/config")
    p.does("another file", lambda: p.bot.document(b"PK", "a.zip", "application/zip"))
    p.step("/update")
    p.step("/update main")


def pictures(p):
    p.step("/imagels")
    p.does("a picture", lambda: p.bot.picture(picture()))
    p.does("a picture as a file", lambda: p.bot.document(picture((200, 9, 9), "PNG"), "Mine.PNG", "image/png"))
    p.does("a picture with no name to go by", lambda: p.bot.document(picture((9, 200, 9), "PNG"), "mine", "image/png"))

    def album():
        for i in range(3):
            p.bot.picture(picture((i * 50, 0, 0)), media_group_id="7", **({"caption": "look"} if not i else {}))
    p.does("three at once", album, until="3 images uploaded")
    p.step("/imagels")
    under = p.buttons()["number"]
    for data in ("imgls:1", "imgls:5", "imgls:99", "imgdel:1", "imgdel:77"):
        p.does(data, lambda data=data: p.bot.presses(data, under))
    for t in ("/imagels", "/imagedownload 1", "/imagedownload 77", "/imagedl IMG_", "/imagedl .png", "/imagelist"):
        p.step(t)
    photo = {"photo": [{**p.bot.file(data, "photo.jpg"), "width": w, "height": w} for data, w in ((b"small", 90), (picture((1, 2, 3)), 900))]}
    for t in ("/imageupload", "/pfp", "/banner", "/imageupload nothing"):
        p.does(f"{t} to a picture", lambda t=t: p.bot.says(t, reply_to_message={"message_id": 5, "date": 1, "chat": {"id": OWNER, "type": "private"}, **photo}))
    p.does("a new face", lambda: p.bot.picture(picture((7, 7, 7)), caption="/pfp"))
    p.does("a new banner", lambda: p.bot.document(picture((8, 7, 7)), "b.jpg", "image/jpeg", caption="/banner"))
    p.does("no banner", lambda: p.bot.picture(picture((9, 7, 7)), caption="/bannered"))
    p.bot.files.clear()
    p.does("one that is gone", lambda: p.bot.update(message={"message_id": 999, "date": 1, "chat": {"id": OWNER, "type": "private"}, "from": {"id": OWNER, "is_bot": False, "first_name": "Zoe"}, "photo": [
        {"file_id": "nosuch", "file_unique_id": "u", "width": 1, "height": 1}]}))


def board(p):
    p.step("/leaderboard")
    under = p.buttons()["number"]
    for _ in range(4):
        p.does("the last button", lambda: p.bot.presses(p.buttons()["buttons"][-1][1], under))
    p.step("/account snap")
    p.step("/leaderboard 1W")


def alerts(p):
    for target, kind, title in ((1, "crash", "Discord #1 stopped"), (1, None, "An error (429)!"), ("snap", "info", "It went to a_server"), ("tg", "crash", "Telegram #1 stopped")):
        def there(what={"title": title, "detail": "It crashed 3.5 times\nin a row_", **({"kind": kind} if kind else {})}, target=target):
            p.leaves(target, what)
            p.until(lambda: not p.waiting(), "taking of the alert")
        p.does(title, there)


def trouble(p):
    p.bot.instead += [("sendMessage", 429, "Too Many Requests: retry after 1", {"parameters": {"retry_after": 1}})]
    p.step("/mood")


STORIES = {
    "nothing-set": {"env": {"DISCORD_TOKEN": "x"}, "ends": True},
    "no-owner": {"env": {"TELEGRAM_BOT_TOKEN": TOKEN, "TELEGRAM_OWNER_ID": "your_telegram_user_id_here"}, "ends": True},
    "basics": {"do": basics},
    "switching": {"env": ALL, "set": ON, "do": switching},
    "everything": {"do": says(*ROUND)},
    "everything-with-two": {"env": {**ONE, "DISCORD_TOKEN_1": "made-up-one", "DISCORD_TOKEN_2": "made-up-two"}, "do": says("/account 2", *ROUND)},
    "it-says-no": {"answers": NO, "do": says(*ROUND)},
    "nobody-there": {"answers": {}, "do": says(*[t for t in ROUND if t not in ("/response 42", "/leave 55", "/autojoin off", "/call deaf", "/setstatus hello there", "/setstatus", "/bio")])},
    "nobody-there-of-two": {"env": {**ONE, "DISCORD_TOKEN_1": "a", "DISCORD_TOKEN_2": "b"}, "answers": {}, "do": says("/leaderboard", "/status", "/mood")},
    "said-wrong": {"do": says(*WRONG)},
    "other-platforms": {"env": ALL, "set": ON, "do": everywhere},
    "their-own": {"env": ALL, "set": ON, "do": theirs},
    "their-own-no": {"env": ALL, "set": ON, "answers": {**NO, "mc_state": {"ok": True, "in_game": False, "reason": "kicked"}}, "do": theirs},
    "settings": {"do": settings},
    "settings-file": {"do": says("/config typo_chance 0.2", "/config allow_dm TRUE", "/config mood.enabled false", "/config tts.tones calm, loud,,", "/config trigger zoé, z", "/config telegram_quiet true", "/getconfig")},
    "settings-of-a-persona": {"files": {"config/personas.json": '{"accounts": {"discord_1": "zoe"}}'}, "do": settings},
    "pictures": {"do": pictures},
    "pictures-of-a-persona": {"files": {"config/personas.json": '{"accounts": {"discord_1": "zoe"}}'}, "do": says("/imagels", "/imagedl wide", "/imagedl 1", "/imagedl not")},
    "pictures-no": {"answers": {k: v for k, v in NO.items() if k == "image_analyse"}, "do": lambda p: p.does("a picture", lambda: p.bot.picture(picture()))},
    "leaderboard": {"env": ALL, "set": ON, "do": board},
    "leaderboard-empty": {"answers": {"get_leaderboard": {"rows": [], "filter_label": "last 7d"}}, "do": says("/leaderboard 7d")},
    "snapchat-first": {"env": ALL, "set": {**ON, "discord": {"enabled": False}}, "do": says("/account", "/help", "/pause")},
    "alerts": {"env": ALL, "set": ON, "do": alerts},
    "alerts-of-everything": {"env": ALL, "set": {**ON, "notifications": {"telegram_error_notifications": True, "telegram_quiet": True}}, "do": alerts},
    "alerts-off": {"env": ALL, "set": {**ON, "notifications": {"telegram_error_notifications": False, "telegram_crash_alerts": False}}, "do": lambda p: (p.leaves(1, {"title": "x", "kind": "crash"}), p.step("/ping"))},
    "clearing": {"do": says("/ping", "/clear", "/clear")},
    "told-to-wait": {"do": trouble},
    "no-picture-to-telegram": {"do": lambda p: (p.does("a picture", lambda: p.bot.picture(picture())), p.bot.instead.append(("sendPhoto", 400, "Bad Request: IMAGE_PROCESS_FAILED", {})), p.step("/imagels"))},
}


class Play:
    """One of the two bots, from its start to its end."""

    def __init__(self, folder: Path, cmd: list, how: dict):
        self.folder, self.how, self.rust, self.bot, self.steps, self.asked, self.busy = folder, how, cmd[0] == EXE, Bot(), [], [], False
        shutil.copytree(MADE, folder)
        path = folder / "config" / "config.yaml"
        cfg = yaml.safe_load(path.read_text(encoding="utf-8"))
        for name, v in {"notifications": {"telegram_error_notifications": False, "telegram_crash_alerts": True}, **how.get("set", {})}.items():
            cfg[name] = {**(cfg.get(name) or {}), **v}
        path.write_text(yaml.safe_dump(cfg, allow_unicode=True, sort_keys=False), encoding="utf-8")
        (folder / "config" / ".env").write_text("".join(f"{k}={v}\n" for k, v in how.get("env", ONE).items()), encoding="utf-8")
        for name, text in how.get("files", {}).items():
            (folder / name).write_text(text, encoding="utf-8")
        (folder / "tmp").mkdir()
        tmp = {k: str(folder / "tmp") for k in ("TMPDIR", "TEMP", "TMP")}
        env = {**environment(folder, self.bot.url[7:]), **tmp, "LLMSELFBOT_PATIENCE": "1", "LLMSELFBOT_OURS": "control"}
        self.err = open(folder.parent / f"{folder.name}.log", "w+b")
        self.p = subprocess.Popen(cmd, env=env, cwd=ROOT, stdin=subprocess.PIPE, stdout=self.err, stderr=subprocess.STDOUT)
        self.over = threading.Event()
        self.accounts = threading.Thread(target=self._accounts, daemon=True)
        self.accounts.start()

    # ── The accounts it is for ───────────────────────────────────────────────────────────────
    def files(self):
        return [*self.folder.glob("config/tg_commands_*.json"), *self.folder.glob("ipc/tg_commands_*.json")]

    @staticmethod
    def read(path, other):
        try:
            return json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return other

    def _accounts(self):
        answers = self.how.get("answers", FINE)
        while not self.over.is_set():
            for path in self.files():
                target = path.stem.removeprefix("tg_commands_")
                if not any(c["cmd"] != "send_error_notification" for c in self.read(path, [])):
                    continue
                with held(path):
                    all_ = self.read(path, [])
                    mine = [c for c in all_ if c["cmd"] != "send_error_notification"]
                    self.busy = True
                    write_json_atomic(path, [c for c in all_ if c not in mine])
                for c in mine:
                    with_ = c.get("payload") or {}
                    got = answers.get(c["cmd"])
                    got = got(with_) if callable(got) else got
                    if len(str(with_.get("b64") or "")) > 100:
                        with_ = {**with_, "b64": hashlib.sha256(with_["b64"].encode()).hexdigest()[:10]}
                    self.asked.append([target, c["cmd"], with_])
                    if got is not None:
                        to = path.with_name(f"tg_results_{target}.json")
                        with held(to):
                            write_json_atomic(to, {**self.read(to, {}), c["id"]: got})
                self.busy = False
            time.sleep(0.01)

    def leaves(self, target, what):
        path = self.folder / ("config" if target == 1 else "ipc") / f"tg_commands_{target}.json"
        with held(path):
            write_json_atomic(path, [*self.read(path, []), {"id": f"a{time.monotonic_ns()}", "cmd": "send_error_notification", "payload": what}])

    def buttons(self):
        """The last there are."""
        return [s for s in self.bot.said if s.get("buttons")][-1]

    def waiting(self):
        return any(self.read(f, []) for f in self.files())

    # ── What it is told ──────────────────────────────────────────────────────────────────────
    def until(self, there, what, secs=25):
        end = time.monotonic() + secs
        while not (got := there()):
            if time.monotonic() > end or self.p.poll() is not None:
                self.err.seek(0)
                raise RuntimeError(f"no {what}, it said {json.dumps(self.bot.said[-3:], ensure_ascii=False)[:900]}, turned away {self.bot.turned_away[-3:]}\n{self.err.read().decode('utf-8', 'replace')[-2500:]}")
            time.sleep(0.004)
        return got

    def step(self, text, who=OWNER):
        self.does(f"{text}" + (f" (from {who})" if who != OWNER else ""), lambda: self.bot.says(text, who))

    def does(self, name, do, until=None):
        """And a /ping behind it: that one is answered once everything before it is over."""
        bot = self.bot
        said, asked = len(bot.said), len(self.asked)
        do()
        if until:
            self.until(lambda: any(until in s.get("text", "") for s in bot.said[said:]), until)
        there = len(bot.said) if until else said
        bot.says("/ping")
        def pings():
            return [i for i, s in enumerate(bot.said) if i >= there and s.get("text", "").startswith("🟢 Controller is running.")]
        last = self.until(lambda: (ps := pings()) and len(ps) == 1 + (name.lower() in ("/ping", "/ping@made_up_bot")) and ps, f"answer to the ping after {name}")[-1]
        self.until(lambda: not any(c["cmd"] != "send_error_notification" for f in self.files() for c in self.read(f, [])) and not self.busy, "account that listens")
        first = max(i for i, s in enumerate(bot.said[:last]) if "measuring latency" in s.get("text", ""))
        self.steps.append([name, [self.tidy(s) for i, s in enumerate(bot.said[said:], said) if i not in (first, last)], self.asked[asked:]])

    def play(self) -> dict:
        try:
            if self.how.get("ends"):
                return {"ends": self.p.wait(25), "asked": self.bot.polls}
            self.until(lambda: self.bot.polls, "question for messages")
            self.how["do"](self)
            self.p.stdin.close()
            if self.rust:
                self.p.wait(10)
            return {"menu": self.bot.menu, "steps": self.steps, "left": self.left()}
        finally:
            self.over.set()
            if self.p.poll() is None:
                self.p.kill()
                self.p.wait(10)
            self.accounts.join(5)
            if os.environ.get("KEEP"):
                shutil.copytree(self.folder, Path(os.environ["KEEP"]) / f"{self.folder.parent.name}-{self.folder.name}", dirs_exist_ok=True)
            self.bot.stop()
            self.err.close()

    def left(self) -> dict:
        cfg, out = self.folder / "config", {}
        for path in sorted(p for p in cfg.rglob("*") if p.is_file()):
            name = path.relative_to(cfg).as_posix()
            if name.endswith((".yaml", ".yml")):
                out[name] = yaml.safe_load(path.read_text(encoding="utf-8"))
            elif "/pictures/" in f"/{name}" or name.endswith((".txt", ".flag", ".env")):
                out[name] = hashlib.sha256(path.read_bytes()).hexdigest()[:12] if "/pictures/" in f"/{name}" else path.read_text(encoding="utf-8")
        return out


    def tidy(self, s: dict) -> dict:
        """Without what its number happens to be: one that is changed later is said by what it was."""
        n, s = s.get("number"), {k: v for k, v in s.items() if v not in ([], "") and k not in ("number", "message")}
        if s["does"].startswith("edit"):
            first = next((x for x in self.bot.said if x.get("number") == n), {})
            s["of"] = first.get("text", first.get("caption", ""))[:60]
        return blanked(s)


def blanked(s: dict) -> dict:
    if "text" in s:
        s["text"] = re.sub(r"(Latency: )\d+", r"\1N", s["text"])
        # Each library has words of its own for what is wrong with a file.
        s["text"] = re.sub(r"(Invalid YAML: ).+", r"\1what is wrong with it", s["text"], flags=re.S)
    if "Latency" in s.get("text", ""):
        s["marks"] = "how long it took"
    return s


def one(who: str, cmd: list, name: str) -> dict:
    return Play(OUT / name / who, cmd, STORIES[name]).play()


def play(name: str):
    (OUT / name).mkdir()
    with ThreadPoolExecutor(2) as both:
        a, b = both.submit(one, "python", [sys.executable, str(HERE / "control_python.py")], name), both.submit(one, "rust", [EXE], name)
        wrong = []
        got = []
        for who, x in (("Python", a), ("Rust", b)):
            try:
                got.append(x.result())
            except (RuntimeError, subprocess.TimeoutExpired, OSError) as e:
                wrong.append(f"  {who}: {e}")
        if wrong:
            return name, wrong, 0
    a, b = got
    out, seen = [], 0
    for part in a:
        if part == "steps":
            for x, y in zip(a[part], b[part]):
                seen += 1
                if show:
                    out.append(f"  {json.dumps(x, ensure_ascii=False)[:1500]}")
                if x != y:
                    out += [f"  {x[0]}:"] + differs(x[1:], y[1:])
        elif a[part] != b[part]:
            out += [f"  {part}:"] + differs(a[part], b[part])
    return name, out, seen or 1


def differs(a, b) -> list:
    text = [json.dumps(x, ensure_ascii=False, indent=1).splitlines() for x in (a, b)]
    return [f"    {line[:600]}" for line in list(difflib.unified_diff(*text, "Python", "Rust", lineterm="", n=1))[2:40]]


with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as out:
    OUT = Path(out)
    MADE = OUT / "made"
    subprocess.run([sys.executable, "-c", f"import sys; sys.path[:0] = [{str(HERE)!r}, {str(ROOT)!r}]; import cases; cases.make_data()"], env=environment(MADE), check=True, stdout=subprocess.DEVNULL)
    shutil.rmtree(MADE / "ipc", ignore_errors=True)
    (MADE / "ipc").mkdir()
    bad, names = 0, [n for n in STORIES if not only or n in only]
    with ThreadPoolExecutor(min(4, os.cpu_count() or 2)) as lanes:
        for name, wrong, n in lanes.map(play, names):
            failed = bool(wrong) and not show
            bad += failed
            print(f"{'FAIL' if failed else 'PASS'} {name} ({n} things)", *wrong, sep="\n", flush=True)
    print(f"{len(names) - bad} of {len(names)} the same")
sys.exit(bool(bad))
