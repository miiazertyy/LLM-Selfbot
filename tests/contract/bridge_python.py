"""One account of app/platforms/snapchat_bridge.py for bridge_check.py: the made-up time and internet, chance as it is told, and waits a fraction as long."""
import asyncio
import datetime
import importlib
import json
import os
import random
import sys
import time
from pathlib import Path

platform, account, rolls = sys.argv[1], sys.argv[2], json.loads(sys.argv[3])
os.environ.update({"BRIDGE_PLATFORM": platform, f"{platform.upper()}_ACCOUNT_INDEX": account, "LLMSELFBOT_ACCOUNT": f"{platform}_{account}", "LLMSELFBOT_CHILD": "1"})
sys.path.insert(0, str(Path(__file__).resolve().parent.parent.parent))
import elsewhere  # noqa: E402,F401
from luck import Luck  # noqa: E402

# The made-up time goes on from where it is, as in the Rust half.
_now, _began = time.time, float(os.environ.get("LLMSELFBOT_SINCE") or time.time())
time.time = lambda: float(os.environ["LLMSELFBOT_NOW"]) + _now() - _began
from app.platforms import snapchat_bridge as bridge  # noqa: E402

for late in ("ai", "helpers", "stealth", "memory", "mood", "pictures", "personas", "imagedesc", "db", "web.lookup", "web.agent", "web.links", "xwatch", "xsocial", "redditwatch", "redditsocial", "videowatch", "tiktokwatch", "tiktoklinks", "tiktoksocial", "instagramwatch", "instagramlinks", "instagramsocial", "livecohost"):
    try:
        importlib.import_module(f"app.utils.{late}")
    except ModuleNotFoundError:
        pass


class Then(datetime.datetime):
    """What time it is, at the made-up time."""
    @classmethod
    def now(cls, tz=None):
        return cls.fromtimestamp(time.time(), tz)


class Quick:
    """asyncio, with shorter waits."""
    def __getattr__(self, name):
        return getattr(asyncio, name)

    async def sleep(self, secs):
        await asyncio.sleep(secs * float(os.environ["LLMSELFBOT_WAITS"]))


async def _hook(_ctx, error, is_ratelimit=False):
    """Goes out through Chrome's own TLS, which can't be sent here."""

for name, module in list(sys.modules.items()):
    if name.startswith("app."):
        if getattr(module, "random", None) is random:
            module.random = Luck(rolls)
        if getattr(module, "datetime", None) is datetime.datetime:
            module.datetime = Then
sys.modules["app.utils.ai"].webhook_log = _hook
sys.modules["app.utils.mood"].current_mood = "chill"
# Told to start again it starts another of itself and ends. That one would be nobody's here, and go on for ever.
from app.core import launcher  # noqa: E402

launcher.spawn_role = lambda *_a, **_k: None
bridge.asyncio = Quick()
from app.utils import mailcodes  # noqa: E402

mailcodes.EVERY_S *= float(os.environ["LLMSELFBOT_WAITS"])
mailcodes.wait_for_code.__defaults__ = (mailcodes.WAIT_S * float(os.environ["LLMSELFBOT_WAITS"]), None)
if platform == "telegram":
    from app.platforms.telegram import client  # noqa: E402

    async def types(self, chat, secs, _typing=client.Telegram.typing):
        await _typing(self, chat, secs * float(os.environ["LLMSELFBOT_WAITS"]))
    client.Telegram.typing = types
    if client.random is random:
        client.random = Luck(rolls)
bridge.run()
