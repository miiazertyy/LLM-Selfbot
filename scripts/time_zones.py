"""The time zones there are and when their clocks change, for the Rust half (rust/src/hours.rs): a line for each rule, then the
places that go by it. From the system's own zone files; run it again when a country changes its mind.

    python scripts/time_zones.py
"""
import struct
import zoneinfo
from pathlib import Path

FROM = next(Path(p) for p in zoneinfo.TZPATH if Path(p, "Europe/Paris").is_file())
OUT = Path(__file__).resolve().parent.parent / "rust" / "src" / "zones.txt"


def rule(name: str) -> str:
    """What the file ends with: how it goes on from now, like CET-1CEST,M3.5.0,M10.5.0/3."""
    raw = (FROM / name).read_bytes()
    if raw[:4] != b"TZif":
        return ""
    # Two blocks, the second one with longer times. The rule is what follows them.
    utc, std, leap, times, types, chars = struct.unpack(">6l", raw[20:44])
    at = 44 + times * 5 + types * 6 + chars + leap * 8 + std + utc
    utc, std, leap, times, types, chars = struct.unpack(">6l", raw[at + 20:at + 44])
    return raw[at + 44 + times * 9 + types * 6 + chars + leap * 12 + std + utc:].strip().decode()


if __name__ == "__main__":
    by: dict = {}
    for zone in sorted(zoneinfo.available_timezones()):
        if r := rule(zone):
            by.setdefault(r, []).append(zone)
    OUT.write_text("".join(f"{r} {' '.join(names)}\n" for r, names in sorted(by.items())), encoding="utf-8", newline="\n")
    print(f"written: {len(by)} rules, {sum(map(len, by.values()))} places")
