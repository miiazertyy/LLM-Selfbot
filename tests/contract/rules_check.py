"""What a community profile may hold, by the Rust app (rust/src/community/rules.rs) and by the one file that the app and the repo's
own workflow check everything with (app/utils/community_rules.py). What the app lets through and the workflow refuses is a request
that fails in public, and what either misses may be somebody's phone number: so both get the same thousands of texts, settings,
details and files, made from the pieces the patterns are about, and have to say the same of every one.

    python tests/contract/rules_check.py rust/target/release/examples/ai"""
import base64
import io
import json
import os
import random
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT), str(Path(__file__).resolve().parent)]

from app.utils import community_rules as rules  # noqa: E402

PIECES = (
    "discord", ".gg", ".com", "/invite", "discordapp", "t.me", "telegram.dog", "wa.me", "chat.whatsapp.com", "snapchat.com/add", "instagram", "linktr.ee", "cash.app",
    "https://", "http:/", "www.", "HTTPS://", "example", "a", "x", "co", ".co", ".io", ".xyz", ".party", ".c", ".co.uk", "/path", "?q=1", "a-b", "-", "--", "_", "9",
    "me", "@", "+", ".", "..", "mail", "m\u00e9l", "site", "name", "user_1", "@user", "@a", "@a.", "@x_y.z", "/", "\\", "//",
    "cash", "app", "cashapp", "venmo", "PayPal", "gift", "card", "cards", "giftcards", "steam", "western", "union", "nitro", "bitcoin", "btc", "bc1", "bc1q" + "0a" * 12, "0x", "0x" + "aB" * 20, "wallet", "address", "crypto",
    "$", "$cash", "$a", "$abc_1", "password", "passcodes", "2fa", "two-factor", "two factor", "verification", "code", "codes", "login", "one", "time", "one-time", "otp", "seed", "phrase", "phrases", "recovery", "private", "key", "api", "keys", "token", "tokens", "to\u212aen", "pa\u017f\u017fword",
    "123456789012345678", "1" * 21, "12345678901234567", "555", "010", "9999", "+1", "(555)", "12", "1", "0123456789", "\u0661\u0662\u0663", "\uff11\uff12\uff13\uff14\uff15", "\u00b2",
    " ", " ", " ", " ", "  ", "\n", "\t", "\u00a0", "\u2003", "\r\n", "\u0085", ",", ";", ":", "!", ")", "'", '"', "(", "[", "]", "[HOBBIES", "[NAME]", "*", "`", "```", "#", "|", "<", ">", "-->",
    "\u200b", "\u202e", "\ufeff", "\x00", "\x1f", "e\u0301", "\u00e9", "\u00df", "\u0130", "\u01c5", "\u65e5\u672c", "\U0001f602", "\U0001faa8", "\u2764\ufe0f", "\ufb01", "\u0915\u093f", "\u0301", "\u200d", "\u00aa", "\u2160",
    "hello", "you", "The", "rocks", "mysnap", "MySnap", "my.snap", "snap1", "stra\u00dfe", "\u0399\u03a3", "\u03b9\u03c2",
)
rnd = random.Random(18)


def text(most: int = 9) -> str:
    return "".join(rnd.choice(PIECES) for _ in range(rnd.randrange(1, most)))


LONG = "You are Pebble, a calm study buddy who loves rocks and minerals. You text in lowercase, keep things short and kind, and ask what the other person is working on. You always know a fun fact about quartz. You are just a friend who happens to love rocks, and geodes. "
META = {"slug": "pebble", "name": "Pebble", "tagline": "Rocks", "description": "Kind.", "tags": ["chill"], "color": "#A78BFA", "author": "rockfan", "adult": False, "language": "en", "note": ""}
#: Good ones, and what is just past good, by setting. (A name with a line end after it is let through there and not here.)
VALUES = (True, False, None, 0, 1, 2, 3, 4, 40, 41, 30, 29, 120, 119, 300, 300.0, 300.5, 86400, 86401, 1200, -2, -2.0, -2.01, 0.05, 0.04999, 0.15, 0.150001, 0.33335, 0.6, 0.5, 1.6, 1e-9, 1e300, 2 ** 40, "", "a", "short", "Short", "hype", "viewer", "persona",
          "diana", "Diana!", "en", "eng-US", "english", "[warm]", "[Warm]", "[a]", "[so warm]", "[warm]\n", "en\n", "Pebble, Peb", "Pebble,,", ",", "hi", "Lol, Mia", "Mi\u00e1 d'Or, x-y", "a b c d e f g h i j k l m n", "a, bb", "aa,bb,cc,dd,ee,ff,gg", "x" * 300, "x" * 301, "me@site.com", "call 555 010 99 99",
          [], [True], ["\U0001f602"], ["\u2764\ufe0f", "\U0001faa8"], ["lol"], ["\u00e9"], [""], ["\u00a0"], ["huh?"] * 12, ["huh?"] * 13, ["a"], [["a"]], ["[casual]", "[warm]"], ["casual"], ["join discord.gg/abc", "fine"], ["x" * 60], ["x" * 61], [1, 2],
          {}, {"chill": "Be relaxed."}, {"Bad Name": "x"}, {"chill": ""}, {"chill": 3}, {"en": ["sorry was out "]}, {"en": []}, {"english": ["x"]}, {"a" * 25: "x"}, {"fr": ["dm @me_now", "ok"], "en": ["yo"]}, {f"m{i}": "x" for i in range(13)})


def zip_of(entries, how=None, change=None) -> bytes:
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        for name, data in entries:
            info = zipfile.ZipInfo(name)
            info.compress_type = how or zipfile.ZIP_DEFLATED
            z.writestr(info, data)
    got = bytearray(out.getvalue())
    if change:
        change(got)
    return bytes(got)


def ok(name: str, *want):
    try:
        return [name(*want), ""]
    except ValueError as e:
        return [None, str(e)]


def b64(data: bytes) -> str:
    return base64.b64encode(data).decode()


def questions():
    """Each with what Python says of it."""
    found = lambda all: [[f["kind"], f["field"], f["match"], f["start"], f["end"]] for f in all]  # noqa: E731
    yield {"do": "lists"}, [
        {**{k: rules.LIMITS[k] for k in ("pictures", "videos", "video_seconds", "core_bytes")}, "text": list(rules.LIMITS["text"])}, list(rules.TAGS), list(rules.ALLOWED), [[w, list(p)] for w, p in rules.NEVER],
        rules.DATA_BRANCH, rules.RELEASE_TAG, rules.label("x"), rules.asset_name("mix-v2", 3), [[rules.KIND_WORDS[k], k in rules.WARN] for k in ("invite", "link", "email", "money", "secret", "phone", "id", "handle", "yours")]]
    yours = ["mysnap", "@My.Snap", " snap1", "ab", "stra\u00dfe", "123456789012345678", "\u03b9\u03c3"]
    for i in range(12000):
        t = text(rnd.choice((4, 6, 9, 14)))
        mine = yours if i % 3 == 0 else []
        fields = {"text": t} if i % 5 else {"text": t, "settings:b": text(), "name": text(), "a": text()}
        yield {"do": "scan", "v": list(map(list, fields.items())), "yours": mine}, found(rules.scan(fields, mine))
    for t in ["", "a" * 90, "``` ````` `", "v1.8.1", "1.8.0-beta.2", "0.0.0-dev", "2.0", "1", "1.2.3.4.5", "V1.2", "1.2 ", " 1.2+x", "1.2; rm", "0.0", "0.0.1", "01.2", "1.2_b", "default", "pebble-2", "-a", "a--b", "Zo\u00e9 L\u00e9a", "\u65e5\u672c", "ab", "a" * 31 + " b",
              *(rules.render_status(s, "Live") for s in ({"state": "published", "version": 2}, {"state": "refused", "reasons": ["a <b> --> c", "\u00e9"]})), "<!-- llmselfbot:status {} -->", "<!--llmselfbot:status [1] -->", "<!-- llmselfbot:status {\"a\": {\"b\": 1}} \n --> <!-- llmselfbot:status {\"c\":1} -->", "<!-- llmselfbot:status {bad} --> <!-- llmselfbot:status {\"c\":1} -->",
              *(text(12) for _ in range(3000))]:
        yield {"do": "words", "text": t}, [rules.normalize_text(t), rules.one_line(t), rules.one_line(t, 12), rules.slug_from(t), rules.words(t), rules.app_version(t), rules.md_inline(t), rules.fence(t), bool(rules.SLUG.fullmatch(t)), rules.parse_status(t)]
    from app.utils.community import segments
    for t in ["", "hi there", LONG, "word " * 5000, "a\n" * 700, LONG + "[HOBBIES - games]", LONG + "[HOBBIES\n]", LONG + "[" + "A" * 90 + "]", *(LONG + text(30) for _ in range(800))]:
        clean, wrong = rules.check_text(t)
        yield {"do": "text", "text": t}, [clean, wrong, segments(clean, rules.scan({"text": clean}))]
    for i in range(3000):
        m, tags = dict(META), list(rules.TAGS) if i % 4 else []
        for k in rnd.sample(list(META), rnd.randrange(1, 4)):
            m[k] = rnd.choice({"slug": ("ab", "a" * 32, "a" * 33, "Pebble", "peb--ble", "default", "pebble-2", "", None, 5), "tags": ([], ["chill"] * 3, ["Chill ", "FUNNY"], ["x", "y", "z", "w"], ["chill", "funny", "shy", "gamer", "anime", "music"], "chill", None, ["", 5]),
                              "color": ("red", "#fff", "#ABCDEF", "", None, "#12345g"), "language": ("en", "eng", "english!", "en-US", "EN", "", None, "en-"), "adult": (True, False, None, "yes", 1, 0)}.get(k)
                              or ("", None, "x" * 41, "x" * 91, "x" * 201, "x" * 601, "a", "@me", "line\n" * 9, "e\u0301" * 45, 7, text(), text(12), "\u200b", "  two  words "))
        if i % 7 == 0:
            m.pop(rnd.choice(list(m)))
        yield {"do": "meta", "v": m, "tags": tags}, list(rules.check_meta(m, tags=tuple(tags)))
    keys = [*rules.ALLOWED, "bot.groq_models", "bot.owner_id", "bot.typing.wpm_min", "bot.typing", "bot.typingx", "bot.allow_dm", "discord.enabled", "tiktok.engage.like_sent", "nothing", "", "services", "\u00c9T\u00c9"]
    for k in ("text", "settings:bot.trigger", "name"):
        yield {"do": "never", "text": k}, [False, rules.never_reason(k), rules._field_word(k)]
    for k in keys:
        yield {"do": "never", "text": k}, [k in rules.ALLOWED, rules.never_reason(k), rules._field_word(k)]
        for v in VALUES:
            clean, wrong = rules.check_settings({k: v})
            yield {"do": "settings", "v": {k: v}}, [rules.canonical_json(clean).decode(), wrong, list(map(list, rules.text_values(clean).items()))]
    for n in range(400):
        m = {k: rnd.choice(VALUES) for k in rnd.sample(keys, rnd.randrange(2, 8))} if n else {f"bot.x{i}": 1 for i in range(41)}
        clean, wrong = rules.check_settings(m)
        yield {"do": "settings", "v": m}, [rules.canonical_json(clean).decode(), wrong, list(map(list, rules.text_values(clean).items()))]
    face, base = bytes(range(256)) * 60, [("profile.json", rules.canonical_json(META)), ("persona.txt", LONG.encode())]
    for entries, how, change in (
            (base, None, None), (base, zipfile.ZIP_STORED, None), (base, zipfile.ZIP_BZIP2, None), (base, zipfile.ZIP_LZMA, None), (base[:1], None, None), (base[1:], None, None), ([], None, None), ([*base, ("evil.exe", b"MZ")], None, None),
            ([*base, ("../x.txt", b"x")], None, None), ([*base, ("media/", b"")], None, None), ([*base, ("media/m01.jpg", face), ("media/m02.mp4", face)], None, None), ([*base, ("media/m1.jpg", b"x")], None, None), ([*base, ("Media/m01.jpg", b"x")], None, None),
            ([*base, ("avatar.jpg", b"x" * 200_000)], None, None), ([*base, ("avatar.jpg", b"x" * 200_001)], None, None), ([*base, ("settings.json", b"x" * 64_001)], None, None), ([base[0], ("persona.txt", b"x" * 200_000)], None, None),
            ([*base, *((f"media/m{i:02d}.jpg", b"x") for i in range(24))], None, None), ([*base, *((f"media/m{i:02d}.jpg", b"x") for i in range(27))], None, None)):
        z = zip_of(entries, how, change)
        yield {"do": "unzip", "text": b64(z)}, ok(lambda z=z: {k: b64(v) for k, v in sorted(rules.read_zip(z, media=True).items())})
    for z in (b"", b"hello", b"PK\x05\x06" + bytes(18), zip_of(base)[:-30], zip_of(base) + b"tail", b"head" + zip_of(base)):
        yield {"do": "unzip", "text": b64(z)}, ok(lambda z=z: {k: b64(v) for k, v in sorted(rules.read_zip(z, media=True).items())})
    for data in (b"abc", face * 40):
        yield {"do": "parts", "text": b64(data)}, [[rules.part_name("m01.mp4", i), p] for i, p in enumerate(rules.split_parts(data))]
    for r, core in (({"v": 1, "action": "publish", "slug": "x", "sha256": rules.sha256(face), "bytes": len(face), "author": "--> <script> \u00e9", "media": {"files": [{"name": "m01.mp4", "seconds": 12.5}], "gist": "a"}}, face), ({"v": 1, "action": "remove", "slug": "x"}, b"")):
        yield {"do": "request", "v": r, "text": b64(core), "summary": " **a** \n"}, rules.render_request(r, core, " **a** \n")
    # The other way around: what the Rust app packs, this reads.
    files = dict([*base, ("settings.json", b"{}\n"), ("avatar.jpg", face)])
    yield {"do": "zip", "v": {k: b64(v) for k, v in files.items()}}, lambda got: rules.read_zip(base64.b64decode(got[0])) == files and zipfile.ZipFile(io.BytesIO(base64.b64decode(got[0]))).namelist() == zipfile.ZipFile(io.BytesIO(rules.build_zip(files))).namelist()


def main() -> int:
    data = tempfile.mkdtemp(prefix="rules-")
    (Path(data) / "config").mkdir()
    (Path(data) / "config" / "config.yaml").write_text("bot: {}\n")
    p = subprocess.Popen([sys.argv[1]], env={**os.environ, "LLMSELFBOT_DATA_DIR": data, "LLMSELFBOT_WEB_AT": "http://127.0.0.1:1"}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    n = bad = 0
    for ask, want in questions():
        p.stdin.write(json.dumps(["rules", ask]) + "\n")
        p.stdin.flush()
        line = p.stdout.readline()
        if not line:
            print(f"  it ended at {json.dumps(ask)[:300]}")
            return 1
        got = json.loads(line)["ok"]
        n += 1
        if not (want(got) if callable(want) else json.dumps(got, sort_keys=True) == json.dumps(want, sort_keys=True)):
            bad += 1
            if bad <= int(os.environ.get("MOST", 12)):
                print(f"  FAIL  {json.dumps(ask, ensure_ascii=True)[:400]}\n    rust   {json.dumps(got)[:600]}\n    python {json.dumps(want)[:600]}")
    p.stdin.close()
    p.wait()
    print(f"rules: {n}, not the same: {bad}")
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
