"""Providers someone added themselves, next to the built-in ones.

Anything that speaks OpenAI's API can be one: a service the app does not know yet, a gateway at work, a friend's
server. Each is a name, an address and what it can do, kept in bot.providers in config.yaml:

    providers:
      - id: own-my-server
        name: My server
        base_url: https://ai.example.com/v1
        jobs: [chat, vision]        # chat, vision, stt, tts
        key_header: ""              # empty: "Authorization: Bearer <key>". A name (x-api-key): the bare key in it
        no_key: false               # true: it wants no key
        models: []                  # names it does not list itself
        color: "#7c9cff"

Its key and its extra headers are secrets, so they are in .env with every other key (OWNMYSERVER_API_KEY,
OWNMYSERVER_SECRET_HEADERS) and never in a settings file someone might share. providers.set_own() puts these rows in
the same list as the built-in ones, so replies, pictures, hearing, speaking, usage and the pickers all treat them the
same way.
"""
import ipaddress
import json
import re
import urllib.error
import urllib.parse

JOBS = ("chat", "vision", "stt", "tts")
MAX = 30
#: What stands in for the key of a provider that wants none: the libraries refuse to send nothing at all.
NO_KEY = "none"

_COLOR = re.compile(r"^#[0-9a-fA-F]{6}$")
_HEADER = re.compile(r"^[A-Za-z0-9!#$%&'*+.^_`|~-]{1,64}$")
_ID = re.compile(r"^own-[a-z0-9]+(?:-[a-z0-9]+)*$")
#: Ends people paste along with the address, straight from a provider's own example.
_TAILS = ("/chat/completions", "/completions", "/responses", "/embeddings", "/models", "/audio/speech",
          "/audio/transcriptions")
#: Headers that are not a person's to set: they would break the request, or say it is somebody else's.
_TAKEN = {"host", "content-length", "content-type", "transfer-encoding", "connection"}


def env_stem(pid: str) -> str:
    """OWNMYSERVER for own-my-server: the name its lines in .env start with."""
    return re.sub(r"[^A-Z0-9]", "", pid.upper())


def new_id(name: str, taken) -> str:
    """own-my-server for "My server", never one in use, nor one whose lines in .env would be another's."""
    slug = re.sub(r"[^a-z0-9]+", "-", (name or "").lower()).strip("-")[:32].strip("-") or "provider"
    stems = {env_stem(t) for t in taken}
    pid, n = f"own-{slug}", 2
    # "-x2": a bare number would make own-ai2 and own-ai-2 the same name in .env.
    while env_stem(pid) in stems:
        pid, n = f"own-{slug}-x{n}", n + 1
    return pid


def clean_url(raw) -> str:
    """The address as it is kept, or ValueError with what is wrong with it."""
    url = str(raw or "").strip()
    if not url:
        raise ValueError("The address is missing.")
    if any(c.isspace() for c in url):
        raise ValueError("An address has no spaces in it.")
    if "://" not in url:
        host = urllib.parse.urlsplit("//" + url).hostname or ""
        url = ("http://" if on_this_network(host) else "https://") + url
    try:
        parts = urllib.parse.urlsplit(url)
        host, _port = parts.hostname, parts.port
    except ValueError:
        raise ValueError("That is not an address.") from None
    if parts.scheme not in ("http", "https"):
        raise ValueError("The address has to start with http:// or https://.")
    if not host:
        raise ValueError("That is not an address.")
    if parts.username or parts.password:
        raise ValueError("Leave the key out of the address: it has its own box.")
    path = parts.path.rstrip("/")
    for tail in _TAILS:
        if path.lower().endswith(tail):
            path = path[:-len(tail)]
            break
    return urllib.parse.urlunsplit((parts.scheme, parts.netloc, path.rstrip("/"), "", ""))


def on_this_network(host: str) -> bool:
    """This computer or one next to it, where a server rarely has a certificate."""
    host = (host or "").lower()
    if host in ("localhost", "") or host.endswith((".local", ".lan", ".home", ".internal")) or \
            ("." not in host and ":" not in host):
        return True
    try:
        ip = ipaddress.ip_address(host)
    except ValueError:
        return False
    # 100.64.0.0/10 is Tailscale's, which encrypts everything itself.
    return ip.is_private or ip.is_loopback or ip.is_link_local or \
        (ip.version == 4 and ip in ipaddress.ip_network("100.64.0.0/10"))


def in_the_open(url: str) -> bool:
    """Whether the key and every message would cross the internet unencrypted."""
    parts = urllib.parse.urlsplit(url or "")
    return parts.scheme == "http" and not on_this_network(parts.hostname or "")


def clean_headers(raw) -> dict:
    """{name: value} out of what the form sent, or ValueError."""
    out = {}
    for name, value in (raw or {}).items() if isinstance(raw, dict) else []:
        name, value = str(name).strip(), str(value).strip()
        if not name:
            continue
        if not _HEADER.match(name):
            raise ValueError(f"\"{name[:40]}\" cannot be a header's name.")
        if name.lower() in _TAKEN:
            raise ValueError(f"{name} is set by the app itself.")
        if any(ord(c) < 32 or ord(c) > 126 for c in value) or len(value) > 2000:
            raise ValueError(f"The value of {name} has something in it a header cannot hold.")
        out[name] = value
    if len(out) > 20:
        raise ValueError("Twenty headers at most.")
    return out


def clean(raw, pid: str) -> dict:
    """One provider as it is kept in config.yaml, or ValueError with what is wrong, in words for the form."""
    raw = raw if isinstance(raw, dict) else {}
    name = " ".join(str(raw.get("name") or "").split())[:40]
    if not name:
        raise ValueError("Give it a name.")
    jobs = [j for j in JOBS if j in (raw.get("jobs") or [])]
    if not jobs:
        raise ValueError("Pick at least one thing it can do.")
    header = str(raw.get("key_header") or "").strip()
    if header and (not _HEADER.match(header) or header.lower() in _TAKEN):
        raise ValueError(f"\"{header[:40]}\" cannot be a header's name.")
    # Written out or not, the usual way is the usual way.
    if header.lower() == "authorization":
        header = ""
    models = raw.get("models") or []
    if isinstance(models, str):
        models = re.split(r"[\n,]", models)
    models = list(dict.fromkeys(" ".join(str(m).split())[:200] for m in models if str(m).strip()))[:200]
    color = str(raw.get("color") or "").strip()
    return {"id": pid, "name": name, "base_url": clean_url(raw.get("base_url")), "jobs": jobs, "key_header": header,
            "no_key": bool(raw.get("no_key")), "models": models, "color": color if _COLOR.match(color) else ""}


def rows(raw) -> list:
    """The rows for providers.PROVIDERS out of bot.providers. One written wrong by hand is left out, and does not
    take the others with it."""
    out, stems = [], set()
    for item in raw if isinstance(raw, list) else []:
        pid = str(item.get("id") or "") if isinstance(item, dict) else ""
        if not _ID.match(pid) or env_stem(pid) in stems:
            continue
        try:
            own = clean(item, pid)
        except ValueError:
            continue
        stems.add(env_stem(pid))
        host = urllib.parse.urlsplit(own["base_url"]).netloc
        out.append({**own, "env": f"{env_stem(pid)}_API_KEY", "site": own["base_url"], "own": True,
                    "blurb": f"Yours, at {host}."})
        if len(out) >= MAX:
            break
    return out


def headers_env(pid: str) -> str:
    return f"{env_stem(pid)}_SECRET_HEADERS"


def headers_from(value: str) -> dict:
    """The extra headers out of their line in .env. Broken by hand, there are none rather than an error per reply."""
    try:
        return clean_headers(json.loads(value)) if value else {}
    except ValueError:
        return {}


def headers_line(headers: dict) -> str:
    return json.dumps(headers, ensure_ascii=True, separators=(",", ":")) if headers else ""


def find(url: str, ask) -> dict:
    """Where its API really starts, and what it lists: {base_url, models, error, status}.

    People paste the front page (https://ai.example.com) as often as the API's own address, so with no version in it
    /v1 is tried too. `ask(base)` asks for the models there: it returns (names, what went wrong, status)."""
    tries = [url]
    if not re.search(r"/v\d+[a-z0-9]*(/|$)", urllib.parse.urlsplit(url).path):
        tries.append(url + "/v1")
    seen = []
    for base in tries:
        names, error, status = ask(base)
        if names:
            return {"base_url": base, "models": names, "error": "", "status": status}
        seen.append((base, error, status))
    # None listed any. One that asked for a key, or said it has none to list, is at least an API; a 404 is not.
    base, error, status = next((s for s in seen if s[2] in (200, 401, 403, 429)), seen[0])
    return {"base_url": base, "models": [], "error": error, "status": status}
