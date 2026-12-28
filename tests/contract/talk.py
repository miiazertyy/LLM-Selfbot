"""The Chats page's stories: made-up chats that were kept, pretend accounts that answer what they are told to here
(worker.py), and what the page asks of both."""
import json
import os

ANN, BOB, LONG, NOBODY = (f"12345678901234500{n}" for n in (1, 2, 3, 7))
#: A channel on a server, which is no person.
ROOM = "ch900000000000000001"
NOW = 1_800_000_000


def fill() -> None:
    """Into the data folder cases.make_data() made."""
    from app.utils import chatlog, db
    from app.utils.paths import DATA_DIR
    png, mp4 = {"type": "image/png", "name": "shot é.png", "url": "https://cdn.example.com/shot.png?x=1"}, {"name": "clip.MOV", "url": "https://cdn.example.com/clip.MOV"}
    said = ["hey", "Café tomorrow?", "the CAFÉ on Straße 5 https://example.com/a_(b).", "x https://example.com/a, https://example.com/a and HTTPS://EXAMPLE.org/é?q=1!", "cafe cafe CAFE", "ＦＵＬＬ width ﬁne",
            "ΣΊΣΥΦΟΣ", 'she said "no" \\ then', "", "İstanbul is far", "tab\there\nand a line", "100% sure_ly", "😭👍🏽", "http://", "see <https://example.com/in>", "halfway"]
    rows = []
    for i, text in enumerate(said):
        rows.append((f"{5000 + i}", i % 3 == 0, NOW - 86400 * 20 + i * 3600.25, {"text": text}))
    at = NOW - 86400 * 5
    rows += [
        ("6001", False, at, {"text": "look", "attachments": [png, mp4, {"type": "audio/ogg; codecs=opus", "name": "voice.ogg", "url": "https://cdn.example.com/v", "duration": 2.5}]}),
        ("6002", True, at + 1, {"text": "", "attachments": [{"type": "", "name": "plan.pdf", "url": "https://cdn.example.com/plan.pdf", "size": 12}, {"url": "https://cdn.example.com/no-name.webp?a=b"}, {"name": None}]}),
        ("6003", False, at + 2, {"text": "https://example.com/card", "embeds": [{"url": "https://example.com/card", "title": "The same one"}, {"url": "https://example.com/other", "title": "Café card", "image": "https://example.com/i.png"}, {"title": "no address"}, {"url": "javascript:x"}]}),
        ("6004", False, at + 3, {"text": "", "stickers": [{"name": "Wave é", "id": "1"}]}),
        ("6005", False, at + 3, {"text": "same moment", "reactions": [{"emoji": "🔥", "count": 2, "me": True}], "author": {"id": BOB, "name": "Bob é"}}),
        ("6006", True, at + 3, {"text": "same moment too", "reply_to": {"mid": "6005", "text": "same moment"}}),
        ("6007", False, at + 4, {"text": "gone now cafe", "attachments": [png]}),
        ("6008", False, at + 5, {"text": "written twice"}),
        ("6009", False, at + 6, {"text": "a gift", "gift": {"code": "abc", "state": "waiting"}}),
        ("local-1", True, at + 7, {"text": "on its way"})]
    chatlog.put_many(1, ANN, rows)
    chatlog.put_many(1, BOB, [(f"70{i:02}", i % 2, NOW - 5000 + i * 10.5, {"text": f"cafe number {i}"}) for i in range(12)])
    chatlog.put_many(1, LONG, [(f"{80000 + i}", i % 5 == 0, NOW - 90000 + i * 60, {"text": f"line {i} " + "words " * (i % 4)}) for i in range(540)])
    chatlog.put_many(1001, "made-up-5", [(f"s{i}", i % 2, NOW - 900 + i, {"text": f"snap café {i}"}) for i in range(5)])
    chatlog.put_many(2002, "tt_three", [(f"t-{i}", i % 2, NOW - 700 + i * 2, {"text": f"tok {i} https://example.com/{i}", **({"attachments": [{"type": "image/jpeg", "url": ""}]} if i == 2 else {})}) for i in range(30)])
    chatlog.put_many(2002, "tt_other", [("t-900", 0, NOW - 100000, {"text": "older"})])
    # What Python itself can't read: it shows the message without it.
    with db._connect() as conn:
        conn.execute("UPDATE chat_log SET deleted = ? WHERE mid IN ('6007', '7003', 't-3', '80100')", (NOW - 50,))
        conn.execute("UPDATE chat_log SET edited = ? WHERE mid IN ('6008', 't-3')", (NOW - 60.5,))
        conn.execute("UPDATE chat_log SET body = 'not json' WHERE mid = '7005'")
    media = DATA_DIR / "cache" / "chat_media"
    media.mkdir(parents=True, exist_ok=True)
    for name in ("6001_0.png", "6007_0.png", "t-2_0.jpg", "80003_0.png"):
        (media / name).write_bytes(b"x")
    sound = DATA_DIR / "cache" / "live_audio"
    sound.mkdir(parents=True)
    (sound / f"1_{'0a' * 16}_3.wav").write_bytes(b"RIFF" + bytes(20) + (24000).to_bytes(4, "little") + bytes(40))
    db.set_profile_details(int(ANN), username="ann.made.up", display_name="Ann É", avatar="https://cdn.discordapp.com/avatars/2/b.png")
    db.set_profile_details(int(BOB), username="bob.made.up")
    with db._connect() as conn:
        conn.executemany("INSERT INTO ignored_users (id) VALUES (?)", [(int(ANN),), (int(NOBODY),)])
        conn.executemany("INSERT INTO ignored_users_tiktok (id) VALUES (?)", [("tt_three",), ("12345",), ("tt_never",)])


def _post(path, send, **k):
    return {"method": "POST", "path": f"/api/{path}", "send": send, **k}


def _get(path, **k):
    return {"path": f"/api/{path}", **k}


def _of(who, **more):
    return {"target": "discord_1", "user_id": who, **more}


_TOK = {"target": "tiktok_2", "user_id": "tt_three"}


def _find(**more):
    return _post("chats/search", _of(ANN, **more))


KEPT = {"filled": "talk", "files": [], "cases": [
    *(_find(words=w) for w in (["cafe"], ["CAFÉ", "strasse"], ["σισυφος"], ["full", "FINE"], ['"no"'], ["\\"], ["istanbul"], ["%"], ["_"], ["😭"], ["card"], ["wave"], ["shot e"], ["a\nand"], [" "], [], ["nowhere"], ["same", 5])),
    _find(), _find(words=["cafe"], sort="relevant"), _find(words=["cafe"], sort="oldest", limit=2), _find(words=["cafe"], sort="oldest", limit=2, offset=2), _find(sort="nothing", limit="3"),
    _find(limit=0), _find(limit=-4), _find(limit=2.9, offset=1.9), _find(limit=5000), _find(offset=5000),
    *(_find(has=[h]) for h in ("link", "image", "video", "file", "sound", "sticker", "embed", "else")), _find(has=["sound", "sticker"], words=["wave"]), _find(has="image"),
    _find(mine=True), _find(mine=False, words=["cafe"]), _find(mine=0, limit=3), _find(before=NOW - 86400 * 19, after=NOW - 86400 * 20 + 7200), _find(before="x"), _find(after=[]), _find(before=str(NOW - 86400 * 20 + 1)), _find(before=0),
    _post("chats/search", {"target": "discord_1"}), _post("chats/search", _of("x")), _post("chats/search", _of(ROOM)), _post("chats/search", {"user_id": int(BOB), "words": ["cafe"]}), _post("chats/search", {"target": "discord_9", "user_id": 1}),
    _post("chats/search", {"target": "reddit_1", "user_id": "r_1"}), _post("chats/search", {"target": 1, "user_id": 1}), _post("chats/search", {**_TOK, "words": ["TOK 2"]}), _post("chats/search", {"target": "snapchat_1", "user_id": "made-up-5", "words": ["cafe 3"]}),
    _post("chats/search", _of(LONG, words=["line 1"], limit=2)), _post("chats/search", _of(LONG, words=["words"], sort="relevant", limit=3)),
    _post("chats/search-discord", _TOK), _post("chats/search-discord", _of(ANN)), _post("chats/search-discord", _of(ROOM, words=["x"])),
    *(_post("chats/search-all", {"target": "discord_1", **s}) for s in ({}, {"words": ["cafe"]}, {"words": ["cafe"], "limit": 3}, {"has": ["image", "sound"]}, {"words": ["line"], "limit": 1000, "mine": True}, {"has": ["what"]}, {"words": ["cafe"], "after": NOW - 86400}, {"words": ["cafe"], "before": "soon"})),
    _post("chats/search-all", {"target": "tiktok_2", "words": ["tok 1"]}), _post("chats/search-all", {"target": "discord_2", "words": ["cafe"]}), _post("chats/search-all", {"words": ["number 1"]}),
    *(_post("chats/shared", _of(ANN, kind=k)) for k in ("media", "files", "links", "all", None)), _post("chats/shared", {**_TOK, "kind": "links"}), _post("chats/shared", {**_TOK, "kind": "media"}), _post("chats/shared", _of(ROOM, kind="links")),
    _post("chats/export", _of(ANN, me="Mé", name="Ann"), when=True), _post("chats/export", {**_TOK, "name": "x" * 100}, when=True), _post("chats/export", _of(NOBODY)), _post("chats/export", _of(LONG), body="length"),
    *(_post("chats/around", {**_TOK, "mid": "t-15", "dir": d, "limit": n}) for d, n in (("around", 7), ("older", 5), ("older", 100), ("newer", 6), ("newer", 90), ("first", 8), ("", 2), ("sideways", 5))),
    _post("chats/around", _TOK), _post("chats/around", {**_TOK, "mid": "t-none"}), _post("chats/around", {**_TOK, "dir": "first", "limit": 200}), _post("chats/around", _of(ANN, mid="local-1", limit=6)), _post("chats/around", _of(ANN, mid="local-9")),
    *(_get(f"chats/archive{q}") for q in ("", "?limit=2", "?limit=0", "?limit=9999&target=discord_1", "?limit=x", "?target=discord_2&limit=3", "?target=tiktok_2", "?target=tiktok_1", "?target=snapchat_1", "?target=x_1", "?target=telegram_1", "?target=telegram_9", "?target=whatsapp_1")),
    _get("chats/ignored?target=discord_1"), _get("chats/ignored?target=tiktok_2"), _get("chats/ignored"), _get("chats/ignored?target=x_1"), _get("chats/ignored?target=x_4"),
    *(_get(f"chats/{p}", heads=["cache-control"]) for p in ("snap-picture/1/made-up-5", "snap-picture/2/made-up-5", "snap-picture/x/made-up-5", "snap-picture/1/made-up-4", "web-picture/tiktok/2/tt_three", "web-picture/tiktok/1/..x", "web-picture/discord/1/1", "web-picture/snapchat/1/made-up-5", "web-picture/what/1/1")),
    _get("live/tiktok_1"), _get("live/tiktok_9"), _get("live/discord_1"),
    *(_post("config/field", {"key": f"tiktok.live.overlay_{k}", "value": v}, body="status") for k, v in (("seconds", 20), ("position", "top"), ("comment", False), ("size", "large"), ("theme", "tiktok"))), _get("live/tiktok_2"),
    *(_get(f"live/{w}/audio/{n}", heads=["cache-control"]) for w, n in (("tiktok_1", f"1_{'0a' * 16}_3.wav"), ("tiktok_2", f"1_{'0a' * 16}_3.wav"), ("tiktok_1", f"1_{'0b' * 16}_3.wav"), ("tiktok_1", "1_x_3.wav"), ("discord_1", f"1_{'0a' * 16}_3.wav"))),
    # What is refused before any account is asked.
    _get("chats/voice?target=tiktok_2"), _get("chats/voice?target=discord_1&guild=x"), _get("chats?target=nobody_1"), _get("chats?fresh=perhaps"), _get("friends?target=x_7"),
    _post("chats/reply", {}), _post("chats/reply", _of("x")), _post("chats/cancel", {"target": "discord_1"}), _post("chats/cancel", _of("1.5")), _post("chats/history", _of(None)), _post("chats/ignore", {}), _post("chats/ignore/set", {}), _post("chats/ignore/set", _of("x")),
    _post("chats/message", {"target": "x_1", "user_id": "x_a"}), _post("chats/message", {"target": "telegram_1", "user_id": "tg_1"}), _post("chats/message", _TOK), _post("chats/message", {}),
    _post("chats/react", _of(ANN, mid="1")), _post("chats/react", _of(ANN, mid="local-4", emoji="🔥")), _post("chats/react", {"mid": "1", "emoji": "x"}),
    _post("chats/send", _of(ANN)), _post("chats/send", _of(ANN, text="  ")), _post("chats/send", _of(ANN, text="hey", files=[1] * 5)), _post("chats/send", _of(ANN, text="hey", files="x")), _post("chats/send", _of(ANN, text="hey", reply_to="a b")), _post("chats/send", _of(ANN, text="hey", reply_to="-_-")),
    _post("chats/send", _of(ANN, text="hey", reply_to="9" * 81)), _post("chats/send", {"target": "discord_7", "user_id": 1, "text": "x"}),
    _post("gifts/accept", {}), _post("gifts/accept", {"code": "a b"}), _post("gifts/accept", {"code": "a" * 65}), _post("gifts/accept", {"code": "abc", "target": "tiktok_2"}),
    _post("friends/add", {}), _post("friends/add", {"username": "@"}), _post("friends/add", {"username": "a b"}), _post("friends/accept", {}), _post("friends/decline", {"user_id": "x", "target": "discord_1"}), _post("friends/dance", {"user_id": 1}),
    # Nobody runs: from what is kept.
    _post("chats/history", _of(ANN, limit=6)), _post("chats/history", _of(LONG, limit=2)), _post("chats/history", _of(NOBODY)), _post("chats/around", _of(BOB, mid="7004", limit=5)),
    _post("chats/ignore/set", _of(int(BOB))), _post("chats/ignore/set", {"target": "tiktok_2", "user_id": "tt_three", "ignored": False}), _get("chats/ignored?target=discord_1"), _get("chats/ignored?target=tiktok_2"),
    _get("chats?target=discord_2"), _get("chats/servers?target=x_1")]}

_WAITING = {"users": [
    {"id": int(ANN), "name": ANN, "count": 2, "snippet": "hey", "ts": NOW - 50.5, "avatar": "", "username": "", "reply_at": None, "ignored": False},
    {"id": int(BOB), "name": "Bobby", "count": 1, "avatar": "https://example.com/b.png", "reply_at": NOW + 9},
    {"id": 99, "name": "99", "count": 1}, {"id": ROOM, "kind": "server", "name": "Someone", "avatar": "https://example.com/s.png", "channel_id": 900000000000000001, "author_id": int(ANN)}],
    "truncated": 0, "paused": False, "cooldown_until": 0, "cooldown_range": [5, 10]}
_WINDOW = [{"mid": f"70{i:02}", "mine": bool(i % 2), "ts": NOW - 5000 + i * 10.5, "text": f"cafe number {i}"} for i in range(1, 9) if i != 3]

#: What each account says to what, one after the other, the last of them again and again. None: it doesn't answer.
SAYS = {
    "discord_1": {
        "reply_check": [_WAITING, {"users": [], "paused": True, "truncated": True, "cooldown_until": NOW + 60}, None, _WAITING],
        "reply_user": [{"ok": True, "sent": "hey é"}, {"ok": False, "reason": "nothing to answer"}, None], "cancel_reply": [{"ok": True, "cancelled": True}, None],
        "react": [{"ok": True}, {"ok": False, "reason": "They blocked it"}, {"ok": False}, None], "chat_message": [{"ok": True, "message": {"mid": "1", "text": "é"}}, {"ok": False}, None],
        "chat_history": [{"ok": True, "messages": [{"mid": "1", "text": "é"}], "more": True}, {"ok": False, "reason": "No such chat"}, None],
        "chat_search": [{"ok": True, "messages": [], "total": 0, "cursor": "12"}, {"ok": False, "retry": 3, "reason": "Discord is still indexing"}, {"ok": False}, None],
        "chat_window": [{"ok": True, "messages": _WINDOW, "more": True}, {"ok": True, "messages": _WINDOW, "more": False}, {"ok": True, "messages": _WINDOW[4:], "more": False}, {"ok": True, "messages": []}, {"ok": False, "reason": "Unknown Channel"}, None],
        "send_message": [{"ok": True, "mid": "55"}, {"ok": True}, {"ok": False, "reason": "Cannot send messages to this user"}, None],
        "ignore_toggle": [{"ok": True, "ignored": True}, None], "ignore_add": [{"ok": True}], "ignore_remove": [{"ok": True}],
        "reply_all": [{"ok": True, "results": [{"id": int(ANN), "ok": True}, {"id": None, "ok": False}, {"name": "no id"}]}, {"ok": False, "reason": "paused"}, None],
        "friends_pending": [{"ok": True, "requests": [{"id": int(ANN), "username": "ann"}]}, {"ok": True}, {"ok": False}, {"ok": False, "reason": "Discord said no"}, None],
        "guilds": [{"ok": True, "guilds": [{"id": "1", "name": "é", "channels": []}]}, {"ok": True, "unsupported": True}, {"ok": False, "reason": "not yet"}, None],
        "voice_people": [{"ok": True, "channels": {"5": [{"id": "1", "name": "é"}]}}, {"ok": True}, {"ok": False}, None],
        "gift_accept": [{"ok": False, "reason": "taken"}, None], "friend_add": [{"ok": True}, None], "friend_accept": [{"ok": True, "did": "accept"}], "friend_decline": [None]},
    "tiktok_2": {
        "reply_check": [{"users": [{"id": "tt_three", "name": "tt_three"}, {"id": "tt_new", "name": ""}, {"id": "tt_two-x", "name": "Two", "avatar": "https://example.com/2.png"}], "paused": 1}],
        "reply_user": [{"ok": True}], "chat_history": [{"ok": True, "messages": []}], "friends_pending": [{"ok": True, "requests": [{"id": 5, "name": "é"}]}], "guilds": [{"ok": True, "unsupported": True, "guilds": []}],
        "send_message": [{"ok": True}], "friend_add": [{"ok": False, "reason": "not here"}], "friend_accept": [{"ok": True}], "ignore_add": [{"ok": True}], "reply_all": [{"ok": True, "results": [{"id": "tt_three"}]}], "react": [{"ok": True}]}}

_LIST = {"changes": ["swept_at"]}
ASKED = {"filled": "talk", "says": SAYS, "files": ["play/asked.jsonl"], "cases": [
    _get("chats?target=discord_1", **_LIST), _get("chats?target=discord_1", **_LIST), _get("chats", **_LIST), _get("chats?target=discord_1&fresh=true", **_LIST), _get("chats?target=discord_1&fresh=1", **_LIST),
    _get("chats?target=tiktok_2", **_LIST),
    _post("chats/reply", _of(int(ANN))), _get("chats?target=discord_1", **_LIST), _post("chats/reply", _of(ANN)), _post("chats/reply", _of(ROOM)), _get("chats?target=discord_1", **_LIST), _post("chats/reply", _TOK),
    _post("chats/cancel", _of(ANN)), _post("chats/cancel", _of(ROOM)),
    _post("chats/react", _of(ANN, mid=5001, emoji=" 🔥 ")), _post("chats/react", _of(ANN, mid="5001", emoji="🔥", remove=1)), _post("chats/react", _of(ROOM, mid="5001", emoji="x")), _post("chats/react", _of(ANN, mid="5001", emoji="🔥")), _post("chats/react", {**_TOK, "mid": "t-1", "emoji": "❤️"}),
    _post("chats/message", _of(ANN)), _post("chats/message", _of(ANN)), _post("chats/message", _of(ANN)),
    _post("chats/history", _of(ANN)), _post("chats/history", _of(ANN, limit="7")), _post("chats/history", _of(ANN, limit=9)), _post("chats/history", {**_TOK, "limit": 500}),
    _post("chats/search-discord", _of(ANN, words=[" café ", "", "x" * 120], has=["link", "what"], mine=False, before=NOW, sort="relevant", offset=25, cursor="123")), _post("chats/search-discord", _of(ANN, words=["a"], cursor="x")), _post("chats/search-discord", _of(ANN, after=5)), _post("chats/search-discord", _of(ANN, mine=True)),
    _post("chats/around", _of(BOB, mid="7004")), _post("chats/around", _of(BOB, mid="7009", dir="older", limit=3)), _post("chats/around", _of(BOB, mid="7001", dir="newer")), _post("chats/around", _of(BOB, dir="first")), _post("chats/around", _of(BOB, mid="7004")), _post("chats/around", _of(BOB, mid="7004", limit=5)),
    _post("chats/send", _of(int(ANN), text=" hey é ")), _post("chats/send", _of(ANN, text="", files=[{"name": "a.png", "data": "AAAA"}], reply_to=" 5001 ")), _post("chats/send", _of(ANN, text="x")), _post("chats/send", _of(ANN, text="x")), _post("chats/send", {**_TOK, "text": "tok", "reply_to": "t-1_é"}),
    _post("chats/ignore", _of(ANN)), _post("chats/ignore", _of(ANN)),
    _get("chats?target=discord_1&fresh=1", **_LIST), _post("chats/ignore/set", _of(int(ANN), ignored=True)), _get("chats?target=discord_1", **_LIST), _post("chats/ignore/set", _of(ANN, ignored=0)), _post("chats/ignore/set", _TOK), _get("chats?target=discord_1", **_LIST), _get("chats/ignored?target=discord_1"),
    ]}
MORE = {**ASKED, "cases": [
    _post("chats/reply-all", {"target": "discord_1"}), _post("chats/reply-all", {"target": "discord_1"}), _post("chats/reply-all", {}), _post("chats/reply-all", {"target": "tiktok_2"}),
    *(_get("friends?target=discord_1") for _ in range(5)), _get("friends?target=tiktok_2"), *(_get("chats/servers?target=discord_1") for _ in range(4)), _get("chats/servers?target=tiktok_2"),
    *(_get(f"chats/voice?guild=5&first={f}") for f in ("5,x,6", "", "", "")),
    _post("gifts/accept", {"target": "discord_1", "code": " abc ", "mid": 5, "user_id": ANN}), _post("gifts/accept", {"code": "abc"}),
    _post("friends/add", {"target": "discord_1", "username": " @@ann.b "}), _post("friends/add", {"username": "ann", "text": "é" * 2100}), _post("friends/add", {"target": "tiktok_2", "username": "ann", "text": " hi "}),
    _post("friends/accept", {"target": "discord_1", "user_id": ANN}), _post("friends/decline", {"target": "discord_1", "user_id": 5}), _post("friends/accept", {"target": "tiktok_2", "user_id": 5})]}

_AGAIN = {"mid": "m1", "uid": ANN, "t": "msg"}
_LINE = {"t": "live", "event": "comment", "name": "noah é", "text": "what camera?"}


def _then(*events):
    return {"ok": True, "happens": list(events)}


#: What the accounts say happened, in the order the questions below ask for it.
HAPPENS = {"discord_1": {
    # While it goes through its chats: newer than what it saw in them.
    "reply_check": [{**_WAITING, "happens": [{"t": "done", "uid": BOB}, {**_AGAIN, "text": "during", "snippet": "during", "ts": NOW + 1}]}, _WAITING],
    "chat_message": [
        _then({**_AGAIN, "text": "é", "snippet": "é", "ts": NOW + 2, "attachments": [1], "gift": {"code": "x"}}, {**_AGAIN, "mid": "m2"}, {"t": "state", "uid": ANN, "state": {"state": "typing", "at": 5}}),
        _then({"t": "state", "uid": ANN, "state": {"state": "failed"}}, {**_AGAIN, "mid": "m3", "ignored": 1}, {"t": "state", "uid": "99", "state": None}, {"t": "state", "uid": "nobody", "state": 1}),
        _then({"t": "msg", "uid": 7, "text": "new é", "mid": 8, "username": "seven", "kind": "x", "extra": 1}, {"t": "msg", "uid": "ch5", "kind": "server", "name": "Zed", "channel_id": 5, "author_id": 7, "where": "#é", "avatar": None}, {"t": "msg", "uid": ROOM, "kind": "server", "name": "Someone else", "author_id": 8}),
        _then({"t": "ignored", "uid": "7", "ignored": True}, {"t": "payload", "uid": "ch5", "text": "whole", "embeds": [1], "ts": 3}, {"t": "payload", "uid": "gone", "text": "x"}, {"t": "meta", "paused": 1, "cooldown_until": None}),
        _then({"t": "done", "uid": 7}, {"t": "done", "uid": "7"}, {"t": "what", "uid": ANN}, {"t": "typing", "uid": ANN, "at": 1}, {}, {"t": "meta"}, [1], {"t": "sent", "uid": ANN}, {"t": "attention", "what": "nothing"}),
        _then({"t": "call", "uid": 42, "call": {"state": "ringing", "name": "Mé", "since": 5}}, {"t": "call", "uid": "43", "call": {"state": "in_call", "uid": 1}}, {"t": "call", "uid": "44"}),
        _then({"t": "call", "uid": "42", "call": {"state": "in_call"}}, {"t": "call", "uid": "43", "call": None}, {"t": "ring", "uid": "9"}, {"t": "call_room", "dm": 1})]},
    "tiktok_2": {
        "react": [
            _then({"t": "live_state", "live": True}, _LINE, {"t": "live_say", "id": "a1", "to": "noah é", "text": "a canonet", "audio": []}, {"t": "live_said", "id": "a1"}),
            _then({"t": "visit_state", "on": True, "host": "mara_k", "name": "Mara é", "why": "chats"}, {**_LINE, "t": "visit", "host": "mara_k"}, {"t": "visit_say", "text": "hey mara!"}, {"t": "visit_said", "text": "hey mara!"}, {"t": "live_state"}),
            _then({"t": "visit_state", "host": "mara_k"}, *({**_LINE, "text": i} for i in range(90))), _then({"t": "visit_state", "on": 1, "host": 5}, {"t": "visit_say"})],
        "reply_check": [{"users": []}]}}


def _next(who):
    return _post("chats/message", _of(ANN)) if who == "discord_1" else _post("chats/react", {**_TOK, "mid": "t-1", "emoji": "x"})


_LIVE = {"changes": ["feed.*.at", "visit.since", "visit.feed.*.at"]}
LIVE = {"filled": "talk", "says": HAPPENS, "files": [], "cases": [
    # Before anyone asked for the list there is none to change.
    _get("live/tiktok_2", **_LIVE), *(q for _ in range(4) for q in (_next("tiktok_2"), _get("live/tiktok_2", **_LIVE))), _get("live/tiktok_1", **_LIVE), _get("chats?target=tiktok_2", **_LIST),
    _get("chats?target=discord_1", **_LIST), *(q for _ in range(7) for q in (_next("discord_1"), _get("chats?target=discord_1", **_LIST))), _get("chats?target=discord_1&fresh=1", **_LIST)]}

GROUPS = {"chats_live": LIVE, "chats_kept": KEPT, "chats_asked": ASKED, "chats_more": MORE}
