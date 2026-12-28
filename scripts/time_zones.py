"""The time zones there are and when their clocks change, for the Rust half (rust/src/hours.rs): a line for each rule, then the
places that go by it. From the tzdata package, which has the older names as well (US/Eastern, Asia/Calcutta). When a country
changes its mind: put the new version here and in .github/workflows/rust.yml, and run it again.

    pip install tzdata==2026.6 && python scripts/time_zones.py
"""
import io
import struct
import time
import zoneinfo
from datetime import datetime, timezone
from pathlib import Path

import tzdata

FROM = Path(tzdata.__file__).parent / "zoneinfo"
OUT = Path(__file__).resolve().parent.parent / "rust" / "src" / "zones.txt"
#: How far ahead a place's clocks are looked at.
FAR = 15 * 366
DAY = 86400


def rule(raw: bytes) -> str:
    """What the file ends with: how it goes on from now, like CET-1CEST,M3.5.0,M10.5.0/3."""
    # Two blocks, the second one with longer times. The rule is what follows them.
    utc, std, leap, times, types, chars = struct.unpack(">6l", raw[20:44])
    at = 44 + times * 5 + types * 6 + chars + leap * 8 + std + utc
    utc, std, leap, times, types, chars = struct.unpack(">6l", raw[at + 20:at + 44])
    return raw[at + 44 + times * 9 + types * 6 + chars + leap * 12 + std + utc:].strip().decode()


def only(rule: str) -> zoneinfo.ZoneInfo:
    """A zone that has always gone by it."""
    none = b"TZif2" + bytes(15) + struct.pack(">6l", 0, 0, 0, 0, 1, 4) + struct.pack(">lbb", 0, 0, 0) + b"UTC\0"
    return zoneinfo.ZoneInfo.from_file(io.BytesIO(none * 2 + b"\n" + rule.encode() + b"\n"))


def besides(raw: bytes, rule: str, now: int) -> str:
    """When it doesn't go by its rule: ;from/to/seconds ahead of London, for each time."""
    real, usual = zoneinfo.ZoneInfo.from_file(io.BytesIO(raw)), only(rule)

    def ahead(at: int, zone=real) -> int:
        return int(datetime.fromtimestamp(at, timezone.utc).astimezone(zone).utcoffset().total_seconds())

    def other(at: int):
        return ahead(at) if ahead(at) != ahead(at, usual) else None

    out, since, was = "", now, other(now)
    for day in range(now + DAY, now + FAR * DAY, DAY):
        if (new := other(day)) == was:
            continue
        low, high = day - DAY, day
        while high - low > 1:
            middle = (low + high) // 2
            low, high = (middle, high) if other(middle) == was else (low, middle)
        if was is not None:
            out += f";{since}/{high}/{was}"
        since, was = high, new
    return out


if __name__ == "__main__":
    zoneinfo.reset_tzpath(to=())
    by: dict = {}
    # A week back: clocks are wrong now and then.
    now = (int(time.time()) // DAY - 7) * DAY
    for zone in sorted(zoneinfo.available_timezones()):
        raw = (FROM / zone).read_bytes()
        if r := raw[:4] == b"TZif" and rule(raw):
            by.setdefault(r + besides(raw, r, now), []).append(zone)
    OUT.write_text(f"# {tzdata.IANA_VERSION}\n" + "".join(f"{r} {' '.join(names)}\n" for r, names in sorted(by.items())), encoding="utf-8", newline="\n")
    print(f"written: {len(by)} rules, {sum(map(len, by.values()))} places")
