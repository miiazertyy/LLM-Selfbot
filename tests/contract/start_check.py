"""What the app does with a data folder when it starts, by the Rust half against the Python one: a new folder, one from an older
version, a backup that waits to be put back. Every file and every table has to come out the same.

    python tests/contract/start_check.py <rust/target/debug/examples/start>
"""
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from contextlib import closing
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent.parent
# As run_supervisor does, and the panel after it.
PYTHON = """
import sys
sys.path.insert(0, sys.argv[1])
from app.utils import paths
paths.seed_data_dir()
paths.apply_pending_restore()
from app.utils.db import init_db
from app.utils.memory import init_memory
init_db()
init_memory()
"""

OLD = """
CREATE TABLE pictures (filename TEXT PRIMARY KEY, description TEXT NOT NULL DEFAULT '');
INSERT INTO pictures VALUES ('IMG_1.png', 'a cat'), ('IMG_2.png', '');
CREATE TABLE user_memory (user_id INTEGER, key TEXT, value TEXT, PRIMARY KEY (user_id, key));
INSERT INTO user_memory VALUES (1234567890123456789, 'name', 'Sam'), ('abc-def', 'likes', 'tea'), (5, 'name', NULL);
CREATE TABLE user_summaries (user_key TEXT PRIMARY KEY, summary TEXT NOT NULL, generated_at REAL NOT NULL, message_count INTEGER NOT NULL DEFAULT 0, settings_sig TEXT NOT NULL DEFAULT '', source TEXT NOT NULL DEFAULT '');
INSERT INTO user_summaries VALUES ('5', 'they talked', 12.5, 3, 's', 'log');
CREATE TABLE message_log (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL, username TEXT NOT NULL, ts REAL NOT NULL);
INSERT INTO message_log (user_id, username, ts) VALUES (5, 'sam', 100.0), (6, 'lou', 200.0);
CREATE TABLE message_log_snap (id INTEGER PRIMARY KEY AUTOINCREMENT, chat_id TEXT NOT NULL, username TEXT NOT NULL, ts REAL NOT NULL);
INSERT INTO message_log_snap (chat_id, username, ts) VALUES ('abc-def', 'sam', 100.0);
CREATE TABLE user_profiles (user_id INTEGER PRIMARY KEY, bio TEXT, fetched_at REAL NOT NULL);
INSERT INTO user_profiles VALUES (5, 'hello', 1.0);
"""
NEWER = """
CREATE TABLE user_memory (persona TEXT NOT NULL DEFAULT 'default', user_id INTEGER, key TEXT, value TEXT, PRIMARY KEY (persona, user_id, key));
INSERT INTO user_memory VALUES ('default', 5, 'name', 'Sam'), ('mia', 5, 'name', 'Samuel');
CREATE TABLE pictures (persona TEXT NOT NULL DEFAULT 'default', filename TEXT NOT NULL, description TEXT NOT NULL DEFAULT '', PRIMARY KEY (persona, filename));
INSERT INTO pictures VALUES ('mia', 'IMG_1.png', 'a dog');
"""


def write(at: Path, text: str):
    at.parent.mkdir(parents=True, exist_ok=True)
    at.write_text(text, encoding="utf-8")


def database(at: Path, sql: str):
    at.parent.mkdir(parents=True, exist_ok=True)
    with closing(sqlite3.connect(at)) as c:
        c.executescript(sql)
        c.commit()


def new(d): pass


def used(d):
    write(d / "config/config.yaml", "# mine\nbot:\n  captcha:\n    enabled: true\n  trigger: [é, 'yes', '12']\n  long: " + "word " * 40 + "\nservices: {webui: {port: 8787}}\n")
    write(d / "config/instructions.txt", "Be kind.\n")
    write(d / "config/.env", "GROQ_API_KEY_1=made-up\n")
    write(d / "config/example.env", "an older one\n")
    write(d / "config/pictures/IMG_1.png", "x")


def blank(d):
    write(d / "config/config.yaml", "bot: {trigger: hey}\n")
    write(d / "config/instructions.txt", " \n\n")


def broken(d):
    write(d / "config/config.yaml", "bot: [captcha\n")
    write(d / "config/instructions.txt", "")


def waiting(d):
    used(d)
    database(d / "config/bot_data.db", "CREATE TABLE channels (id INTEGER PRIMARY KEY); INSERT INTO channels VALUES (1);")
    # Left by the database that is being replaced. Put into the new one it would break it.
    write(d / "config/bot_data.db-wal", "not for the new one")
    write(d / "config/bot_data.db-shm", "nor this")
    write(d / "restore-pending/config/config.yaml", "bot: {trigger: back}\n")
    write(d / "restore-pending/config/instructions.txt", "As it was.\n")
    write(d / "restore-pending/config/personas/mia/instructions.txt", "Mia.\n")
    database(d / "restore-pending/config/bot_data.db", OLD)


def before_personas(d): database(d / "config/bot_data.db", OLD)


def before_learning(d): database(d / "config/bot_data.db", NEWER)


def twice(d):
    """An older version's change that was cut off half way."""
    database(d / "config/bot_data.db", OLD + "CREATE TABLE pictures__p (x); INSERT INTO pictures__p VALUES (1);")


def tables(at: Path) -> dict:
    with closing(sqlite3.connect(at)) as c:
        out = {}
        for (name,) in c.execute("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name").fetchall():
            out[name] = {"columns": c.execute(f"PRAGMA table_info({name})").fetchall(), "rows": sorted(map(repr, c.execute(f"SELECT * FROM {name}"))),
                         "indexes": sorted((i[1], i[2], i[3], repr(c.execute(f"PRAGMA index_xinfo('{i[1]}')").fetchall())) for i in c.execute(f"PRAGMA index_list({name})").fetchall())}
        return {**out, "journal": c.execute("PRAGMA journal_mode").fetchone()[0]}


def looked(d: Path) -> dict:
    out = {}
    for f in sorted(d.rglob("*")):
        name = f.relative_to(d).as_posix()
        if name.endswith(("-wal", "-shm")):
            continue
        if f.suffix == ".db":
            out["backups/bot_data-before-personas-{when}.db" if name.startswith("backups/") else name] = tables(f)
        elif name == "config/config.yaml" and b"[captcha" not in f.read_bytes():
            out[name] = yaml.safe_load(f.read_text(encoding="utf-8"))       # what it says: only Python folds long lines
        else:
            # A text's line ends are the disk's own on Windows when Python writes it.
            out[name] = "a folder" if f.is_dir() else f.read_bytes().replace(b"\r\n", b"\n")
    return out


def main() -> int:
    exe, bad = str(Path(sys.argv[1]).resolve()), 0
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        for make in (new, used, blank, broken, waiting, before_personas, before_learning, twice):
            got = {}
            begun = Path(tmp) / make.__name__
            begun.mkdir()
            make(begun)
            for half in ("python", "rust"):
                d = Path(tmp) / f"{make.__name__}-{half}"
                shutil.copytree(begun, d)
                env = {**os.environ, "LLMSELFBOT_DATA_DIR": str(d), "PYTHONIOENCODING": "utf-8", "PYTHONDONTWRITEBYTECODE": "1"}
                # A second start changes nothing more.
                said = [subprocess.run([sys.executable, "-c", PYTHON, str(ROOT)] if half == "python" else [exe], env=env, capture_output=True, text=True, encoding="utf-8", timeout=60) for _ in range(2)]
                got[half] = {**looked(d), "said": [[line.removeprefix("[LLMSelfbot] ") for line in s.stdout.splitlines()] for s in said], "ended": [s.returncode for s in said], "trouble": [s.stderr[-600:] for s in said]}
            a, b = got["python"], got["rust"]
            diff = [k for k in sorted({*a, *b}) if a.get(k) != b.get(k)]
            print(f"  {'FAIL' if diff else 'PASS'}  {make.__name__}: {len(a)} files")
            for k in diff:
                bad += 1
                print(f"        {k}\n          python: {str(a.get(k))[:700]}\n          rust:   {str(b.get(k))[:700]}")
    print("the same" if not bad else f"{bad} differ")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
