"""The Telegram page's questions (app/web/routes/telegram_routes.py), for cases.py: a bot's token, its owner, and whether they fit
together. Which of the made-up bots it is decides what Telegram says."""
from bot_there import OWNER, TOKEN
from nearby import FILES

STOPPED, PLAIN, BLOCKED, BUSY, NOBODY, ODD, GONE = (f"{n}:AA{'x' * 30}{n}" for n in range(1, 8))
API = "api.telegram.org"


def ok(result):
    return [200, {"ok": True, "result": result}]


def no(status, why):
    return [status, {"ok": False, "error_code": status, "description": why}]


def person(n, **more):
    return {"id": n, "is_bot": False, "first_name": f"P{n}", **more}


def wrote(who, text=None, at=1799999000, kind="private", **more):
    return {"update_id": at, "message": {"message_id": 1, "date": at, "chat": {"id": who["id"], "type": kind}, "from": who, **({"text": text} if text is not None else {}), **more}}


MET = [wrote(person(1), "first"), wrote(person(2, last_name="Two", username="p2"), "é" * 80, 1799999001), wrote(person(1), "second", 1799999002), wrote(person(3), "in a group", kind="group"),
       wrote({**person(4), "is_bot": True}, "a bot"), wrote({"id": 5, "username": "only_that"}, None, 1799999003, photo=[]), wrote({"id": 6}, ""), {"update_id": 9, "edited_message": {}},
       *[wrote(person(n), f"hello {n}", 1799999000 + n) for n in range(10, 15)]]
SITES = {f"{API}/bot{token}/{method}": got for token, methods in {
    TOKEN: {"getMe": ok({"id": 77, "is_bot": True, "first_name": "Zoé's", "username": "zoe_bot"}), "getUpdates": ok(MET), "sendMessage": ok({"message_id": 5})},
    STOPPED: {"getMe": no(401, "Unauthorized")}, PLAIN: {"getMe": ok({"id": 78, "is_bot": True, "username": "plain_bot"}), "getUpdates": ok([]), "sendMessage": no(400, "Bad Request: chat not found")},
    BLOCKED: {"getMe": ok({"id": 79}), "getUpdates": no(409, "Conflict: terminated by other getUpdates request; make sure that only one bot instance is running"), "sendMessage": no(403, "Forbidden: bot was blocked by the user")},
    BUSY: {"getMe": no(500, "Internal Server Error"), "getUpdates": no(409, "Conflict: can't use getUpdates method while webhook is active"), "sendMessage": no(400, "Bad Request: something new")},
    NOBODY: {"getMe": no(404, "Not Found")}, ODD: {"getMe": [502, "<html>Bad gateway</html>"]}, GONE: {"getMe": []}}.items() for method, got in methods.items()}
STATUS, COMMANDS = {"path": "/api/telegram"}, {"path": "/api/telegram/commands"}


def do(what, **send):
    return {"method": "POST", "path": f"/api/telegram/{what}", "send": send}


def env(token=None, owner=None):
    return "".join(f"{k}={v}\n" for k, v in (("GROQ_API_KEY_1", "gsk_made_up"), ("TELEGRAM_BOT_TOKEN", token), ("TELEGRAM_OWNER_ID", owner)) if v is not None)


FILES.update({k: v.encode() for k, v in {"bot_set": env(TOKEN, OWNER), "bot_example": env("your_telegram_bot_token_here", "your_telegram_user_id_here"), "bot_away": env(PLAIN, OWNER),
                                         "bot_blocked": env(BLOCKED, OWNER), "bot_busy": env(BUSY, OWNER)}.items()})


def with_(name):
    return {"has": {"config/.env": name}, "sites": SITES, "files": ["config/.env"]}


ASKS = [do("find-owner"), do("test"), do("check"), STATUS]
GROUPS = {
    "control_page": {"sites": SITES, "files": ["config/.env"], "cases": [
        COMMANDS, STATUS, *ASKS,
        *[do("check", token=t) for t in (TOKEN, f"  {TOKEN}\n", STOPPED, PLAIN, BLOCKED, BUSY, NOBODY, ODD, GONE, "x", "1:short", f"x{TOKEN}", f"{TOKEN} and more", "", None, 5)],
        {"method": "POST", "path": "/api/telegram/check", "send": "[1]"}, {"method": "POST", "path": "/api/telegram/check", "send": "{no"},
        *[do("token", token=t) for t in ("", "x", STOPPED, ODD)], do("token"), do("token", token=TOKEN), STATUS, do("find-owner"), do("test"),
        *[do("owner", id=i) for i in ("", "me", "-5", "1" * 21, None)], do("owner"), do("token", token=PLAIN), STATUS, do("owner", id=5555), STATUS]},
    "control_page_set": {**with_("bot_set"), "cases": [STATUS, do("check"), STATUS, do("find-owner"), do("test"), do("check", token=PLAIN), STATUS]},
    "control_page_example": {**with_("bot_example"), "cases": [STATUS, *ASKS]},
    "control_page_away": {**with_("bot_away"), "cases": ASKS}, "control_page_blocked": {**with_("bot_blocked"), "cases": ASKS}, "control_page_busy": {**with_("bot_busy"), "cases": ASKS},
    "control_page_off": {**with_("bot_set"), "set": {"services.telegram.enabled": False}, "cases": [STATUS, do("owner", id="6666"), STATUS]},
}
