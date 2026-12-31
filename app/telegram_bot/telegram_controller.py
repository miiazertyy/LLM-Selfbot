"""External Telegram controller for the LLMSelfbot, keeps all management off Discord. Setup: BotFather -> /newbot -> token, get your id from @userinfobot, put TELEGRAM_BOT_TOKEN / TELEGRAM_OWNER_ID in config/.env, pip install python-telegram-bot. Multi-account: /account <n> or /account snap. Commands: /account /pause /pauseuser /unpauseuser /wipe /persona /analyse /reply /response /config /prompt /getconfig /setconfig /instructions /getinstructions /getdb /reload /mood /ignore /status /setstatus /bio /pfp /banner /toggledm /togglegc /toggleserver /toggleactive /join /leave /autojoin /imagels /imagedownload /imagedelete /imagedesc /imagedeleteall /leaderboard /addfriend /restart /shutdown /ping /update."""

import asyncio
import functools
import json
import os
import re
import sys
import time
import logging
from pathlib import Path

# ── Dependency check (auto-install python-telegram-bot if missing) ───────────
def _ensure_telegram_installed():
    try:
        import telegram  # noqa: F401
        return
    except ImportError:
        pass
    if getattr(sys, "frozen", False):
        # No pip inside a frozen app, telegram must be bundled.
        print("[TG Controller] python-telegram-bot is not bundled, reinstall the app.")
        sys.exit(1)
    print("[TG Controller] python-telegram-bot not found, installing it now (one-time)...")
    import subprocess
    for spec in ("python-telegram-bot", "python-telegram-bot --break-system-packages"):
        try:
            subprocess.check_call([sys.executable, "-m", "pip", "install", *spec.split()])
            import telegram  # noqa: F401
            print("[TG Controller] ✓ Installed python-telegram-bot.")
            return
        except Exception:
            continue
    print(
        "\n[TG Controller] Could not auto-install the Telegram dependency.\n"
        "Run manually:  pip install python-telegram-bot\n"
    )
    sys.exit(1)


_ensure_telegram_installed()

from telegram import Update, BotCommand
from telegram.ext import (
    Application,
    CommandHandler,
    ContextTypes,
    MessageHandler,
    filters,
)
from telegram.constants import ParseMode

from dotenv import load_dotenv

# paths: telegram_controller.py lives in app/telegram_bot/, two levels below root
_BASE = Path(__file__).resolve().parent.parent.parent
if str(_BASE) not in sys.path:
    sys.path.insert(0, str(_BASE))

from app.utils.paths import DATA_DIR
from app.core.ipc import (
    cmd_file as _cmd_file,
    result_file as _result_file,
    send_command as _send_command,
    wait_for_result as _wait_for_result,
    is_bridged as _is_snap,
    is_tiktok as _is_tiktok,
    is_instagram as _is_insta,
    is_minecraft as _is_mc,
    is_imessage as _is_imsg,
    is_telegram as _is_tg,
    is_x as _is_x,
    x_index as _x_index,
    is_reddit as _is_reddit,
    reddit_index as _reddit_index,
    is_whatsapp as _is_wa,
    whatsapp_index as _wa_index,
    snap_index as _snap_index,
    tiktok_index as _tiktok_index,
    instagram_index as _insta_index,
    minecraft_index as _mc_index,
    imessage_index as _imsg_index,
    telegram_index as _tg_index,
)
# _is_snap here: an account run by the shared bridge, Snapchat's, TikTok's, Instagram's, Minecraft's or iMessage's.
# None has Discord's voice, profile edits, channel toggles or friend commands, so all of them are guarded and helped
# the same way.

_CONFIG_DIR = DATA_DIR / "config"
_IPC_DIR = DATA_DIR / "ipc"
_ENV_PATH = _CONFIG_DIR / ".env"
_CONFIG_YAML = _CONFIG_DIR / "config.yaml"
_INSTRUCTIONS_PATH = _CONFIG_DIR / "instructions.txt"
_DB_PATH = _CONFIG_DIR / "bot_data.db"
# Default's pictures; the commands use the selected account's persona's (_pictures_dir).
_PICTURES_DIR = _CONFIG_DIR / "pictures"

# Buffer for media-group (album) messages: media_group_id -> [(file, name, ts)]
_media_group_buffer: dict = {}
_MEDIA_GROUP_WAIT = 1.2  # seconds to wait for all album messages to arrive

load_dotenv(dotenv_path=_ENV_PATH, override=True)

# parsed defensively: the template seeds TELEGRAM_OWNER_ID with literal "your_telegram_user_id_here", and a bare int() on that raised ValueError before the friendly check below could run
from app.utils.credentials import real, real_int

TG_TOKEN = real("TELEGRAM_BOT_TOKEN")
TG_OWNER_ID = real_int("TELEGRAM_OWNER_ID")

if not TG_TOKEN or not TG_OWNER_ID:
    print(
        "\n[TG Controller] TELEGRAM_BOT_TOKEN / TELEGRAM_OWNER_ID are not set in\n"
        "config/.env, or still hold the template placeholders. Telegram control\n"
        "is off; everything else runs normally.\n",
        flush=True,
    )
    sys.exit(0)


# ── Discover how many accounts are configured ─────────────────────────────────
def _count_accounts() -> int:
    count = 0
    i = 1
    while real(f"DISCORD_TOKEN_{i}"):
        count = i
        i += 1
    if count == 0 and real("DISCORD_TOKEN"):
        count = 1
    return max(count, 1)


NUM_ACCOUNTS = _count_accounts()


def _social_on(name: str) -> bool:
    """A social switched off in Settings has no accounts here either (app/utils/socials.py). Read as this bot starts,
    like the counts below."""
    try:
        from app.utils import socials
        return socials.on().get(name, True)
    except Exception:
        return True


def _count_snap_accounts() -> int:
    """Account 1 = SNAP_USERNAME / SNAP_USERNAME_1; then _2, _3 contiguously."""
    if not (real("SNAP_USERNAME") or real("SNAP_USERNAME_1")):
        return 0
    n = 1
    while real(f"SNAP_USERNAME_{n + 1}"):
        n += 1
    return n


NUM_SNAP_ACCOUNTS = _count_snap_accounts() if _social_on("snapchat") else 0


def _count_tiktok_accounts() -> int:
    """TIKTOK_USERNAME_1, _2, ... contiguously: the accounts signed in from the panel."""
    if not real("TIKTOK_USERNAME_1"):
        return 0
    n = 1
    while real(f"TIKTOK_USERNAME_{n + 1}"):
        n += 1
    return n


NUM_TIKTOK_ACCOUNTS = _count_tiktok_accounts() if _social_on("tiktok") else 0


def _count_instagram_accounts() -> int:
    """INSTAGRAM_USERNAME_1, _2, ... contiguously: the accounts added from the panel."""
    if not real("INSTAGRAM_USERNAME_1"):
        return 0
    n = 1
    while real(f"INSTAGRAM_USERNAME_{n + 1}"):
        n += 1
    return n


NUM_INSTA_ACCOUNTS = _count_instagram_accounts() if _social_on("instagram") else 0


def _count_x_accounts() -> int:
    """X_USERNAME_1, _2, ... contiguously: the accounts added from the panel."""
    if not real("X_USERNAME_1"):
        return 0
    n = 1
    while real(f"X_USERNAME_{n + 1}"):
        n += 1
    return n


NUM_X_ACCOUNTS = _count_x_accounts() if _social_on("x") else 0


def _count_reddit_accounts() -> int:
    """REDDIT_USERNAME_1, _2, ... contiguously: the accounts added from the panel."""
    if not real("REDDIT_USERNAME_1"):
        return 0
    n = 1
    while real(f"REDDIT_USERNAME_{n + 1}"):
        n += 1
    return n


NUM_REDDIT_ACCOUNTS = _count_reddit_accounts() if _social_on("reddit") else 0


def _count_whatsapp_accounts() -> int:
    """WHATSAPP_NUMBER_1, _2, ... contiguously: the numbers linked from the panel."""
    if not real("WHATSAPP_NUMBER_1"):
        return 0
    n = 1
    while real(f"WHATSAPP_NUMBER_{n + 1}"):
        n += 1
    return n


NUM_WHATSAPP_ACCOUNTS = _count_whatsapp_accounts() if _social_on("whatsapp") else 0


def _count_minecraft_accounts() -> int:
    """MINECRAFT_USERNAME_1, _2, ... contiguously: the accounts added from the panel."""
    if not real("MINECRAFT_USERNAME_1"):
        return 0
    n = 1
    while real(f"MINECRAFT_USERNAME_{n + 1}"):
        n += 1
    return n


NUM_MC_ACCOUNTS = _count_minecraft_accounts() if _social_on("minecraft") else 0


def _count_imessage_accounts() -> int:
    """IMESSAGE_SERVER_1, _2, ... contiguously: the accounts added from the panel, each a BlueBubbles server."""
    if not real("IMESSAGE_SERVER_1"):
        return 0
    n = 1
    while real(f"IMESSAGE_SERVER_{n + 1}"):
        n += 1
    return n


NUM_IMSG_ACCOUNTS = _count_imessage_accounts() if _social_on("imessage") else 0


def _count_telegram_accounts() -> int:
    """TELEGRAM_SESSION_1, _2, ... contiguously: the persona's own Telegram accounts, each one signed in from the
    panel. Not this bot, which is the one you are talking to."""
    if not real("TELEGRAM_SESSION_1"):
        return 0
    n = 1
    while real(f"TELEGRAM_SESSION_{n + 1}"):
        n += 1
    return n


NUM_TG_ACCOUNTS = _count_telegram_accounts() if _social_on("telegram") else 0


def _platform_word(account) -> str:
    """The name of the platform an account is on, for a sentence."""
    if _is_tiktok(account):
        return "TikTok"
    if _is_insta(account):
        return "Instagram"
    if _is_x(account):
        return "X"
    if _is_reddit(account):
        return "Reddit"
    if _is_wa(account):
        return "WhatsApp"
    if _is_mc(account):
        return "Minecraft"
    if _is_imsg(account):
        return "iMessage"
    if _is_tg(account):
        return "Telegram"
    return "Snapchat" if _is_snap(account) else "Discord"


logging.basicConfig(
    format="%(asctime)s [TG] %(levelname)s %(message)s",
    level=logging.WARNING,
)
# Suppress noisy httpx / httpcore / python-telegram-bot polling logs
for _noisy in ("httpx", "httpcore", "telegram.ext.Application", "apscheduler"):
    logging.getLogger(_noisy).setLevel(logging.ERROR)
logger = logging.getLogger(__name__)
logger.setLevel(logging.WARNING)


def _get_account(context: ContextTypes.DEFAULT_TYPE):
    return context.bot_data.get("account", 1)


def _account_label(account) -> str:
    # Clean, premium target prefix shown at the head of every reply.
    if _is_tiktok(account):
        return "🎵 " if NUM_TIKTOK_ACCOUNTS <= 1 else f"🎵 #{_tiktok_index(account)} "
    if _is_insta(account):
        return "📷 " if NUM_INSTA_ACCOUNTS <= 1 else f"📷 #{_insta_index(account)} "
    if _is_x(account):
        return "✖️ " if NUM_X_ACCOUNTS <= 1 else f"✖️ #{_x_index(account)} "
    if _is_reddit(account):
        return "👽 " if NUM_REDDIT_ACCOUNTS <= 1 else f"👽 #{_reddit_index(account)} "
    if _is_wa(account):
        return "📞 " if NUM_WHATSAPP_ACCOUNTS <= 1 else f"📞 #{_wa_index(account)} "
    if _is_mc(account):
        return "⛏️ " if NUM_MC_ACCOUNTS <= 1 else f"⛏️ #{_mc_index(account)} "
    if _is_imsg(account):
        return "💬 " if NUM_IMSG_ACCOUNTS <= 1 else f"💬 #{_imsg_index(account)} "
    if _is_tg(account):
        return "✈️ " if NUM_TG_ACCOUNTS <= 1 else f"✈️ #{_tg_index(account)} "
    if _is_snap(account):
        if NUM_SNAP_ACCOUNTS <= 1:
            return "👻 "                       # one Snapchat account (ghost = logo)
        return f"👻 #{_snap_index(account)} "   # Snapchat account N
    if NUM_ACCOUNTS == 1:
        return ""             # single Discord account, no prefix needed
    return f"🅓 #{account} "    # Discord account N


def _snap_enabled() -> bool:
    """Whether the Snapchat platform is enabled in config.yaml."""
    try:
        cfg = _load_config()
        return bool(cfg.get("snapchat", {}).get("enabled", False))
    except Exception:
        return False


def _coerce_user_id(account, raw):
    """Coerce a user-id argument: Discord ids are ints, Snapchat ids are UUID strings; None if it can't parse."""
    if _is_snap(account):
        return str(raw).strip()
    try:
        return int(raw)
    except (ValueError, TypeError):
        return None


async def _block_on_snap(update: Update, account, feature: str = "This command") -> bool:
    """Warn and return True when the target is Snapchat, guarding Discord-only commands (voice, friends, profile, toggles)."""
    if _is_snap(account):
        await update.message.reply_text(
            f"⚠️ {feature} isn't available on {_platform_word(account)}. "
            f"Switch with /account <n> to control a Discord account."
        )
        return True
    return False


# ── Auth guard ────────────────────────────────────────────────────────────────
def owner_only(func):
    @functools.wraps(func)
    async def wrapper(update: Update, context: ContextTypes.DEFAULT_TYPE):
        user = update.effective_user
        uid = user.id if user else None
        if uid != TG_OWNER_ID:
            logger.warning(f"[AUTH] Rejected /{func.__name__}, uid={uid}")
            await update.message.reply_text(
                f"⛔ Not authorised.\n\n"
                f"Your Telegram user ID is: `{uid}`\n"
                f"Configured TELEGRAM\\_OWNER\\_ID is: `{TG_OWNER_ID}`\n\n"
                f"If these don't match, update `TELEGRAM_OWNER_ID={uid}` in your `config/.env` and restart the controller.",
                parse_mode=ParseMode.MARKDOWN
            )
            return
        await func(update, context)
    return wrapper


# ── Config helpers (direct file access, same filesystem) ─────────────────────
def _load_config() -> dict:
    import yaml
    with open(_CONFIG_YAML, "r", encoding="utf-8") as f:
        return yaml.safe_load(f)


# ── The selected account's persona (app/utils/personas.py) ───────────────────
# Each account speaks as a persona of its own, with its own text and pictures: the commands here work on the one the
# selected account (/account) speaks as. The Application's bot_data, which holds the selection, is kept by main().
_BOT_DATA: dict = {}


def _selected_persona() -> str:
    from app.core.ipc import web_id_for
    from app.utils import personas
    web = web_id_for(_BOT_DATA.get("account", 1))
    return personas.persona_of(web) if web else personas.DEFAULT


def _pictures_dir():
    """The selected account's persona's pictures. Asking for them also makes the rest of this command work as that
    persona (personas.scope): the database rows it reads and writes are that persona's."""
    from app.utils import personas
    pid = _selected_persona()
    personas._scope.set(pid)
    return personas.pictures_dir(pid)


def _instructions_path():
    from app.utils import personas
    return personas.instructions_path(_selected_persona())


def _load_instructions() -> str:
    from app.utils import personas
    return personas.read_text(_selected_persona())


def _save_instructions(text: str):
    from app.utils import personas
    personas.save_text(_selected_persona(), text)


def _fmt_bool(val) -> str:
    return "✅" if val else "❌"


def _escape(text: str) -> str:
    for ch in r"\_*[]()~`>#+-=|{}.!":
        text = text.replace(ch, f"\\{ch}")
    return text


# ── /account ──────────────────────────────────────────────────────────────────
@owner_only
async def cmd_account(update: Update, context: ContextTypes.DEFAULT_TYPE):
    current = _get_account(context)
    snap_on = _snap_enabled()

    # Snapchat target names: "snap" (account 1), "snap2", "snap3", ...
    snap_targets = []
    if snap_on or NUM_SNAP_ACCOUNTS:
        n_snap = max(1, NUM_SNAP_ACCOUNTS)
        snap_targets = ["snap"] + [f"snap{i}" for i in range(2, n_snap + 1)]

    if not context.args:
        if _is_tiktok(current):
            cur_str = "*TikTok*" if NUM_TIKTOK_ACCOUNTS <= 1 else f"*TikTok #{_tiktok_index(current)}*"
        elif _is_insta(current):
            cur_str = "*Instagram*" if NUM_INSTA_ACCOUNTS <= 1 else f"*Instagram #{_insta_index(current)}*"
        elif _is_mc(current):
            cur_str = "*Minecraft*" if NUM_MC_ACCOUNTS <= 1 else f"*Minecraft #{_mc_index(current)}*"
        elif _is_imsg(current):
            cur_str = "*iMessage*" if NUM_IMSG_ACCOUNTS <= 1 else f"*iMessage #{_imsg_index(current)}*"
        elif _is_tg(current):
            cur_str = "*Telegram*" if NUM_TG_ACCOUNTS <= 1 else f"*Telegram #{_tg_index(current)}*"
        elif _is_snap(current):
            cur_str = "*Snapchat*" if NUM_SNAP_ACCOUNTS <= 1 else f"*Snapchat #{_snap_index(current)}*"
        else:
            cur_str = f"*account {current}* of {NUM_ACCOUNTS}"
        targets = [f"`{i}`" for i in range(1, NUM_ACCOUNTS + 1)]
        targets += [f"`{t}`" for t in snap_targets]
        targets += [f"`{'tiktok' if i == 1 else f'tiktok{i}'}`" for i in range(1, NUM_TIKTOK_ACCOUNTS + 1)]
        targets += [f"`{'insta' if i == 1 else f'insta{i}'}`" for i in range(1, NUM_INSTA_ACCOUNTS + 1)]
        targets += [f"`{'mc' if i == 1 else f'mc{i}'}`" for i in range(1, NUM_MC_ACCOUNTS + 1)]
        targets += [f"`{'x' if i == 1 else f'x{i}'}`" for i in range(1, NUM_X_ACCOUNTS + 1)]
        targets += [f"`{'reddit' if i == 1 else f'reddit{i}'}`" for i in range(1, NUM_REDDIT_ACCOUNTS + 1)]
        targets += [f"`{'wa' if i == 1 else f'wa{i}'}`" for i in range(1, NUM_WHATSAPP_ACCOUNTS + 1)]
        targets += [f"`{'imsg' if i == 1 else f'imsg{i}'}`" for i in range(1, NUM_IMSG_ACCOUNTS + 1)]
        targets += [f"`{'tg' if i == 1 else f'tg{i}'}`" for i in range(1, NUM_TG_ACCOUNTS + 1)]
        await update.message.reply_text(
            f"Currently targeting {cur_str}.\n"
            f"Available targets: {', '.join(targets)}\n"
            f"Switch with `/account <n>`, `/account snap`, `/account tiktok`, `/account insta`, "
            f"`/account x`, `/account reddit`, `/account wa`, `/account mc` or `/account imsg`.",
            parse_mode=ParseMode.MARKDOWN
        )
        return

    arg = context.args[0].lower().strip()

    # "tiktok", "tt", "tiktok2" -> TikTok account N.
    tt_match = re.fullmatch(r"(?:tiktok|tt)(\d*)", arg)
    if tt_match:
        idx = int(tt_match.group(1)) if tt_match.group(1) else 1
        if not NUM_TIKTOK_ACCOUNTS or idx > NUM_TIKTOK_ACCOUNTS:
            await update.message.reply_text(f"❌ {NUM_TIKTOK_ACCOUNTS or 'No'} TikTok account(s) signed in. "
                                            "Add one from the panel's Accounts page.")
            return
        context.bot_data["account"] = "tiktok" if idx == 1 else f"tiktok{idx}"
        label = "*TikTok*" if NUM_TIKTOK_ACCOUNTS <= 1 else f"*TikTok #{idx}*"
        await update.message.reply_text(f"✅ Switched to {label}.", parse_mode=ParseMode.MARKDOWN)
        return

    # "tg", "telegram", "tg2" -> the persona's own Telegram account N (never this bot).
    tg_match = re.fullmatch(r"(?:tg|telegram)(\d*)", arg)
    if tg_match:
        idx = int(tg_match.group(1)) if tg_match.group(1) else 1
        if not NUM_TG_ACCOUNTS or idx > NUM_TG_ACCOUNTS:
            await update.message.reply_text(f"❌ {NUM_TG_ACCOUNTS or 'No'} Telegram account(s) added. "
                                            "Sign one in from the panel's Accounts page.")
            return
        context.bot_data["account"] = "tg" if idx == 1 else f"tg{idx}"
        label = "*Telegram*" if NUM_TG_ACCOUNTS <= 1 else f"*Telegram #{idx}*"
        await update.message.reply_text(f"✅ Switched to {label}.", parse_mode=ParseMode.MARKDOWN)
        return

    # "imsg", "imessage", "im", "imsg2" -> iMessage account N.
    im_match = re.fullmatch(r"(?:imsg|imessage|im)(\d*)", arg)
    if im_match:
        idx = int(im_match.group(1)) if im_match.group(1) else 1
        if not NUM_IMSG_ACCOUNTS or idx > NUM_IMSG_ACCOUNTS:
            await update.message.reply_text(f"❌ {NUM_IMSG_ACCOUNTS or 'No'} iMessage account(s) added. "
                                            "Add one from the panel's Accounts page.")
            return
        context.bot_data["account"] = "imsg" if idx == 1 else f"imsg{idx}"
        label = "*iMessage*" if NUM_IMSG_ACCOUNTS <= 1 else f"*iMessage #{idx}*"
        await update.message.reply_text(f"✅ Switched to {label}.", parse_mode=ParseMode.MARKDOWN)
        return

    # "insta", "instagram", "ig", "insta2" -> Instagram account N.
    ig_match = re.fullmatch(r"(?:insta|instagram|ig)(\d*)", arg)
    if ig_match:
        idx = int(ig_match.group(1)) if ig_match.group(1) else 1
        if not NUM_INSTA_ACCOUNTS or idx > NUM_INSTA_ACCOUNTS:
            await update.message.reply_text(f"❌ {NUM_INSTA_ACCOUNTS or 'No'} Instagram account(s) added. "
                                            "Add one from the panel's Accounts page.")
            return
        context.bot_data["account"] = "insta" if idx == 1 else f"insta{idx}"
        label = "*Instagram*" if NUM_INSTA_ACCOUNTS <= 1 else f"*Instagram #{idx}*"
        await update.message.reply_text(f"✅ Switched to {label}.", parse_mode=ParseMode.MARKDOWN)
        return

    # "x", "twitter", "x2" -> X account N.
    x_match = re.fullmatch(r"(?:x|twitter)(\d*)", arg)
    if x_match:
        idx = int(x_match.group(1)) if x_match.group(1) else 1
        if not NUM_X_ACCOUNTS or idx > NUM_X_ACCOUNTS:
            await update.message.reply_text(f"❌ {NUM_X_ACCOUNTS or 'No'} X account(s) added. "
                                            "Add one from the panel's Accounts page.")
            return
        context.bot_data["account"] = "x" if idx == 1 else f"x{idx}"
        label = "*X*" if NUM_X_ACCOUNTS <= 1 else f"*X #{idx}*"
        await update.message.reply_text(f"✅ Switched to {label}.", parse_mode=ParseMode.MARKDOWN)
        return

    # "reddit", "rd", "reddit2" -> Reddit account N. Not a bare "r": too easy to hit by accident.
    reddit_match = re.fullmatch(r"(?:reddit|rd)(\d*)", arg)
    if reddit_match:
        idx = int(reddit_match.group(1)) if reddit_match.group(1) else 1
        if not NUM_REDDIT_ACCOUNTS or idx > NUM_REDDIT_ACCOUNTS:
            await update.message.reply_text(f"❌ {NUM_REDDIT_ACCOUNTS or 'No'} Reddit account(s) added. "
                                            "Add one from the panel's Accounts page.")
            return
        context.bot_data["account"] = "reddit" if idx == 1 else f"reddit{idx}"
        label = "*Reddit*" if NUM_REDDIT_ACCOUNTS <= 1 else f"*Reddit #{idx}*"
        await update.message.reply_text(f"✅ Switched to {label}.", parse_mode=ParseMode.MARKDOWN)
        return

    # "wa", "whatsapp", "wa2" -> WhatsApp account N.
    wa_match = re.fullmatch(r"(?:wa|whatsapp)(\d*)", arg)
    if wa_match:
        idx = int(wa_match.group(1)) if wa_match.group(1) else 1
        if not NUM_WHATSAPP_ACCOUNTS or idx > NUM_WHATSAPP_ACCOUNTS:
            await update.message.reply_text(f"❌ {NUM_WHATSAPP_ACCOUNTS or 'No'} WhatsApp account(s) added. "
                                            "Link one from the panel's Accounts page.")
            return
        context.bot_data["account"] = "wa" if idx == 1 else f"wa{idx}"
        label = "*WhatsApp*" if NUM_WHATSAPP_ACCOUNTS <= 1 else f"*WhatsApp #{idx}*"
        await update.message.reply_text(f"✅ Switched to {label}.", parse_mode=ParseMode.MARKDOWN)
        return

    # "mc", "minecraft", "mc2" -> Minecraft account N.
    mc_match = re.fullmatch(r"(?:mc|minecraft)(\d*)", arg)
    if mc_match:
        idx = int(mc_match.group(1)) if mc_match.group(1) else 1
        if not NUM_MC_ACCOUNTS or idx > NUM_MC_ACCOUNTS:
            await update.message.reply_text(f"❌ {NUM_MC_ACCOUNTS or 'No'} Minecraft account(s) added. "
                                            "Add one from the panel's Accounts page.")
            return
        context.bot_data["account"] = "mc" if idx == 1 else f"mc{idx}"
        label = "*Minecraft*" if NUM_MC_ACCOUNTS <= 1 else f"*Minecraft #{idx}*"
        await update.message.reply_text(f"✅ Switched to {label}. /mc says what it is doing.",
                                        parse_mode=ParseMode.MARKDOWN)
        return

    # "snap", "snapchat", "snap2", "snapchat2" -> Snapchat account N.
    snap_match = re.fullmatch(r"(?:snap|snapchat)(\d*)", arg)
    if snap_match:
        idx = int(snap_match.group(1)) if snap_match.group(1) else 1
        target = "snap" if idx == 1 else f"snap{idx}"
        context.bot_data["account"] = target
        n_snap = max(1, NUM_SNAP_ACCOUNTS)
        label = "*Snapchat*" if n_snap <= 1 else f"*Snapchat #{idx}*"
        warn = "" if snap_on else "\n⚠️ Note: snapchat.enabled is false in config, start the Snapchat bridge for commands to take effect."
        if idx > n_snap and NUM_SNAP_ACCOUNTS:
            warn += f"\n⚠️ Only {n_snap} Snapchat account(s) configured."
        await update.message.reply_text(
            f"✅ Switched to {label}.{warn}",
            parse_mode=ParseMode.MARKDOWN
        )
        return

    if arg in ("discord",):
        context.bot_data["account"] = 1
        await update.message.reply_text("✅ Switched to *account 1* (Discord).", parse_mode=ParseMode.MARKDOWN)
        return

    try:
        n = int(arg)
    except ValueError:
        await update.message.reply_text("❌ Usage: /account <number> or /account snap")
        return

    if n < 1 or n > NUM_ACCOUNTS:
        await update.message.reply_text(
            f"❌ Invalid account. You have {NUM_ACCOUNTS} Discord account(s) configured (1–{NUM_ACCOUNTS})."
        )
        return

    context.bot_data["account"] = n
    await update.message.reply_text(
        f"✅ Switched to *account {n}* of {NUM_ACCOUNTS}.",
        parse_mode=ParseMode.MARKDOWN
    )


# ── /ping ─────────────────────────────────────────────────────────────────────
@owner_only
async def cmd_ping(update: Update, context: ContextTypes.DEFAULT_TYPE):
    start = time.time()
    msg = await update.message.reply_text("🟢 Controller is running, measuring latency...")
    latency = (time.time() - start) * 1000
    await msg.edit_text(
        f"🟢 Controller is running.\nLatency: `{latency:.0f} ms`",
        parse_mode=ParseMode.MARKDOWN
    )


# ── /status, live bot state via IPC ─────────────────────────────────────────
@owner_only
async def cmd_status(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    cmd_id = _send_command(account, "get_status")
    result = await _wait_for_result(account, cmd_id, timeout=10.0)

    if not result:
        await update.message.reply_text(
            f"{label}⚠️ LLMSelfbot didn't respond. Make sure the IPC bridge is running in main.py."
        )
        return

    try:
        cfg = _load_config()
        bot_cfg = cfg.get("bot", {})
        mood = result.get("mood", "?")
        paused = result.get("paused", False)
        channels = result.get("active_channels", 0)
        ignored = result.get("ignored_users", 0)
        lines = [
            f"📊 *{label}Bot Status*",
            f"  paused: {_fmt_bool(paused)}",
            f"  allow\\_dm: {_fmt_bool(bot_cfg.get('allow_dm'))}",
            f"  allow\\_gc: {_fmt_bool(bot_cfg.get('allow_gc'))}",
            f"  allow\\_server: {_fmt_bool(bot_cfg.get('allow_server', True))}",
            f"  mood: `{mood}`",
            f"  active channels: {channels}",
            f"  ignored users: {ignored}",
        ]
        await update.message.reply_text("\n".join(lines), parse_mode=ParseMode.MARKDOWN)
    except Exception as e:
        await update.message.reply_text(f"❌ Error: {e}")


# ── /config ───────────────────────────────────────────────────────────────────
@owner_only
async def cmd_config(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    args = context.args

    if not args:
        try:
            cfg = _load_config()
            bot_cfg = cfg.get("bot", {})
            tts = bot_cfg.get("tts") or {}
            mood = bot_cfg.get("mood") or {}
            late = bot_cfg.get("late_reply") or {}
            nudge = bot_cfg.get("nudge") or {}
            fr = bot_cfg.get("friend_requests") or {}
            stale = bot_cfg.get("stale_reply") or {}
            status = bot_cfg.get("status") or {}
            notif = cfg.get("notifications") or {}
            wait_times = bot_cfg.get("batch_wait_times") or []
            wt_str = "  ".join(f"{w['time']}s" + (f"-{w['to']}s" if w.get('to') and w['to'] > w['time'] else "") + f"({w['weight']})" for w in wait_times)
            mood_list = ", ".join(mood.get("moods", {}).keys())
            nudge_hours = nudge.get("send_during_hours", [10, 22])
            models = bot_cfg.get("groq_models", [])
            tts_tones = tts.get('tones', [])
            status_statuses = status.get('statuses', [])
            SEP = "`─────────────────────────────`"

            def e(text: str) -> str:
                """Escape a plain string for MarkdownV2."""
                for ch in r"\_*[]()~`>#+-=|{}.!":
                    text = text.replace(ch, f"\\{ch}")
                return text

            def row(key: str, val) -> str:
                """key in monospace, plain escaped value."""
                v = str(val) if val is not None else "not set"
                return f"  `{key}` \u2014 {e(v)}"

            def brow(key: str, val) -> str:
                """key in monospace, true/false for booleans."""
                word = "true" if val else "false"
                return f"  `{key}` \u2014 {word}"

            title_label = f" \u2014 {e(label.strip())}" if label else ""
            lines = [
                f"⚙️ *Bot Config{title_label}*",
                SEP,
                "  🔧  *General*",
                row("prefix",          bot_cfg.get("prefix")),
                row("trigger",         bot_cfg.get("trigger")),
                row("owner_id",        bot_cfg.get("owner_id")),
                row("priority_prefix", bot_cfg.get("priority_prefix")),
                SEP,
                "  💬  *Responses*",
                brow("allow_dm",                  bot_cfg.get("allow_dm")),
                brow("allow_gc",                  bot_cfg.get("allow_gc")),
                brow("allow_server",               bot_cfg.get("allow_server", True)),
                brow("discord_commands_enabled",   bot_cfg.get("discord_commands_enabled", True)),
                brow("hold_conversation",          bot_cfg.get("hold_conversation")),
                brow("realistic_typing",           bot_cfg.get("realistic_typing")),
                brow("reply_ping",                 bot_cfg.get("reply_ping")),
                brow("disable_mentions",           bot_cfg.get("disable_mentions")),
                brow("batch_messages",             bot_cfg.get("batch_messages")),
                row("batch_wait_times",            wt_str or "not set"),
                SEP,
                "  🎭  *Behaviour*",
                row("ignore_chance",  bot_cfg.get("ignore_chance")),
                row("typo_chance",    bot_cfg.get("typo_chance")),
                brow("anti_age_ban", bot_cfg.get("anti_age_ban")),
                SEP,
                "  🤖  *Models*",
                row("groq_models",         ", ".join(models) if isinstance(models, list) else str(models)),
                row("groq_image_model",    bot_cfg.get("groq_image_model")),
                row("groq_whisper_model",  bot_cfg.get("groq_whisper_model")),
                SEP,
                "  🔊  *TTS*",
                brow("tts.enabled", tts.get("enabled")),
                row("tts.voice",    tts.get("voice")),
                row("tts.tones",    ", ".join(tts_tones) if isinstance(tts_tones, list) else str(tts_tones)),
                SEP,
                "  😶  *Mood*",
                brow("mood.enabled",            mood.get("enabled")),
                row("mood.shift_interval_min",  mood.get("shift_interval_min")),
                row("mood.shift_interval_max",  mood.get("shift_interval_max")),
                row("mood.moods",               mood_list or "none"),
                SEP,
                "  🕐  *Status*",
                brow("status.enabled",             status.get("enabled")),
                row("status.change_interval_min",  status.get("change_interval_min")),
                row("status.change_interval_max",  status.get("change_interval_max")),
                row("status.statuses",             ", ".join(status_statuses) if isinstance(status_statuses, list) else str(status_statuses)),
                SEP,
                "  💬  *Late Reply*",
                brow("late_reply.enabled",    late.get("enabled")),
                row("late_reply.threshold",   late.get("threshold")),
                SEP,
                "  🗑️  *Stale Reply* _\\(servers & GCs only\\)_",
                brow("stale_reply.enabled",      stale.get("enabled", False)),
                row("stale_reply.max_messages",  stale.get("max_messages", 10)),
                row("stale_reply.min_age",       f"{stale.get('min_age', 120)}s"),
                SEP,
                "  💤  *Nudge*",
                brow("nudge.enabled",              nudge.get("enabled", False)),
                row("nudge.threshold_days",        nudge.get("threshold_days", 2)),
                row("nudge.check_interval_hours",  nudge.get("check_interval_hours", 6)),
                row("nudge.send_during_hours",     f"{nudge_hours[0]}:00\u2013{nudge_hours[1]}:00"),
                SEP,
                "  👥  *Friend Requests*",
                brow("friend_requests.enabled",          fr.get("enabled", True)),
                row("friend_requests.accept_delay_min",  f"{fr.get('accept_delay_min', 120)}s"),
                row("friend_requests.accept_delay_max",  f"{fr.get('accept_delay_max', 600)}s"),
                SEP,
                "  🔔  *Notifications*",
                row("error_webhook",                  "set" if notif.get("error_webhook") else "not set"),
                brow("ratelimit_notifications",        notif.get("ratelimit_notifications")),
                brow("telegram_error_notifications",   notif.get("telegram_error_notifications", False)),
                SEP,
                "*✏️ To edit:* `/config key value`",
                "_e\\.g\\. /config tts\\.enabled true_",
            ]
            await update.message.reply_text("\n".join(lines), parse_mode=ParseMode.MARKDOWN_V2)
        except Exception as e:
            await update.message.reply_text(f"❌ Error reading config: {e}")
        return

    if len(args) < 2:
        await update.message.reply_text("Usage: /config <key> <value>\nExample: /config tts.enabled true")
        return

    key = args[0]
    value = " ".join(args[1:])

    def coerce(v, existing=None):
        if v.lower() == "true": return True
        if v.lower() == "false": return False
        try: return int(v)
        except ValueError: pass
        try: return float(v)
        except ValueError: pass
        LIST_KEYS = {"groq_models", "tones", "statuses"}
        keys_parts = key.split(".")
        if isinstance(existing, list) or (keys_parts[-1] in LIST_KEYS):
            return [item.strip() for item in v.split(",") if item.strip()]
        return v

    try:
        from app.utils import configstore
        # As the selected account has it: its persona's own value where it has one, everyone's otherwise.
        pid = _selected_persona()
        cfg = configstore.effective(pid)
        keys_parts = key.split(".")
        dotted = None
        old_val = None
        for _section in ["bot", "notifications"]:
            _candidate = cfg.get(_section, {})
            _found = True
            for k in keys_parts[:-1]:
                if not isinstance(_candidate, dict) or k not in _candidate:
                    _found = False
                    break
                _candidate = _candidate[k]
            if _found and isinstance(_candidate, dict) and keys_parts[-1] in _candidate:
                dotted = f"{_section}.{key}"
                old_val = _candidate[keys_parts[-1]]
                break
        if dotted is None:
            await update.message.reply_text(f"❌ Key `{key}` not found in config.")
            return
        new_val = coerce(value, old_val)
        # Written where it comes from (configstore.set_effective), as ,config does on Discord: rewriting the whole
        # file put one persona's change into everyone's, and a crash mid-write could leave it half written.
        configstore.set_effective(dotted, new_val, persona=pid)
        _send_command(account, "config_update", {"key": dotted})
        await update.message.reply_text(
            f"{label}✅ `{key}` updated: `{old_val}` → `{new_val}`",
            parse_mode=ParseMode.MARKDOWN
        )
    except Exception as e:
        await update.message.reply_text(f"❌ Error: {e}")


@owner_only
async def cmd_getconfig(update: Update, context: ContextTypes.DEFAULT_TYPE):
    if not _CONFIG_YAML.exists():
        await update.message.reply_text("❌ config.yaml not found.")
        return
    await update.message.reply_document(
        document=open(_CONFIG_YAML, "rb"),
        filename="config.yaml",
        caption="📄 config.yaml"
    )


@owner_only
async def cmd_setconfig(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    if not update.message.document:
        await update.message.reply_text(
            "📎 Attach a `.yaml` file to update the config.\n"
            "Example: send /setconfig with a config.yaml attached."
        )
        return
    doc = update.message.document
    if not doc.file_name.endswith(".yaml"):
        await update.message.reply_text("❌ Only `.yaml` files are supported.")
        return
    try:
        import yaml
        tg_file = await doc.get_file()
        content = await tg_file.download_as_bytearray()
        text = content.decode("utf-8")
        yaml.safe_load(text)
    except UnicodeDecodeError:
        await update.message.reply_text("❌ Could not read file, make sure it's valid UTF-8.")
        return
    except Exception as e:
        await update.message.reply_text(f"❌ Invalid YAML: {e}")
        return
    _CONFIG_YAML.write_text(text, encoding="utf-8")
    _send_command(account, "restart")
    await update.message.reply_text("✅ Config updated. Restart command sent to selfbot.")


@owner_only
async def cmd_getdb(update: Update, context: ContextTypes.DEFAULT_TYPE):
    if not _DB_PATH.exists():
        await update.message.reply_text("❌ bot_data.db not found.")
        return
    from app.utils.db import write_back
    await asyncio.to_thread(write_back)
    await update.message.reply_document(
        document=open(_DB_PATH, "rb"),
        filename="bot_data.db",
        caption="🗄️ bot_data.db"
    )


@owner_only
async def cmd_prompt(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    args = context.args

    if not args:
        text = _load_instructions()
        if text:
            if len(text) > 3800:
                for i in range(0, len(text), 3800):
                    await update.message.reply_text(f"```\n{text[i:i+3800]}\n```", parse_mode=ParseMode.MARKDOWN)
            else:
                await update.message.reply_text(f"📝 Current instructions:\n```\n{text}\n```", parse_mode=ParseMode.MARKDOWN)
        else:
            await update.message.reply_text("No instructions currently set.")
        return

    if args[0].lower() == "clear":
        _save_instructions("")
        _send_command(account, "instructions_update", {"text": ""})
        await update.message.reply_text("🗑️ Instructions cleared.")
        return

    new_text = " ".join(args)
    _save_instructions(new_text)
    _send_command(account, "instructions_update", {"text": new_text})
    await update.message.reply_text("✅ Instructions updated.")


@owner_only
async def cmd_getinstructions(update: Update, context: ContextTypes.DEFAULT_TYPE):
    if not _instructions_path().exists():
        await update.message.reply_text("❌ instructions.txt not found.")
        return
    await update.message.reply_document(
        document=open(_instructions_path(), "rb"),
        filename="instructions.txt",
        caption="📝 instructions.txt"
    )


@owner_only
async def cmd_instructions_file(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    doc = update.message.document
    if not doc or not doc.file_name.endswith(".txt"):
        return
    try:
        tg_file = await doc.get_file()
        content = await tg_file.download_as_bytearray()
        text = content.decode("utf-8")
    except Exception as e:
        await update.message.reply_text(f"❌ Could not read file: {e}")
        return
    _save_instructions(text)
    _send_command(account, "instructions_update", {"text": text})
    await update.message.reply_text("✅ Instructions updated from file!")


# ── /leaderboard, via IPC with pagination ───────────────────────────────────
@owner_only
async def cmd_leaderboard(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    import re as _re
    from telegram import InlineKeyboardButton, InlineKeyboardMarkup

    filter_str = context.args[0] if context.args else None
    if filter_str:
        m = _re.fullmatch(r"(\d+(?:\.\d+)?)\s*([hdwm])", filter_str.strip().lower())
        if not m:
            await update.message.reply_text(
                "Invalid filter\\. Examples: /leaderboard 24h · /leaderboard 7d · /leaderboard 1w",
                parse_mode=ParseMode.MARKDOWN_V2
            )
            return

    wait_msg = await update.message.reply_text("📊 Fetching leaderboard\\.\\.\\.", parse_mode=ParseMode.MARKDOWN_V2)
    cmd_id = _send_command(account, "get_leaderboard", {"filter": filter_str})
    result = await _wait_for_result(account, cmd_id, timeout=15.0)

    if not result:
        await wait_msg.edit_text(f"{label}⚠️ LLMSelfbot didn't respond in time\\.", parse_mode=ParseMode.MARKDOWN_V2)
        return

    rows = result.get("rows", [])
    filter_label = result.get("filter_label", "all time")

    if not rows:
        safe_label = _escape(f"{label}No conversations recorded ({filter_label}).")
        await wait_msg.edit_text(safe_label, parse_mode=ParseMode.MARKDOWN_V2)
        return

    PER_PAGE = 10
    total_pages = max(1, (len(rows) + PER_PAGE - 1) // PER_PAGE)
    medal = ["🥇", "🥈", "🥉"]

    def _build_lb_page(page: int) -> str:
        start = page * PER_PAGE
        chunk = rows[start:start + PER_PAGE]
        header_raw = f"📊 {label}Leaderboard, {filter_label}  (page {page+1}/{total_pages})"
        lines = [_escape(header_raw), ""]
        for i, row in enumerate(chunk):
            rank_n = start + i
            rank = medal[rank_n] if rank_n < 3 else f"\\#{rank_n+1}"
            msg_count = row["message_count"]
            msg_str = f"{msg_count} msg{'s' if msg_count != 1 else ''}"
            name_esc = _escape(row["username"])
            date_esc = _escape(row["first_seen_fmt"])
            lines.append(f"{rank} `{name_esc}`, {_escape(msg_str)} · since {date_esc}")
        return "\n".join(lines)

    def _build_lb_keyboard(page: int, filter_arg: str):
        buttons = []
        if page > 0:
            buttons.append(InlineKeyboardButton("◀ Prev", callback_data=f"lb:{page-1}:{filter_arg or ''}:{account}"))
        if page < total_pages - 1:
            buttons.append(InlineKeyboardButton("Next ▶", callback_data=f"lb:{page+1}:{filter_arg or ''}:{account}"))
        return InlineKeyboardMarkup([buttons]) if buttons else None

    kb = _build_lb_keyboard(0, filter_str)
    await wait_msg.edit_text(
        _build_lb_page(0),
        parse_mode=ParseMode.MARKDOWN_V2,
        reply_markup=kb,
    )


async def _leaderboard_callback(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """Handle ◀/▶ pagination for /leaderboard."""
    from telegram import InlineKeyboardButton, InlineKeyboardMarkup
    query = update.callback_query
    if not query:
        return
    user = query.from_user
    if not user or user.id != TG_OWNER_ID:
        await query.answer("Not authorised.")
        return
    await query.answer()

    parts = query.data.split(":", 3)
    if len(parts) < 4 or parts[0] != "lb":
        return
    page = int(parts[1])
    filter_str = parts[2] or None
    account = parts[3] if _is_snap(parts[3]) else int(parts[3])

    cmd_id = _send_command(account, "get_leaderboard", {"filter": filter_str})
    result = await _wait_for_result(account, cmd_id, timeout=15.0)
    if not result:
        await query.edit_message_text("⚠️ LLMSelfbot didn't respond in time.")
        return

    rows = result.get("rows", [])
    filter_label = result.get("filter_label", "all time")
    label = _account_label(account)

    if not rows:
        await query.edit_message_text(f"{label}No conversations recorded ({filter_label}).")
        return

    PER_PAGE = 10
    total_pages = max(1, (len(rows) + PER_PAGE - 1) // PER_PAGE)
    medal = ["🥇", "🥈", "🥉"]

    def _build_lb_page(pg: int) -> str:
        start = pg * PER_PAGE
        chunk = rows[start:start + PER_PAGE]
        header_raw = f"📊 {label}Leaderboard, {filter_label}  (page {pg+1}/{total_pages})"
        lines = [_escape(header_raw), ""]
        for i, row in enumerate(chunk):
            rank_n = start + i
            rank = medal[rank_n] if rank_n < 3 else f"\\#{rank_n+1}"
            msg_count = row["message_count"]
            msg_str = f"{msg_count} msg{'s' if msg_count != 1 else ''}"
            name_esc = _escape(row["username"])
            date_esc = _escape(row["first_seen_fmt"])
            lines.append(f"{rank} `{name_esc}`, {_escape(msg_str)} · since {date_esc}")
        return "\n".join(lines)

    def _build_lb_keyboard(pg: int):
        buttons = []
        if pg > 0:
            buttons.append(InlineKeyboardButton("◀ Prev", callback_data=f"lb:{pg-1}:{filter_str or ''}:{account}"))
        if pg < total_pages - 1:
            buttons.append(InlineKeyboardButton("Next ▶", callback_data=f"lb:{pg+1}:{filter_str or ''}:{account}"))
        return InlineKeyboardMarkup([buttons]) if buttons else None

    await query.edit_message_text(
        _build_lb_page(page),
        parse_mode=ParseMode.MARKDOWN_V2,
        reply_markup=_build_lb_keyboard(page),
    )


# ── /clear, delete all messages in the Telegram chat ────────────────────────
_bot_message_ids: list[int] = []   # track message IDs sent by the controller

@owner_only
async def cmd_clear(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """Delete everything recent in this chat: bots can only delete their own messages in private chats, so bot messages + the /clear command, plus a 200-id sweep."""
    chat_id = update.effective_chat.id
    clear_msg_id = update.message.message_id

    # Delete the /clear command first
    try:
        await update.message.delete()
    except Exception:
        pass

    # tracked ids + a sweep of recent history, catches everything regardless of tracking
    ids_to_delete = set(_bot_message_ids)
    _bot_message_ids.clear()

    for msg_id in range(max(1, clear_msg_id - 200), clear_msg_id):
        ids_to_delete.add(msg_id)

    deleted = 0
    failed = 0
    for msg_id in sorted(ids_to_delete, reverse=True):
        try:
            await context.bot.delete_message(chat_id=chat_id, message_id=msg_id)
            deleted += 1
        except Exception:
            failed += 1

    note = await context.bot.send_message(
        chat_id=chat_id,
        text=f"🧹 Cleared {deleted} message(s)." + (f" ({failed} couldn't be deleted, normal for old/user messages)" if failed else ""),
    )
    _bot_message_ids.append(note.message_id)


# ── /imagels, browse images as photos with full descriptions ─────────────────
@owner_only
async def cmd_imagels(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """Send images one by one as actual photos with their full AI description as caption."""
    from telegram import InlineKeyboardButton, InlineKeyboardMarkup
    try:
        from app.utils.db import get_picture_description
        if not _pictures_dir().exists():
            await update.message.reply_text("No pictures folder found.")
            return
        exts = {".jpg", ".jpeg", ".png", ".gif", ".webp", ".mp4"}
        files = sorted([f for f in _pictures_dir().iterdir() if f.suffix.lower() in exts])
        if not files:
            await update.message.reply_text("No images saved yet.")
            return

        total = len(files)

        # send page 0 with ◀ ▶ buttons, nav state rides in the callback data
        def _build_nav(index: int):
            buttons = []
            if index > 0:
                buttons.append(InlineKeyboardButton("◀ Prev", callback_data=f"imgls:{index-1}"))
            if index < total - 1:
                buttons.append(InlineKeyboardButton("Next ▶", callback_data=f"imgls:{index+1}"))
            buttons.append(InlineKeyboardButton("🗑 Delete", callback_data=f"imgdel:{index}"))
            return InlineKeyboardMarkup([buttons]) if buttons else None

        async def _send_image(idx: int, reply_to=None):
            f = files[idx]
            desc = get_picture_description(f.name) or "(no description)"
            caption = f"🖼 `{f.name}`, {idx+1}/{total}\n\n{desc}"
            # Truncate to Telegram's 1024-char caption limit
            if len(caption) > 1024:
                caption = caption[:1021] + "…"
            kb = _build_nav(idx)
            if f.suffix.lower() == ".mp4":
                target = reply_to or update.message
                return await target.reply_video(video=open(f, "rb"), caption=caption, reply_markup=kb)
            try:
                if reply_to:
                    return await reply_to.reply_photo(
                        photo=open(f, "rb"),
                        caption=caption,
                        reply_markup=kb,
                    )
                else:
                    return await update.message.reply_photo(
                        photo=open(f, "rb"),
                        caption=caption,
                        reply_markup=kb,
                    )
            except Exception:
                # Fallback: send as document if photo fails (e.g. webp)
                cap2 = caption[:1024]
                if reply_to:
                    return await reply_to.reply_document(
                        document=open(f, "rb"),
                        filename=f.name,
                        caption=cap2,
                        reply_markup=kb,
                    )
                return await update.message.reply_document(
                    document=open(f, "rb"),
                    filename=f.name,
                    caption=cap2,
                    reply_markup=kb,
                )

        await _send_image(0)

    except Exception as e:
        await update.message.reply_text(f"❌ Error: {e}")


async def _imagels_callback(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """Handle ◀/▶ navigation and 🗑 delete for /imagels."""
    from telegram import InlineKeyboardButton, InlineKeyboardMarkup
    query = update.callback_query
    if not query:
        return
    if not query.from_user or query.from_user.id != TG_OWNER_ID:
        await query.answer("Not authorised.")
        return
    await query.answer()

    data = query.data
    if not (data.startswith("imgls:") or data.startswith("imgdel:")):
        return

    try:
        from app.utils.db import get_picture_description, delete_picture_db, rename_picture_db
        exts = {".jpg", ".jpeg", ".png", ".gif", ".webp", ".mp4"}

        if data.startswith("imgdel:"):
            idx = int(data.split(":")[1])
            files = sorted([f for f in _pictures_dir().iterdir() if f.suffix.lower() in exts])
            if idx >= len(files):
                await query.edit_message_caption(caption="❌ Image not found (already deleted?)")
                return
            target = files[idx]
            target.unlink(missing_ok=True)
            delete_picture_db(target.name)
            # Renumber remaining
            remaining = sorted(
                [f for f in _pictures_dir().iterdir() if f.suffix.lower() in exts],
                key=lambda f: int(f.stem[4:]) if f.stem.startswith("IMG_") and f.stem[4:].isdigit() else 99999
            )
            for i, rf in enumerate(remaining, start=1):
                if rf.stem.startswith("IMG_") and rf.stem[4:].isdigit() and int(rf.stem[4:]) != i:
                    new_name = f"IMG_{i}{rf.suffix}"
                    rf.rename(_pictures_dir() / new_name)
                    rename_picture_db(rf.name, new_name)
            await query.edit_message_caption(caption=f"🗑 Deleted `{target.name}`.")
            return

        # Navigation
        idx = int(data.split(":")[1])
        files = sorted([f for f in _pictures_dir().iterdir() if f.suffix.lower() in exts])
        total = len(files)
        if not files or idx >= total:
            await query.edit_message_caption(caption="No more images.")
            return

        f = files[idx]
        desc = get_picture_description(f.name) or "(no description)"
        caption = f"🖼 `{f.name}`, {idx+1}/{total}\n\n{desc}"
        if len(caption) > 1024:
            caption = caption[:1021] + "…"

        buttons = []
        if idx > 0:
            buttons.append(InlineKeyboardButton("◀ Prev", callback_data=f"imgls:{idx-1}"))
        if idx < total - 1:
            buttons.append(InlineKeyboardButton("Next ▶", callback_data=f"imgls:{idx+1}"))
        buttons.append(InlineKeyboardButton("🗑 Delete", callback_data=f"imgdel:{idx}"))
        kb = InlineKeyboardMarkup([buttons]) if buttons else None

        # Edit the existing message, replace the photo (or video)
        is_video = f.suffix.lower() == ".mp4"
        try:
            from telegram import InputMediaPhoto, InputMediaVideo
            media_cls = InputMediaVideo if is_video else InputMediaPhoto
            await query.edit_message_media(
                media=media_cls(media=open(f, "rb"), caption=caption),
                reply_markup=kb,
            )
        except Exception:
            # Fallback: send a new message
            if is_video:
                await query.message.reply_video(video=open(f, "rb"), caption=caption, reply_markup=kb)
            else:
                await query.message.reply_photo(photo=open(f, "rb"), caption=caption, reply_markup=kb)

    except Exception as e:
        try:
            await query.edit_message_caption(caption=f"❌ Error: {e}")
        except Exception:
            pass


@owner_only
async def cmd_imagedownload(update: Update, context: ContextTypes.DEFAULT_TYPE):
    if not context.args:
        await update.message.reply_text("Usage: /imagedownload <number>\nUse /imagels to see images.")
        return
    name = context.args[0]
    if not _pictures_dir().exists():
        await update.message.reply_text("No pictures folder found.")
        return
    exts = {".jpg", ".jpeg", ".png", ".gif", ".webp", ".mp4"}
    files = sorted([f for f in _pictures_dir().iterdir() if f.suffix.lower() in exts])
    target = None
    if name.isdigit():
        matches = [f for f in files if f.stem == f"IMG_{name}"]
        if matches:
            target = matches[0]
    if not target:
        matches = [f for f in files if name.lower() in f.name.lower()]
        if len(matches) == 1:
            target = matches[0]
        elif len(matches) > 1:
            await update.message.reply_text(f"Multiple matches: {', '.join(f.name for f in matches)}. Be more specific.")
            return
    if not target or not target.exists():
        await update.message.reply_text(f"❌ Image `{name}` not found.", parse_mode=ParseMode.MARKDOWN)
        return
    await update.message.reply_document(
        document=open(target, "rb"),
        filename=target.name,
        caption=f"🖼️ {target.name}"
    )


@owner_only
async def cmd_imagedelete(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if not context.args:
        await update.message.reply_text(
            "Usage: /imagedelete <n> [n2 n3 ...]\n"
            "Examples: /imagedelete 3  |  /imagedelete 1 4 7\n"
            "Use /imagels to see image numbers."
        )
        return

    # Parse all args, support "1,2,3", "1 2 3", or a mix
    raw = " ".join(context.args).replace(",", " ").split()
    nums = []
    for token in raw:
        token = token.strip()
        if token.isdigit():
            nums.append(token)
        else:
            await update.message.reply_text(f"❌ Invalid number: `{token}`")
            return

    if len(nums) == 1:
        # Single delete, use existing IPC command
        cmd_id = _send_command(account, "image_delete", {"name": nums[0]})
        result = await _wait_for_result(account, cmd_id, timeout=10.0)
        if result and result.get("ok"):
            await update.message.reply_text(f"{label}✅ Deleted image #{nums[0]}.")
        elif result:
            await update.message.reply_text(f"❌ {result.get('reason', 'Unknown error')}")
        else:
            await update.message.reply_text(f"{label}⚠️ LLMSelfbot did not respond in time.")
    else:
        # Multi-delete, send as a batch
        status = await update.message.reply_text(
            f"{label}⏳ Deleting {len(nums)} images: {', '.join(f'#{n}' for n in nums)}..."
        )
        cmd_id = _send_command(account, "image_delete_multi", {"names": nums})
        result = await _wait_for_result(account, cmd_id, timeout=15.0)
        if result and result.get("ok"):
            deleted = result.get("deleted", nums)
            failed = result.get("failed", [])
            lines = [f"{label}✅ Deleted {len(deleted)} image(s)."]
            if failed:
                lines.append(f"⚠️ Not found: {', '.join(f'#{n}' for n in failed)}")
            await status.edit_text("\n".join(lines))
        elif result:
            await status.edit_text(f"❌ {result.get('reason', 'Unknown error')}")
        else:
            await status.edit_text(f"{label}⚠️ LLMSelfbot did not respond in time.")


@owner_only
async def cmd_imagedesc(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if not context.args or len(context.args) < 2:
        await update.message.reply_text(
            "Usage: /imagedesc <n> <description>\n"
            "Example: /imagedesc 3 me at the beach in a blue hoodie, sunset in background\n"
            "Use /imagels to see image numbers. This replaces any existing (auto-generated "
            "or manual) description for that image."
        )
        return

    num = context.args[0].strip()
    if not num.isdigit():
        await update.message.reply_text(f"❌ Invalid number: `{num}`")
        return

    description = " ".join(context.args[1:]).strip()
    cmd_id = _send_command(account, "image_setdesc", {"name": num, "description": description})
    result = await _wait_for_result(account, cmd_id, timeout=10.0)
    if result and result.get("ok"):
        desc_preview = result.get("description", description)
        if len(desc_preview) > 200:
            desc_preview = desc_preview[:197] + "…"
        await update.message.reply_text(f"{label}✅ Description set for image #{num}:\n{desc_preview}")
    elif result:
        await update.message.reply_text(f"❌ {result.get('reason', 'Unknown error')}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot did not respond in time.")


@owner_only
async def cmd_imagedeleteall(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    cmd_id = _send_command(account, "image_delete_all")
    result = await _wait_for_result(account, cmd_id, timeout=10.0)
    if result:
        await update.message.reply_text(f"{label}✅ Deleted all {result.get('count', '?')} image(s).")
    else:
        await update.message.reply_text(f"{label}⚠️ Command sent, selfbot did not respond in time.")


def _next_img_index() -> int:
    """Return the next free IMG_N index in the pictures folder."""
    valid_exts = {".jpg", ".jpeg", ".png", ".gif", ".webp", ".mp4"}
    if not _pictures_dir().exists():
        _pictures_dir().mkdir(parents=True, exist_ok=True)
    used = set()
    for f in _pictures_dir().iterdir():
        if f.suffix.lower() in valid_exts and f.stem.startswith("IMG_") and f.stem[4:].isdigit():
            used.add(int(f.stem[4:]))
    idx = 1
    while idx in used:
        idx += 1
    return idx


def _extract_tg_file_info(msg):
    """Return (tg_file_coro_getter, filename_hint) for a message, or (None, None)."""
    valid_exts = (".jpg", ".jpeg", ".png", ".gif", ".webp")
    if msg.photo:
        return msg.photo[-1], "upload.jpg"
    elif msg.document:
        doc = msg.document
        fname = doc.file_name or ""
        is_img = (doc.mime_type and doc.mime_type.startswith("image/")) or any(fname.lower().endswith(e) for e in valid_exts)
        if is_img:
            return doc, fname or "upload.png"
    return None, None


async def _process_images(account, label, msg, file_infos):
    """Download, save and analyse (tg_obj, filename_hint) tuples; one status message, updated per image."""
    total = len(file_infos)
    status = await msg.reply_text(f"{label}⏳ Uploading {total} image{'s' if total > 1 else ''}...")

    saved = []   # (new_name, ext)
    for i, (tg_obj, filename_hint) in enumerate(file_infos, 1):
        if total > 1:
            try:
                await status.edit_text(f"{label}⏳ Downloading image {i}/{total}...")
            except Exception:
                pass
        try:
            image_bytes = await _tg_download_image(tg_obj)
        except Exception as e:
            await status.edit_text(f"❌ Failed to download image {i}: {e}")
            return

        ext = ".jpg"
        if filename_hint:
            _, e2 = os.path.splitext(filename_hint)
            if e2.lower() in {".jpg", ".jpeg", ".png", ".gif", ".webp"}:
                ext = e2.lower()

        idx = _next_img_index()
        new_name = f"IMG_{idx}{ext}"
        dest = _pictures_dir() / new_name
        try:
            dest.write_bytes(bytes(image_bytes))
        except Exception as e:
            await status.edit_text(f"❌ Failed to save image {i}: {e}")
            return
        saved.append((new_name, ext))

    # Now run vision analysis on each saved image sequentially
    results_text = []
    for i, (new_name, ext) in enumerate(saved, 1):
        if total > 1:
            try:
                await status.edit_text(
                    f"{label}⏳ Analysing image {i}/{total}: `{new_name}`..."
                )
            except Exception:
                pass
        else:
            try:
                await status.edit_text(f"{label}⏳ Saved as `{new_name}`, running AI vision analysis...")
            except Exception:
                pass

        cmd_id = _send_command(account, "image_analyse", {"name": new_name, "b64": "", "ext": ext})
        _VISION_TIMEOUT = 90.0
        _TICK = 15.0
        result = None
        f = _result_file(account)
        deadline = time.time() + _VISION_TIMEOUT
        while time.time() < deadline:
            await asyncio.sleep(min(_TICK, max(0.3, deadline - time.time())))
            if f.exists():
                try:
                    res_data = json.loads(f.read_text(encoding="utf-8"))
                    if cmd_id in res_data:
                        result = res_data.pop(cmd_id)
                        f.write_text(json.dumps(res_data, ensure_ascii=False), encoding="utf-8")
                        break
                except Exception:
                    pass
            if time.time() < deadline:
                remaining_s = int(deadline - time.time())
                try:
                    await status.edit_text(
                        f"{label}⏳ Analysing {i}/{total}: `{new_name}`... (~{remaining_s}s left)"
                    )
                except Exception:
                    pass

        if result and result.get("ok"):
            desc = result.get("description", "")
            # One clean line: strip the vision model's own markdown + newlines.
            for ch in "*_`[]()~#>":
                desc = desc.replace(ch, "")
            snippet = " ".join(desc.split())
            snippet = (snippet[:64] + "…") if len(snippet) > 64 else snippet
            results_text.append(f"  ✅ `{new_name}`{f', {snippet}' if snippet else ''}")
        elif result:
            results_text.append(f"  ⚠️ `{new_name}`, analysis failed")
        else:
            results_text.append(f"  ⚠️ `{new_name}`, analysis timed out")

    header = f"{label}🖼️ *{total} image{'s' if total > 1 else ''} uploaded & analysed*"
    summary = header + "\n" + "\n".join(results_text)
    if len(summary) > 4000:
        summary = summary[:3997] + "…"
    try:
        await status.edit_text(summary, parse_mode=ParseMode.MARKDOWN)
    except Exception:
        await status.edit_text(summary.replace("*", "").replace("`", ""))


async def cmd_imageupload(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """Upload one or multiple images. Send photos/files directly or reply to a photo."""
    user = update.effective_user
    if not user or user.id != TG_OWNER_ID:
        return

    account = _get_account(context)
    label = _account_label(account)
    msg = update.message

    # media group (album) handling: Telegram sends each album photo as its own message with one media_group_id, buffer briefly then process together
    if msg.media_group_id:
        mgid = msg.media_group_id
        tg_obj, filename_hint = _extract_tg_file_info(msg)
        if tg_obj is None:
            return  # not an image in this album slot
        if mgid not in _media_group_buffer:
            _media_group_buffer[mgid] = {"files": [], "account": account, "label": label, "msg": msg}
        _media_group_buffer[mgid]["files"].append((tg_obj, filename_hint))

        async def _flush_after_wait(group_id):
            await asyncio.sleep(_MEDIA_GROUP_WAIT)
            group = _media_group_buffer.pop(group_id, None)
            if not group or not group["files"]:
                return
            await _process_images(group["account"], group["label"], group["msg"], group["files"])

        # Only the first message in the group starts the flush timer
        if len(_media_group_buffer[mgid]["files"]) == 1:
            asyncio.create_task(_flush_after_wait(mgid))
        return

    # ── Single image or reply ─────────────────────────────────────────────────
    tg_obj, filename_hint = _extract_tg_file_info(msg)

    if tg_obj is None and msg.reply_to_message:
        tg_obj, filename_hint = _extract_tg_file_info(msg.reply_to_message)

    if tg_obj is None:
        await msg.reply_text(
            "📎 To upload image(s):\n"
            "• Send one or more photos directly (album supported)\n"
            "• Send image files as documents\n"
            "• Reply to an existing photo with /imageupload"
        )
        return

    await _process_images(account, label, msg, [(tg_obj, filename_hint)])


# ── /mood, live state via IPC ────────────────────────────────────────────────
@owner_only
async def cmd_mood(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)

    try:
        cfg = _load_config()
        available = list(cfg["bot"]["mood"]["moods"].keys())
    except Exception:
        available = []

    if not context.args:
        cmd_id = _send_command(account, "mood_get")
        result = await _wait_for_result(account, cmd_id, timeout=8.0)
        current = result.get("mood", "?") if result else "?"
        moods_str = "  ".join(f"`{m}`" for m in available)
        await update.message.reply_text(
            f"{label}Current mood: `{current}`\nAvailable: {moods_str}",
            parse_mode=ParseMode.MARKDOWN
        )
        return

    mood_name = context.args[0].lower().strip()
    if available and mood_name not in available:
        await update.message.reply_text(f"❌ Unknown mood `{mood_name}`. Available: {', '.join(available)}")
        return

    _send_command(account, "mood_set", {"mood": mood_name})
    await update.message.reply_text(f"{label}✅ Mood set to `{mood_name}`.", parse_mode=ParseMode.MARKDOWN)


# ── IPC-relayed commands ───────────────────────────────────────────────────────

@owner_only
async def cmd_pause(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    cmd_id = _send_command(account, "pause")
    result = await _wait_for_result(account, cmd_id)
    if result:
        state = "⏸️ Paused" if result.get("paused") else "▶️ Unpaused"
        await update.message.reply_text(
            f"{label}{state} - AI responses are now {'paused' if result.get('paused') else 'active'}."
        )
    else:
        await update.message.reply_text(
            f"{label}⚠️ Command sent, but selfbot didn't respond.\n"
            "Make sure the IPC bridge is running in main.py."
        )


@owner_only
async def cmd_wipe(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    cmd_id = _send_command(account, "wipe")
    result = await _wait_for_result(account, cmd_id)
    if result:
        await update.message.reply_text(f"{label}🗑️ Conversation history wiped.")
    else:
        await update.message.reply_text(f"{label}⚠️ Command sent. LLMSelfbot will wipe on next poll.")


@owner_only
async def cmd_ignore(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if not context.args:
        await update.message.reply_text("Usage: /ignore <user_id>")
        return
    user_id = _coerce_user_id(account, context.args[0])
    if user_id is None:
        await update.message.reply_text("❌ Invalid user ID.")
        return
    # Use a single toggle command that returns the new state
    cmd_id = _send_command(account, "ignore_toggle", {"user_id": user_id})
    result = await _wait_for_result(account, cmd_id, timeout=8.0)
    if result:
        if result.get("ignored"):
            await update.message.reply_text(f"{label}✅ Now ignoring `{user_id}`.", parse_mode=ParseMode.MARKDOWN)
        else:
            await update.message.reply_text(f"{label}✅ Unignored `{user_id}`.", parse_mode=ParseMode.MARKDOWN)
    else:
        await update.message.reply_text(f"{label}⚠️ Command sent, selfbot didn't respond in time.")


@owner_only
async def cmd_pauseuser(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if not context.args:
        await update.message.reply_text("Usage: /pauseuser <user_id>")
        return
    user_id = _coerce_user_id(account, context.args[0])
    if user_id is None:
        await update.message.reply_text("❌ Invalid user ID.")
        return
    _send_command(account, "pauseuser", {"user_id": user_id})
    await update.message.reply_text(
        f"{label}✅ Pause command sent for user `{user_id}`.",
        parse_mode=ParseMode.MARKDOWN
    )


@owner_only
async def cmd_unpauseuser(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if not context.args:
        await update.message.reply_text("Usage: /unpauseuser <user_id>")
        return
    user_id = _coerce_user_id(account, context.args[0])
    if user_id is None:
        await update.message.reply_text("❌ Invalid user ID.")
        return
    _send_command(account, "unpauseuser", {"user_id": user_id})
    await update.message.reply_text(
        f"{label}✅ Unpause command sent for user `{user_id}`.",
        parse_mode=ParseMode.MARKDOWN
    )


@owner_only
async def cmd_persona(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if not context.args:
        await update.message.reply_text(
            "Usage:\n"
            "  /persona <user_id> <instructions>\n"
            "  /persona <user_id> off, clear persona\n"
            "  /persona <user_id> show, view current persona"
        )
        return
    user_id = _coerce_user_id(account, context.args[0])
    if user_id is None:
        await update.message.reply_text("❌ Invalid user ID.")
        return
    if len(context.args) < 2:
        await update.message.reply_text("Usage: /persona <user_id> <text|off|show>")
        return

    rest = " ".join(context.args[1:])

    if rest.strip().lower() == "show":
        cmd_id = _send_command(account, "persona_get", {"user_id": user_id})
        result = await _wait_for_result(account, cmd_id, timeout=8.0)
        if result:
            p = result.get("persona")
            if p:
                await update.message.reply_text(
                    f"{label}🎭 Persona for `{user_id}`:\n{p}",
                    parse_mode=ParseMode.MARKDOWN
                )
            else:
                await update.message.reply_text(
                    f"{label}No custom persona set for `{user_id}`.",
                    parse_mode=ParseMode.MARKDOWN
                )
        else:
            await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")
        return

    if rest.strip().lower() in ("off", "clear", "remove", "none"):
        _send_command(account, "persona_clear", {"user_id": user_id})
        await update.message.reply_text(
            f"{label}✅ Persona cleared for `{user_id}`.",
            parse_mode=ParseMode.MARKDOWN
        )
        return

    _send_command(account, "persona_set", {"user_id": user_id, "persona": rest.strip()})
    await update.message.reply_text(
        f"{label}✅ Persona set for `{user_id}`:\n_{rest.strip()}_",
        parse_mode=ParseMode.MARKDOWN
    )


@owner_only
async def cmd_analyse(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if not context.args:
        await update.message.reply_text(
            "Usage: /analyse <user_id>\n"
            "Discord: numeric ID. Snapchat: chat id from /reply check."
        )
        return
    user_id = _coerce_user_id(account, context.args[0])
    if user_id is None:
        await update.message.reply_text("❌ Invalid user ID.")
        return

    await update.message.reply_text(
        f"{label}🔍 Analysing user `{user_id}`... (waiting up to 60s)",
        parse_mode=ParseMode.MARKDOWN
    )
    cmd_id = _send_command(account, "analyse_user", {"user_id": user_id})
    result = await _wait_for_result(account, cmd_id, timeout=60.0)

    if not result:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")
        return
    if not result.get("ok"):
        await update.message.reply_text(f"❌ {result.get('reason', 'Unknown error')}")
        return

    profile = result.get("profile", "")
    if not profile:
        await update.message.reply_text("❌ No profile was generated.")
        return

    if len(profile) > 4000:
        for i in range(0, len(profile), 4000):
            await update.message.reply_text(profile[i:i+4000])
    else:
        await update.message.reply_text(profile)


@owner_only
async def cmd_reply(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if not context.args:
        await update.message.reply_text(
            "Usage:\n"
            "  /reply check, list unreplied conversations\n"
            "  /reply all, respond to all unreplied users\n"
            "  /reply <user_id>, respond to a specific user"
        )
        return

    keyword = context.args[0].lower()

    if keyword == "check":
        cmd_id = _send_command(account, "reply_check")
        await update.message.reply_text(f"{label}🔍 Checking... (waiting up to 15s)")
        result = await _wait_for_result(account, cmd_id, timeout=15.0)
        if result and result.get("users"):
            lines = [f"*{label}Unreplied conversations:*"]
            for entry in result["users"]:
                count_label = f" ({entry['count']} msgs)" if entry["count"] > 1 else ""
                lines.append(f"• *{entry['name']}* (`{entry['id']}`){count_label}, `{entry['snippet']}`")
            await update.message.reply_text("\n".join(lines), parse_mode=ParseMode.MARKDOWN)
        elif result:
            await update.message.reply_text(f"{label}✅ No unreplied conversations.")
        else:
            await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")

    elif keyword == "all":
        cmd_id = _send_command(account, "reply_all")
        await update.message.reply_text(
            f"{label}⏳ Replying to all unreplied users... (waiting up to 120s)"
        )
        result = await _wait_for_result(account, cmd_id, timeout=120.0)
        if result:
            total = result.get('total', 0)
            if total == 0:
                await update.message.reply_text(f"{label}✅ No unreplied users found.")
            else:
                lines = [f"{label}✅ Done, replied to {total} user(s):"]
                for r in result.get("results", []):
                    icon = "✅" if r["success"] else "❌"
                    name = _escape(r['name'])
                    lines.append(f"{icon} {name} (`{r['id']}`)" + ("" if r["success"] else f", {r.get('reason', '')}"))
                await update.message.reply_text("\n".join(lines), parse_mode=ParseMode.MARKDOWN)
        else:
            await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time. It may still be replying, check Discord.")

    else:
        user_id = _coerce_user_id(account, context.args[0])
        if user_id is None:
            await update.message.reply_text("❌ Invalid user ID.")
            return
        cmd_id = _send_command(account, "reply_user", {"user_id": user_id})
        await update.message.reply_text(
            f"{label}⏳ Replying to `{user_id}`...",
            parse_mode=ParseMode.MARKDOWN
        )
        result = await _wait_for_result(account, cmd_id, timeout=20.0)
        if result:
            if result.get("success"):
                await update.message.reply_text(
                    f"{label}✅ Replied to `{user_id}`.",
                    parse_mode=ParseMode.MARKDOWN
                )
            else:
                await update.message.reply_text(f"❌ Couldn't reply: {result.get('reason', 'unknown error')}")
        else:
            await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


@owner_only
async def cmd_toggledm(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Toggling DMs (Snapchat is DM-only)"):
        return
    cmd_id = _send_command(account, "toggle_dm")
    result = await _wait_for_result(account, cmd_id)
    if result:
        await update.message.reply_text(
            f"{label}DMs are now {'✅ allowed' if result.get('allow_dm') else '❌ disallowed'}."
        )
    else:
        await update.message.reply_text(f"{label}⚠️ Command sent to selfbot.")


@owner_only
async def cmd_togglegc(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Group chat toggle"):
        return
    cmd_id = _send_command(account, "toggle_gc")
    result = await _wait_for_result(account, cmd_id)
    if result:
        await update.message.reply_text(
            f"{label}Group chats are now {'✅ allowed' if result.get('allow_gc') else '❌ disallowed'}."
        )
    else:
        await update.message.reply_text(f"{label}⚠️ Command sent to selfbot.")


@owner_only
async def cmd_toggleserver(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Server toggle"):
        return
    cmd_id = _send_command(account, "toggle_server")
    result = await _wait_for_result(account, cmd_id)
    if result:
        await update.message.reply_text(
            f"{label}Server responses are now {'✅ enabled' if result.get('allow_server') else '❌ disabled'}."
        )
    else:
        await update.message.reply_text(f"{label}⚠️ Command sent to selfbot.")


@owner_only
async def cmd_toggleactive(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Channel toggle"):
        return
    if not context.args:
        await update.message.reply_text("Usage: /toggleactive <channel_id>")
        return
    try:
        channel_id = int(context.args[0])
    except ValueError:
        await update.message.reply_text("❌ Invalid channel ID.")
        return
    cmd_id = _send_command(account, "toggle_active", {"channel_id": channel_id})
    result = await _wait_for_result(account, cmd_id)
    if result:
        await update.message.reply_text(
            f"{label}Channel `{channel_id}` is now {'✅ active' if result.get('active') else '❌ inactive'}.",
            parse_mode=ParseMode.MARKDOWN
        )
    else:
        await update.message.reply_text(f"{label}⚠️ Command sent to selfbot.")


@owner_only
async def cmd_join(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Voice channels"):
        return
    if not context.args:
        await update.message.reply_text("Usage:\n  /join <channel_id>\n  /join <discord channel link>")
        return
    cmd_id = _send_command(account, "voice_join", {"args": " ".join(context.args)})
    await update.message.reply_text(f"{label}⏳ Sending join command... (waiting up to 15s)")
    result = await _wait_for_result(account, cmd_id, timeout=15.0)
    if result:
        if result.get("ok"):
            await update.message.reply_text(
                f"{label}✅ Joined **{result.get('channel', '?')}** in **{result.get('guild', '?')}**."
            )
        else:
            await update.message.reply_text(f"❌ {result.get('reason', 'Unknown error')}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


@owner_only
async def cmd_leave(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Voice channels"):
        return
    guild_id = None
    if context.args:
        try:
            guild_id = int(context.args[0])
        except ValueError:
            await update.message.reply_text("❌ Invalid guild ID.")
            return
    cmd_id = _send_command(account, "voice_leave", {"guild_id": guild_id})
    result = await _wait_for_result(account, cmd_id, timeout=10.0)
    if result:
        if result.get("ok"):
            await update.message.reply_text(
                f"{label}✅ Left **{result.get('channel', '?')}** in **{result.get('guild', '?')}**."
            )
        else:
            await update.message.reply_text(f"❌ {result.get('reason', 'Not in a voice channel.')}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


@owner_only
async def cmd_autojoin(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Voice auto-join"):
        return
    if not context.args:
        await update.message.reply_text(
            "Usage:\n"
            "  /autojoin <channel_id>, set auto-join channel\n"
            "  /autojoin <discord link>, set via channel link\n"
            "  /autojoin off, disable auto-join"
        )
        return
    cmd_id = _send_command(account, "voice_autojoin", {"args": " ".join(context.args)})
    result = await _wait_for_result(account, cmd_id, timeout=10.0)
    if result:
        if result.get("ok"):
            if result.get("disabled"):
                await update.message.reply_text(f"{label}✅ Auto-join disabled.")
            else:
                await update.message.reply_text(
                    f"{label}✅ Auto-join set to **{result.get('channel', '?')}** in **{result.get('guild', '?')}**."
                )
        else:
            await update.message.reply_text(f"❌ {result.get('reason', 'Unknown error')}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


@owner_only
async def cmd_call(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """Join the picked voice channel ready to talk: /call, or /call <channel id/link> for another channel."""
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Voice calls"):
        return
    cmd_id = _send_command(account, "call_start", {"args": " ".join(context.args)})
    result = await _wait_for_result(account, cmd_id, timeout=15.0)
    if result:
        if result.get("ok"):
            note = "" if result.get("hearing", True) else f"\n⚠️ {result.get('reason', 'it cannot hear there')}"
            await update.message.reply_text(
                f"{label}✅ In **{result.get('channel', '?')}** in **{result.get('guild', '?')}**, "
                f"ready to answer when someone talks.{note}"
            )
        else:
            await update.message.reply_text(f"❌ {result.get('reason', 'Unknown error')}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


@owner_only
async def cmd_hangup(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Voice calls"):
        return
    cmd_id = _send_command(account, "call_hangup", {})
    result = await _wait_for_result(account, cmd_id, timeout=15.0)
    if result:
        if result.get("ok"):
            await update.message.reply_text(f"{label}✅ Hung up.")
        else:
            await update.message.reply_text(f"❌ {result.get('reason', 'Not in a call.')}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


@owner_only
async def cmd_setstatus(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Custom status"):
        return
    emoji = None
    text = None
    if context.args:
        first = context.args[0]
        if len(first) <= 2 or (len(first) <= 4 and not first.isalpha()):
            emoji = first
            text = " ".join(context.args[1:]) or None
        else:
            text = " ".join(context.args)
    cmd_id = _send_command(account, "set_status", {"emoji": emoji, "text": text})
    result = await _wait_for_result(account, cmd_id, timeout=10.0)
    if result:
        msg = "✅ Discord status updated." if (text or emoji) else "✅ Discord status cleared."
        await update.message.reply_text(f"{label}{msg}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


@owner_only
async def cmd_bio(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Profile bio"):
        return
    text = " ".join(context.args) if context.args else ""
    cmd_id = _send_command(account, "set_bio", {"text": text})
    result = await _wait_for_result(account, cmd_id, timeout=10.0)
    if result:
        if result.get("ok"):
            await update.message.reply_text(f"{label}✅ Bio updated." if text else f"{label}✅ Bio cleared.")
        else:
            await update.message.reply_text(f"❌ {result.get('reason', 'Unknown error')}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


async def _tg_download_image(tg_obj) -> bytes:
    """Download a Telegram photo/document via aiohttp; httpx raises ConnectError on some networks, so we call getFile ourselves."""
    import aiohttp

    file_id = tg_obj.file_id
    api_base = f"https://api.telegram.org/bot{TG_TOKEN}"

    async with aiohttp.ClientSession() as session:
        # Step 1: resolve file_id → file_path via getFile
        async with session.get(
            f"{api_base}/getFile",
            params={"file_id": file_id},
            timeout=aiohttp.ClientTimeout(total=15),
        ) as resp:
            resp.raise_for_status()
            data = await resp.json()
            if not data.get("ok"):
                raise RuntimeError(f"Telegram getFile error: {data.get('description', data)}")
            file_path = data["result"]["file_path"]

        # Step 2: download the actual file bytes
        file_url = f"https://api.telegram.org/file/bot{TG_TOKEN}/{file_path}"
        async with session.get(
            file_url,
            timeout=aiohttp.ClientTimeout(total=60),
        ) as resp:
            resp.raise_for_status()
            return await resp.read()


@owner_only
async def cmd_pfp(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Profile picture"):
        return
    url = None
    image_b64 = None
    _valid_img_exts = (".jpg", ".jpeg", ".png", ".gif", ".webp")

    async def _tg_obj_from_msg(msg):
        """Return (tg_file_obj, ext) from a message's photo or document, or (None, None)."""
        if msg.photo:
            return msg.photo[-1], ".jpg"
        if msg.document:
            doc = msg.document
            _mime = doc.mime_type or ""
            _fname = doc.file_name or ""
            _ext = os.path.splitext(_fname)[1].lower() or ".png"
            if _mime.startswith("image/") or any(_fname.lower().endswith(e) for e in _valid_img_exts):
                return doc, _ext
        return None, None

    # args only exist for plain /command messages; captioned photo -> parse the URL from the caption
    if context.args:
        url = context.args[0]
    elif update.message.caption:
        _cap_parts = update.message.caption.split()
        if len(_cap_parts) > 1:
            url = _cap_parts[1]

    if not url:
        # Check the command message itself, then the replied-to message
        tg_obj, ext = await _tg_obj_from_msg(update.message)
        if tg_obj is None and update.message.reply_to_message:
            tg_obj, ext = await _tg_obj_from_msg(update.message.reply_to_message)
        if tg_obj is not None:
            try:
                import base64 as _b64
                img_bytes = await _tg_download_image(tg_obj)
                image_b64 = _b64.b64encode(img_bytes).decode()
            except Exception as e:
                await update.message.reply_text(f"❌ Failed to download image: {e}")
                return

    if not url and not image_b64:
        await update.message.reply_text(
            "Usage: /pfp <image_url>\n"
            "Or attach an image (as photo or document) and send /pfp,\n"
            "or reply to an image with /pfp."
        )
        return

    cmd_id = _send_command(account, "set_pfp", {"url": url, "b64": image_b64})
    await update.message.reply_text(f"{label}⏳ Updating profile picture...")
    result = await _wait_for_result(account, cmd_id, timeout=20.0)
    if result:
        if result.get("ok"):
            await update.message.reply_text(f"{label}✅ Profile picture updated!")
        else:
            reason = result.get("reason", "Unknown error")
            if reason == "rate_limited":
                await update.message.reply_text(
                    f"{label}⏱️ You're being rate limited on avatar changes. Try again later."
                )
            else:
                await update.message.reply_text(f"❌ {reason}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


# ── /banner, change profile banner ──────────────────────────────────────────
@owner_only
async def cmd_banner(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Profile banner"):
        return
    url = None
    image_b64 = None
    _valid_img_exts = (".jpg", ".jpeg", ".png", ".gif", ".webp")

    async def _tg_obj_from_msg(msg):
        """Return (tg_file_obj, ext) from a message's photo or document, or (None, None)."""
        if msg.photo:
            return msg.photo[-1], ".jpg"
        if msg.document:
            doc = msg.document
            _mime = doc.mime_type or ""
            _fname = doc.file_name or ""
            _ext = os.path.splitext(_fname)[1].lower() or ".png"
            if _mime.startswith("image/") or any(_fname.lower().endswith(e) for e in _valid_img_exts):
                return doc, _ext
        return None, None

    # args only exist for plain /command messages; captioned photo -> parse the URL from the caption
    if context.args:
        url = context.args[0]
    elif update.message.caption:
        _cap_parts = update.message.caption.split()
        if len(_cap_parts) > 1:
            url = _cap_parts[1]

    if not url:
        tg_obj, ext = await _tg_obj_from_msg(update.message)
        if tg_obj is None and update.message.reply_to_message:
            tg_obj, ext = await _tg_obj_from_msg(update.message.reply_to_message)
        if tg_obj is not None:
            try:
                import base64 as _b64
                img_bytes = await _tg_download_image(tg_obj)
                image_b64 = _b64.b64encode(img_bytes).decode()
            except Exception as e:
                await update.message.reply_text(f"❌ Failed to download image: {e}")
                return

    if not url and not image_b64:
        await update.message.reply_text(
            "Usage: /banner <image_url>\n"
            "Or attach an image (as photo or document) and send /banner,\n"
            "or reply to an image with /banner."
        )
        return

    cmd_id = _send_command(account, "set_banner", {"url": url, "b64": image_b64})
    await update.message.reply_text(f"{label}⏳ Updating profile banner...")
    result = await _wait_for_result(account, cmd_id, timeout=20.0)
    if result:
        if result.get("ok"):
            await update.message.reply_text(f"{label}✅ Profile banner updated!")
        else:
            reason = result.get("reason", "Unknown error")
            if reason == "rate_limited":
                await update.message.reply_text(
                    f"{label}⏱️ You're being rate limited on banner changes. Try again later."
                )
            else:
                await update.message.reply_text(f"❌ {reason}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


@owner_only
async def cmd_addfriend(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    if await _block_on_snap(update, account, "Friend requests"):
        return
    if not context.args:
        await update.message.reply_text("Usage: /addfriend <discord_user_id>")
        return
    try:
        user_id = int(context.args[0])
    except ValueError:
        await update.message.reply_text("❌ Invalid user ID.")
        return
    cmd_id = _send_command(account, "add_friend", {"user_id": user_id})
    await update.message.reply_text(
        f"{label}⏳ Sending friend request to `{user_id}`...",
        parse_mode=ParseMode.MARKDOWN
    )
    result = await _wait_for_result(account, cmd_id, timeout=15.0)
    if result:
        if result.get("ok"):
            await update.message.reply_text(
                f"{label}✅ Friend request sent to `{user_id}`.",
                parse_mode=ParseMode.MARKDOWN
            )
        else:
            await update.message.reply_text(f"❌ {result.get('reason', 'Unknown error')}")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


async def _block_unless_tiktok(update: Update, account, feature: str) -> bool:
    """Warn and return True when the target is not a TikTok account (its LIVE visits, For You)."""
    if not _is_tiktok(account):
        await update.message.reply_text(f"⚠️ {feature} is TikTok's. Switch with /account tiktok first.")
        return True
    return False


async def _tiktok_ask(update: Update, account, cmd: str, payload: dict, timeout: float, done: str) -> None:
    label = _account_label(account)
    cmd_id = _send_command(account, cmd, payload)
    result = await _wait_for_result(account, cmd_id, timeout=timeout)
    if not result:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")
    elif result.get("ok"):
        await update.message.reply_text(f"{label}✅ {done}")
    else:
        await update.message.reply_text(f"{label}❌ {result.get('reason', 'Unknown error')}")


@owner_only
async def cmd_visit(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """/visit @name: join their TikTok LIVE now, as a viewer. /visit leave: leave the one it is in."""
    account = _get_account(context)
    if await _block_unless_tiktok(update, account, "Visiting a LIVE"):
        return
    if not context.args:
        await update.message.reply_text("Usage: /visit @username, or /visit leave")
        return
    arg = context.args[0].strip()
    if arg.lower() == "leave":
        await _tiktok_ask(update, account, "tiktok_leave", {}, 30.0, "Leaving the LIVE.")
        return
    handle = arg.lstrip("@").lower()
    if not re.fullmatch(r"[a-z0-9._]{2,24}", handle):
        await update.message.reply_text("❌ That is not a TikTok username.")
        return
    await update.message.reply_text(f"{_account_label(account)}⏳ Looking for @{handle}'s LIVE...")
    await _tiktok_ask(update, account, "tiktok_visit", {"handle": handle}, 80.0,
                      f"In @{handle}'s LIVE. It says hello, answers who talks to it, and leaves after a while.")


@owner_only
async def cmd_foryou(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """/foryou: a few minutes of TikTok's For You, now."""
    account = _get_account(context)
    if await _block_unless_tiktok(update, account, "For You"):
        return
    await _tiktok_ask(update, account, "tiktok_foryou", {}, 80.0, "Scrolling For You for a few minutes.")


async def _block_unless_insta(update: Update, account, feature: str) -> bool:
    """Warn and return True when the target is not an Instagram account (its stories, Reels, its Note)."""
    if not _is_insta(account):
        await update.message.reply_text(f"⚠️ {feature} is Instagram's. Switch with /account insta first.")
        return True
    return False


@owner_only
async def cmd_reels(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """/reels: a few minutes of Instagram's Reels, now."""
    account = _get_account(context)
    if await _block_unless_insta(update, account, "Reels"):
        return
    await _tiktok_ask(update, account, "insta_reels", {}, 80.0, "Scrolling Reels for a few minutes.")


@owner_only
async def cmd_story(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """/story <user> [text]: watch someone's Instagram story, and answer it when something is typed after."""
    account = _get_account(context)
    if await _block_unless_insta(update, account, "Stories"):
        return
    if not context.args:
        await update.message.reply_text("Usage: /story <user> \u2014 watch their story; /story <user> <text> \u2014 reply to it")
        return
    chat = str(context.args[0]).strip()
    text = " ".join(context.args[1:]).strip()
    if not chat.startswith("ig_"):
        from app.utils.snappeople import instagram_id
        chat = instagram_id(chat)
    await _tiktok_ask(update, account, "insta_story",
                      {"user_id": chat, "action": "reply" if text else "watch", "text": text}, 95.0,
                      "Replied to their story." if text else "Watched their story.")


@owner_only
async def cmd_note(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """/note [text]: set the account's Instagram Note; with nothing after it, one of its own."""
    account = _get_account(context)
    if await _block_unless_insta(update, account, "Notes"):
        return
    text = " ".join(context.args or []).strip()[:60]
    await _tiktok_ask(update, account, "insta_note", {"text": text}, 70.0,
                      f"Note set: {text}" if text else "Note set.")


async def _block_unless_mc(update: Update, account, feature: str) -> bool:
    """Warn and return True when the target is not a Minecraft account."""
    if not _is_mc(account):
        await update.message.reply_text(f"⚠️ {feature} is Minecraft's. Switch with /account mc first.")
        return True
    return False


def _mc_status_text(game: dict) -> str:
    """Where it is and what it is doing, from what its runner last heard from mindcraft."""
    if not game.get("in_game"):
        why = str(game.get("reason") or "").strip()
        return "Not in the world right now." + (f"\n{why}" if why else "")
    s = game.get("state") or {}
    play = s.get("gameplay") or {}
    pos = play.get("position") or {}
    doing = (s.get("action") or {}).get("current") or "Idle"
    lines = [f"In the world. {doing}."]
    if play:
        lines.append(f"❤️ {play.get('health', '?')}/20 · 🍗 {play.get('hunger', '?')}/20 · "
                     f"{play.get('timeLabel', '')} {('· ' + play['weather']) if play.get('weather') else ''}".rstrip())
    if pos:
        lines.append(f"📍 {round(pos.get('x', 0))}, {round(pos.get('y', 0))}, {round(pos.get('z', 0))}"
                     f"{(' in ' + str(play.get('biome')).replace('_', ' ')) if play.get('biome') else ''}")
    near = [p for p in ((s.get("nearby") or {}).get("humanPlayers") or []) if p]
    if near:
        lines.append("👥 " + ", ".join(near[:8]))
    return "\n".join(lines)


@owner_only
async def cmd_mc(update: Update, context: ContextTypes.DEFAULT_TYPE):
    """/mc: what the Minecraft account is doing. /mc say <words>: say it in the game. /mc do <goal>: something to
    get done, worked at by itself. /mc go <server>, /mc home: play on another server, and on its own again.
    /mc leave, /mc join: out of the world, and back in."""
    account = _get_account(context)
    if await _block_unless_mc(update, account, "/mc"):
        return
    args = list(context.args or [])
    sub = args[0].lower() if args else ""
    rest = " ".join(args[1:]).strip()
    label = _account_label(account)
    if sub in ("", "status", "where"):
        cmd_id = _send_command(account, "mc_state", {})
        result = await _wait_for_result(account, cmd_id, timeout=15.0)
        if not result:
            await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")
        elif not result.get("ok"):
            await update.message.reply_text(f"{label}❌ {result.get('reason', 'Unknown error')}")
        else:
            await update.message.reply_text(f"{label}{_mc_status_text(result)}")
        return
    if sub == "say":
        if not rest:
            await update.message.reply_text("Usage: /mc say <words>")
            return
        await _tiktok_ask(update, account, "send_message", {"user_id": "", "text": rest}, 50.0, f"Said: {rest}")
        return
    if sub in ("do", "goal"):
        if not rest:
            await update.message.reply_text("Usage: /mc do <something to get done>, e.g. /mc do build a shelter")
            return
        await _tiktok_ask(update, account, "mc_tell", {"text": rest}, 50.0, f"On it: {rest}")
        return
    if sub == "leave":
        await _tiktok_ask(update, account, "mc_leave", {}, 20.0, "It left the world.")
        return
    if sub in ("join", "back"):
        await _tiktok_ask(update, account, "mc_join", {}, 20.0, "It is joining the world again.")
        return
    if sub in ("go", "server", "play"):
        if not rest:
            await update.message.reply_text("Usage: /mc go <server address>, e.g. /mc go play.example.net")
            return
        await _tiktok_ask(update, account, "mc_join_server", {"address": rest, "by_owner": True}, 40.0,
                          f"Going to {rest}.")
        return
    if sub == "home":
        await _tiktok_ask(update, account, "mc_join_server", {"address": "home", "by_owner": True}, 40.0,
                          "Going back to its own server.")
        return
    await update.message.reply_text("Usage: /mc · /mc say <words> · /mc do <goal> · /mc go <server> · /mc home · "
                                    "/mc leave · /mc join")


@owner_only
async def cmd_reload(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    cmd_id = _send_command(account, "reload")
    await update.message.reply_text(f"{label}⏳ Reloading... (waiting up to 15s)")
    result = await _wait_for_result(account, cmd_id, timeout=15.0)
    if result:
        await update.message.reply_text(f"{label}✅ All cogs reloaded.")
    else:
        await update.message.reply_text(f"{label}⚠️ LLMSelfbot didn't respond in time.")


@owner_only
async def cmd_update(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    source = "main" if (context.args and context.args[0].lower() == "main") else "release"
    label_str = "latest commit (main)" if source == "main" else "latest release"

    # sentinel flag file directly, avoids the JSON IPC channel that the error notification loop also reads
    flag_path = _CONFIG_DIR / "update.flag"
    try:
        flag_path.write_text(source, encoding="utf-8")
    except Exception as e:
        await update.message.reply_text(f"\u274c Failed to write update flag: {e}")
        return

    await update.message.reply_text(
        f"{label}\U0001f504 Update flag written \u2014 pulling {label_str}. Bot will restart shortly."
    )


@owner_only
async def cmd_restart(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    await update.message.reply_text(f"{label}🔄 Sending restart command to selfbot...")
    _send_command(account, "restart")
    await update.message.reply_text(f"{label}✅ Restart command sent. Bot will be back shortly.")


@owner_only
async def cmd_shutdown(update: Update, context: ContextTypes.DEFAULT_TYPE):
    account = _get_account(context)
    label = _account_label(account)
    await update.message.reply_text(f"{label}🛑 Sending shutdown command to selfbot...")
    _send_command(account, "shutdown")
    await update.message.reply_text(f"{label}✅ Shutdown command sent.")


# ── /start & /help ─────────────────────────────────────────────────────────────
async def cmd_start(update: Update, context: ContextTypes.DEFAULT_TYPE):
    user = update.effective_user
    uid = user.id if user else None
    logger.info(f"[START] /start from user_id={uid}")

    if uid != TG_OWNER_ID:
        await update.message.reply_text(
            f"⛔ Not authorised.\n\n"
            f"Your Telegram user ID is: `{uid}`\n"
            f"Configured TELEGRAM\\_OWNER\\_ID is: `{TG_OWNER_ID}`\n\n"
            f"If these don't match, update `TELEGRAM_OWNER_ID={uid}` in your `config/.env` and restart the controller.",
            parse_mode=ParseMode.MARKDOWN
        )
        return

    platform = _parse_platform_arg(context)
    if platform:
        _switch_platform(context, platform)
    await _send_help(update, context, platform=platform)


def _parse_platform_arg(context: ContextTypes.DEFAULT_TYPE):
    """Return 'snap'/'snapN', 'discord', or None from the first command arg."""
    if context and getattr(context, "args", None):
        a = context.args[0].lower().strip()
        m = re.fullmatch(r"(?:snap|snapchat)(\d*)", a)
        if m:
            idx = int(m.group(1)) if m.group(1) else 1
            return "snap" if idx == 1 else f"snap{idx}"
        m = re.fullmatch(r"(?:tiktok|tt)(\d*)", a)
        if m:
            idx = int(m.group(1)) if m.group(1) else 1
            return "tiktok" if idx == 1 else f"tiktok{idx}"
        m = re.fullmatch(r"(?:insta|instagram|ig)(\d*)", a)
        if m:
            idx = int(m.group(1)) if m.group(1) else 1
            return "insta" if idx == 1 else f"insta{idx}"
        m = re.fullmatch(r"(?:mc|minecraft)(\d*)", a)
        if m:
            idx = int(m.group(1)) if m.group(1) else 1
            return "mc" if idx == 1 else f"mc{idx}"
        m = re.fullmatch(r"(?:x|twitter)(\d*)", a)
        if m:
            idx = int(m.group(1)) if m.group(1) else 1
            return "x" if idx == 1 else f"x{idx}"
        m = re.fullmatch(r"(?:reddit|rd)(\d*)", a)
        if m:
            idx = int(m.group(1)) if m.group(1) else 1
            return "reddit" if idx == 1 else f"reddit{idx}"
        if a in ("discord", "dc", "dis"):
            return "discord"
    return None


def _switch_platform(context: ContextTypes.DEFAULT_TYPE, platform: str):
    """Point the active target at the chosen platform, keeping the current Discord account number when already on Discord."""
    if _is_snap(platform):
        context.bot_data["account"] = platform
    elif platform == "discord" and _is_snap(_get_account(context)):
        context.bot_data["account"] = 1


def _trim_help_for_snap(help_text: str) -> str:
    """Drop the Discord-only sections so Snapchat help only shows commands that work there (mood & ignore stay)."""
    SEP_CH = "─"  # the box-drawing char used in the separator rows
    drop_titles = ("*Channels*", "*Voice*", "*Profile & Status*")
    drop_cmds = (
        "/toggleactive", "/toggledm", "/togglegc", "/toggleserver",
        "/join ", "/leave", "/autojoin", "/setstatus", "/bio", "/pfp",
        "/banner", "/addfriend",
    )
    out, skip_section = [], False
    for line in help_text.split("\n"):
        if SEP_CH in line:
            skip_section = False
            out.append(line)
            continue
        if any(t in line for t in drop_titles):
            skip_section = True
            if out and SEP_CH in out[-1]:
                out.pop()  # drop the leading separator of this removed section
            continue
        if skip_section or any(c in line for c in drop_cmds):
            continue
        out.append(line)
    result = "\n".join(out).rstrip()
    # Re-add the platform-agnostic commands that lived under dropped headers.
    result += (
        "\n`─────────────────────────────`"
        "\n  🎭  *Behaviour*"
        "\n  /mood \\[name\\], view or set current mood"
        "\n  /ignore \\<user\\>, ignore / unignore a user"
        "\n_Voice, profile edits, channel toggles & friend requests are Discord\\-only\\._"
    )
    return result


async def _send_help(update: Update, context: ContextTypes.DEFAULT_TYPE = None, platform: str = None):
    account = _get_account(context) if context else 1
    if platform is None:
        platform = account if _is_snap(account) else "discord"
    is_snap = _is_snap(platform)

    account_section = ""
    snap_on = _snap_enabled() or bool(NUM_SNAP_ACCOUNTS)
    if (NUM_ACCOUNTS > 1 or snap_on or NUM_TIKTOK_ACCOUNTS or NUM_INSTA_ACCOUNTS or NUM_X_ACCOUNTS
            or NUM_REDDIT_ACCOUNTS or NUM_MC_ACCOUNTS or NUM_IMSG_ACCOUNTS or NUM_TG_ACCOUNTS):
        if _is_tiktok(account):
            cur = "tiktok" if NUM_TIKTOK_ACCOUNTS <= 1 else f"tiktok #{_tiktok_index(account)}"
        elif _is_insta(account):
            cur = "instagram" if NUM_INSTA_ACCOUNTS <= 1 else f"instagram #{_insta_index(account)}"
        elif _is_x(account):
            cur = "x" if NUM_X_ACCOUNTS <= 1 else f"x #{_x_index(account)}"
        elif _is_reddit(account):
            cur = "reddit" if NUM_REDDIT_ACCOUNTS <= 1 else f"reddit #{_reddit_index(account)}"
        elif _is_mc(account):
            cur = "minecraft" if NUM_MC_ACCOUNTS <= 1 else f"minecraft #{_mc_index(account)}"
        elif _is_imsg(account):
            cur = "imessage" if NUM_IMSG_ACCOUNTS <= 1 else f"imessage #{_imsg_index(account)}"
        elif _is_tg(account):
            cur = "telegram" if NUM_TG_ACCOUNTS <= 1 else f"telegram #{_tg_index(account)}"
        elif _is_snap(account):
            cur = "snapchat" if NUM_SNAP_ACCOUNTS <= 1 else f"snapchat #{_snap_index(account)}"
        else:
            cur = f"account {account} of {NUM_ACCOUNTS}"
        snap_line = "/account snap \u2014 control the Snapchat bot\n" if snap_on else ""
        if NUM_TIKTOK_ACCOUNTS:
            snap_line += "/account tiktok \u2014 control the TikTok bot\n"
        if NUM_INSTA_ACCOUNTS:
            snap_line += "/account insta \u2014 control the Instagram bot\n"
        if NUM_X_ACCOUNTS:
            snap_line += "/account x \u2014 control the X bot\n"
        if NUM_REDDIT_ACCOUNTS:
            snap_line += "/account reddit \u2014 control the Reddit bot\n"
        if NUM_MC_ACCOUNTS:
            snap_line += "/account mc \u2014 control the Minecraft bot \\(then /mc\\)\n"
        if NUM_IMSG_ACCOUNTS:
            snap_line += "/account imsg \u2014 control the iMessage bot\n"
        if NUM_TG_ACCOUNTS:
            snap_line += "/account tg \u2014 control the Telegram bot\n"
        account_section = (
            f"\n*\ud83d\udd00 Targets* \u2014 currently {cur}\n"
            "/start discord \u00b7 /start snapchat \u2014 switch \\+ show that platform's commands\n"
            "/account \u2014 show current target\n"
            "/account \\<n\\> \u2014 switch to Discord account n\n"
            f"{snap_line}"
        )

    help_text = f"""📋 *Commands, {_platform_word(platform)}*{account_section}
`─────────────────────────────`
  🌙  *AI*
  /pause \u2014 pause / unpause AI responses
  /pauseuser \\<user\\> \u2014 stop responding to a user
  /unpauseuser \\<user\\> \u2014 resume responding to a user
  /persona \\<user\\> \\[text\\] \u2014 set / clear / show a per\\-user persona
  /wipe \u2014 clear conversation history
  /analyse \\<user\\> \u2014 psychological read of a user
`─────────────────────────────`
  💬  *Replies*
  /reply \\<user\\> \u2014 manually reply to a user \\(also: /response\\)
  /reply check \u2014 show users with unread messages
  /reply all \u2014 respond to all users with unread messages
`─────────────────────────────`
  ⚙️  *Instructions & Config*
  /prompt \\[text\\] \u2014 view / set / clear instructions
  /instructions \u2014 upload a new instructions\\.txt
  /getinstructions \u2014 download current instructions\\.txt
  /config \u2014 view full config \\(all sections\\)
  /config \\<key\\> \\<value\\> \u2014 edit a config value
  /getconfig \u2014 download config\\.yaml
  /setconfig \u2014 upload a new config\\.yaml
`─────────────────────────────`
  📡  *Channels*
  /toggleactive \\<id\\> \u2014 toggle a channel as active
  /toggledm \u2014 toggle DM responses
  /togglegc \u2014 toggle group chat responses
  /toggleserver \u2014 toggle server mention\\/reply responses
  /ignore \\<user\\> \u2014 ignore / unignore a user
`─────────────────────────────`
  🎙️  *Voice*
  /join \\<id\\/link\\> \u2014 join a voice channel
  /leave \u2014 leave the current voice channel
  /autojoin \\<id\\/link\\> \u2014 auto\\-join a voice channel on startup
  /autojoin off \u2014 disable auto\\-join
`─────────────────────────────`
  🖼️  *Images*
  /imagels /imagelist \u2014 list all pictures with descriptions
  /imageupload \u2014 upload picture\\(s\\) \\(attach file \u2014 auto\\-analysed\\)
  /imagedownload /imagedl \\<n\\> \u2014 download a picture by number
  /imagedelete \\<n\\> \u2014 delete a picture by number
  /imagedesc \\<n\\> \\<text\\> \u2014 manually set an image's description
  /imagedeleteall \u2014 delete all pictures
`─────────────────────────────`
  🎭  *Profile & Status*
  /setstatus \\[emoji\\] \\[text\\] \u2014 set a custom status
  /bio \\[text\\] \u2014 set profile bio
  /pfp \\<url\\> \u2014 change profile picture
  /banner \\<url\\> \u2014 change profile banner
  /mood \\[name\\] \u2014 view or set current mood
`─────────────────────────────`
  🛠️  *System*
  /addfriend \\<user\\_id\\> \u2014 send a friend request by user ID
  /reload \u2014 reload all cogs \\+ instructions
  /restart \u2014 restart the bot
  /shutdown \u2014 shut down the bot
  /update \u2014 update to latest release
  /update main \u2014 update to latest commit
  /getdb \u2014 download memory database
  /leaderboard \\[f\\] \u2014 show top users \\(e\\.g\\. /leaderboard 3d / 1w\\)
  /ping \u2014 check controller is running
"""
    if is_snap:
        help_text = _trim_help_for_snap(help_text)
    # recombine UTF-16 surrogate pairs (emoji can land as surrogates, which Telegram's UTF-8 encoder rejects)
    try:
        help_text = help_text.encode("utf-16", "surrogatepass").decode("utf-16")
    except Exception:
        help_text = help_text.encode("utf-8", "ignore").decode("utf-8")
    # Retry up to 3 times on transient network errors, fall back to plain text
    from telegram.error import NetworkError as TGNetworkError
    for attempt in range(3):
        try:
            await update.message.reply_text(help_text, parse_mode=ParseMode.MARKDOWN_V2)
            return
        except TGNetworkError as e:
            if attempt < 2:
                logger.warning(f"[HELP] Network error on attempt {attempt + 1}, retrying in 2s: {e}")
                await asyncio.sleep(2)
            else:
                logger.error(f"[HELP] All retries failed, sending plain text fallback: {e}")
                try:
                    await update.message.reply_text(
                        "Bot controller is running.\nSend /help to see commands."
                    )
                except Exception:
                    pass
        except Exception as e:
            logger.error(f"[HELP] Unexpected error sending help: {e}")
            try:
                await update.message.reply_text(
                    "Bot controller is running.\nSend /help to see commands."
                )
            except Exception:
                pass
            return


@owner_only
async def cmd_help(update: Update, context: ContextTypes.DEFAULT_TYPE):
    platform = _parse_platform_arg(context)
    if platform:
        _switch_platform(context, platform)
    await _send_help(update, context, platform=platform)


# ── Global error handler ──────────────────────────────────────────────────────
async def _error_handler(update: object, context: ContextTypes.DEFAULT_TYPE) -> None:
    """Log all errors; suppress transient network errors silently."""
    from telegram.error import NetworkError as TGNetworkError, TimedOut
    err = context.error
    if isinstance(err, (TGNetworkError, TimedOut)):
        logger.warning(f"[ERROR] Transient network error (suppressed): {err}")
        return
    logger.error(f"[ERROR] Unhandled exception: {err}", exc_info=err)


# ── Error notification polling loop ──────────────────────────────────────────
async def _error_notification_loop(app):
    """Poll the IPC commands file for error notifications from the selfbot and DM them to the owner."""
    _POLL_INTERVAL = 3.0

    def _alert_settings() -> tuple[bool, bool, bool]:
        """Errors on, crashes on, and whether they arrive silently."""
        # load_config() is mtime-cached, so this is a stat() not a YAML parse (direct parsing every 3s was ~28,800/day)
        from app.utils.helpers import load_config
        try:
            n = (load_config() or {}).get("notifications", {}) or {}
        except Exception:
            n = {}
        return (bool(n.get("telegram_error_notifications", False)),
                bool(n.get("telegram_crash_alerts", True)),
                bool(n.get("telegram_quiet", False)))

    logger.info("[TG Error Loop] Started, polling for error notifications")
    while True:
        await asyncio.sleep(_POLL_INTERVAL)
        errors_on, crashes_on, quiet = _alert_settings()
        if not errors_on and not crashes_on:
            continue
        targets = list(range(1, NUM_ACCOUNTS + 1))
        # Include every configured Snapchat account: snap, snap2, snap3...
        for i in range(1, NUM_SNAP_ACCOUNTS + 1):
            targets.append("snap" if i == 1 else f"snap{i}")
        # And every TikTok account: tiktok, tiktok2...
        for i in range(1, NUM_TIKTOK_ACCOUNTS + 1):
            targets.append("tiktok" if i == 1 else f"tiktok{i}")
        # And every Instagram account: insta, insta2...
        for i in range(1, NUM_INSTA_ACCOUNTS + 1):
            targets.append("insta" if i == 1 else f"insta{i}")
        # And every X account: x, x2... (never polled before 2026-11-01, so their alerts went nowhere)
        for i in range(1, NUM_X_ACCOUNTS + 1):
            targets.append("x" if i == 1 else f"x{i}")
        # And every Reddit account: reddit, reddit2...
        for i in range(1, NUM_REDDIT_ACCOUNTS + 1):
            targets.append("reddit" if i == 1 else f"reddit{i}")
        # And every WhatsApp account: wa, wa2...
        for i in range(1, NUM_WHATSAPP_ACCOUNTS + 1):
            targets.append("wa" if i == 1 else f"wa{i}")
        # And every Minecraft account: mc, mc2...
        for i in range(1, NUM_MC_ACCOUNTS + 1):
            targets.append("mc" if i == 1 else f"mc{i}")
        # And every Telegram account of the persona's: tg, tg2...
        for i in range(1, NUM_TG_ACCOUNTS + 1):
            targets.append("tg" if i == 1 else f"tg{i}")
        # And every iMessage account: imsg, imsg2...
        for i in range(1, NUM_IMSG_ACCOUNTS + 1):
            targets.append("imsg" if i == 1 else f"imsg{i}")
        for account in targets:
            cmd_file = _cmd_file(account)
            if not cmd_file.exists():
                continue
            try:
                raw = cmd_file.read_text(encoding="utf-8")
                commands_list = json.loads(raw)
            except Exception:
                continue
            if not commands_list:
                continue

            sent_ids = set()
            for entry in commands_list:
                if entry.get("cmd") != "send_error_notification":
                    continue
                sent_ids.add(entry.get("id"))
                payload = entry.get("payload", {})
                title = payload.get("title", "Error")
                detail = payload.get("detail", "")
                # A crash alert (queued by the supervisor) has its own switch; one switched off is dropped, not kept for later.
                crash = payload.get("kind") == "crash"
                # Something an account did rather than something that went wrong (a Minecraft account going to
                # another server, and who asked): told whenever any alert is on.
                info = payload.get("kind") == "info"
                if not ((errors_on or crashes_on) if info else (crashes_on if crash else errors_on)):
                    continue
                try:
                    msg_text = f"{'ℹ️' if info else '⚠️' if crash else '🚨'} *{_escape(title)}*\n\n{_escape(detail)}"
                    sent = await app.bot.send_message(
                        chat_id=TG_OWNER_ID,
                        text=msg_text,
                        parse_mode=ParseMode.MARKDOWN_V2,
                        disable_notification=quiet,
                    )
                    _bot_message_ids.append(sent.message_id)
                    if len(_bot_message_ids) > 2000:
                        del _bot_message_ids[:-1000]
                except Exception as e:
                    logger.error(f"[TG Error Loop] Failed to send error notification: {e}")
            if sent_ids:
                # re-read before writing: the bot drains this same file, and our stale copy would resurrect commands it already ran
                from app.utils.atomic import held, write_json_atomic
                with held(cmd_file):
                    try:
                        current = json.loads(cmd_file.read_text(encoding="utf-8"))
                    except Exception:
                        current = []
                    if not isinstance(current, list):
                        current = []
                    keep = [e for e in current if e.get("id") not in sent_ids]
                    try:
                        write_json_atomic(cmd_file, keep)
                    except Exception as e:
                        logger.error(f"[TG Error Loop] Could not rewrite {cmd_file.name}: {e}")



# ── Telegram command menu (shown in the "/" list so you don't memorise them) ──
# The list lives in app/telegram_bot/commands.py, which the panel's Telegram page reads too.
from app.telegram_bot.commands import menu as _menu
_MENU_COMMANDS = [BotCommand(name, does) for name, does in _menu()]


# single-instance lock: only one controller may poll a token, two instances make Telegram return 409 Conflict and neither gets commands
_lock_handle = None


def _acquire_single_instance_lock():
    global _lock_handle
    import tempfile
    lock_path = os.path.join(tempfile.gettempdir(), "llmselfbot_tgcontroller.lock")
    try:
        _lock_handle = open(lock_path, "w")
        if sys.platform == "win32":
            import msvcrt
            msvcrt.locking(_lock_handle.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(_lock_handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except Exception:
        print("[TG Controller] Another controller is already running, this one will exit.")
        print("[TG Controller] (Only one controller can poll the bot token; close the duplicate window.)")
        sys.exit(0)


# ── Main ──────────────────────────────────────────────────────────────────────
def main():
    _acquire_single_instance_lock()
    print("[TG Controller] Starting")
    print(f"[TG Controller] Owner ID  : {TG_OWNER_ID}")
    print(f"[TG Controller] Accounts  : {NUM_ACCOUNTS} Discord account(s) detected")
    if NUM_SNAP_ACCOUNTS > 1:
        print(f"[TG Controller] Snapchat  : {NUM_SNAP_ACCOUNTS} accounts, use /account snap, snap2, ...")
    elif _snap_enabled() or NUM_SNAP_ACCOUNTS == 1:
        print("[TG Controller] Snapchat  : enabled, use /account snap")
    else:
        print("[TG Controller] Snapchat  : disabled")
    if NUM_TIKTOK_ACCOUNTS:
        print(f"[TG Controller] TikTok    : {NUM_TIKTOK_ACCOUNTS} account(s), use /account tiktok")
    if NUM_INSTA_ACCOUNTS:
        print(f"[TG Controller] Instagram : {NUM_INSTA_ACCOUNTS} account(s), use /account insta")
    if NUM_X_ACCOUNTS:
        print(f"[TG Controller] X         : {NUM_X_ACCOUNTS} account(s), use /account x")
    if NUM_REDDIT_ACCOUNTS:
        print(f"[TG Controller] Reddit    : {NUM_REDDIT_ACCOUNTS} account(s), use /account reddit")
    print("[TG Controller] IPC files : ../config/tg_commands_N.json (per account) + ../ipc/tg_commands_snap.json")
    print(f"[TG Controller] Token     : {TG_TOKEN[:8]}...{TG_TOKEN[-4:]}")

    from telegram.request import HTTPXRequest
    from telegram.ext import CallbackQueryHandler

    request = HTTPXRequest(connect_timeout=20.0, read_timeout=20.0)
    app = Application.builder().token(TG_TOKEN).request(request).build()

    # default target: Discord account 1, or snap when Discord is off and Snapchat is on
    default_target = 1
    try:
        _cfg = _load_config()
        if not _cfg.get("discord", {}).get("enabled", True) and _snap_enabled():
            default_target = "snap"
    except Exception:
        pass
    app.bot_data["account"] = default_target
    # The selection, for the commands that work on the selected account's persona (_selected_persona).
    global _BOT_DATA
    _BOT_DATA = app.bot_data

    app.add_handler(CommandHandler("start",           cmd_start))
    app.add_handler(CommandHandler("account",         cmd_account))
    app.add_handler(CommandHandler("ping",            cmd_ping))
    app.add_handler(CommandHandler("pause",           cmd_pause))
    app.add_handler(CommandHandler("pauseuser",       cmd_pauseuser))
    app.add_handler(CommandHandler("unpauseuser",     cmd_unpauseuser))
    app.add_handler(CommandHandler("wipe",            cmd_wipe))
    app.add_handler(CommandHandler("persona",         cmd_persona))
    app.add_handler(CommandHandler("analyse",         cmd_analyse))
    app.add_handler(CommandHandler("analyze",         cmd_analyse))
    app.add_handler(CommandHandler("reply",           cmd_reply))
    app.add_handler(CommandHandler("response",        cmd_reply))
    app.add_handler(CommandHandler("config",          cmd_config))
    app.add_handler(CommandHandler("getconfig",       cmd_getconfig))
    app.add_handler(CommandHandler("setconfig",       cmd_setconfig))
    app.add_handler(CommandHandler("prompt",          cmd_prompt))
    app.add_handler(CommandHandler("getinstructions", cmd_getinstructions))
    app.add_handler(CommandHandler("getdb",           cmd_getdb))
    app.add_handler(CommandHandler("reload",          cmd_reload))
    app.add_handler(CommandHandler("update",          cmd_update))
    app.add_handler(CommandHandler("mood",            cmd_mood))
    app.add_handler(CommandHandler("ignore",          cmd_ignore))
    app.add_handler(CommandHandler("status",          cmd_status))
    app.add_handler(CommandHandler("setstatus",       cmd_setstatus))
    app.add_handler(CommandHandler("bio",             cmd_bio))
    app.add_handler(CommandHandler("pfp",             cmd_pfp))
    app.add_handler(CommandHandler("banner",          cmd_banner))
    app.add_handler(CommandHandler("toggledm",        cmd_toggledm))
    app.add_handler(CommandHandler("togglegc",        cmd_togglegc))
    app.add_handler(CommandHandler("toggleserver",    cmd_toggleserver))
    app.add_handler(CommandHandler("toggleactive",    cmd_toggleactive))
    app.add_handler(CommandHandler("join",            cmd_join))
    app.add_handler(CommandHandler("leave",           cmd_leave))
    app.add_handler(CommandHandler("autojoin",        cmd_autojoin))
    app.add_handler(CommandHandler("call",            cmd_call))
    app.add_handler(CommandHandler("hangup",          cmd_hangup))
    app.add_handler(CommandHandler("imagels",         cmd_imagels))
    app.add_handler(CommandHandler("imagelist",       cmd_imagels))
    app.add_handler(CommandHandler("imagedownload",   cmd_imagedownload))
    app.add_handler(CommandHandler("imagedl",         cmd_imagedownload))
    app.add_handler(CommandHandler("imagedelete",     cmd_imagedelete))
    app.add_handler(CommandHandler("imagedesc",       cmd_imagedesc))
    app.add_handler(CommandHandler("imagedeleteall",  cmd_imagedeleteall))
    app.add_handler(CommandHandler("imageupload",     cmd_imageupload))
    app.add_handler(CallbackQueryHandler(_imagels_callback,     pattern=r"^imgls:"))
    app.add_handler(CallbackQueryHandler(_imagels_callback,     pattern=r"^imgdel:"))
    app.add_handler(CommandHandler("leaderboard",     cmd_leaderboard))
    app.add_handler(CommandHandler("addfriend",       cmd_addfriend))
    app.add_handler(CommandHandler("visit",           cmd_visit))
    app.add_handler(CommandHandler("foryou",          cmd_foryou))
    app.add_handler(CommandHandler("reels",           cmd_reels))
    app.add_handler(CommandHandler("story",           cmd_story))
    app.add_handler(CommandHandler("note",            cmd_note))
    app.add_handler(CommandHandler("mc",              cmd_mc))
    app.add_handler(CommandHandler("restart",         cmd_restart))
    app.add_handler(CommandHandler("shutdown",        cmd_shutdown))
    app.add_handler(CommandHandler("clear",           cmd_clear))
    app.add_handler(CommandHandler("help",            cmd_help))
    app.add_handler(CallbackQueryHandler(_leaderboard_callback, pattern=r"^lb:"))
    app.add_handler(MessageHandler(filters.Document.FileExtension("txt"),  cmd_instructions_file))
    app.add_handler(MessageHandler(filters.Document.FileExtension("yaml"), cmd_setconfig))
    # photos with a /pfp or /banner caption go to those handlers; everything else falls through to imageupload
    _cap_pfp    = filters.CaptionRegex(r"^/pfp(\s|$)")
    _cap_banner = filters.CaptionRegex(r"^/banner(\s|$)")
    _cap_either = _cap_pfp | _cap_banner
    app.add_handler(MessageHandler((filters.PHOTO | filters.Document.IMAGE) & _cap_pfp,    cmd_pfp))
    app.add_handler(MessageHandler((filters.PHOTO | filters.Document.IMAGE) & _cap_banner, cmd_banner))
    app.add_handler(MessageHandler((filters.PHOTO | filters.Document.IMAGE) & ~_cap_either, cmd_imageupload))
    app.add_error_handler(_error_handler)

    async def _post_init(application):
        """Start background tasks after the app initialises."""
        # identify which bot this token connects to, so a token/bot mismatch (the #1 reason commands seem dead) is obvious
        try:
            me = await application.bot.get_me()
            print("=" * 60)
            print(f"[TG Controller] ✓ CONNECTED as @{me.username}  (bot id {me.id})")
            print(f"[TG Controller]   → In Telegram, message THIS bot: @{me.username}")
            print(f"[TG Controller]   → Commands only work from your owner id: {TG_OWNER_ID}")
            print("=" * 60)
        except Exception as e:
            print(f"[TG Controller] ✗ Could not connect with this token: {e}")
        # Register the command menu so Telegram shows the "/" command list.
        try:
            await application.bot.set_my_commands(_MENU_COMMANDS)
            print(f"[TG Controller] ✓ Registered {len(_MENU_COMMANDS)} commands in the Telegram menu.")
        except Exception as e:
            print(f"[TG Controller] Could not set command menu: {e}")
        asyncio.create_task(_error_notification_loop(application))

    app.post_init = _post_init

    print("[TG Controller] Running, send /start to your bot on Telegram.")
    # Signal handlers can only be set from a process's main thread, which a
    # controller running on a thread of the app (a phone) is not.
    from app.core import inprocess
    signals = {"stop_signals": None} if inprocess.current() is not None else {}
    try:
        app.run_polling(allowed_updates=Update.ALL_TYPES, bootstrap_retries=5, **signals)
    except Exception as e:
        from telegram.error import Conflict, InvalidToken
        if isinstance(e, Conflict):
            print("\n[TG Controller] ✗ 409 CONFLICT, another process is already polling this bot token.")
            print("[TG Controller]   Close every other 'Telegram Controller' window / kill duplicate")
            print("[TG Controller]   python processes, then start ONE controller.\n")
        elif isinstance(e, InvalidToken):
            print("\n[TG Controller] ✗ INVALID TOKEN, TELEGRAM_BOT_TOKEN in config/.env is wrong.")
            print("[TG Controller]   Get a fresh token from @BotFather and update config/.env.\n")
        else:
            raise


if __name__ == "__main__":
    main()