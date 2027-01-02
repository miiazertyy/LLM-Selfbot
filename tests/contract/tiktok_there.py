"""A made-up TikTok for bridge_check.py: its messages and requests, people's pages with their videos, a video with what is said under
it, For You, what is new, LIVEs with their chat, TikTok Studio's page for a new video, and the switch for who sees that it is there."""
import json
import os
import time

import web_there
from web_there import when  # noqa: F401

CDN = "https://p16-sign-va.tiktokcdn.com/v"


#: How far the account's clock is from UTC, in seconds: its TZ is EST5 (contract.py), which Windows pays no attention to.
ZONE = -5 * 3600 if os.name == "posix" else -time.timezone


def number(n):
    return f"74123456789012{n:05}"


def link(n, by="max.m"):
    return f"https://www.tiktok.com/@{by}/video/{number(n)}"


def post(n, by, text="", **more):
    """`comments`: [(who, what)]. `pinned`: it comes first on their page."""
    return {"id": number(n), "author": by, "text": text, "pinned": False, **more, "comments": [{"by": w, "text": t} for w, t in more.get("comments", [])]}


class Site(web_there.Site):
    script, title, cookie = "tiktok_there.js", "TikTok", ("sessionid", "tiktok.com")

    def begins(self, at):
        self.rooms = {"r1": self.room(["lou.l"], "See you then", at - 90000), "r2": {**self.room(["bea_b", "lou.l"], "hi all", at - 80000), "name": "Bea, Lou"}, "r3": self.room(["tiktok"], "Welcome to TikTok", at - 70000)}
        self.names = {"lou.l": "Lou", "bea_b": "Bea", self.me: "Alicia", "tiktok": "TikTok", "kim.live": "Kim"}
        self.posts, self.followers, self.follows, self.likes, self.saves, self.gone, self.mentions = [], [], [], [], [], [], []
        #: {who: [{kind, by, text}]} of those who are on a LIVE, and whether others see that the account is there.
        self.lives, self.active = {}, True

    def room(self, people, first="", at=0, **more):
        return {"name": "", "people": people, "unread": 0, "invite": False, "messages": [self.message(people[0], first, at)] if first else [], **more}

    def with_(self, who):
        room = next((k for k, r in self.rooms.items() if r["people"] == [who]), None)
        if room is None:
            self.n += 1
            room = f"r1{self.n:02}"
            self.rooms[room] = self.room([who])
        return room

    def state(self, mine):
        if not mine:
            return {"me": "", "version": self.version, "captcha": self.captcha}
        return {"me": self.me, "version": self.version, **{k: getattr(self, k) for k in ("rooms", "names", "posts", "followers", "follows", "likes", "saves", "gone", "mentions", "lives", "active", "captcha", "odd")}, "zone": ZONE}

    def head(self, path):
        """What a page of somebody's says of them, for its own script."""
        who = path[2:]
        if not path.startswith("/@") or "/" in who or who in self.gone or self.odd == "profiles":
            return ""
        user = {"uniqueId": who, "nickname": self.names.get(who, who.title()), "signature": f"I am {who}", "avatarLarger": f"{CDN}/{who}.jpg", "verified": who == "bea_b", "privateAccount": False, "roomId": "7400000000000000001" if who in self.lives else ""}
        stats = {"followerCount": 1200, "followingCount": 12, "heartCount": 3400, "videoCount": sum(p["author"] == who for p in self.posts)}
        return f"""<script id="__UNIVERSAL_DATA_FOR_REHYDRATION__" type="application/json">{json.dumps({"__DEFAULT_SCOPE__": {"webapp.user-detail": {"userInfo": {"user": user, "stats": stats}}}}).replace("<", chr(92) + "u003c")}</script>"""

    def file(self, path, mine, query):
        if path == "/passport/web/account/info/":
            return json.dumps({"data": {"username": self.me, "screen_name": "its login's name", "avatar_url": f"{CDN}/login.jpg"} if mine else {}})
        if path.endswith((".m4a", ".mp4")):
            return b"\0\0\0\x18ftypmp42made up", "audio/mp4" if path.endswith("a") else "video/mp4", [("Access-Control-Allow-Origin", "*")]

    def lets_in(self, path):
        return not path.startswith("/login")

    def does(self, what, b):
        one = lambda had: [x for x in had if x != b["id"]] if b["id"] in had else [*had, b["id"]]     # noqa: E731
        if what == "send":
            self.rooms[b["room"]]["messages"].append(self.message(self.me, b["text"], quote=b.get("quote", ""), **({"image": f"{CDN}/sent.jpg"} if b.get("file") else {})))
        if what == "react":
            m = next(m for r in self.rooms.values() for m in r["messages"] if m["id"] == b["id"])
            had = m.get("reactions", [])
            m["reactions"] = [x for x in had if x != b["emoji"]] if b["emoji"] in had else [*had, b["emoji"]]
        if what == "request":
            if b["yes"]:
                self.rooms[b["room"]]["invite"] = False
            else:
                del self.rooms[b["room"]]
        if what == "writes to":
            return {"room": self.with_(b["id"])}
        if what == "comment":
            next(p for p in self.posts if p["id"] == b["id"])["comments"].append({"by": self.me, "text": b["text"]})
        if what == "like":
            self.likes = one(self.likes)
        if what == "save":
            self.saves = one(self.saves)
        if what == "follow":
            self.follows = one(self.follows)
        if what == "says" and b["host"] in self.lives:
            self.lives[b["host"]].append({"kind": "chat", "by": self.me, "text": b["text"]})
        if what == "post":
            self.n += 1
            self.posts.insert(0, post(900 + self.n, self.me, b["text"]))
        if what == "active":
            self.active = b["on"]
