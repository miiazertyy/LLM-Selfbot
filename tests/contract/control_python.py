"""app/telegram_bot/telegram_controller.py for control_check.py: a made-up Telegram, and no account is waited for longer than the tests do."""
import asyncio
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent.parent))
import elsewhere  # noqa: E402,F401
from app.core import ipc  # noqa: E402

os.environ["LLMSELFBOT_CHILD"] = "1"
_now, _began = time.time, time.time()
time.time = lambda: float(os.environ["LLMSELFBOT_NOW"]) + _now() - _began
_wait = ipc.wait_for_result


async def _waits(account, cmd_id, timeout=10.0):
    return await _wait(account, cmd_id, timeout=min(timeout, float(os.environ["LLMSELFBOT_PATIENCE"])))

ipc.wait_for_result = _waits
from app.telegram_bot import telegram_controller as bot  # noqa: E402


class Quick:
    """asyncio, that looks for what went wrong elsewhere more often."""
    def __getattr__(self, name):
        return getattr(asyncio, name)

    async def sleep(self, secs):
        await asyncio.sleep(secs if secs < 2 else secs * float(os.environ["LLMSELFBOT_WAITS"]))

bot.asyncio = Quick()
bot.main()
