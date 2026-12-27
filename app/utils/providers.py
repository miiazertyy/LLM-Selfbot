"""Where each AI job runs.

The app used to know two places a model could live: Groq, and a server on this
machine. Replies went to one or the other - a switch, on or off - and the three
smaller jobs (reading pictures, hearing voice messages, speaking) could only
move to the local server once replies had. There was no way to say "write with
my local model, and if it is down use Groq", or to use any other provider.

Now there is a list of providers, and a plan for each job:

  * Replies are a chain, tried top to bottom. When one is rate limited, down or
    out of credit, the next one writes the reply. The order is yours.
  * Background work (memory, language, summaries), pictures, voice messages and
    speaking each name one model. Leave one unset and it stays on Groq, exactly
    as before, and a named one that fails falls back to Groq too.

Every provider here except Groq is reached through its OpenAI-compatible
endpoint, so one client covers all of them: OpenAI itself, Anthropic, Google,
OpenRouter, Mistral, DeepSeek, xAI, Together, Cerebras and the rest, any server
on this machine (Ollama, LM Studio, llama.cpp, vLLM), and whatever someone adds
themselves (app/utils/ownproviders.py). Groq keeps its own client because of
the key rotation it has always had.

A config written before this existed has no `bot.models` block; plan() reads
the old keys (groq_models, groq_*_model, bot.local.*) and gives the same
answer they always did, so nothing changes until someone edits the new tab.
"""

import json
import os
import re
import time
import urllib.error
import urllib.request

# The order is the order the Providers tab shows them in: Groq first because
# it is what the app was built on and is free, then the big names, then the
# aggregators and the fast-inference hosts. `jobs` is what each one can do
# through the OpenAI-compatible API, which is not always all it can do.
PROVIDERS = [
    {"id": "groq", "name": "Groq", "env": "GROQ_API_KEY",
     "base_url": "https://api.groq.com/openai/v1",
     "site": "https://console.groq.com/keys", "jobs": ["chat", "vision", "stt", "tts"],
     "blurb": "Fast, with a free tier."},
    {"id": "openai", "name": "OpenAI", "env": "OPENAI_API_KEY",
     "base_url": "https://api.openai.com/v1",
     "site": "https://platform.openai.com/api-keys", "jobs": ["chat", "vision", "stt", "tts"],
     "blurb": "GPT models, Whisper and speech."},
    {"id": "anthropic", "name": "Anthropic", "env": "ANTHROPIC_API_KEY",
     "base_url": "https://api.anthropic.com/v1",
     "site": "https://console.anthropic.com/settings/keys", "jobs": ["chat", "vision"],
     "blurb": "Claude models."},
    {"id": "gemini", "name": "Google Gemini", "env": "GEMINI_API_KEY",
     "base_url": "https://generativelanguage.googleapis.com/v1beta/openai",
     "site": "https://aistudio.google.com/apikey", "jobs": ["chat", "vision", "tts"],
     "blurb": "Gemini models, with a free tier."},
    {"id": "openrouter", "name": "OpenRouter", "env": "OPENROUTER_API_KEY",
     "base_url": "https://openrouter.ai/api/v1",
     "site": "https://openrouter.ai/keys", "jobs": ["chat", "vision"],
     "blurb": "Hundreds of models, one key. Some free."},
    {"id": "mistral", "name": "Mistral", "env": "MISTRAL_API_KEY",
     "base_url": "https://api.mistral.ai/v1",
     "site": "https://console.mistral.ai/api-keys", "jobs": ["chat", "vision", "stt", "tts"],
     "blurb": "Mistral and Pixtral models."},
    {"id": "deepseek", "name": "DeepSeek", "env": "DEEPSEEK_API_KEY",
     "base_url": "https://api.deepseek.com/v1",
     "site": "https://platform.deepseek.com/api_keys", "jobs": ["chat"],
     "blurb": "Chat and reasoning models. Cheap."},
    {"id": "xai", "name": "xAI", "env": "XAI_API_KEY",
     "base_url": "https://api.x.ai/v1",
     "site": "https://console.x.ai", "jobs": ["chat", "vision", "tts"],
     "blurb": "Grok models."},
    {"id": "together", "name": "Together AI", "env": "TOGETHER_API_KEY",
     "base_url": "https://api.together.xyz/v1",
     "site": "https://api.together.ai/settings/api-keys", "jobs": ["chat", "vision", "stt"],
     "blurb": "Open models, hosted."},
    {"id": "cerebras", "name": "Cerebras", "env": "CEREBRAS_API_KEY",
     "base_url": "https://api.cerebras.ai/v1",
     "site": "https://cloud.cerebras.ai", "jobs": ["chat"],
     "blurb": "Very fast open models."},
    # Each of these answered at this address, and asked for a key there, when it was added.
    {"id": "nvidia", "name": "NVIDIA", "env": "NVIDIA_API_KEY",
     "base_url": "https://integrate.api.nvidia.com/v1",
     "site": "https://build.nvidia.com", "jobs": ["chat", "vision"],
     "blurb": "Lots of open models, free to try."},
    {"id": "sambanova", "name": "SambaNova", "env": "SAMBANOVA_API_KEY",
     "base_url": "https://api.sambanova.ai/v1",
     "site": "https://cloud.sambanova.ai/apis", "jobs": ["chat", "vision"],
     "blurb": "Very fast open models."},
    {"id": "zai", "name": "Z.ai", "env": "ZAI_API_KEY",
     "base_url": "https://api.z.ai/api/paas/v4",
     "site": "https://z.ai/manage-apikey/apikey-list", "jobs": ["chat", "vision"],
     "blurb": "GLM models. The Flash ones are cheap or free."},
    {"id": "qwen", "name": "Qwen", "env": "DASHSCOPE_API_KEY",
     "base_url": "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
     "site": "https://modelstudio.console.alibabacloud.com", "jobs": ["chat", "vision"],
     "blurb": "Alibaba's Qwen models."},
    {"id": "moonshot", "name": "Moonshot", "env": "MOONSHOT_API_KEY",
     "base_url": "https://api.moonshot.ai/v1",
     "site": "https://platform.moonshot.ai/console/api-keys", "jobs": ["chat", "vision"],
     "blurb": "Kimi models."},
    {"id": "cohere", "name": "Cohere", "env": "COHERE_API_KEY",
     "base_url": "https://api.cohere.ai/compatibility/v1",
     "site": "https://dashboard.cohere.com/api-keys", "jobs": ["chat", "vision"],
     "blurb": "Command models, good at many languages."},
    {"id": "fireworks", "name": "Fireworks", "env": "FIREWORKS_API_KEY",
     "base_url": "https://api.fireworks.ai/inference/v1",
     "site": "https://app.fireworks.ai/settings/users/api-keys", "jobs": ["chat", "vision"],
     "blurb": "Fast open models."},
    {"id": "deepinfra", "name": "DeepInfra", "env": "DEEPINFRA_API_KEY",
     "base_url": "https://api.deepinfra.com/v1/openai",
     "site": "https://deepinfra.com/dash/api_keys", "jobs": ["chat", "vision", "stt", "tts"],
     "blurb": "Open models, cheap. Hears and speaks too."},
    {"id": "huggingface", "name": "Hugging Face", "env": "HUGGINGFACE_API_KEY",
     "base_url": "https://router.huggingface.co/v1",
     "site": "https://huggingface.co/settings/tokens", "jobs": ["chat", "vision"],
     "blurb": "Open models from many hosts, one key."},
    {"id": "nebius", "name": "Nebius", "env": "NEBIUS_API_KEY",
     "base_url": "https://api.tokenfactory.nebius.com/v1",
     "site": "https://tokenfactory.nebius.com", "jobs": ["chat", "vision"],
     "blurb": "Open models, hosted in Europe."},
    {"id": "novita", "name": "Novita", "env": "NOVITA_API_KEY",
     "base_url": "https://api.novita.ai/openai/v1",
     "site": "https://novita.ai/settings/key-management", "jobs": ["chat", "vision"],
     "blurb": "Open models, cheap."},
    {"id": "vercel", "name": "Vercel AI Gateway", "env": "AI_GATEWAY_API_KEY",
     "base_url": "https://ai-gateway.vercel.sh/v1",
     "site": "https://vercel.com/ai-gateway", "jobs": ["chat", "vision"],
     "blurb": "Hundreds of models from every big name, one key."},
    {"id": "venice", "name": "Venice", "env": "VENICE_API_KEY",
     "base_url": "https://api.venice.ai/api/v1",
     "site": "https://venice.ai/settings/api", "jobs": ["chat", "vision", "stt", "tts"],
     "blurb": "Open and big-name models, with privacy first."},
    {"id": "opencode", "name": "OpenCode Zen", "env": "OPENCODE_API_KEY",
     "base_url": "https://opencode.ai/zen/v1",
     "site": "https://opencode.ai/zen", "jobs": ["chat", "vision"],
     "blurb": "Models OpenCode picked and tested."},
    {"id": "elevenlabs", "name": "ElevenLabs", "env": "ELEVENLABS_API_KEY",
     "base_url": "https://api.elevenlabs.io/v1",
     "site": "https://elevenlabs.io/app/settings/api-keys", "jobs": ["stt", "tts"],
     "blurb": "Natural voices, and custom ones."},
    # Only hearing and speaking, each through its own API (app/voice/speech.py).
    {"id": "deepgram", "name": "Deepgram", "env": "DEEPGRAM_API_KEY",
     "base_url": "https://api.deepgram.com/v1",
     "site": "https://console.deepgram.com", "jobs": ["stt", "tts"],
     "blurb": "Fast speech in and out, for calls."},
    {"id": "cartesia", "name": "Cartesia", "env": "CARTESIA_API_KEY",
     "base_url": "https://api.cartesia.ai",
     "site": "https://play.cartesia.ai", "jobs": ["stt", "tts"],
     "blurb": "Fast voices."},
    {"id": "fish", "name": "Fish Audio", "env": "FISH_API_KEY",
     "base_url": "https://api.fish.audio",
     "site": "https://fish.audio", "jobs": ["tts"],
     "blurb": "Thousands of voices, or your own."},
    {"id": "rime", "name": "Rime", "env": "RIME_API_KEY",
     "base_url": "https://coda.api.rime.ai",
     "site": "https://app.rime.ai", "jobs": ["tts"],
     "blurb": "Natural voices."},
    {"id": "minimax", "name": "MiniMax", "env": "MINIMAX_API_KEY",
     "base_url": "https://api.minimax.io/v1",
     "site": "https://platform.minimax.io", "jobs": ["chat", "tts"],
     "blurb": "Expressive voices in many languages, and its own chat models."},
    {"id": "local", "name": "This computer", "env": "",
     "base_url": "",            # from bot.local.base_url
     "site": "https://ollama.com/download", "jobs": ["chat", "vision", "stt", "tts"],
     "blurb": "Ollama, LM Studio or any local server. Nothing leaves this computer."},
]
BY_ID = {p["id"]: p for p in PROVIDERS}
_BUILT_IN = tuple(PROVIDERS)


def set_own(raw) -> None:
    """The providers someone added themselves (bot.providers), put in the same list as the built-in ones. Called
    whenever config.yaml is read (helpers.load_base_config), so every process has them, and has them right."""
    from app.utils import ownproviders
    own = ownproviders.rows(raw)
    if own == PROVIDERS[len(_BUILT_IN):]:
        return
    changed = {p["id"] for p in own} | {p["id"] for p in PROVIDERS[len(_BUILT_IN):]}
    # The new ones in before the old ones out: another thread may be looking one up right now.
    BY_ID.update({p["id"]: p for p in own})
    PROVIDERS[:] = [*_BUILT_IN, *own]
    for pid in changed - {p["id"] for p in own}:
        BY_ID.pop(pid, None)
    for pid in changed:
        forget(pid)

# What each one costs, for the Free / Paid tags, so someone who does not know
# these services can tell which to try first. Free tiers are rate limited and
# their terms change, which the note says rather than promising anything.
COST = {
    "groq": ("free", "Free tier with rate limits. A paid plan raises them."),
    "local": ("free", "Runs on your own computer, so it costs nothing to use."),
    "gemini": ("free", "Free tier in Google AI Studio, with rate limits."),
    "cerebras": ("free", "Free tier with rate limits."),
    "elevenlabs": ("some", "A small free allowance each month, then paid."),
    "mistral": ("free", "Free Experiment plan with rate limits."),
    "openrouter": ("some", "Some models are free (their names end in :free), the rest are pay per use."),
    "openai": ("paid", "Pay per use. The account needs credit."),
    "anthropic": ("paid", "Pay per use. The account needs credit."),
    "deepseek": ("paid", "Pay per use, and cheap. The account needs credit."),
    "xai": ("paid", "Pay per use. The account needs credit."),
    "together": ("paid", "Pay per use. The account needs credit."),
    "deepgram": ("some", "Free credit to start, then pay per use."),
    "cartesia": ("some", "A free plan with a monthly allowance, then paid."),
    "fish": ("some", "A free tier, then pay per use."),
    "rime": ("paid", "Paid. Its site has the current plans."),
    "minimax": ("paid", "Pay per use."),
    "nvidia": ("free", "Free to try, with rate limits. Meant for testing, not for a business."),
    "sambanova": ("free", "Free with small daily limits. A card on the account raises them."),
    "zai": ("some", "A few Flash models are free, the rest are pay per use."),
    "qwen": ("some", "New accounts get a free allowance for a while, then pay per use."),
    "moonshot": ("paid", "Pay per use. The account needs credit."),
    "cohere": ("some", "A free trial key with a monthly limit, not for a business. Then pay per use."),
    "fireworks": ("paid", "Pay per use."),
    "deepinfra": ("paid", "Pay per use, and cheap."),
    "huggingface": ("paid", "Pay per use. Its Pro plan has some credit each month."),
    "nebius": ("paid", "Pay per use."),
    "novita": ("paid", "Pay per use."),
    "vercel": ("some", "A small free credit each month for some models, then pay per use."),
    "venice": ("paid", "Pay per use, or with its plan."),
    "opencode": ("paid", "Pay per use. Its free models only work inside OpenCode itself."),
}

# The jobs besides replies, the capability each needs, and the old Groq key
# that holds its model when nothing else is chosen.
JOBS = {
    "small": {"needs": "chat", "groq_key": "groq_small_model", "local_key": ""},
    "vision": {"needs": "vision", "groq_key": "groq_image_model", "local_key": "vision_model"},
    "stt": {"needs": "stt", "groq_key": "groq_whisper_model", "local_key": "stt_model"},
    "tts": {"needs": "tts", "groq_key": "groq_tts_model", "local_key": "tts_model"},
    # Looking things up on the web (app/utils/web/agent.py): searching, reading pages, browsing.
    "web": {"needs": "chat", "groq_key": "", "local_key": ""},
}
DEFAULTS = {
    "small": "openai/gpt-oss-20b",
    "vision": "meta-llama/llama-4-scout-17b-16e-instruct",
    "stt": "whisper-large-v3-turbo",
    "tts": "canopylabs/orpheus-v1-english",
    # Not the replies' model: on Groq each model has its own allowance, so a lookup's several calls never use up the
    # one the replies need. Fast, and it answers in plain JSON; gpt-oss reaches for a browser tool of its own instead,
    # which Groq refuses (ai.web_completion reads what it wanted anyway).
    "web": "qwen/qwen3.8-27b",
}


def _env_value(name: str) -> str:
    """A real value for NAME: from .env, which the panel edits, else the environment.

    The file first: the panel process loaded .env once at start, so a key added
    or removed in the Models tab would otherwise read the old way until a restart.
    """
    from app.utils.credentials import is_placeholder
    try:
        from app.web.envfile import read_env
        values = read_env()
        if name in values:
            value = values.get(name)
            return str(value).strip() if value and not is_placeholder(value) else ""
    except Exception:
        pass
    value = os.getenv(name)
    return value.strip() if value and not is_placeholder(value) else ""


def keys_for(pid: str) -> list:
    """Every key set for this provider, in the order they are tried: NAME, then NAME_1, NAME_2, ..."""
    p = BY_ID.get(pid)
    if not p or not p["env"]:
        return []
    out = []
    first = _env_value(p["env"])
    if first:
        out.append(first)
    for i in range(1, 51):
        k = _env_value(f"{p['env']}_{i}")
        if k and k not in out:
            out.append(k)
    if not out and p.get("no_key"):
        from app.utils import ownproviders
        return [ownproviders.NO_KEY]
    return out


def extra_headers(pid: str) -> dict:
    """The headers someone asked to have on every request to a provider of their own. Nothing for the others."""
    if not (BY_ID.get(pid) or {}).get("own"):
        return {}
    from app.utils import ownproviders
    return ownproviders.headers_from(_env_value(ownproviders.headers_env(pid)))


def auth_headers(pid: str, key: str) -> dict:
    """What says who is asking, for a request written out by hand."""
    named = (BY_ID.get(pid) or {}).get("key_header")
    if (BY_ID.get(pid) or {}).get("no_key"):
        out = {}
    else:
        out = {named: key} if named else {"Authorization": f"Bearer {key}"}
    if pid == "anthropic":
        out.update({"x-api-key": key, "anthropic-version": "2023-06-01"})
    return {**out, **extra_headers(pid)}


def client_args(pid: str, key: str) -> dict:
    """The same for OpenAI's library, on top of its base_url and api_key: nothing for a provider that takes a key the
    usual way. The Authorization it adds by itself is taken off again on the way out, where it is not wanted
    (own_auth, in usage.http_client)."""
    headers = auth_headers(pid, key) if own_auth(pid) else extra_headers(pid)
    return {"default_headers": headers} if headers else {}


def own_auth(pid: str) -> bool:
    """Whether this one is asked without "Authorization: Bearer": it wants its key in another header, or none."""
    p = BY_ID.get(pid) or {}
    return bool(p.get("key_header") or p.get("no_key"))


# Keys that have just run out or been refused, and when each may be asked again: the provider's next one takes over.
_key_rest: dict = {}


def rest_key(pid: str, key: str, seconds: float) -> None:
    _key_rest[(pid, key)] = time.time() + seconds


def key_order(pid: str) -> list:
    """Its keys, the ones resting last: not gone, because when all of them are, one may have come back."""
    now = time.time()
    return sorted(keys_for(pid), key=lambda k: _key_rest.get((pid, k), 0) > now)


def key_now(pid: str) -> str:
    keys = key_order(pid)
    return keys[0] if keys else ""


def key_at_fault(status: int) -> float:
    """How long a key is left alone after this answer, in seconds: rate limited, refused, or out of credit. 0 when
    it says nothing about the key, and another would only be told the same."""
    if status == 429:
        return 20.0
    return 600.0 if status in (401, 402, 403) else 0.0


def local_settings(config: dict) -> dict:
    from app.utils import localai
    return localai.settings(config)


def base_url(pid: str, config: dict) -> str:
    if pid == "local":
        return local_settings(config)["base_url"]
    p = BY_ID.get(pid)
    return p["base_url"] if p else ""


def usable(pid: str, config: dict) -> bool:
    """Whether this provider can be asked at all: a key, or for local an address."""
    if pid == "local":
        return bool(local_settings(config)["base_url"])
    return bool(keys_for(pid))


def _entry(raw) -> dict | None:
    if not isinstance(raw, dict):
        return None
    pid = str(raw.get("provider") or "").strip()
    model = str(raw.get("model") or "").strip()
    if pid not in BY_ID or not model:
        return None
    out = {"provider": pid, "model": model}
    if raw.get("voice"):
        out["voice"] = str(raw["voice"]).strip()
    return out


def _groq_models(bot: dict) -> list:
    raw = bot.get("groq_models") or []
    if isinstance(raw, str):
        raw = [m.strip() for m in raw.split(",")]
    return [m for m in raw if isinstance(m, str) and m.strip()]


def reply_chain(config: dict) -> list:
    """Who writes replies, in the order to try them."""
    bot = (config or {}).get("bot") or {}
    models = bot.get("models") or {}
    chain = [e for e in (_entry(r) for r in (models.get("replies") or [])) if e]
    if chain:
        return chain
    # Before the Models tab: the local server when it was switched on, and then
    # nothing else (that switch meant "never Groq"), otherwise Groq's list.
    local = local_settings(config)
    if local["enabled"] and local["model"]:
        return [{"provider": "local", "model": local["model"]}]
    return [{"provider": "groq", "model": m} for m in _groq_models(bot)]


def _chosen_chain(config: dict, name: str) -> list:
    """What was picked for a job under Models, in order: one entry, or a list of fallbacks."""
    bot = (config or {}).get("bot") or {}
    raw = (bot.get("models") or {}).get(name)
    items = raw if isinstance(raw, list) else [raw]
    out = []
    for item in items:
        e = _entry(item)
        if not e:
            continue
        if name == "tts" and "voice" not in e:
            voice = ((bot.get("tts") or {}).get("voice") or "") if e["provider"] == "groq" \
                else local_settings(config).get("tts_voice", "")
            if voice:
                e["voice"] = voice
        if not any(x["provider"] == e["provider"] and x["model"] == e["model"] for x in out):
            out.append(e)
    return out


def job_chain(config: dict, name: str) -> list:
    """Who does one of the smaller jobs, in the order to try them. Groq's model for the job is
    not in it; it is what every job falls back to last (see ai._job_call)."""
    chosen = _chosen_chain(config, name)
    return chosen or [job(config, name)]


def job(config: dict, name: str) -> dict:
    """The first model for one of the smaller jobs: {provider, model[, voice]}."""
    spec = JOBS[name]
    bot = (config or {}).get("bot") or {}
    chosen = _chosen_chain(config, name)
    if chosen:
        return chosen[0]
    # The old way: a model named for this job on the local server wins, and
    # works whether or not replies are local - which is the point.
    if spec["local_key"]:
        local = local_settings(config)
        lm = local.get(spec["local_key"]) or ""
        if name == "vision" and not lm and local["vision"] and local["model"]:
            lm = local["model"]
        if lm:
            out = {"provider": "local", "model": lm}
            if name == "tts" and local.get("tts_voice"):
                out["voice"] = local["tts_voice"]
            return out
    if name == "small":
        # Replies on this computer used to mean background work there too.
        local = local_settings(config)
        if local["enabled"] and local["model"] and not (bot.get("models") or {}).get("replies"):
            return {"provider": "local", "model": local["model"]}
        small = bot.get("groq_small_model") or ""
        if not small:
            chain = _groq_models(bot)
            small = chain[-1] if chain else DEFAULTS["small"]
        return {"provider": "groq", "model": small}
    out = {"provider": "groq", "model": bot.get(spec["groq_key"]) or DEFAULTS[name]}
    if name == "tts":
        voice = (bot.get("tts") or {}).get("voice") or ""
        if voice:
            out["voice"] = voice
    return out


def groq_fallback(config: dict, name: str) -> dict:
    """What a job falls back to when its chosen provider fails: its Groq model."""
    bot = (config or {}).get("bot") or {}
    if name == "small":
        return {"provider": "groq", "model": bot.get("groq_small_model") or DEFAULTS["small"]}
    return {"provider": "groq", "model": bot.get(JOBS[name]["groq_key"]) or DEFAULTS[name]}


def plan(config: dict) -> dict:
    """Everything, for the Models tab and the health checks."""
    return {"replies": reply_chain(config), **{name: job(config, name) for name in JOBS},
            # Every model each job tries, in order; the entries above are each chain's first.
            "chains": {name: job_chain(config, name) for name in JOBS}}


# ── What each model can do ────────────────────────────────────────────────────

_NOT_CHAT = ("embed", "moderation", "guard", "dall-e", "gpt-image", "imagen", "rerank",
             "text-search", "similarity", "davinci-002", "babbage", "tts", "whisper",
             "transcribe", "speech", "realtime", "audio-preview", "search-preview", "veo")
_VISION = ("vision", "-vl", "vl-", "llava", "pixtral", "gpt-4o", "gpt-4.1", "gpt-5", "o3", "o4",
           "claude", "gemini", "gemma-3", "llama-4", "scout", "maverick", "grok-4", "grok-2-vision",
           "qwen2.5-vl", "qwen3-vl", "qwen3.6", "qwen3.8", "minicpm-v", "moondream", "multimodal")
# Hearing first: SenseVoice hears, though "voice" is in its name. A voice model was offered for writing replies
# (OmniVoice, which Ollama itself calls a text model), so "voice" and the speech models' own names say speaking.
_STT = ("whisper", "transcribe", "voxtral", "stt", "sensevoice", "parakeet", "canary-", "moonshine", "wav2vec")
_TTS = ("tts", "speech", "orpheus", "kokoro", "playai", "voice", "parler", "chatterbox", "zonos", "piper")


def capabilities(pid: str, model_id: str) -> list:
    """What a model can be used for, as far as its name says.

    Groq has an exact table (groqmodels.CAPABILITIES). Nobody else publishes
    capabilities in the model list, so the rest is read off the name, generously
    towards chat: a text model wrongly hidden from the reply picker is worse than
    one wrongly offered.
    """
    if pid == "groq":
        from app.utils import groqmodels
        return sorted(groqmodels.capabilities(model_id))
    low = (model_id or "").lower()
    p = BY_ID.get(pid) or {}
    caps = set()
    # "tts" says speaking even where a hearing name is in it too (voxtral-mini-tts).
    if any(n in low for n in _STT) and "tts" not in low:
        caps.add("stt")
    if any(n in low for n in _TTS) and "stt" not in caps:
        caps.add("tts")
    if not caps and not any(n in low for n in _NOT_CHAT):
        caps.add("chat")
        if any(n in low for n in _VISION):
            caps.add("vision")
    if p.get("own"):
        # Whoever added it said what it does. A name that says otherwise, or nothing, does not outrank them.
        return sorted(caps & set(p["jobs"]) or set(p["jobs"]))
    return sorted(caps)


# ── How a reply is sampled ────────────────────────────────────────────────────
# The knobs that change how a model writes. temperature and top_p are how varied
# it lets itself be; frequency_penalty and presence_penalty push it away from
# repeating itself, which is what stops a character answering four people with
# the same three sentences. Every one is optional: left unset, the provider's own
# default is used and nothing is sent.
SAMPLING = ("temperature", "top_p", "frequency_penalty", "presence_penalty")

# Which of them a provider will accept. Everything here speaks the OpenAI chat
# API, but not all of them take the whole of it, and one unknown field is a 400
# for the whole request rather than a warning. Anthropic and Gemini have no
# penalties at all; a local server takes whatever it was built with, so it gets
# the two that every implementation has.
_SAMPLING_SUPPORT = {
    "anthropic": ("temperature", "top_p"),
    "gemini": ("temperature", "top_p"),
    "local": ("temperature", "top_p"),
}


def sampling_support(pid: str) -> tuple:
    """The sampling settings this provider accepts."""
    return _SAMPLING_SUPPORT.get(pid, SAMPLING)


def sampling_args(pid: str, config: dict) -> dict:
    """The sampling settings to send to this provider, from bot.sampling. Anything unset, out of range or unsupported here is simply not sent, so the provider's own default stands."""
    raw = ((config.get("bot") or {}).get("sampling")) or {}
    allowed = sampling_support(pid)
    limits = {"temperature": (0.0, 2.0), "top_p": (0.0, 1.0),
              "frequency_penalty": (-2.0, 2.0), "presence_penalty": (-2.0, 2.0)}
    out = {}
    for name in SAMPLING:
        if name not in allowed:
            continue
        value = raw.get(name)
        if value is None or value == "":
            continue
        try:
            number = float(value)
        except (TypeError, ValueError):
            continue
        low, high = limits[name]
        out[name] = max(low, min(high, number))
    return out


# ── Model lists ───────────────────────────────────────────────────────────────

_cache: dict = {}
_TTL = 3600.0
_NEG_TTL = 60.0
# The server on this computer answers in a moment, and its list changes under the app's own hands (a model
# downloaded, one removed): kept an hour like the others, the picker went on offering a model removed long before
# and not the one downloaded since.
_LOCAL_TTL = 15.0


def forget(pid: str) -> None:
    """Its list asked for again next time: something changed it."""
    _cache.pop(pid, None)


def user_agent() -> str:
    """How the app names itself to a provider. Several sit behind Cloudflare, which turns Python's default "Python-urllib/3.x" away with a 403 ("error code: 1010") before the key is even looked at. Try then said "the key is not allowed to use this model" about a key every reply was using without trouble: replies go through the providers' own libraries, which name themselves."""
    try:
        from app.version import __version__ as version
    except Exception:
        version = "dev"
    return f"LLMSelfbot/{version}"


def http_error(pid: str, code: int, raw: str) -> tuple:
    """(what went wrong, the provider's own words) for an HTTP error, in terms a person can act on. Only an answer from the provider itself, which is JSON, can say anything about the key or the model. Anything else came from something in front of it, and blaming the key for that sends people off to make new keys that fail the same way."""
    name = BY_ID.get(pid, {}).get("name", pid)
    try:
        data = json.loads(raw)
    except Exception:
        data = None
    if not isinstance(data, dict):
        said = " ".join((raw or "").split())[:80]
        return (f"{name} turned the request away before checking the key"
                + (f" ({said})." if said else f" ({code})."), (raw or "")[:300])
    err = data.get("error")
    detail = (err.get("message") if isinstance(err, dict) else err) or data.get("message") or ""
    reason = {401: "The key was refused.",
              403: "This key is not allowed to use this model.",
              404: f"{name} does not have that model.",
              429: "Rate limited right now."}.get(code) or explain(str(detail)) or f"{name} answered {code}."
    return reason, str(detail)[:300]


_NEEDS = re.compile(r"requires more (system|gpu) memory \(([\d.]+)\s*([KMGT]i?B)\) than is available \(([\d.]+)\s*([KMGT]i?B)\)", re.I)
_NO_MEMORY = re.compile(r"out of memory|unable to allocate|cudaMalloc failed|insufficient memory|not enough memory|"
                        r"failed to allocate|memory allocation", re.I)


def explain(detail: str) -> str:
    """A server's error in words a person can act on, when it is one of the usual ones; "" otherwise. A model too big
    for the computer came back as "This computer answered 500." from Try, with the real reason only in a tooltip."""
    m = _NEEDS.search(detail or "")
    if m:
        where = "graphics memory" if m.group(1).lower() == "gpu" else "memory"
        return (f"Not enough {where}: it needs {m.group(2)} {m.group(3).replace('i', '')}, and this computer has "
                f"{m.group(4)} {m.group(5).replace('i', '')} free. A smaller model, or closing other apps, would fit.")
    if _NO_MEMORY.search(detail or ""):
        return "Not enough memory to load it on this computer. A smaller model, or closing other apps, would fit."
    # A file that is not the model (a draft, a vision part) or a format the server cannot read says so in its error;
    # a runner that simply died while loading, with nothing more, is almost always memory.
    specific = re.search(r"wrong shape|missing tensor|check_tensor_dims|unknown model architecture|version", detail or "", re.I)
    if not specific and re.search(r"runner process (has terminated|no longer running)", detail or "", re.I):
        return "It stopped while loading, which is usually not enough memory for it. A smaller model would fit."
    try:
        from app.utils import localfix
        if localfix.load_failure(detail):
            why = localfix.reason(detail)
            return f"It would not load: {why}." if why and "could not load it" not in why else \
                "It would not load on this computer."
    except Exception:
        pass
    return ""


def _get_json(url: str, headers: dict, timeout: float):
    req = urllib.request.Request(url, headers={"accept": "application/json", "user-agent": user_agent(), **headers})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read().decode("utf-8", "replace"))


def list_models(pid: str, config: dict, force: bool = False, timeout: float = 8.0) -> dict:
    """{models: [{id, capabilities}], error} for one provider, cached for an hour."""
    now = time.time()
    hit = _cache.get(pid)
    ttl = _LOCAL_TTL if pid == "local" else (_TTL if hit and hit["models"] else _NEG_TTL)
    if hit and not force and now - hit["at"] < ttl:
        return {"models": hit["models"], "error": hit["error"]}

    models, error = [], ""
    if pid == "groq":
        from app.utils import groqmodels
        data = groqmodels.available(force=force)
        models = [{"id": m["id"], "capabilities": m.get("capabilities") or capabilities(pid, m["id"])}
                  for m in data["models"] if m.get("active", True)]
        error = data.get("error", "")
    elif pid == "local":
        from app.utils import localai
        result = localai.probe(base_url("local", config), timeout=min(timeout, 4.0))
        # Ollama's word for what a model is (its family, "omnivoice-lm") read with its name: a name alone can hide it.
        family = (localai.ollama_models(base_url("local", config)) or {}) if result["models"] else {}
        models = [{"id": m, "capabilities": capabilities(pid, f"{m} {(family.get(m) or {}).get('family') or ''}")}
                  for m in result["models"]]
        # A local model's name says little about it (a llava tag is obvious,
        # a custom one is not), so every job is offered and the person decides.
        for m in models:
            if not m["capabilities"]:
                m["capabilities"] = ["chat"]
        # Its own voice (app/voice/onboard.py): no server, so listed whether or not one is running.
        from app.voice import onboard
        models += [{"id": m, "capabilities": [onboard.MODELS[onboard._key(m)]["job"]]} for m in onboard.installed()]
        error = result["error"]
    else:
        keys = key_order(pid)
        if not keys:
            error = "No key set."
        for key in keys:
            models, error, status = _models_with(pid, key, config, timeout)
            rest = key_at_fault(status)
            if not rest:
                break
            rest_key(pid, key, rest)
    if pid not in ("groq", "local") and models and not error:
        # What a provider hears and speaks with in its own API is not always in its list of models.
        from app.voice import speech
        have = {m["id"] for m in models}
        models += [m for m in speech.models_for(pid) if m["id"] not in have]
    models.sort(key=lambda m: m["id"])
    _cache[pid] = {"at": now, "models": models, "error": error}
    return {"models": models, "error": error}


def _models_with(pid: str, key: str, config: dict, timeout: float) -> tuple:
    """(models, what went wrong, the status it came back with), asking with this key."""
    models, error, status = [], "", 0
    if not any(job in ("chat", "vision") for job in BY_ID[pid]["jobs"]) and pid != "elevenlabs":
        # Hearing and speaking only, each in its own API: what they have is known, there is no list to ask for.
        from app.voice import speech
        return speech.models_for(pid), "", 0
    if pid == "elevenlabs":
        # Not OpenAI's shape: the key goes in xi-api-key, and the list is a plain array of model_id.
        try:
            data = _get_json(base_url(pid, config).rstrip("/") + "/models", {"xi-api-key": key}, timeout)
            for item in data if isinstance(data, list) else []:
                mid = item.get("model_id") if isinstance(item, dict) else None
                if mid and item.get("can_do_text_to_speech", True):
                    models.append({"id": mid, "capabilities": ["tts"]})
        except urllib.error.HTTPError as e:
            status = e.code
            error = "The key was refused." if e.code in (401, 403) else f"ElevenLabs said {e.code}."
        except Exception as e:
            error = f"Could not reach ElevenLabs: {type(e).__name__}"
        return models, error, status
    try:
        data = _get_json(base_url(pid, config).rstrip("/") + "/models", auth_headers(pid, key), timeout)
        items = data.get("data") if isinstance(data, dict) else data
        for item in items or []:
            mid = item.get("id") if isinstance(item, dict) else None
            if not mid:
                continue
            # Gemini lists them as "models/gemini-2.5-flash".
            if pid == "gemini" and mid.startswith("models/"):
                mid = mid[len("models/"):]
            models.append({"id": mid, "capabilities": capabilities(pid, mid)})
    except urllib.error.HTTPError as e:
        status = e.code
        try:
            raw = e.read().decode("utf-8", "replace")
        except Exception:
            raw = ""
        error, _ = http_error(pid, e.code, raw)
        if e.code == 403 and error.startswith("This key"):
            error = "The key was refused."
    except Exception as e:
        error = f"Could not reach {BY_ID[pid]['name']}: {type(e).__name__}"
    named = [m for m in BY_ID[pid].get("models") or [] if m not in {x["id"] for x in models}]
    if named:
        # Typed in by whoever added it. One that lists none is not in trouble, when these are all there is to list.
        models += [{"id": m, "capabilities": capabilities(pid, m)} for m in named]
        if status in (404, 405, 501):
            error, status = "", 0
    return models, error, status


def label(entry: dict) -> str:
    """"Groq · openai/gpt-oss-120b", for logs."""
    p = BY_ID.get(entry.get("provider", ""), {})
    return f"{p.get('name', entry.get('provider', '?'))} · {entry.get('model', '')}"
