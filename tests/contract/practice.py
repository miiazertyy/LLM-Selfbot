"""The LIVE to practise on (app/web/routes/livedemo_routes.py), for contract.py: who goes live, what its chat gets for an answer, the
answer out loud, and what is on its screen. What its model is told is not looked at here: a clock is in it, and Python's is the real one."""
from nearby import FILES
from sent import SENT

PANEL = {"X-LLMSelfbot": "1"}
_TALKS = {"replies": [{"provider": "mistral", "model": "talk-parrot"}], "tts": [{"provider": "groq", "model": "canopylabs/orpheus-v1-english"}]}
_CALM = {"bot.mood.enabled": False, "bot.typo_chance": 0, "bot.models": _TALKS, "bot.tts.enabled": True, "tiktok.live": {"per_minute": 3, "topic": " tea  time ", "tone": "hype", "made_up": 1}}
# On the page, and saved nowhere.
FAST = {"per_minute": 30, "viewer_cooldown": 0, "max_per_viewer": 50, "reply_delay": 0}


def fill() -> None:
    from app.utils.paths import DATA_DIR
    (DATA_DIR / "config" / ".env").write_bytes(FILES["voices"] + b"TIKTOK_USERNAME_1=made.up.tt\nTIKTOK_USERNAME_2=made.up.tt2\n")


def _get(path, **k):
    return {"path": f"/api/live-demo{path}", **k}


def _post(path, send=None, **k):
    return {"method": "POST", "path": f"/api/live-demo/{path}", "send": send, **k}


def _says(event, name="", text="", persona="", live=None, **k):
    return _post("answer", {"event": event, "name": name, "text": text, "persona": persona, "live": {**FAST, **(live or {})}}, changes=["id"], **k)


def _put(what, name="", persona="zoe", field="file", **k):
    return _post(f"screen?persona={persona}", (field, name or what.replace("_", "."), SENT[what]), **{"headers": PANEL, "changes": ["version"], **k})


def _own(persona, key, value):
    return {"method": "POST", "path": "/api/config/field", "send": {"key": key, "value": value, "persona": persona}}


def _screen(persona="zoe", **k):
    return _get(f"/screen?persona={persona}", **{"changes": ["version"], **k})


def _shown(persona="zoe", more="", **k):
    return _get(f"/screen/file?persona={persona}{more}", heads=["cache-control", "x-content-type-options"], **k)


# One that is made into another kind comes out as big as whoever wrote it makes it.
OTHER = {"changes": ["version", "size"]}
_AGAIN = _post("start")
_MADE_UP = "0a" * 16
LIVE = {"filled": "practice", "set": _CALM, "files": ["config/tiktok_people*"], "cases": [
    # One of them has voices off, and another model.
    _own("zoe", "bot.tts.enabled", False), _own("max", "bot.models", {"replies": [{"provider": "mistral", "model": "talk-a"}], "tts": _TALKS["tts"]}),
    *[_get(q, changes=["host.avatar"]) for q in ("", "?persona=zoe", "?persona=max", "?persona=default", "?persona=nobody", "?persona=../x")], _AGAIN,
    # Everything that can happen, as it does with what is saved, and with what is on the page.
    *[_says(*x) for x in (("comment", "Sam é", "where are you from? say:from Paris"), ("comment", " ", "hi say:hello you"), ("gift", "Kim", "Galaxy say:thank you"), ("follow", "Kim", ""), ("comment", "Sam", "  "), ("comment", "Sam", "❤️ 1"),
                          ("join", "Kim", ""), ("share", "Kim", "say:thanks for the share"), ("like", "Kim", ""), ("quiet", "", ""), ("nothing", "Sam", "hi"), ("", "", ""))],
    *[_says(*x) for x in (("quiet", "", "", "", {"fill_silence": True}), ("join", "Kim", "say:hey", "", {"greet_joins": 1, "tone": "chill"}), ("gift", "Kim", "Rose", "", {"gift_min_coins": 10}), ("gift", "Kim", "Rose", "", {"thank_gifts": False}),
                          ("comment", "Sam", "a bad word say:x", "", {"blocked_words": "word, other"}), ("comment", "@Sam", "hi say:x", "", {"ignore_viewers": ["sam"]}), ("comment", "Sam", "nice hat say:x", "", {"answer_mode": "questions"}),
                          # By its own name, its handle and the persona's.
                          *(("comment", "Sam", f"{who} say:it is me", p, {"answer_mode": "named"}) for who, p in (("hey zoé", ""), ("made.up.tt", ""), ("hey max", ""), ("hey max", "max"), ("made.up.tt", "max"), ("hi all", "zoe"))),
                          ("comment", "S" * 60, "é" * 320 + "say:cut off"), ("comment", "Sam", "long say:" + " ".join(f"word{i}" for i in range(40)), "", {"max_words": 5}), ("comment", "Sam", "lines say:one\ntwo"),
                          ("comment", "Sam", "bonjour say:salut", "max", {"language": "persona", "topic": "é", "emoji": False, "use_names": False, "tone": "sweet"}))],
    _AGAIN, _post("answer", {"event": "comment", "text": "hi say:nobody set anything"}, changes=["id"]), _post("answer", {}),
    # As often as the settings say, and from the start again in a new one.
    _AGAIN, *[_says("comment", n, "hi say:yes", "", {"per_minute": 2, "viewer_cooldown": 600}) for n in ("Sam", "sam", "Kim", "Bea")], _AGAIN, *[_says("comment", "Sam", "hi say:yes", "", {"max_per_viewer": 1}) for _ in range(2)],
    # Out loud.
    _AGAIN, _says("comment", "Sam", "hi say:for zoe voices are off", "zoe", keep={"line": "id"}), _post("voice", {"id": "<line>"}), _says("comment", "Kim", "hi say:a line of its own", "default", {"read_comment": True}, keep={"line": "id"}), _post("voice", {"id": "<line>"}, changes=["audio.*"], keep={"first": "audio.0", "second": "audio.1"}),
    *[_get(f"/audio/<{w}>", heads=["cache-control"]) for w in ("first", "second")],
    *[_get(f"/audio/{n}") for n in (f"demo_{_MADE_UP}_0.wav", f"1_{_MADE_UP}_0.wav", f"demo_{_MADE_UP}_123.wav", "demo_x_0.wav", "..%5Cconfig.yaml")],
    *[_post("voice", {"id": i}) for i in (_MADE_UP, "", None)], _post("voice", {}), _AGAIN, _post("voice", {"id": "<line>"}),
    # Its screen.
    _screen(), _shown(), *[_screen(p) for p in ("default", "nobody", "", "..%2Fzoe")], _put("png", headers={}), _put("png", headers={**PANEL, "Origin": "https://elsewhere.example"}), _put("png", headers={**PANEL, "Origin": "null"}), _screen(),
    *[c for w, n in (("png", "One é.PNG"), ("side_heic", "x.HEIC"), ("moves_gif", ""), ("bmp", "")) for c in (_put(w, n, **OTHER), _screen(**OTHER), _shown(body="picture"), _shown(more="&still=1"))], _screen("max"), _put("jpg", persona="default"), _screen("default"),
    *[_put(w, n) for w, n in (("words", "a.jpg"), ("nothing", "a.png"), ("half_png", ""), ("zip", "a.zip"))], _put("png", persona="nobody"), _put("png", persona=""), _put("png", field="other"), _screen(**OTHER), _shown("nobody"), _shown(more="&still=perhaps"),
    *[{"method": "DELETE", "path": f"/api/live-demo/screen?persona={p}", **k} for p, k in (("zoe", {}), ("nobody", {"headers": PANEL}), ("zoe", {"headers": PANEL}), ("zoe", {"headers": PANEL}))], _screen(), _shown(), _screen("default")]}
# Nothing to write with, nothing to speak with, and no account.
ALONE = {"has": {"config/.env": "nothing"}, "cases": [
    _get("", changes=["host.avatar"]), _get("?persona=zoe", changes=["host.avatar"]), _says("comment", "Sam", "hi"), _says("comment", "Sam", " ")]}
# A model, and no voice: there is none, or it is switched off.
MUTE = {"has": {"config/.env": "only_mistral"}, "set": {**_CALM, "bot.models": {"replies": _TALKS["replies"]}}, "cases": [
    _get(""), _says("comment", "Sam", "hi say:only written", keep={"line": "id"}), _post("voice", {"id": "<line>"})]}
FILM = {"near": {"programs": ["ffmpeg", "ffprobe"], "there": []}, "files": ["cache/convert/*"], "cases": [
    *[c for w, n in (("clip", "My clip é.mov"), ("big", "x.avi")) for c in (_put(w, n), _screen(), _shown(), _shown(more="&still=true", body="picture"))], _get("/screen/file?persona=zoe", headers={"Range": "bytes=2-5"}, heads=["content-range"]),
    *[_put(w, "x.mp4") for w in ("breaks", "song", "torn")], _screen(), _put("flat_png", "x.png"), _screen(), _shown(more="&still=true")]}
AS_IT_IS = {"near": {"programs": [], "there": []}, "files": ["cache/convert/*"], "cases": [
    *[c for n in ("a.mp4", "b.M4V", "c.webm", "d.mov", "e") for c in (_put("clip", n), _screen(), _shown())], _shown(more="&still=true")]}

GROUPS = {"practice": LIVE, "practice_alone": ALONE, "practice_mute": MUTE, "practice_film": FILM, "practice_as_it_is": AS_IT_IS}
