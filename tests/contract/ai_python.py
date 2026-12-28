"""app/utils/ai.py on the made-up internet, for ai_check.py: a JSON line in is something to do, a line out is what came of it."""
import asyncio
import base64
import contextlib
import json
import os
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent.parent))
import elsewhere  # noqa: E402,F401

# The made-up time goes on from where it is, as in the Rust half.
_now, _began = time.time, time.time()
time.time = lambda: float(os.environ["LLMSELFBOT_NOW"]) + _now() - _began
import yaml  # noqa: E402
from app.core import engine  # noqa: E402
from app.platforms.minecraft import link  # noqa: E402
from app.utils import ai, helpers, logger, mood, pictures, providers, tts, tts_trigger  # noqa: E402
from app.utils.paths import DATA_DIR  # noqa: E402
from app.utils.web import agent, browser, freetime, guard, journal, links, lookup, page, search  # noqa: E402
from app.voice import audio, speech  # noqa: E402
from app.voice.speak import Speaker  # noqa: E402
from luck import Luck  # noqa: E402

counting = ThreadPoolExecutor(2)  # where usage.py writes down what was used
FOLDER, OUT, had = DATA_DIR / "config", sys.stdout, set()


async def _hook(_ctx, error, is_ratelimit=False):
    """Goes out through Chrome's own TLS, which can't be sent here."""

ai.webhook_log = _hook


def new(config, env):
    for name in had:
        os.environ.pop(name, None)
    had.clear()
    had.update(env)
    os.environ.update(env)  # as a runner reads them when it starts
    (FOLDER / "config.yaml").write_text(yaml.safe_dump(config, allow_unicode=True, sort_keys=False), encoding="utf-8")
    (FOLDER / ".env").write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8")
    helpers.invalidate_config_cache()
    providers._key_rest.clear()
    for kept in (ai._resting, ai._no_sampling, ai._wont_load, ai._said, ai._provider_clients, speech._fetched, tts._tts_clients):
        kept.clear()
    tts._client = None
    ai._initialised = False
    if browser._helper:
        browser._helper.stop()
    browser._helper, browser._broken_until, search._google_rested_until, search._google_strikes = None, 0, 0, 0
    for kept in (lookup._stamps, lookup._busy, links._seen, lines):
        kept.clear()


class Then(helpers.datetime):
    """What time it is in Paris, at the made-up time."""
    @classmethod
    def now(cls, tz=None):
        return cls.fromtimestamp(time.time(), tz)

helpers.datetime = agent.datetime = freetime.datetime = Then

# What the web's part of the app says of what it does.
lines = []
logger.log_system = lambda text: lines.append(f"\u2699 {text}")
logger.log_thinking = lambda text, by: lines.append(f"Thinking ({by})\n{text}")


def speak_as(account, luck):
    """The runner of this account, just started."""
    os.environ["LLMSELFBOT_ACCOUNT"] = account
    engine.random = pictures.random = mood.random = Luck(luck)
    mood.current_mood = "chill"
    for kept in (engine._memory_cache, engine._lang_cache, engine.message_history, pictures._last_sent):
        kept.clear()


async def message(a):
    looked = []
    x = {"no_web": True, **a.get("extra", {}), "on_lookup": looked.append}
    said = await engine.generate_ai_response(engine.IncomingMessage(a["on"], a["who"], a["name"], a["channel"], a["text"], a.get("picture"), a.get("private", True), a.get("waited", 0), x))
    await asyncio.gather(*engine._memory_tasks)
    sent = None if said is None else [said, x.get("react"), x.get("effect"), x.get("picture_to_send") and Path(x["picture_to_send"]).name]
    return [sent, engine.get_history(a["who"], a["channel"]), engine.has_pending(a["who"], a["channel"]), looked]


def waiting(text):
    for t in ("hey", text):
        engine.add_user_message("w", "c", t)
    return [engine.has_pending("w", "c"), engine.pop_pending_user_messages("w", "c"), engine.has_pending("w", "c"), engine.get_history("w", "c")]


def looks_like(t):
    said, effect = engine.take_effect(t)
    return [engine.is_refusal(t), pictures.is_picture_request(t), pictures.is_video_request(t), [said, effect or None], link.take_tags(t)]


def heard(pcm, rate):
    return [rate, base64.b64encode(pcm).decode()]


def mono(data):
    pcm, rate, channels = audio.read_wav(data)
    return audio.to_mono(pcm, channels), rate


def as_page(p):
    # One that was cut off has a name of its own in Python.
    return [p.url, p.title, p.site, p.description, p.text, p.links, p.error.replace("ChunkedEncodingError", "ConnectionError"), p.blocked]


async def goes(url):
    try:
        await guard.check(url)
    except guard.Blocked as e:
        return str(e)


async def online(what, a):
    """The web (app/utils/web)."""
    if what == "goes":
        return [await goes(u) for u in a["all"]]
    if what == "page":
        return as_page(await page.fetch(a["url"]))
    if what == "read":
        return [as_page(page.extract(t, a["url"])) for t in a["all"]]
    if what == "actions":
        return [agent.parse_action(t) for t in a["all"]]
    if what == "marks":
        return [[lookup.marker(t), lookup.strip(t), links.links_in(t)] for t in a["all"]]
    if what == "enrich":
        return await links.enrich(a["text"])
    if what == "free":
        kept = await freetime.browse(a["persona"])
        return [kept.get("saw", kept.get("reason")), freetime.now_state["steps"], freetime.now_state["busy"], [e | {"ts": 0} for e in journal.entries(a["persona"])]]
    if what == "answer":
        looked = []
        turn = lookup.Turn(a["who"], a["talk"], a["about"], looked.append)
        return [await turn.answer(lambda how: ai.generate_response(a["about"], how), "be nice"), looked]
    tab = await browser.session()
    try:
        if what == "search":
            found, who = await search.search(a["q"], a.get("n", 6), tab, a.get("with"))
            return [[[r.title, r.url, r.snippet] for r in found], who]
        if what == "research":
            f = await agent.research(a["task"], a.get("about", ""), tab)
            return [f.answer, f.sources, f.steps]
        f = await agent.wander(a["name"], a["text"], a["lately"], tab)
        return [f.saw, f.steps, f.sources]
    finally:
        await browser.release(tab)


async def do(what, a):
    if what in ("goes", "page", "read", "actions", "marks", "enrich", "free", "answer", "search", "research", "wander"):
        return await online(what, a)
    if what == "said":
        said = [line for line in lines if "runner updated from this build" not in line]
        lines.clear()
        return said
    if what == "note":
        got = await tts.generate_voice_message(a["text"])
        return got and [heard(*mono(w)) for w in got]
    if what == "line":
        who = Speaker.for_call(calls=a["calls"])
        out = heard(*await who.say(a["text"]))
        return [*out, who.failed if "Error code" not in who.failed else "the SDK's words"]
    if what == "voices":
        return await speech.voices(a["provider"], a.get("model", ""))
    if what == "wants":
        return [tts_trigger.is_tts_request(t) for t in a["all"]]
    if what == "sound":
        pcm, rate = mono(base64.b64decode(a["wav"]))
        return heard(audio.resample(pcm, rate, a["to"]), a["to"])
    if what == "reply":
        return await ai.generate_response(a.get("prompt"), a["instructions"], a.get("history"), a.get("max_tokens"))
    if what == "together":
        return sorted(await asyncio.gather(*(ai.generate_response("hi", "be nice") for _ in range(a["n"]))))
    if what == "remember":
        return await ai.extract_memory(a["said"], a["answered"], a.get("known"))
    if what == "forget":
        return await ai.detect_memory_deletion(a["said"], a["known"])
    if what == "language":
        return await ai.detect_language(a["history"], a["now"])
    if what == "shorten":
        return await ai.summarize_history(a["history"], a["instructions"])
    if what == "summary":
        return await ai.summarize_conversation(a["lines"], a["their"], a["length"], a["language"])
    if what == "condense":
        return await ai.condense(a["prompt"], a["instructions"], a["max_tokens"])
    if what == "nudge":
        return await ai.generate_nudge(a["said"], a["days"], a["instructions"])
    if what == "web":
        return await ai.web_completion(a["messages"])
    if what == "hear":
        return await ai.transcribe_voice(base64.b64decode(a["sound"]), a["name"])
    if what == "picture":
        talk = a.get("history") or []
        was = talk[-1] if talk else None
        said = await ai.generate_response_image(a["prompt"], a["instructions"], a["url"], talk or None)
        return [said, talk[-1]["content"] if talk and talk[-1] is not was else None]
    if what == "look":
        return await ai.answer_to_picture(a["prompt"], a["instructions"], a["url"])
    if what == "nobody":
        return ai.unavailable_now()
    if what == "settle":
        global counting
        counting.shutdown()
        counting = ThreadPoolExecutor(2)
        return asyncio.get_running_loop().set_default_executor(counting)
    if what == "rested":
        return ai.reset_client_index()
    raise SystemExit(what)


async def main():
    asyncio.get_running_loop().set_default_executor(counting)
    for line in sys.stdin:
        what, a = json.loads(line)
        if what == "new":
            new(a["config"], a["env"])
            out = None
        elif what == "as":
            out = speak_as(**a)
        elif what == "message":
            out = await message(a)
        elif what == "waiting":
            out = waiting(**a)
        elif what == "refuses":
            out = [looks_like(t) for t in a["all"]]
        else:
            try:
                out = {"ok": await do(what, a)}
            except Exception as e:
                large = isinstance(e, ai.RequestTooLarge) or ai.is_request_too_large(e)
                out = {"no": "too large: " + ai.explain_too_large(e) if large else str(e) if isinstance(e, (ai.ModelWontLoad, RuntimeError)) else "limited" if ai._is_rate_limit(e) else "failed"}
        OUT.write(json.dumps(out) + "\n")
        OUT.flush()


with contextlib.redirect_stdout(sys.stderr):
    asyncio.run(main())
