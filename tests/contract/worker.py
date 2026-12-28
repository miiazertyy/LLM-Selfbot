"""A pretend account for tests/test_workers.py, started the way a real one is: `worker.py --role discord --account 1`.
It says what the runners say, does what it is asked, and ends the way play/<account>.txt in the data folder tells it."""
import json
import os
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT))
sys.stdout.reconfigure(encoding="utf-8")
args = dict(zip(sys.argv[1::2], sys.argv[2::2]))
me = args["--role"] + (f"_{args['--account']}" if "--account" in args else "")
data = Path(os.environ["LLMSELFBOT_DATA_DIR"])


def play() -> list:
    try:
        return (data / "play" / f"{me}.txt").read_text(encoding="utf-8").split()
    except OSError:
        return []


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
target = "" if me == "telegram" else {"discord": "", "snapchat": "snap", "tiktok": "tiktok", "telegram": "tg"}[args["--role"]]
n = args.get("--account", "1")
target = me if me == "telegram" else (n if not target else target + ("" if n == "1" else n))
folder = data / ("config" if target[:1].isdigit() else "ipc")
commands, results = folder / f"tg_commands_{target}.json", folder / f"tg_results_{target}.json"
while True:
    time.sleep(0.05)
    try:
        asked = json.loads(commands.read_text(encoding="utf-8"))
        commands.unlink()
    except (OSError, ValueError):
        continue
    for c in asked:
        if c["cmd"] == "send_error_notification":
            with open(data / "play" / "alerts.jsonl", "a", encoding="utf-8") as f:
                f.write(json.dumps([me, c["payload"]]) + "\n")
        elif c["cmd"] == "shutdown":
            if do != ["deaf"]:
                say(f"{me} logs out")
                sys.exit(0)
        else:
            if c["cmd"] in ("memory_changed", "summarize_user"):
                with open(data / "play" / "told.jsonl", "a", encoding="utf-8") as f:
                    f.write(json.dumps([me, c["cmd"], c["payload"]]) + "\n")
            new = results.with_suffix(".new")
            who = {"avatar": f"https://example.com/{c['payload']['user_id']}.png", "username": "made.up", "display_name": "Made Up"} if c["cmd"] == "get_profile" else {}
            if c["cmd"] == "summarize_user":
                if do == ["speechless"]:
                    who = {"ok": False, "reason": "The model returned nothing."}
                else:
                    who = {"summary": f"By {me}, é.", "count": 7, "source": "live", "recent": [{"mine": i % 2 == 0, "text": f"{i} " + "x" * 400} for i in range(6)] + [{"mine": True, "text": ""}]}
            new.write_text(json.dumps({c["id"]: {"ok": True, "did": c["cmd"], "who": me, **who}}), encoding="utf-8")
            os.replace(new, results)
