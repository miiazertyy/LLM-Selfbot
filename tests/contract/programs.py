"""The made-up programs of contract.py's made-up computer: `llama`, `ollama`, `node`, `ffmpeg`, `ffprobe`, `pgrep` and `xdg-open` (a Mac's `open`), each this file by another
name (contract.py puts them in a folder that is the whole PATH). A server says it is up by a question that stays open, and is
down once it ends; the rest say what they were asked to do."""
import json
import os
import re
import socket
import sys
import time
import urllib.request
from pathlib import Path

ME = Path(sys.argv[0])
WEB = os.environ["LLMSELFBOT_WEB_AT"].removeprefix("http://")


def tell(what: str, value: dict) -> socket.socket:
    s = socket.create_connection(WEB.rsplit(":", 1))
    raw = json.dumps(value).encode()
    s.sendall(f"POST /_{what}/ HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {len(raw)}\r\n\r\n".encode() + raw)
    return s


def named(args: list) -> list:
    """The same with files that only are there for a moment called by their kind: each has a name of its own."""
    return [re.sub(r"^.*(?:llmselfbot-video-|llmselfbot-share-[^\\/]+[\\/]|[\\/]convert[\\/])\.?[0-9a-z_]+(?:\.part)?(?=\.)", "<file>", a) for a in args]


def serve(port: str, value: dict) -> None:
    """Until it is ended, which nobody has to wait for."""
    (ME.parent / f"{os.getpid()}.pid").write_text(" ".join([ME.name, *sys.argv[1:]]))
    with tell("up", {"port": port, **value}) as s:
        while s.recv(100):
            pass


def convert(args: list, given: dict) -> int:
    """A made-up video as an MP4: what is said of it again, and as many spaces as make it as big as it would be."""
    film = json.loads(Path(given["-i"]).read_text(encoding="utf-8"))
    if film.get("breaks"):
        print(film["breaks"], file=sys.stderr)
        return 1
    try:
        seconds = float(film["format"]["duration"])
    except ValueError:
        seconds = 0
    size = int(film["makes"] * (seconds or 1))
    if "-b:v" in given:
        size = int(sum(int(given.get(k, "0k")[:-1]) for k in ("-b:v", "-b:a")) * 125 * seconds)
        # A shy one comes out twice as big as it was told to, the first times.
        tries = ME.parent / f"{film['shy']}.tries" if film.get("shy") else None
        if tries:
            n = len(tries.read_text()) if tries.is_file() else 0
            tries.write_text("x" * (n + 1))
            size *= 2 if n < film["shy"] else 1
    for at in ("N/A", int(seconds * 5e5), int(seconds * 1e6)):
        print(f"frame=1\nout_time_us={at}\nprogress=continue")
    said = json.dumps({**film, "streams": [{**s, "codec_name": "h264"} if s["codec_type"] == "video" else s for s in film["streams"]]})
    Path(args[-1]).write_text(said.ljust(size), encoding="utf-8")
    return 0


def main(args: list) -> int:
    if ME.name == "pgrep":
        for f in ME.parent.glob("*.pid"):
            if re.search(args[1], f.read_text()):
                try:
                    os.kill(int(f.stem), 0)
                    print(f.stem)
                except OSError:
                    pass
    elif ME.name == "ffprobe":
        # A made-up video is what is to be said of it.
        # Python looks at what it made once more, and does nothing with it.
        if "llmselfbot-share-" not in args[-1]:
            tell("ran", {"args": named(args)}).recv(100)
        sys.stdout.write(Path(args[-1]).read_text(encoding="utf-8"))
        return "x" in args[-1]
    elif ME.name == "ffmpeg":
        from PIL import Image
        tell("ran", {"args": named(args)}).recv(100)
        given = dict(zip(args, args[1:]))
        if args[-1] != "pipe:1":
            return convert(args, given)
        if "-vn" in args:
            sys.stdout.buffer.write(b"sound" * 1000 if '"says"' in Path(given["-i"]).read_text(encoding="utf-8") else b"")
            return 0
        late = float(given["-ss"])
        if "never" in Path(given["-i"]).read_text(encoding="utf-8") or late and "only at once" in Path(given["-i"]).read_text(encoding="utf-8"):
            return 1
        # The later in it, the redder.
        Image.new("RGB", (640, 360), (int(late * 224), 0, 96)).save(sys.stdout.buffer, "JPEG")
    elif ME.name in ("xdg-open", "open"):
        # A Mac is given the file itself, to have it selected.
        tell("opened", {"path": args[-1] if os.path.isdir(args[-1]) or "://" in args[-1] else os.path.dirname(args[-1])}).recv(100)
    elif ME.name == "node" and args[0].endswith("webbrowser.js"):
        # The web's own Chrome: what it is asked is asked of the made-up internet, and that is what it says.
        for line in sys.stdin:
            a = json.loads(line)
            asked = urllib.request.Request(f"http://{WEB}/chrome.example/{a.pop('cmd')}", json.dumps({k: v for k, v in a.items() if k != "id"}).encode(), {"content-type": "application/json", "user-agent": "node"})
            with urllib.request.urlopen(asked) as got:
                print(json.dumps({"id": a["id"], **json.load(got)}), flush=True)
    elif ME.name == "node" and args[0] == "-e" and "puppeteer" in args[1]:
        # Where Puppeteer's browser is: what the folder it is asked in says.
        sys.stdout.write(Path("chrome.txt").read_text(encoding="utf-8").replace("{HERE}", os.getcwd()))
    elif ME.name in ("npm", "npx"):
        # It says something both ways, and leaves what the real one does: the packages, or the browser they run.
        tell("ran", {"program": ME.name, "args": args, "in": os.getcwd(), "without": sorted(k for k in os.environ if k.startswith("PUPPETEER_SKIP"))}).recv(100)
        print(f"{ME.name} says \u00e9", flush=True)
        print("\x1b[33mnpm warn\x1b[0m made up", file=sys.stderr, flush=True)
        time.sleep(0.3)
        if Path("breaks").exists() and Path("breaks").read_text(encoding="utf-8") in ("all", "browser" if "browsers" in args else "packages"):
            return 7
        Path("node_modules").mkdir(exist_ok=True)
        Path("chrome.txt").write_text("{HERE}/chrome.txt" if "browsers" in args else "{HERE}/nowhere", encoding="utf-8")
    elif ME.name == "llama" and args[0] == "serve":
        given = dict(zip(args[1::2], args[2::2]))
        models = {}
        for f in sorted(Path(given["--models-dir"]).glob("**/*.gguf")):
            if "mmproj" not in f.name:
                models[f.stem if f.parent == Path(given["--models-dir"]) else f.parent.name] = str(f)
        serve(given["--port"], {"args": args, "models": models})
    elif ME.name == "ollama" and args[0] == "serve":
        serve(os.environ["OLLAMA_HOST"].rsplit(":", 1)[1], {"ollama": True, "room": os.environ.get("OLLAMA_CONTEXT_LENGTH")})
    elif ME.name == "ollama" and args[0] == "create":
        said = Path(args[3]).read_text()
        size = Path(said.removeprefix("FROM ").strip()).stat().st_size
        if "refuse" in args[1]:
            print("gathering\nError: unsupported architecture", file=sys.stderr)
            return 1
        tell("create", {"model": args[1], "host": os.environ["OLLAMA_HOST"], "size": size}).recv(100)
    else:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
