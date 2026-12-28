"""This computer's own voice in the Rust half, with the real models: what it says, it hears back.

    python tests/contract/voice_check.py rust/target/release/examples/ai FOLDER

FOLDER is the app's voice/models, with the archives app/voice/onboard.py names unpacked in it."""
import base64
import json
import os
import re
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent.parent)]
from internet import wav  # noqa: E402

PASS, FAIL = [], []


def check(name, ok, extra=""):
    (PASS if ok else FAIL).append(name)
    print(("  PASS  " if ok else "  FAIL  ") + name + (f"  [{extra}]" if extra else ""), flush=True)


def main(exe, models):
    data = Path(tempfile.mkdtemp(prefix="voice-check-"))
    (data / "config").mkdir()
    (data / "voice").mkdir()
    # A folder of links: one of them is broken on purpose further down.
    here = data / "voice" / "models"
    for folder in (p for p in Path(models).resolve().iterdir() if p.is_dir()):
        (here / folder.name).mkdir(parents=True)
        for f in folder.iterdir():
            if f.is_file():
                (here / folder.name / f.name).hardlink_to(f) if os.stat(f).st_dev == os.stat(here).st_dev else (here / folder.name / f.name).write_bytes(f.read_bytes())
        (here / folder.name / ".ready").write_text("1")
    env = {**os.environ, "LLMSELFBOT_DATA_DIR": str(data), "LLMSELFBOT_WEB_AT": "http://127.0.0.1:1", "LLMSELFBOT_VOICE_IDLE": "3"}
    p = subprocess.Popen([exe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env, cwd=HERE.parent.parent)

    def ask(what, a):
        t = time.monotonic()
        p.stdin.write(json.dumps([what, a]) + "\n")
        p.stdin.flush()
        got = json.loads(p.stdout.readline()) or {}
        return got.get("ok"), got.get("no", ""), time.monotonic() - t

    def running():
        return ask("helpers", {})[0]

    def plan(ears="whisper-tiny", **voice):
        ask("new", {"env": {}, "config": {"bot": {"tts": {"enabled": True}, "models": {
            "replies": [{"provider": "local", "model": "x"}], "tts": [{"provider": "local", "model": "builtin:supertonic-3", **voice}], "stt": [{"provider": "local", "model": f"builtin:{ears}"}]}}}})

    def heard(sound, rate):
        got, no, took = ask("hear", {"sound": base64.b64encode(wav(sound, rate)).decode(), "name": "call.wav"})
        return re.sub(r"[^\w' ]", "", (got or no).lower()), took

    plan()
    try:
        for lang, text in (("English", "Hello there, it's really good to hear you today."), ("French", "Bonjour, je suis très content de te parler aujourd'hui.")):
            got, no, first = ask("line", {"calls": {}, "text": text})
            check(f"it says a line in {lang}", bool(got) and got[0] == 44100 and not got[2], no)
            if not got:
                continue
            _, _, again = ask("line", {"calls": {}, "text": text})
            pcm = base64.b64decode(got[1])
            check("as long as it takes a person", 1.5 < len(pcm) / 2 / got[0] < 7, f"{len(pcm) / 2 / got[0]:.1f} s of sound, {first:.2f} s the first time, {again:.2f} s after")
            back, first = heard(pcm, got[0])
            _, again = heard(pcm, got[0])
            # The smallest Whisper gets a word wrong now and then, and no line sounds quite the same twice.
            said = re.sub(r"[^\w' ]", "", text.lower()).split()
            check("and hears it back", sum(w in back.split() for w in said) >= len(said) * 0.7, f"{back!r}, {first:.2f} s the first time, {again:.2f} s after")
        a, b = (base64.b64decode(ask("line", {"calls": {"speak": "local:builtin:supertonic-3", "voice": v}, "text": "Hey, it's me."})[0][1]) for v in ("F1", "M3"))
        check("each of its voices is another", a != b)
        got, _, _ = ask("note", {"text": "One. " * 90 + "The end."})
        check("a long voice message is one recording", bool(got) and len(got) == 1 and len(base64.b64decode(got[0][1])) > 44100 * 2 * 20)
        got, _, _ = ask("hear", {"sound": base64.b64encode(wav(b"\0\0" * 16000, 16000)).decode(), "name": "call.wav"})
        check("silence is nothing said", got == "", repr(got))
        helpers = running()
        check("one program hears and one speaks", len(helpers) == 2, str(helpers))
        for pid in helpers:
            os.kill(pid, signal.SIGKILL if hasattr(signal, "SIGKILL") else signal.SIGTERM)
        got, no, _ = ask("line", {"calls": {}, "text": "Still there."})
        check("one that was ended from outside is started again", bool(got), no)
        folder = next(here.glob("*supertonic*"))
        (folder / "vocoder.int8.onnx").rename(folder / "gone")
        for pid in running():
            os.kill(pid, signal.SIGTERM)
        _, no, _ = ask("line", {"calls": {}, "text": "Hey."})
        check("one with a file missing says so", "look damaged" in no, no)
        (folder / "gone").rename(folder / "vocoder.int8.onnx")
        got, no, _ = ask("line", {"calls": {"speak": "local:builtin:supertonic-3"}, "text": "Hey."})
        check("and speaks again once it is whole", bool(got), no)
        t = time.monotonic()
        while running() and time.monotonic() - t < 20:
            time.sleep(0.2)
        check("both are gone when nobody has needed them for a while", not running(), f"{time.monotonic() - t:.1f} s")
        (folder / ".ready").unlink()
        ask("new", {"env": {}, "config": {}})
        plan()
        _, no, _ = ask("line", {"calls": {}, "text": "Hey."})
        check("one that was taken away says where to get it", "Settings > Calls" in no, no)
    finally:
        p.stdin.close()
        p.wait(20)
    print(f"\n{len(PASS)} passed, {len(FAIL)} failed")
    return 1 if FAIL else 0


if __name__ == "__main__":
    sys.exit(main(os.path.abspath(sys.argv[1]), sys.argv[2]))
