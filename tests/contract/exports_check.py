"""The exports of each social, and how someone texts, read by the Rust app against the Python one: every message with its time
and its chat, on made-up exports by the hundred, well made and not. Nobody in them is real.

    python tests/contract/exports_check.py <rust/target/debug/examples/exports>
"""
import csv
import io
import json
import os
import random
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT))
_tmp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
TMP = Path(_tmp.name)
os.environ["LLMSELFBOT_DATA_DIR"] = _tmp.name
# A place where the clocks change, and are not UTC's. Windows has only the one it is set to: Python would go by this there, and Rust not.
if hasattr(time, "tzset"):
    os.environ["TZ"] = "EST5EDT,M3.2.0,M11.1.0"
    time.tzset()
(TMP / "config").mkdir()
(TMP / "config" / "config.yaml").write_text("bot:\n  reactions:\n    emojis: ['👍', '😭', '❤️', '🔥']\n", encoding="utf-8")
from app.utils import chatexports, chatpersona  # noqa: E402

EXE = str(Path(sys.argv[1]).resolve())
rnd = random.Random(int(sys.argv[2]) if len(sys.argv) > 2 else 28)
pick = rnd.choice

BITS = ["yo", "wsp", "Hey", "OK", "lol", "loool", "lmaooo", "LMFAO", "haha", "ahahah", "hahahah", "hehe", "hehehe", "heh", "mdrrr", "ptdr", "xD", "xdd", "jaja", "jajaj", "kkkk", "kk", "rsrs", "rs",
        "😭", "💀", "❤️", "❤", "👨‍👩‍👧", "🏳️‍🌈", "🇫🇷", "🇫", "☀", "⭐", "👍🏽", "‍", "️", "é", "Ça", "ß", "日本", "ʼ", "1st", "https://example.com/x?y=1", "www.example.com", "HTTP://X.y", "http://",
        " ", "  ", "\n", "\t", ".", "..", "...", "?", "!", ",", ":", ": ", "\"", "'", "\\", "@", "a_b", "٣", "\u00a0", "\u200b", "x" * 60, "word " * 9]
WHEN = ["2024-03-01 18:02:11.123000+00:00", "2024-03-01T18:03:00+00:00", "2024-03-01 18:00:00 UTC", "2024-03-01T18:00:00.000Z", "2024-03-01", "20240301", "20240301T180000", "2024-03-01T18", "2024-03-01 18:00",
        "2024-03-01 18:00:00.5", "2024-03-01 18:00:00,1234567", "2024-03-01 18:00:00+0530", "2024-03-01 18:00:00-05:00", "2024-03-01 18:00:00 +00:00", "2024-03-01 18:00:00+05:30:15", "2024-3-1", "2024-02-30", "2024-03-01 24:00:00",
        "2024-03-01 18:60:00", "2024-03-01x18:00:00", "1709316000", "1709316000123", "1709316000.5", "170931600", "17093160", " 1709316000 ", "", "yesterday", "2024-03-01 18:00:00.", "2024-03-01 ", 1709316000, 1709316000123, 1709316000.25, 0, None, 5, True]


def text(most=6):
    return "".join(pick(BITS) for _ in range(rnd.randrange(most)))


def when(plain=.7):
    return f"2024-{rnd.randrange(1, 13):02}-{rnd.randrange(1, 29):02} {rnd.randrange(24):02}:{rnd.randrange(60):02}:{rnd.randrange(60):02}" + pick(["", " UTC", "+00:00", ".123000+00:00"]) if rnd.random() < plain else pick(WHEN)


def odd(value):
    """What it is, and now and then something nobody would expect there."""
    return value if rnd.random() < .96 else pick([None, 5, 1.5, True, False, "", [], {}])


def broken(b: bytes) -> bytes:
    k = rnd.random()
    return b if k < .95 else b[:rnd.randrange(len(b) + 1)] if k < .98 else b"\xef\xbb\xbf" + b


def dumped(v) -> bytes:
    return broken(json.dumps(v, ensure_ascii=rnd.random() < .5, indent=pick([None, None, 1])).encode())


def table(head, rows) -> bytes:
    out = io.StringIO()
    w = csv.writer(out, quoting=pick([csv.QUOTE_MINIMAL, csv.QUOTE_ALL]), lineterminator=pick(["\r\n", "\n"]))
    w.writerow(head)
    w.writerows([r[:rnd.randrange(1, len(r) + 1)] if rnd.random() < .03 else r for r in rows])
    return broken(out.getvalue().encode())


def many(f, most=6):
    return [f() for _ in range(rnd.randrange(most))]


NAMES = ["Sam Lee", "sam.tt", "Alex", "Jo", "CafÃ©", "Zoé", "a: b", "99", ""]


def discord():
    files = {"account/user.json": dumped({"id": "1", "username": odd("sammy"), "email": "x"}), "messages/index.json": dumped({"111": "Direct Message with alex#0", "222": None, "444": "é"}), "servers/index.json": b"{}"}
    for c in rnd.sample(["111", "222", "333", "444"], rnd.randrange(1, 5)):
        if rnd.random() < .5:
            files[f"{pick(['messages', 'Messages'])}/{pick(['c', ''])}{c}/messages.json"] = dumped(many(lambda: {pick(["Timestamp", "timestamp"]): when(), pick(["Contents", "contents"]): odd(text()), "Attachments": ""}))
        else:
            files[f"messages/c{c}/messages.csv"] = table(["ID", "Timestamp", "Contents", "Attachments"], many(lambda: ["3", when() or "", text(), ""]))
    return files


def thread(everyone):
    return {"participants": [{"name": n} for n in everyone], pick(["title", "name"]): odd(everyone[-1]), "messages": many(lambda: {"sender_name": odd(pick(everyone)), "timestamp_ms": pick([1709300000000 + rnd.randrange(10**8), when()]),
            "content": pick([text(), text().encode().decode("latin-1"), "Liked a message", "Reacted ❤ to your message", "Reacted \n to your message", "Alex sent an attachment.", "x" * 61 + " sent an attachment.", "You sent an attachment.", " Alex shared a story. ", "This message was unsent."]), "share": {"link": "x"}})}


def instagram():
    files = {f"your_instagram_activity/messages/{pick(['inbox', 'inbox', 'message_requests'])}/{pick('abc')}_{i}/message_{rnd.randrange(1, 3)}.json": dumped(thread(["Sam Lee", *rnd.sample(NAMES[2:7], rnd.randrange(1, 3))])) for i in range(rnd.randrange(1, 4))}
    if rnd.random() < .4:
        files["personal_information/personal_information/personal_information.json"] = dumped({"profile_user": [{"string_map_data": {pick(["Name", "Username"]): {"value": pick(["Sam Lee", "nobody", ""])}}}]})
    return files


def snapchat():
    if rnd.random() < .3:
        return {"json/chat_history.json": dumped({"Sent Saved Chat History": many(lambda: {"To": odd("alex"), "Created": when(), pick(["Text", "Content"]): odd(text())}), "Received Saved Chat History": []})}
    return {"json/chat_history.json": dumped({pick(NAMES[1:8]): many(lambda: {"From": "x", "Media Type": pick(["TEXT", "text", "MEDIA", "", None]), "Created": when(), "Content": odd(text()), "Conversation Title": pick([None, "", "Us é"]), "IsSender": pick([True, True, False]),
            **({"Created(microseconds)": pick([1709316000123456, 0, "1709316000123"])} if rnd.random() < .4 else {})}) for _ in range(3)})}


def tiktok():
    chats = {f"Chat History with {pick(NAMES[2:6])}:": many(lambda: {"Date": when(), "From": pick(["sam.tt", "Sam.TT ", "alex"]), "Content": odd(text())}) for _ in range(3)}
    return {f"user_data{pick(['', '_tiktok'])}.json": dumped({"Following List": {"Following": [{"UserName": "someone_else"}]}, "Profile": {"Profile Information": {"ProfileMap": {pick(["userName", "username", "Username"]): odd("sam.tt")}}},
            "Direct Messages": {pick(["Chat History", "Chat History", "Messages"]): {"ChatHistory": chats} if rnd.random() < .8 else chats}})}


def tiktok_words():
    out = [f"Username: {pick(['sam.tt', 'Sam.TT x'])}", ""]
    for _ in range(rnd.randrange(3)):
        out += [f"{pick(['', ' ', '>>> '])}Chat History with {pick(NAMES[1:7])}{pick([':', '', ' :'])}", ""]
        for _ in range(rnd.randrange(4)):
            out += [f"Date: {when()}", f"From: {pick(['sam.tt', 'SAM.tt', 'alex'])}", f"Content: {text()}", pick(["", "", " "])]
    return {f"user_data{pick(['', '_tiktok'])}.txt": broken(pick(["\n", "\n", "\r\n"]).join(out).encode())}


def x():
    talks = lambda: b"window.YTD.direct_messages.part0 = " + dumped([{"dmConversation": {"conversationId": odd("42-7"), **({"name": "us"} if rnd.random() < .3 else {}), "messages": many(lambda: {pick(["messageCreate", "messageCreate", "joinConversation"]): {
            "senderId": pick(["42", "42", "7"]), "text": pick([text(), text() + " https://t.co/abC1", "https://t.co/x", "https://t.co/", "a https://t.co/x b"]), "createdAt": when()}})} } for _ in range(rnd.randrange(3))])
    return {**({"data/account.js": b"window.YTD.account.part0 = " + dumped([{"account": {"accountId": "42", "username": odd("sam_x")}}])} if rnd.random() < .95 else {}), "data/direct-messages.js": talks(), **({"data/direct-messages-group.js": talks()} if rnd.random() < .5 else {})}


def reddit():
    rows = many(lambda: ["1", "", "", when() or "", "", *(rnd.sample(["sam_r", "alex_r"], 2) if rnd.random() < .9 else ["jo_r", pick(["sam_r", "", "alex_r"])]), pick(["hey", ""]), text()])
    files = {"messages.csv": table(["id", "permalink", "thread_id", "date", "ip", "from", "to", "subject", "body"], rows), "comments.csv": table(["id", "date", "subreddit", "body"], many(lambda: ["1", when() or "", pick(["gaming", ""]), text()]))}
    if rnd.random() < .3:
        files["statistics.csv"] = table(["statistic", "value"], [["Account Name", "sam_r"], ["karma", "5"]])
    if rnd.random() < .3:
        files["chat_history.csv"] = table(["message_id", "created_at", "username", "message", "channel_url"], many(lambda: ["1", when() or "", pick(["sam_r", "jo_r"]), text(), pick(["", "u"])]))
    return {k: v for k, v in files.items() if rnd.random() < .85} or files


def telegram():
    one = lambda: {"name": odd(pick(NAMES)), "type": "personal_chat", "id": 5, "messages": many(lambda: {"id": 1, "type": pick(["message", "message", "service"]), "date": when(), **({"date_unixtime": str(1709316000 + rnd.randrange(10**6))} if rnd.random() < .7 else {}),
            "from": "Sam", "from_id": pick(["user99", "user99", "user5", None]), "text": pick([text(), odd(text()), [text(), {"type": "bold", "text": text()}]]), "text_entities": [{"type": "plain", "text": "x"}]})}
    return one() if rnd.random() < .2 else {"about": "x", "personal_information": {"user_id": pick([99, 99, 99, None]), "first_name": odd("Sam"), "last_name": pick([None, "Lee"])}, "chats": {"about": "y", "list": [one() for _ in range(rnd.randrange(3))]}}


def whatsapp():
    style, words = rnd.randrange(5), []
    for _ in range(rnd.randrange(12)):
        d, m, y, h, mi = rnd.randrange(1, 32), rnd.randrange(1, 13), 2024, rnd.randrange(24), rnd.randrange(60)
        at = [f"{d:02}/{m:02}/{y}, {h:02}:{mi:02} - ", f"[{d:02}/{m:02}/{y}, {h:02}:{mi:02}:05] ", f"{m}/{d}/{y % 100}, {h % 12 or 12}:{mi:02}{pick([' ', chr(0x202f), '', chr(0xa0)])}{pick(['AM', 'PM', 'a. m.', 'p.m.'])} - ", f"{d}.{m}.{y % 100}, {h:02}:{mi:02} - ", f"{d:02}/{m:02}/{y} {h}.{mi:02}: "][style]
        said = pick([text(), text(), "<Media omitted>", "image omitted", "\u200esticker omitted", "<attached: 0001-PHOTO.jpg>", "This message was deleted", "null", f"{text()}\n{text()}", ""])
        words.append(pick(["", "", "\u200e"]) + at + pick([f"{pick(['Sam', 'Alex', ' Jo ', 'Zoé'])}: {said}", f"{pick(['Sam', 'Alex'])}: {said}", "Messages and calls are end-to-end encrypted.", "Sam joined", "Sam:"]))
    return broken(pick(["\n", "\n", "\r\n"]).join(words).encode())


def kept(name: str, raw) -> tuple:
    """On the disk, as somebody would drop it in."""
    path = TMP / f"{len(asked)}"
    if isinstance(raw, dict):
        with zipfile.ZipFile(path, "w", pick([zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED])) as z:
            for n, v in raw.items():
                z.writestr(pick(["", "", "export/"]) + n, v)
    else:
        path.write_bytes(raw)
    return "read", str(path), name, {k: v for k, v in (("instagram", ["Sam Lee"]), ("telegram", ["99"])) if rnd.random() < .5}


began = time.perf_counter()
asked: list = []
for _ in range(500):
    for make in (discord, instagram, snapchat, tiktok, tiktok_words, x, reddit):
        files = make()
        asked.append(kept("export.zip", files))
        # One of the files in it, on its own.
        n = pick(list(files))
        asked.append(kept(pick([n, n.rsplit("/", 1)[-1]]), files[n]))
    asked.append(kept("tg.zip", {"DataExport/result.json": dumped(telegram())}))
    asked.append(kept("result.json", dumped(telegram())))
    for name in ("WhatsApp Chat with Alex.txt", "WhatsApp Chat - Jo é.txt", "_chat.txt", ".txt", "a.b.TXT"):
        asked.append(kept(name, whatsapp()))
    asked.append(kept("WhatsApp Chat - Us.zip", {n: whatsapp() for n in rnd.sample(["_chat.txt", "in/WhatsApp Chat with Al.txt", "b.txt"], rnd.randrange(1, 4))}))
for name, raw in (("a.zip", {"readme.md": b"x"}), ("a.zip", {}), ("a.zip", b"words"), ("a.zip", b"PK\3\4 half"), ("a.txt", b""), ("a.json", b""), ("a.json", b"[]"), ("a.json", b"{}"), ("a.json", b"5"), ("a.js", b"x"), ("messages.csv", b""), ("a.json", b'{"participants": [], "messages": []}'),
                  ("user_data.json", b'{"ChatHistory": {}}'), ("a.json", b'[{"ID": 1, "Contents": "\\ud83d half", "Timestamp": "2024-03-01"}, {"Contents": "\\ud83d\\ude2d both \\\\ud83d"}, {"Contents": "\\ude2d\\ud83dx"}]')):
    asked.append(kept(name, raw))

base = 1_790_000_000
for i in range(1500):
    at, all_ = base, []
    for _ in range(rnd.randrange(60)):
        at += pick([1, 5, 30, 90, 91, 400, 90000, 0, -50])
        all_.append((at + pick([.0, .5]), text(pick([2, 3, 6, 12])), pick(["a", "b", "é"]), rnd.randrange(2)))
    asked.append(("count", all_, pick(["Sam", ""]), ["👍", "😭", "❤️", "🔥"]))

LINES = ["Your name is Sam and you are 19 years old, a guy.", "Your name is Sam.", "Your name is", "Your name is  Sam Lee , 20", "Your name is [NAME] and you are 5", "Your name is Sam  and you are old", "You live in Lyon, France.", "Your job / studies: x",
         "Your hobbies and interests: rap; call +33 6 12 34 56 78 or sam@example.com now", "People around you: a.b+c@d-e.co.uk., x", "Things you care about right now: 2019 - 2021", "Your personality in three words: a, b, c.", "nothing", ""]
RULES = ["- You write short.", "- Call (555) 123-4567.", "-no", "• x", "- between 2019 - 2021 and 12/34/5678 9", "- 😭 only", "- x@y", "- @a.b", "- a@b.c.", "- +1234567890", "- 1234567", "- a1234567890", "- 1234567890a", "- 12 34 56 78 90, é5", "", "words", "- _a@b_c.d-", "- 1.234.567.890-", "- é@ç.fr ok"]
for i in range(3000):
    parts = [("[NAME]", many(lambda: pick(["Sam", "none", "N/A", "Zoé-Lou O'Neil Jr.", "\"Sam\"", "[NAME].", "x" * 50, "", "Nothing", "5é_"]), 3)), ("[IDENTITY]", many(lambda: pick(LINES), 8)), ("[STYLE]", many(lambda: pick(RULES), 30)), ("[EXAMPLES]", many(lambda: pick(["- nah 😭", '"ok bet"', "• - hey", "call 0612345678", "x", ""]), 7))]
    rnd.shuffle(parts)
    asked.append(("say", pick(["", "Sure!\n"]) + pick(["\n", "\r\n", "\n\n"]).join("\n".join([pick([h, h, " " + h + " "]), *lines]) for h, lines in parts if rnd.random() < .95), pick(["Sam", "", "Zoé \\1 Lee"])))


def python(q):
    if q[0] == "read":
        row = lambda all_: [[m["ts"], m["text"], m["chat"]] for m in all_]
        try:
            got = chatexports.read(q[1], q[2], {k: set(v) for k, v in q[3].items()})
        except chatexports.NotAnExport as e:
            return str(e)
        except Exception as e:
            return e
        return [{"platform": r["platform"], "label": r["label"], "owner": r["owner"], "messages": row(r["messages"]), "senders": [[w, row(a)] for w, a in r["senders"].items()] if "senders" in r else None} for r in got]
    if q[0] == "count":
        all_ = chatpersona.clean([{"ts": m[0], "text": m[1], "chat": m[2], "source": f"file-{m[3]}"} for m in q[1]])
        c = chatpersona.measure(all_)
        return [c["messages"], c["median_length"], c["lowercase"], c["ends_with_period"], c["with_emoji"], [list(e) for e in c["emoji_counts"].items()], c["laughs"], c["burst"], [[m["ts"], m["text"], m["chat"]] for m in chatpersona.sample(all_, 25)],
                [list(s) for s in chatpersona.settings_for(c, q[2]).items()]]
    p = chatpersona.parse_final(q[1])
    return [p["name"], p["style"], p["examples"], chatpersona.assemble(p["identity"], p["style"], q[2])]


made = time.perf_counter()
theirs = json.loads(subprocess.run([EXE], input=json.dumps(asked).encode(), capture_output=True, check=True, env=os.environ).stdout)
answered = time.perf_counter()
bad, fell = {}, {}
seen: dict = {}
for q, r in zip(asked, theirs):
    p = python(q)
    what = (q[0], q[2]) if q[0] == "read" else (q[0],)
    seen[q[0]] = seen.get(q[0], 0) + 1
    if isinstance(p, Exception):
        # Something in it that nobody would expect there made Python stop. Rust reads on without it, or says why not.
        fell.setdefault(repr(p)[:90], []).append(q)
        continue
    if json.dumps(p) != json.dumps(r):
        bad.setdefault(what, []).append((q, p, r))
print(f"  making them {made - began:.1f} s, Rust {answered - made:.1f} s, Python {time.perf_counter() - answered:.1f} s")
for name, n in seen.items():
    wrong = sum(len(v) for k, v in bad.items() if k[0] == name)
    print(f"  {'FAIL' if wrong else 'PASS'}  {name}: {n}" + (f", {wrong} not the same" if wrong else ""))
print(f"  Python could not go on with {sum(map(len, fell.values()))} of them" + "".join(f"\n        {len(v)}  {k}" for k, v in sorted(fell.items(), key=lambda f: -len(f[1]))[:12]))
if "--show" in sys.argv:
    for what, all_ in bad.items():
        print("\n==", what, len(all_))
        for q, p, r in sorted(all_, key=lambda b: len(json.dumps(b[1])))[:3]:
            a, b = json.dumps(p, ensure_ascii=False), json.dumps(r, ensure_ascii=False)
            at = next((i for i, (m, n) in enumerate(zip(a, b)) if m != n), min(len(a), len(b)))
            print("   python:", a[max(0, at - 150):at + 150], "\n   rust:  ", b[max(0, at - 150):at + 150])
            if q[0] == "read" and not zipfile.is_zipfile(q[1]):
                print("   file:  ", Path(q[1]).read_bytes()[:500])
sys.exit(1 if bad else 0)
