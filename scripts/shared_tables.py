"""The lists both halves of the app have (docs/RUST_PORT.md), written for the Rust one from the Python one's.

    python scripts/shared_tables.py          write rust/src/families.json and rust/src/settings.json
    python scripts/shared_tables.py check    say whether they are up to date (tests/test_front.py does this)
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
OUT = ROOT / "rust" / "src"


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
    from app.utils import credentials, personas, providers, socials
    from app.web import descriptions as d, settings_io
    from app.web.routes.account_routes import PLATFORMS
    from app.web.routes.env_routes import KEY_FAMILIES
    from app.web.schema import CONFIG_SCHEMA
    own = {p["env"] for p in providers.PROVIDERS if p["env"]}
    return {
        "families.json": one_a_line({
            "examples": sorted(credentials._KNOWN),
            "families": {name: {"prefix": f["prefix"], "label": f["label"], "secret": f.get("secret", True),
                                "extras": f.get("extras", []), "provider": f["prefix"] in own}
                         for name, f in KEY_FAMILIES.items()},
            "slots": PLATFORMS}),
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
    }


if __name__ == "__main__":
    stale = [n for n, text in tables().items() if not (OUT / n).is_file() or (OUT / n).read_text(encoding="utf-8") != text]
    if sys.argv[1:] != ["check"]:
        for n, text in tables().items():
            (OUT / n).write_text(text, encoding="utf-8", newline="\n")
    print(f"{'out of date' if sys.argv[1:] == ['check'] else 'written'}: {', '.join(stale) or 'nothing'}")
    sys.exit(1 if stale and sys.argv[1:] == ["check"] else 0)
