"""The accounts' processes when the Rust half looks after them (rust/src/workers.rs): asked for over the link with it
(app/web/front.py), and the same to whoever asks as the Supervisor, which has them when there is no Rust half."""
import threading

from app.web import front
from app.web.supervisor import Supervisor, prepare

AWAY = {"ok": False, "reason": "The part of the app that runs the accounts is starting again. Try again in a moment."}


def chat_event(web_id: str, evt: dict) -> None:
    """What this half still looks after of what happens in a chat: a call through the Discord app, and telling the
    person that they are needed."""
    if evt.get("t") == "attention":
        from app.web import attention
        attention.raised(web_id, str(evt.get("what") or ""))
    else:
        from app.voice.discordapp import APP
        APP.heard_from(web_id, evt)


class Remote:
    def __init__(self, rust: front.Front, port: int):
        self.rust, self.port = rust, port
        #: By account, for the tray.
        self.paused = rust.paused
        rust.back = self._again

    def _again(self) -> None:
        """It stopped by itself and is up again: what it looked after goes on."""
        self.rust.ask("local")
        self.start_all(self.rust.down)

    def start(self, child_id: str) -> dict:
        return self.rust.ask("start", child=child_id) or AWAY

    def stop(self, child_id: str) -> dict:
        return self.rust.ask("stop", child=child_id) or AWAY

    def restart(self, child_id: str) -> dict:
        return self.rust.ask("restart", wait=60, child=child_id) or AWAY

    def start_all(self, besides=()) -> None:
        """All but `besides`, which were stopped on purpose."""
        self.rust.closing = False
        self.rust.ask("sweep", wait=60)
        prepare()
        self.rust.ask("start_all", wait=60, **{"not": list(besides)})

    def stop_all(self) -> None:
        self.rust.closing = True
        from app.voice.discordapp import APP
        calls = threading.Thread(target=APP.quit, daemon=True, name="stop-callbot")
        calls.start()
        self.rust.ask("stop_all")
        calls.join(timeout=15)

    def apply_socials(self) -> dict:
        return self.rust.ask("socials", wait=60) or {"stopped": [], "started": []}

    def status(self) -> list:
        return self.rust.ask("status", wait=5) or []

    def planned(self) -> set:
        return set(self.rust.ask("planned", wait=5) or ())

    def running_ids(self) -> set:
        return set(self.rust.ask("running", wait=5) or ())


def supervisor(port: int, bind: str, no_web: bool = False) -> "Remote | Supervisor":
    """Whoever looks after the accounts here. With a Rust half this starts it, and the page answers from then on."""
    rust = None if no_web else front.start(bind, port, chat_event)
    return Remote(rust, port) if rust else Supervisor(port=port, no_web=no_web)
