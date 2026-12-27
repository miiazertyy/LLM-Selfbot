"""app/web/envfile.py - read/write config/.env. Shared by the secrets editor and the account manager, both of which change the same file. Reading is plain; writing preserves comments, blank lines and key order, and always leaves a .env.bak behind."""

import os
import re
import shutil

from app.utils.paths import DATA_DIR

ENV_PATH = DATA_DIR / "config" / ".env"

SECRET_KEYS = re.compile(
    r"^(DISCORD_TOKEN(?:_\d+)?|(?:DISCORD|SNAP|TIKTOK|INSTAGRAM|X|REDDIT|WHATSAPP|TELEGRAM|MINECRAFT)_PROXY(?:_\d+)?|GROQ_API_KEY(?:_\d+)?|"
    # every provider on the Models tab keeps its key as <NAME>_API_KEY
    r"[A-Z][A-Z0-9_]*_API_KEY(?:_\d+)?|"
    r"TELEGRAM_BOT_TOKEN|TELEGRAM_SESSION(?:_\d+)?|TELEGRAM_API_HASH(?:_\d+)?|SNAP_PASSWORD(?:_\d+)?|"
    # Anything named as a secret is one, whoever added it: Instagram's password and 2FA key were shown in full on
    # the Keys page until this line, and a Minecraft account's server passwords (MINECRAFT_PASSWORD_<NAME>__<SERVER>)
    # would have been too.
    r"[A-Z0-9_]*(?:PASSWORD|TOTP|SECRET|TOKEN)[A-Z0-9_]*)$"
)


def mask(value: str) -> str:
    if not value or not value.strip():
        return ""
    if len(value) <= 8:
        return "••••"
    return f"{value[:4]}…{value[-4:]}"


# Every secrets, env and account endpoint calls read_env(), and several call it more than once per request, so the file was re-read and re-parsed constantly. Keyed on mtime+size, the same way helpers.load_config() caches config.yaml.
_env_cache = {"key": None, "value": {}}
# Every key the file has had while this ran: what reload_into_process may take out of the environment again.
_seen: set = set()


def _parse_env(text: str) -> dict:
    out = {}
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, _, val = line.partition("=")
        out[key.strip()] = val.strip()
    return out


def read_env() -> dict:
    """The parsed .env, cached until the file changes. Returns a copy: callers mutate what they get back before handing it to write_env(), and handing out the cached dict itself would let one caller's edits leak into the next reader."""
    try:
        st = ENV_PATH.stat()
        key = (st.st_mtime_ns, st.st_size)
    except OSError:
        _env_cache["key"] = None
        _env_cache["value"] = {}
        return {}

    if key != _env_cache["key"]:
        try:
            _env_cache["value"] = _parse_env(ENV_PATH.read_text(encoding="utf-8"))
            _env_cache["key"] = key
            _seen.update(_env_cache["value"])
        except OSError:
            return {}
    return dict(_env_cache["value"])


def write_env(values: dict):
    """Rewrite .env in place, preserving comments, blank lines and ordering. An early version wrote only the parsed key/value pairs, which erased every comment in the file the first time secrets were saved from the UI."""
    ENV_PATH.parent.mkdir(parents=True, exist_ok=True)
    # The next read_env() re-stats and sees the new mtime, so the cache cannot go stale across a write. Cleared anyway: mtime granularity on Windows is coarse enough that a write inside the same tick could otherwise be missed.
    _env_cache["key"] = None
    if ENV_PATH.exists():
        shutil.copyfile(ENV_PATH, ENV_PATH.parent / ".env.bak")

    remaining = dict(values)
    out = []
    if ENV_PATH.exists():
        for line in ENV_PATH.read_text(encoding="utf-8").splitlines():
            stripped = line.strip()
            if not stripped or stripped.startswith("#") or "=" not in stripped:
                out.append(line)
                continue
            key = stripped.partition("=")[0].strip()
            if key in remaining:
                out.append(f"{key}={remaining.pop(key)}")
            # A key dropped from `values` is removed from the file.
    for key, val in remaining.items():          # newly added keys
        out.append(f"{key}={val}")
    ENV_PATH.write_text("\n".join(out).rstrip("\n") + "\n", encoding="utf-8")


def reload_into_process(values: dict | None = None):
    """Make .env changes visible to this process immediately. The account counters read os.environ, so without this a token added from the UI would not appear until the supervisor was restarted. Keys that were deleted from the file are removed from the environment too: a TikTok account taken out went on being counted until a restart, its name still there."""
    values = read_env() if values is None else values
    managed = {k for k in os.environ if k in _seen or SECRET_KEYS.match(k)
               or k.startswith(("DISCORD_TOKEN", "DISCORD_PROXY",
                                "SNAP_USERNAME", "SNAP_PASSWORD"))}
    for key in managed - set(values):
        os.environ.pop(key, None)
    for key, val in values.items():
        os.environ[key] = val
