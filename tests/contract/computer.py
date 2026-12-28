"""A made-up computer for panel.py: its memory and its room are what contract.py says (rust/src/machine.rs reads the same),
and what goes to Hugging Face over connections of its own goes to contract.py's internet too."""
import http.client
import os
import shutil
import threading
import time as _time
import urllib.request
from collections import namedtuple

from app.utils import hfsearch, localai, localfix
from app.utils.helpers import load_config

GB = 1024 ** 3
WEB = os.environ["LLMSELFBOT_WEB_AT"].removeprefix("http://")
ram, vram, room = (int(float(x) * GB) for x in os.environ["LLMSELFBOT_MACHINE"].split(","))
localfix._ram, localfix._vram = lambda: ram, lambda: vram
shutil.disk_usage = lambda _where: namedtuple("usage", "total used free")(room * 2, room, room)


class There(http.client.HTTPConnection):
    def __init__(self, host, timeout):
        super().__init__(WEB, timeout=timeout)
        self._site = host

    def request(self, method, url, *a, **k):
        super().request(method, f"/{self._site}{url}", *a, **k)


class Opener:
    open = staticmethod(lambda req, timeout: urllib.request.urlopen(req, timeout=timeout))


localai.hf_connection, localai._hf_opener = There, Opener()


class _Time:
    """What waits between two looks waits a tenth of it here (rust/src/machine.rs)."""
    time, monotonic, perf_counter = staticmethod(lambda: _time.time()), _time.monotonic, _time.perf_counter
    sleep = staticmethod(lambda s: _time.sleep(s / 10))


localai.time = localfix.time = hfsearch.time = _Time
if os.environ.get("LLMSELFBOT_BEGIN"):
    # What run_server does as the app starts, and the Rust half once it is told to (link.rs).
    def _begin():
        localai.autostart(load_config())
        localfix.watch(load_config)
    threading.Thread(target=_begin, daemon=True).start()
