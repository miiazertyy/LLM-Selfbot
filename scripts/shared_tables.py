"""The lists both halves of the app have (docs/RUST_PORT.md), written for the Rust one from the Python one's.

    python scripts/shared_tables.py          write rust/src/control.json, devices.json, families.json, local.json, mail.json, manner.json, programs.json, providers.json,
                                             settings.json, speech.json and tools.json
    python scripts/shared_tables.py check    say whether they are up to date (tests/test_front.py does this)
"""
import asyncio
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
OUT = ROOT / "rust" / "src"
# Of the engine's refusals, the ones that say what it is: "I'm an AI", "je ne suis pas humain".
SAYS_WHAT = re.compile(r"\b(ai|ia|artificial|artificielle|language model|mod\u00e8le|just a (program|chat)|chatbot|virtual assistant|un assistant|robot|machine|programme|real person|"
                       r"vraie personne|human|humain|body|corps|feelings|sentiments)\b")


def one_a_line(value) -> str:
    """JSON a person can read a change of: an entry a line."""
    def line(v):
        return json.dumps(v, ensure_ascii=False)

    def part(v):
        if isinstance(v, dict):
            return "{\n" + ",\n".join(f"  {line(k)}: {line(x)}" for k, x in v.items()) + "\n}"
        return "[\n" + ",\n".join("  " + line(x) for x in v) + "\n]"
    return "{\n" + ",\n".join(f"{line(k)}: {part(v)}" for k, v in value.items()) + "\n}\n"


def tables() -> dict:
    from app.telegram_bot import commands
    from app.core import engine
    from app.core import update
    from app.utils import appchat, apptools, behavior, binaries, compat, credentials, device, groqmodels, languages, localai, localfix, mailcodes, personas, pictures, providers, socials, stealth, whatsleft
    from app.voice import onboard, speech, voices
    from app.web import descriptions as d, settings_io
    from app.web.routes.account_routes import PLATFORMS
    from app.web.routes.env_routes import KEY_FAMILIES
    from app.web.routes.system_routes import (_BROWSER_CANDIDATES, _BROWSER_ON_PATH, _EXPORT_SKIP_DIRS, _EXPORT_SKIP_SUFFIXES,
                                              _PUPPETEER_PATH_JS, LINKS)
    from app.web.schema import CONFIG_SCHEMA
    built_in = providers._BUILT_IN
    own = {p["env"] for p in built_in if p["env"]}
    # Whose voices are a list here. The rest are asked for theirs, or say none.
    listed = {p["id"]: rows for p in built_in if p["id"] not in ("cartesia", "fish", "elevenlabs") for rows in [asyncio.run(speech.voices(p["id"]))["voices"]] if rows}
    local = os.environ.get("LOCALAPPDATA") or "%LOCALAPPDATA%"      # Windows puts this person's own in as it reads the list
    return {
        "control.json": one_a_line({"groups": commands.as_json(), "help": {"discord": commands.help_lines(), "others": commands.help_lines(False)}}),
        "devices.json": one_a_line({
            "devices": device.DEVICES, "assets": update._NAMES, "features": compat.FEATURES, "links": LINKS,
            "left_out": {"folders": sorted(_EXPORT_SKIP_DIRS), "endings": sorted(e[1:] for e in _EXPORT_SKIP_SUFFIXES)},
            "fetched": {"ffmpeg": binaries.FFMPEG_WIN_URL, "opus": binaries.PYOGG_JSON_URL}}),
        "families.json": one_a_line({
            "examples": sorted(credentials._KNOWN),
            "families": {name: {"prefix": f["prefix"], "label": f["label"], "secret": f.get("secret", True),
                                "extras": f.get("extras", []), "provider": f["prefix"] in own}
                         for name, f in KEY_FAMILIES.items()},
            "slots": PLATFORMS}),
        "local.json": one_a_line({"servers": localai.KNOWN_SERVERS, "sizes": list(localfix.QUANTS),
                                  "on_board": [{"id": onboard.PREFIX + k, "job": m["job"], "name": m["name"], "folder": m["folder"]}
                                               for k, m in onboard.MODELS.items()]}),
        "mail.json": one_a_line({"services": [{"domains": domains, "server": server, "note": note} for domains, server, note in mailcodes._KNOWN],
                                 "goes_to": [list(p) for p in mailcodes._BY_MX]}),
        "manner.json": one_a_line({
            "languages": languages.LANGUAGE_NAMES, "emoji": behavior.DEFAULT_REACTION_EMOJI, "effects": engine.IMESSAGE_EFFECTS,
            # The Rust app never swaps a reply that says what it is for another one: those are a list of their own.
            "refuses": [p for p in dict.fromkeys(engine.REFUSAL_PHRASES) if not SAYS_WHAT.search(p)],
            "says_what": [p for p in dict.fromkeys(engine.REFUSAL_PHRASES) if SAYS_WHAT.search(p)],
            "refusing": [p.pattern for p in engine._REFUSAL_PATTERNS], "refusal": [engine._BARE_REFUSAL.pattern],
            "picture": [p.pattern for p in pictures._PICTURE_REQUEST_PATTERNS],
            "video": [p.pattern for p in pictures._VIDEO_REQUEST_PATTERNS], "call": [pictures._CALL.pattern],
        }),
        "programs.json": one_a_line({"browsers": {system: [(name, at.replace(local, "%LOCALAPPDATA%")) for name, at in all_] for system, all_ in _BROWSER_CANDIDATES.items()},
                                     "on_path": _BROWSER_ON_PATH, "puppeteer": [_PUPPETEER_PATH_JS]}),
        "providers.json": one_a_line({
            "providers": [{**p, "cost": providers.COST[p["id"]][0], "cost_note": providers.COST[p["id"]][1]} for p in built_in],
            "jobs": {name: {**job, "default": providers.DEFAULTS[name]} for name, job in providers.JOBS.items()},
            "names": {"not_chat": providers._NOT_CHAT, "vision": providers._VISION, "stt": providers._STT, "tts": providers._TTS},
            "groq": {name: sorted(caps) for name, caps in groqmodels.CAPABILITIES.items()},
            "groq_names": [[sorted(names), sorted(caps)] for names, caps in groqmodels._NAME_RULES],
            "speech": {p["id"]: speech.models_for(p["id"]) for p in built_in if speech.models_for(p["id"])},
            "consoles": whatsleft.CONSOLES,
            "silent": whatsleft.SILENT}),
        "settings.json": one_a_line({
            "schema": CONFIG_SCHEMA,
            "descriptions": d.DESCRIPTIONS,
            "labels": d.LABELS,
            "units": d.UNITS,
            "sections": sorted(d._SECTIONS.items(), key=lambda kv: -len(kv[0])),
            "common": sorted(d.COMMON),
            "restart": sorted(d._NEEDS_RESTART),
            "hidden": sorted(d.HIDDEN),
            "generic": sorted(d._GENERIC_LEAVES),
            "global_only": list(personas.GLOBAL_ONLY),
            "socials": {name: socials._SERVICE.get(name, name) for name in socials.SOCIALS},
            "whole": sorted(settings_io.TABLES),
            "personal": settings_io.PERSONAL,
            "careful": settings_io.CAREFUL,
            "names": settings_io._NAMES}),
        "speech.json": one_a_line({
            "urls": speech.URLS,
            "hears": speech.HEARS,
            "speaks": speech.SPEAKS,
            "models": {job: {p["id"]: m for p in built_in if (m := speech.default_model(job, p["id"]))} for job in ("stt", "tts")},
            "voice": speech.DEFAULT_VOICE,
            "voices": listed,
            "realtime": {pid: voices._rows(pairs) for pid, pairs in voices.REALTIME_VOICES.items()},
            "near": [{"id": name, "sid": n, "about": about} for name, n, about in onboard.VOICES],
            "words": onboard._WORDS}),
        "tools.json": one_a_line({
            "tools": apptools.TOOLS,
            "mcp": {"instructions": apptools.INSTRUCTIONS},
            "why": {name: getattr(apptools, name) for name in ("SECRET", "WHERE", "SERVICE", "CAREFUL", "PUBLIC", "REACH", "DRY_RUN")},
            "like": {"public": apptools._PUBLIC_KEYS.pattern, "where": apptools._WHERE_KEYS.pattern, "narrowing": apptools._NARROWING.pattern},
            "public_parts": list(stealth.PUBLIC_PARTS),
            "reach": sorted(apptools._REACH_KEYS),
            "switches": sorted(socials.SWITCHES),
            # What the Ask box is told, with real tools and without, and what comes after either on a persona's own page.
            "ask": {"native": appchat.instructions(), "written": appchat.instructions(native=False),
                    "persona": appchat.instructions("{NAME}").removeprefix(appchat.instructions()),
                    "nudge": appchat.NUDGE, "too_long": appchat.TOO_LONG},
            "palette": personas.PALETTE,
            "themes": personas.THEMES}),
    }


if __name__ == "__main__":
    stale = [n for n, text in tables().items() if not (OUT / n).is_file() or (OUT / n).read_text(encoding="utf-8") != text]
    if sys.argv[1:] != ["check"]:
        for n, text in tables().items():
            (OUT / n).write_text(text, encoding="utf-8", newline="\n")
    print(f"{'out of date' if sys.argv[1:] == ['check'] else 'written'}: {', '.join(stale) or 'nothing'}")
    sys.exit(1 if stale and sys.argv[1:] == ["check"] else 0)
