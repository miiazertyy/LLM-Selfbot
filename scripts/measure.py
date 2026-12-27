"""What the app costs: size, start time, memory and CPU, idle and busy.

    python scripts/measure.py --out result.json -- LLMSelfbot-portable.exe
    python scripts/measure.py --out result.json -- python main.py

Works on anything that takes the app's own arguments and answers the same routes, so the Python app and the Rust one
are measured the same way (docs/RUST_PORT.md). Nothing leaves this computer: the accounts are iMessage ones "through
the iPhone", whose messages arrive over HTTP, and the AI is a stand-in started here that answers after a set wait.
Every run gets an empty data folder of its own, deleted afterwards.

Needs psutil and pyyaml.
"""
import argparse
import concurrent.futures
import http.server
import json
import os
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

import psutil
import yaml

ROOT = Path(__file__).resolve().parent.parent
AI_WAIT = 0.3           # seconds the stand-in AI takes, so the app's own time is what differs
RELAY = "measure-relay-secret-{n:04d}"
# What the panel asks for while someone has it open.
PANEL = ("/api/status", "/api/accounts", "/api/chats", "/api/stats/overview", "/api/logs", "/api/health", "/api/config",
         "/api/memory")


class StandInAI(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    asked = 0

    def log_message(self, *a):
        pass

    def _send(self, data: bytes, kind="application/json"):
        try:
            self.send_response(200)
            self.send_header("content-type", kind)
            self.send_header("content-length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        except OSError:
            self.close_connection = True        # it stopped waiting, or was closed

    def do_GET(self):
        self._send(json.dumps({"object": "list", "data": [{"id": "stand-in", "object": "model"}]}).encode())

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length") or 0)) or b"{}")
        StandInAI.asked += 1
        time.sleep(AI_WAIT)
        text = f"yeah that works for me, number {StandInAI.asked}"
        base = {"id": "x", "created": int(time.time()), "model": "stand-in"}
        usage = {"prompt_tokens": 900, "completion_tokens": 12, "total_tokens": 912}
        if body.get("stream"):
            parts = [{**base, "object": "chat.completion.chunk",
                      "choices": [{"index": 0, "delta": {"role": "assistant", "content": text}, "finish_reason": None}]},
                     {**base, "object": "chat.completion.chunk", "usage": usage,
                      "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}]
            self._send(b"".join(b"data: " + json.dumps(p).encode() + b"\n\n" for p in parts) + b"data: [DONE]\n\n",
                       "text/event-stream")
            return
        self._send(json.dumps({**base, "object": "chat.completion", "usage": usage, "choices": [
            {"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}]}).encode())


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def get(url: str, data: bytes = None, timeout=60.0) -> tuple:
    req = urllib.request.Request(url, data=data, headers={"content-type": "application/json"} if data else {})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.status, r.read()


def data_folder(accounts: int, ai_port: int, port: int) -> Path:
    """An empty data folder with this many accounts, set to answer at once and always, its panel on this port."""
    d = Path(tempfile.mkdtemp(prefix="llmselfbot-measure-"))
    (d / "config").mkdir()
    cfg = yaml.safe_load((ROOT / "resources" / "config.yaml").read_text(encoding="utf-8"))
    bot = cfg["bot"]
    bot["local"].update(enabled=True, base_url=f"http://127.0.0.1:{ai_port}/v1", model="stand-in", autostart=False)
    bot["ignore_chance"] = 0.0
    bot["night_invisible"]["enabled"] = False
    if isinstance(bot.get("web"), dict):
        bot["web"]["enabled"] = False
    cfg["imessage"]["burst_ms"] = 0
    cfg["services"]["webui"]["port"] = port
    (d / "config" / "config.yaml").write_text(yaml.safe_dump(cfg, allow_unicode=True, sort_keys=False), encoding="utf-8")
    env = [f"IMESSAGE_SERVER_{n}=phone\nIMESSAGE_RELAY_{n}={RELAY.format(n=n)}" for n in range(1, accounts + 1)]
    (d / "config" / ".env").write_text("\n".join(env) + "\n", encoding="utf-8")
    return d


class App:
    """The app, running, and what it and everything it started use."""

    def __init__(self, cmd: list, data: Path, port: int, window: bool):
        self.port, self.data = port, data
        env = {**os.environ, "LLMSELFBOT_DATA_DIR": str(data), "PYTHONIOENCODING": "utf-8"}
        for k in [k for k in env if k.upper().startswith("IMESSAGE_")]:
            env.pop(k)
        t = time.perf_counter()
        self.log = open(data / "measure.log", "wb")
        self.proc = subprocess.Popen(cmd if window else [*cmd, "--no-window"], env=env, stdout=self.log,
                                     stderr=subprocess.STDOUT)
        self.ps = psutil.Process(self.proc.pid)
        self.start_s = None
        while time.perf_counter() - t < 90:
            try:
                get(self.url("/api/status"), timeout=5)
                self.start_s = time.perf_counter() - t
                break
            except OSError:
                if self.proc.poll() is not None:
                    break
                time.sleep(0.02)
        if self.start_s is None:
            raise SystemExit(f"it never answered:\n{(data / 'measure.log').read_text(errors='replace')[-3000:]}")

    def url(self, path: str) -> str:
        return f"http://127.0.0.1:{self.port}{path}"

    def tree(self) -> list:
        try:
            return [self.ps, *self.ps.children(recursive=True)]
        except psutil.Error:
            return []

    def cpu(self) -> dict:
        out = {}
        for p in self.tree():
            try:
                c = p.cpu_times()
                out[p.pid] = c.user + c.system
            except psutil.Error:
                pass
        return out

    def memory_mb(self) -> tuple:
        """(what only the app uses, processes): shared libraries are not counted once per process."""
        total = n = 0
        for p in self.tree():
            try:
                total += p.memory_full_info().uss
                n += 1
            except psutil.Error:
                pass
        return total / 2**20, n

    def over(self, seconds: float) -> float:
        """Percent of one core used over the next while."""
        a, t = self.cpu(), time.perf_counter()
        time.sleep(seconds)
        return used(a, self.cpu()) * 100 / (time.perf_counter() - t)

    def close(self):
        for p in reversed(self.tree()):
            try:
                p.kill()
            except psutil.Error:
                pass
        self.proc.wait(30)
        self.log.close()


def used(a: dict, b: dict) -> float:
    return sum(v - a.get(pid, 0.0) for pid, v in b.items())


def wait_ready(app: App, accounts: int, limit=90.0) -> float:
    """Seconds until every account says it is up."""
    t = time.perf_counter()
    while time.perf_counter() - t < limit:
        up = 0
        for n in range(1, accounts + 1):
            f = app.data / "ipc" / f"imsg_state{'' if n == 1 else f'_{n}'}.json"
            try:
                up += json.loads(f.read_text(encoding="utf-8")).get("state") == "ready"
            except (OSError, ValueError):
                pass
        if up == accounts:
            return time.perf_counter() - t
        time.sleep(0.1)
    raise SystemExit(f"only {up} of {accounts} accounts came up:\n"
                     + (app.data / "measure.log").read_text(errors="replace")[-3000:])


def measure(cmd: list, accounts: int, idle: float, messages: int, window: bool) -> dict:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), StandInAI)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    port = free_port()
    data = data_folder(accounts, server.server_port, port)
    out = {"accounts": accounts, "window": window}
    app = None
    try:
        app = App(cmd, data, port, window)         # the first start also writes its settings: not what is measured
        app.close()
        app = App(cmd, data, port, window)
        out["start_s"] = round(app.start_s, 2)
        out["accounts_up_s"] = round(app.start_s + wait_ready(app, accounts), 2) if accounts else None
        time.sleep(8)                              # let it settle
        out["idle_cpu_pct"] = round(app.over(idle), 2)
        mb, n = app.memory_mb()
        out["idle_memory_mb"], out["processes"] = round(mb, 1), n

        # The panel open: every page's requests, a few times over.
        times, failed, a, t = [], set(), app.cpu(), time.perf_counter()
        for _ in range(5):
            for path in PANEL:
                s = time.perf_counter()
                try:
                    get(app.url(path))
                    times.append(time.perf_counter() - s)
                except OSError as e:
                    failed.add(f"{path}: {e}")
        out["panel_ms_median"] = round(statistics.median(times) * 1000, 1)
        out["panel_ms_worst"] = round(max(times) * 1000, 1)
        out["panel_cpu_s_per_100"] = round(used(a, app.cpu()) * 100 / len(times), 2)
        out["panel_failed"] = sorted(failed)

        if accounts and messages:
            def write(i: int) -> tuple:
                body = json.dumps({"from": f"+1555010{i:04d}", "text": f"hey are you free later today? ({i})"}).encode()
                s = time.perf_counter()
                _, reply = get(app.url(f"/relay/imessage/{RELAY.format(n=i % accounts + 1)}"), body)
                return time.perf_counter() - s, bool(reply.strip())
            a, t = app.cpu(), time.perf_counter()
            with concurrent.futures.ThreadPoolExecutor(accounts * 2) as pool:
                got = list(pool.map(write, range(messages)))
            took = time.perf_counter() - t
            time.sleep(1)
            answered = [s for s, ok in got if ok]
            out["messages"], out["answered"] = messages, len(answered)
            # Mostly the pauses it makes on purpose, as a person would: cpu_s_per_message is what the app itself costs.
            out["reply_s_median"] = round(statistics.median(answered), 2) if answered else None
            out["cpu_s_per_message"] = round(used(a, app.cpu()) / messages, 3)
            out["busy_cpu_pct"] = round(used(a, app.cpu()) * 100 / (took + 1), 1)
            out["busy_memory_mb"] = round(app.memory_mb()[0], 1)
        return out
    finally:
        if app:
            app.close()
        if os.environ.get("MEASURE_KEEP"):
            print(f"kept {data}")
        else:
            shutil.rmtree(data, ignore_errors=True)
        server.shutdown()


def main():
    ap = argparse.ArgumentParser(description="What the app costs, idle and busy.")
    ap.add_argument("--accounts", type=int, default=3)
    ap.add_argument("--idle", type=float, default=20.0, help="seconds to watch it do nothing")
    ap.add_argument("--messages", type=int, default=12)
    ap.add_argument("--window", action="store_true", help="with its window open, instead of only the panel")
    ap.add_argument("--out", help="also write the numbers here, as JSON")
    ap.add_argument("cmd", nargs="+", help="the app and its arguments, after --")
    a = ap.parse_args()
    exe = Path(a.cmd[0])
    result = {"on": f"{sys.platform}, {psutil.cpu_count()} cores",
              "file_mb": round(exe.stat().st_size / 2**20, 1) if len(a.cmd) == 1 and exe.is_file() else None,
              **measure(a.cmd, a.accounts, a.idle, a.messages, a.window)}
    text = json.dumps(result, indent=1)
    print(text)
    if a.out:
        Path(a.out).write_text(text, encoding="utf-8")


if __name__ == "__main__":
    main()
