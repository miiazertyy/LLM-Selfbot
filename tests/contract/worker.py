"""A pretend account for tests/test_workers.py, started the way a real one is: `worker.py --role discord --account 1`.
It says what the runners say, does what it is asked, and ends the way play/<account>.txt in the data folder tells it."""
import json
import os
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT))
from app.utils.atomic import held, write_json_atomic  # noqa: E402

sys.stdout.reconfigure(encoding="utf-8")
args = dict(zip(sys.argv[1::2], sys.argv[2::2]))
me = args["--role"] + (f"_{args['--account']}" if "--account" in args else "")
data = Path(os.environ["LLMSELFBOT_DATA_DIR"])


def play() -> list:
    try:
        return (data / "play" / f"{me}.txt").read_text(encoding="utf-8").split()
    except OSError:
        return []


def reply(to: str, with_what: dict) -> None:
    with held(results):
        try:
            there = json.loads(results.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            there = {}
        write_json_atomic(results, {**there, to: with_what})


def say(text: str) -> None:
    print(text, flush=True)


say(f"\x1b[32m← hello, é 🙂, from {me}\x1b[0m   ")
say("")
print(f"{me} has a complaint", file=sys.stderr, flush=True)
say(f"child {os.environ.get('LLMSELFBOT_CHILD')}, secret {os.environ.get('LLMSELFBOT_FRONT')}, here {Path.cwd() == ROOT}")
say("\x1eMODEL " + json.dumps({"model": "made-up"}))
say("\x1eWORK " + json.dumps({"on": True}))
say("\x1eUSE " + json.dumps({"key": "bot.prefix"}))
say("\x1eTHINK " + json.dumps({"model": "made-up", "text": "one\ntwo"}))
say("\x1eCHAT " + json.dumps({"t": "typing", "uid": "42", "at": 1}))
say("\x1eWORK not json")
do = play()
if do[:1] == ["limited"]:
    say("Error 429: made up, too many tokens per minute")
if do[:1] == ["crash"]:
    print("Traceback (most recent call last):\n  File \"x.py\", line 1\nValueError: made up", file=sys.stderr, flush=True)
    sys.stdout.write("and no end to the last line")
    sys.stdout.flush()
    os._exit(int(do[1]))
target = "" if me == "telegram" else {"discord": "", "snapchat": "snap", "instagram": "insta", "imessage": "imsg", "telegram": "tg", "whatsapp": "wa"}.get(args["--role"], args["--role"])
n = args.get("--account", "1")


def named(v):
    """A file in the data folder, by a name that is the same wherever that folder is."""
    if isinstance(v, (dict, list)):
        return {k: named(x) for k, x in v.items()} if isinstance(v, dict) else [named(x) for x in v]
    return "{DATA}/" + Path(v).relative_to(data).as_posix() if isinstance(v, str) and v.startswith(str(data)) else v


def note(name, what):
    """A line in a file all the accounts write to, one at a time: on Windows two at once write over each other."""
    mine = data / "play" / f"{name}.lock"
    for _ in range(400):
        try:
            os.close(os.open(mine, os.O_CREAT | os.O_EXCL))
            break
        except OSError:
            time.sleep(0.005)
    try:
        with open(data / "play" / name, "a", encoding="utf-8", newline="\n") as f:
            f.write(json.dumps(what, ensure_ascii=False) + "\n")
    finally:
        mine.unlink(missing_ok=True)


target = me if me == "telegram" else (n if not target else target + ("" if n == "1" else n))
folder = data / ("config" if target[:1].isdigit() else "ipc")
commands, results = folder / f"tg_commands_{target}.json", folder / f"tg_results_{target}.json"
# What it says to what it is asked, for contract.py: one after the other, the last again and again, and None is nothing.
try:
    # Where one says a file is, it is in this data folder.
    says = json.loads((data / "play" / "says.json").read_text(encoding="utf-8").replace("{DATA}", json.dumps(str(data))[1:-1])).get(me)
except OSError:
    says = None
while data.is_dir():
    time.sleep(0.05 if says is None else 0.01)
    if not commands.exists():
        continue
    try:
        with held(commands):
            asked = json.loads(commands.read_text(encoding="utf-8"))
            commands.unlink()
    except (OSError, ValueError):
        continue
    for c in asked:
        if c["cmd"] == "send_error_notification":
            note("alerts.jsonl", [me, c["payload"]])
        elif c["cmd"] == "shutdown":
            if do != ["deaf"]:
                say(f"{me} logs out")
                sys.exit(0)
        elif says is not None:
            note("asked.jsonl", [me, c["cmd"], named(c["payload"])])
            left = says.get(c["cmd"]) or [None]
            answer = left.pop(0) if len(left) > 1 else left[0]
            # What happens in its chats meanwhile. They come another way than the answer does: given time to be there first.
            for e in (happens := (answer or {}).pop("happens", ())):
                say("\x1eCHAT " + json.dumps(e))
            time.sleep(0.3 if happens else 0)
            if answer is not None:
                reply(c["id"], answer)
        else:
            if c["cmd"] in ("memory_changed", "summarize_user"):
                note("told.jsonl", [me, c["cmd"], c["payload"]])
            who = {"avatar": f"https://example.com/{c['payload']['user_id']}.png", "username": "made.up", "display_name": "Made Up"} if c["cmd"] == "get_profile" else {}
            if c["cmd"] == "summarize_user":
                if do == ["speechless"]:
                    who = {"ok": False, "reason": "The model returned nothing."}
                else:
                    who = {"summary": f"By {me}, é.", "count": 7, "source": "live", "recent": [{"mine": i % 2 == 0, "text": f"{i} " + "x" * 400} for i in range(6)] + [{"mine": True, "text": ""}]}
            reply(c["id"], {"ok": True, "did": c["cmd"], "who": me, **who})
