"""What the contract's group about a persona from someone's own chats drops in: an export of each social, as each one makes
them. Nobody in them is real."""
import json
import random

from sent import archive

rnd = random.Random(5)
SAYS = ["yo", "wsp", "nah fr 😭", "ok bet", "lmaooo", "hahaha no 💀", "Wait what?", "im on my way", "u coming tonight ?", "ptdr", "that's so me 😭😭", "ok.", "no way...", "https://example.com/x", "look https://example.com/x", "call me on 0612345678",
        "i was at school all day and then football until eight so im dead now honestly", "é" * 40, "❤️", "👍 ok", "🇫🇷 allez", "bruh", "k", "Sorry i fell asleep", "what time"]


def lines(n: int, at: int = 1_700_000_000):
    """This many messages, some right after each other."""
    for i in range(n):
        at += rnd.choice((4, 20, 80, 95, 4000, 90_000))
        yield at, f"{rnd.choice(SAYS)}{rnd.choice(('', f' {i}', f' {i}'))}"


def day(at: int, how: str = "%Y-%m-%d %H:%M:%S") -> str:
    import datetime
    return datetime.datetime.fromtimestamp(at, datetime.timezone.utc).strftime(how)


def said(v) -> str:
    return json.dumps(v, ensure_ascii=False)


discord = archive(("Account/user.json", said({"id": "1", "username": "sammy"})), ("Messages/index.json", said({"111": "Direct Message with alex#0", "222": None})), ("Servers/index.json", "{}"),
                  ("Messages/c111/messages.json", said([{"ID": i, "Timestamp": day(at), "Contents": t, "Attachments": ""} for i, (at, t) in enumerate(lines(240))])),
                  ("Messages/c222/messages.csv", "ID,Timestamp,Contents,Attachments\r\n" + "".join(f'{i},{day(at)}+00:00,"{t}, ""ok""",\r\n' for i, (at, t) in enumerate(lines(60)))))
thread = lambda other, n: said({"participants": [{"name": "Sam Lee"}, {"name": other}], "title": other, "messages": [{"sender_name": who, "timestamp_ms": at * 1000 + 5, "content": t.encode().decode("latin-1")} for at, t in lines(n) for who in (["Sam Lee"] if at % 3 else ["Sam Lee", other])]
                               + [{"sender_name": "Sam Lee", "timestamp_ms": 1, "content": "Liked a message"}]})
instagram = archive(("your_instagram_activity/messages/inbox/alex_1/message_1.json", thread("Alex", 30)), ("your_instagram_activity/messages/inbox/jo_2/message_1.json", thread("Jo", 20)), ("media/x.jpg", b"x"))
snapchat = archive(("json/chat_history.json", said({"alex": [{"From": "sam", "Media Type": "TEXT", "Created": day(at) + " UTC", "Content": t, "IsSender": at % 4 > 0, "Conversation Title": None} for at, t in lines(24)]})))
tiktok = {"Profile": {"Profile Information": {"ProfileMap": {"userName": "sam.tt"}}}, "Direct Messages": {"Chat History": {"ChatHistory": {"Chat History with alex:": [{"Date": day(at), "From": "sam.tt" if at % 3 else "alex", "Content": t} for at, t in lines(12)]}}}}
x = archive(("data/account.js", 'window.YTD.account.part0 = [{"account": {"accountId": "42", "username": "sam_x"}}]'),
            ("data/direct-messages.js", "window.YTD.direct_messages.part0 = " + said([{"dmConversation": {"conversationId": "42-7", "messages": [{"messageCreate": {"senderId": "42", "text": t + " https://t.co/abc", "createdAt": day(at, "%Y-%m-%dT%H:%M:%S.000Z")}} for at, t in lines(10)]}}])))
comments = "id,permalink,date,ip,subreddit,gildings,link,parent,body,media\n" + "".join(f'{i},,{day(at)} UTC,,gaming,0,,,"{t}",\n' for i, (at, t) in enumerate(lines(9)))
reddit = archive(("messages.csv", 'id,permalink,thread_id,date,ip,from,to,subject,body\n1,,,2024-03-01 18:00:00 UTC,,sam_r,alex_r,hey,"you coming\ntonight?"\n2,,,2024-03-01 18:05:00 UTC,,alex_r,sam_r,re: hey,yeah\n3,,,2024-03-02 18:00:00 UTC,,jo_r,sam_r,hi,hi\n'), ("comments.csv", comments))
chat = {"name": "Alex", "type": "personal_chat", "id": 5, "messages": [{"type": "message", "date_unixtime": str(at), "from": "Sam", "from_id": "user99" if at % 3 else "user5", "text": ["check ", {"type": "bold", "text": t}]} for at, t in lines(15)]}
telegram = archive(("DataExport_2024/result.json", said({"personal_information": {"user_id": 99, "first_name": "Sam", "last_name": "Lee"}, "chats": {"list": [chat]}})))
android = "31/12/2023, 21:41 - Messages and calls are end-to-end encrypted.\n" + "".join(f"{day(at, '%d/%m/%Y, %H:%M')} - {'Sam' if at % 3 else 'Alex'}: {t}\n" for at, t in lines(20)) + "31/12/2023, 21:43 - Sam: <Media omitted>\n"
iphone = "".join(f"\u200e[{day(at, '%m/%d/%y, %I:%M:%S %p')}] {'Sam' if at % 3 else 'Jo'}: {t}\nand more\n" for at, t in lines(12))
CHATS = {
    "discord": ("package.zip", discord), "instagram": ("instagram.zip", instagram), "snapchat": ("mydata.zip", snapchat), "tiktok": ("user_data_tiktok.json", said(tiktok).encode()), "x": ("twitter archive.ZIP", x), "reddit": ("reddit.zip", reddit),
    "telegram": ("tg.zip", telegram), "one_telegram": ("result.json", said(chat).encode()), "one_instagram": ("message_1.json", thread("Alex", 3).encode()), "android": ("WhatsApp Chat with Alex.txt", android.encode()), "iphone": ("WhatsApp Chat - Jo.txt", iphone.encode()),
    "both": ("chats.zip", archive(("WhatsApp Chat with Alex.txt", android), ("in/_chat.txt", iphone))), "nobody": ("WhatsApp Chat with Bo.txt", b"31/12/2023, 21:41 - Bo: hi\n31/12/2023, 21:42 - Al: yo\n"),
    "comments": ("comments.csv", comments.encode()), "silent": ("chat_history.json", b'{"Sent Saved Chat History": [], "Received Saved Chat History": [{"From": "alex", "Text": "ok"}]}'),
    "notes": ("notes.zip", archive(("readme.md", "hello"))), "torn": ("a.json", b'{"participants": [' ), "script": ("direct-messages.js", b"window.YTD.direct_messages.part0 = []"), "plain": ("diary.txt", b"dear diary\n"), "half": ("half.zip", discord[:-40]),
}
