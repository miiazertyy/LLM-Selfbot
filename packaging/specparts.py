"""What goes into a build, shared by every spec.

There are four builds: Windows folder (what the installer wraps) and Windows
single file, plus headless folder and headless single file for Linux, ARM and
macOS. They must contain the same things, and the list is long and easy to get
wrong: a hidden import added to one spec and forgotten in the others produces a
build that starts fine and then dies the moment that module is first needed,
which is in front of a user rather than in CI. The Linux spec had drifted to a
much shorter list than Windows for exactly that reason.

So the list lives here once and every spec asks for it.

The only real difference between them is the desktop shell. Windows opens a
native window; everywhere else the app serves the same panel and you open it in
a browser, so the GUI packages are left out entirely. pywebview and pystray have
no headless backend worth shipping, and app/desktop.py cannot even be imported
off Windows because app/utils/backdrop.py reaches for ctypes.wintypes.
"""

import sys

from PyInstaller.utils.hooks import collect_all, collect_submodules

# Packages that resolve things at runtime. collect_all pulls submodules, data
# files and binaries, which matters for curl_cffi (bundled libcurl), certifi
# (CA bundle) and groq/discord metadata.
_COLLECT = (
    "curl_cffi",      # ships libcurl DLLs
    "certifi",        # CA bundle for requests/httpx/aiohttp
    "groq",
    "openai",         # the local AI provider speaks the OpenAI API
    "discord",        # discord.py-self
    "telegram",       # python-telegram-bot: the bot that controls the app
    "telethon",       # the persona's own Telegram account
    "python_socks",   # how Telethon reaches an account's proxy
    "uvicorn",
    "fastapi",
    "starlette",
    "anyio",
    "aiohttp",
    "yaml",
    "PIL",
    "pillow_heif",    # HEIC and AVIF, which is every iPhone photo
    "segno",          # QR code on the System page, pure Python
)

# Only in the windowed build.
_COLLECT_GUI = (
    "webview",        # pywebview: picks its GUI backend at runtime
    "pystray",        # tray icon backend is chosen at runtime
)

_HIDDEN = [
    # Cogs are loaded by name at runtime, so nothing imports them statically.
    "app.cogs.general",
    "app.cogs.management",
    "app.cogs.error_handler",
    # Roles the exe re-invokes itself as.
    "app.platforms.discord_runner",
    "app.platforms.snapchat_bridge",
    "app.platforms.telegram.client",
    "app.platforms.telegram.signin",
    "app.telegram_bot.telegram_controller",
    "app.web.server",
    "app.web.supervisor",
    # Selected by uvicorn at runtime from strings.
    "uvicorn.protocols.http.auto",
    "uvicorn.protocols.http.h11_impl",
    "uvicorn.protocols.websockets.auto",
    "uvicorn.protocols.websockets.websockets_impl",
    "uvicorn.protocols.websockets.wsproto_impl",
    "uvicorn.lifespan.on",
    "uvicorn.lifespan.off",
    "uvicorn.loops.auto",
    "uvicorn.loops.asyncio",
    "uvicorn.logging",
    "websockets",
    # A realtime voice's connection in Try a call (app/voice/engines/realtime.py), imported only when one starts.
    "websockets.asyncio.client",
    "wsproto",
    "h11",
    # FastAPI multipart uploads (pictures, backup restore).
    "multipart",
    "python_multipart",
    # Discord voice + HTTP stack.
    "nacl",
    "davey",
    "httpx",
    "httpcore",
    "requests",
    "dotenv",
    "colorama",
    "sqlite3",
]

# numpy is not imported anywhere in app/ and is not in requirements.txt, but it
# is a common thing to have installed globally, and PyInstaller will happily
# bundle it - numpy.libs alone is ~37 MB of OpenBLAS. Excluding it keeps a
# developer's machine from quietly producing a much larger build than CI does.
EXCLUDES = ["tkinter", "matplotlib", "pytest", "pydoc_data", "test", "unittest",
            "numpy"]

# Packages the app cannot run without, checked after collection.
#
# collect_all does not raise when it cannot see a package: it logs
# "skipping ... as it is not a package" and hands back empty lists. So running
# PyInstaller under an interpreter that does not have the project's
# dependencies installed - easily done when several Pythons are on PATH and the
# `pyinstaller` launcher belongs to the wrong one - produces an exe that builds
# cleanly, passes a --help smoke test, and then dies with ModuleNotFoundError
# the moment a real user starts it. Failing the build here instead.
_REQUIRED = ("fastapi", "starlette", "uvicorn", "groq", "discord", "yaml", "PIL")

# Do NOT try to drop libx265 from the pillow_heif wheel to save its ~22.7 MB.
# It looks like dead weight - it is the HEVC *encoder* and the app only ever
# decodes HEIC (app/utils/imageimport.py calls register_heif_opener and never
# writes one) - but libheif.dll imports it in its PE import table rather than
# loading it on demand. Tested: with the DLL removed, importing _pillow_heif
# fails outright with "DLL load failed", so HEIC support breaks completely
# rather than losing only encoding. libde265 is the decoder and is separate.


def _assert_collected(hiddenimports):
    """Stop the build if a required package collected nothing."""
    missing = [
        pkg for pkg in _REQUIRED
        if not any(h == pkg or h.startswith(pkg + ".") for h in hiddenimports)
    ]
    if not missing:
        return
    lines = [
        "",
        "[spec] These packages collected nothing: " + ", ".join(missing),
        "[spec] PyInstaller is almost certainly running under an interpreter",
        "[spec] that does not have this project's dependencies installed.",
        "[spec]   building with: " + sys.executable,
        "[spec]   python:        " + sys.version.split()[0],
        "[spec] Build with the interpreter that has them, for example:",
        "[spec]   python -m PyInstaller packaging/selfbot-onefile.spec --noconfirm",
        "",
    ]
    raise SystemExit(chr(10).join(lines))


def build_parts(root, gui=True):
    """(datas, binaries, hiddenimports, excludes) for one build.

    gui=False drops the desktop shell, for the headless builds that serve the
    panel to a browser instead of opening a window.
    """
    datas, binaries, hiddenimports = [], [], []
    excludes = list(EXCLUDES)

    for pkg in _COLLECT + (_COLLECT_GUI if gui else ()):
        try:
            d, b, h = collect_all(pkg)
            datas += d
            binaries += b
            hiddenimports += h
        except Exception as exc:        # a package may be absent on some setups
            print(f"[spec] skipping {pkg}: {exc}")

    _assert_collected(hiddenimports)

    hiddenimports += _HIDDEN
    # Picks up app/_build.py too, the version the CI stamps from the git tag.
    # It has to exist before this runs, which is why the "Stamp the version"
    # step comes before the build steps in the workflow.
    app_modules = collect_submodules("app")

    if gui:
        hiddenimports += ["app.desktop"]
    else:
        # collect_submodules walks the whole package, so it finds the desktop
        # shell whether or not this build wants it. Dropped by name as well as
        # excluded, rather than trusting exclusion to win: app.utils.backdrop
        # does `from ctypes import wintypes` at import time, which does not
        # exist off Windows and takes the whole analysis down with it.
        skip = ("app.desktop", "app.utils.backdrop")
        app_modules = [m for m in app_modules if m not in skip]
        excludes += ["webview", "pywebview", "pystray", *skip]

    hiddenimports += app_modules

    datas += [
        (str(root / "webui" / "dist"), "webui/dist"),
        # Shipped templates, seed_data_dir() copies these into the data dir.
        (str(root / "resources"), "resources"),
        # Node runner source; _sync_node_runner() mirrors it into DATA_DIR.
        (str(root / "app" / "platforms" / "snapchat"), "app/platforms/snapchat"),
        # Minecraft's runner and the app's part of its bot, which minecraft/worker.sync_runner() writes beside
        # mindcraft. Its Python is collected with the rest of the app; these are not Python, so they are data.
        (str(root / "app" / "platforms" / "minecraft" / "minecraft_runner.mjs"), "app/platforms/minecraft"),
        (str(root / "app" / "platforms" / "minecraft" / "agent_hooks.mjs"), "app/platforms/minecraft"),
        (str(root / "app" / "platforms" / "minecraft" / "ms_signin.mjs"), "app/platforms/minecraft"),
        (str(root / "app" / "platforms" / "minecraft" / "ms_skin.mjs"), "app/platforms/minecraft"),
        (str(root / "app" / "platforms" / "minecraft" / "proxy_connect.mjs"), "app/platforms/minecraft"),
    ]

    # Call Bot (callbot/), the program behind calls through the Discord app: Windows only, built by cargo before this
    # runs. A build without it works, and says why that one thing is missing (app/voice/discordapp.py).
    callbot = root / "callbot" / "target" / "release" / "callbot.exe"
    if gui and callbot.is_file():
        datas.append((str(callbot), "callbot"))
    elif gui:
        print("[spec] no callbot.exe: this build has no calls through the Discord app", file=sys.stderr)

    return datas, binaries, hiddenimports, excludes
