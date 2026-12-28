"""The whole app the way cli.run_supervisor starts it, on the port given, with pretend accounts (worker.py) and nothing
going out to the internet: for tests/test_workers.py. LLMSELFBOT_PACE is how long its waits are, for both halves
(rust/src/workers.rs), and a line on its input is what the tray's Quit does."""
import os
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent))
import httpx  # noqa: E402
from app import cli  # noqa: E402

cli.bootstrap()
from app.core import launcher  # noqa: E402

launcher.own_argv = lambda: [sys.executable, str(HERE / "worker.py")]
from app.utils import localai, localfix  # noqa: E402
from app.utils.web import freetime  # noqa: E402
from app.web import remote, server, supervisor  # noqa: E402


async def _nothing(*_a, **_k):
    return None

def _offline(*_a, **_k):
    raise OSError("nothing goes out")

httpx.get = _offline
server._warm_ai = server.chat_routes.warm_chats = freetime.loop = _nothing
localai.autostart = localfix.watch = lambda *_a, **_k: None
first, most, stable, log_out, _end = (float(n) for n in os.environ["LLMSELFBOT_PACE"].split(","))
supervisor.own_argv = launcher.own_argv
supervisor.BACKOFF_BASE, supervisor.BACKOFF_MAX, supervisor.STABLE_RESET = first, most, stable
supervisor.Supervisor.stop.__defaults__ = (log_out,)


class _Quick:
    """Its watchdog looks every second: often enough for this."""
    time = staticmethod(time.time)
    sleep = staticmethod(lambda n: time.sleep(n / 20))

supervisor.time = _Quick
port, bind = server.address(int(sys.argv[1]))
sup = remote.supervisor(port, bind)


def _quit():
    sys.stdin.readline()
    sup.stop_all()
    os._exit(0)

threading.Thread(target=_quit, daemon=True).start()
sup.start_all()
server.run_server(supervisor=sup, port=port, bind=bind)
