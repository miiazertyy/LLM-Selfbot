"""app/utils/ai.py on the made-up internet, for ai_check.py: a JSON line in is something to do, a line out is what came of it."""
import asyncio
import base64
import contextlib
import json
import os
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent.parent))
import elsewhere  # noqa: E402,F401
import yaml  # noqa: E402
from app.utils import ai, helpers, providers, tts, tts_trigger  # noqa: E402
from app.utils.paths import DATA_DIR  # noqa: E402
from app.voice import audio, speech  # noqa: E402
from app.voice.speak import Speaker  # noqa: E402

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
    (FOLDER / "config.yaml").write_text(yaml.safe_dump(config, allow_unicode=True, sort_keys=False), encoding="utf-8")
    (FOLDER / ".env").write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8")
    helpers.invalidate_config_cache()
    providers._key_rest.clear()
    for kept in (ai._resting, ai._no_sampling, ai._wont_load, ai._said, ai._provider_clients, speech._fetched, tts._tts_clients):
        kept.clear()
    tts._client = None
    ai._initialised = False


def heard(pcm, rate):
    return [rate, base64.b64encode(pcm).decode()]


def mono(data):
    pcm, rate, channels = audio.read_wav(data)
    return audio.to_mono(pcm, channels), rate


async def do(what, a):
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
