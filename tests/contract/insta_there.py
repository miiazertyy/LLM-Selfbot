"""A made-up Instagram for bridge_check.py: its messages, requests, profiles, stories, Reels, posts with what is said under them,
followers, its Note, the window for a new post, the phone's page that takes stories, and the steps of signing in."""
import json
import time

import web_there
from web_there import DIGITS, PASSWORD, when  # noqa: F401

CDN = "https://scontent-cdg4-1.cdninstagram.com/v"


def code(n):
    return f"DMsoup{n:04}"


def link(n, kind="p"):
    return f"https://www.instagram.com/{kind}/{code(n)}/"


def post(n, by, text="", **more):
    """`reel`: it is one. `comments`: [(who, what)]. `pinned`: it comes first on their page."""
    return {"id": code(n), "author": by, "text": text, "reel": False, "pinned": False, **more, "comments": [{"id": f"c{n}{i}", "by": w, "text": t} for i, (w, t) in enumerate(more.get("comments", []))]}


class Site(web_there.Site):
    script, title, cookie = "insta_there.js", "Instagram", ("sessionid", "instagram.com")

    def begins(self, at):
        #: `asks_digits`: True for an app's, or the ones that were sent by email. `shut`: it is suspended.
        self.asks_digits, self.shut, self.gone = False, False, []
        self.rooms = {"100770001": self.room(["lou.l"], "See you then", at - 90000), "100770002": {**self.room(["bea_b", "lou.l"], "hi all", at - 80000), "name": "bea_b, lou.l"}, "100770003": self.room(["meta ai"], "Ask me anything", at - 70000)}
        self.names = {"lou.l": "Lou", "bea_b": "Bea"}
        self.posts, self.followers, self.follows, self.likes, self.saves, self.asks, self.calling = [], [], [], [], [], [], []
        #: {who: [{id, video, words}]}, those it has seen, and how others see it.
        self.stories, self.note, self.active, self.private = {}, "", True, []

    def room(self, people, first="", at=0, **more):
        return {"name": people[0], "people": people, "unread": False, "invite": False, "messages": [self.message(people[0], first, at)] if first else [], **more}

    def with_(self, who):
        room = next((k for k, r in self.rooms.items() if r["people"] == [who]), None)
        if room is None:
            self.n += 1
            room = f"1007701{self.n:02}"
            self.rooms[room] = self.room([who])
        return room

    def state(self, mine):
        if not mine:
            return {"me": "", "version": self.version, "captcha": self.captcha, "shut": self.shut}
        return {"me": self.me, "version": self.version, **{k: getattr(self, k) for k in ("rooms", "names", "posts", "followers", "follows", "likes", "saves", "asks", "calling", "stories", "note", "active", "captcha", "odd", "shut", "gone")}}

    def file(self, path, mine, query):
        if path == "/api/v1/users/web_profile_info/":
            who = query["username"][0]
            if who in self.gone or self.odd == "profiles":
                return "{}"
            return json.dumps({"data": {"user": {"username": who, "full_name": self.names.get(who, who.title()), "biography": f"I am {who}", "profile_pic_url_hd": f"{CDN}/{who}.jpg", "is_verified": who == "bea_b", "is_private": who in self.private,
                                                 "edge_followed_by": {"count": 1200}, "edge_follow": {"count": 12}, "edge_owner_to_timeline_media": {"count": sum(p["author"] == who for p in self.posts)}, "has_story": bool(self.stories.get(who)), "id": "7"}}})
        if path.endswith((".m4a", ".mp4")):
            return b"\0\0\0\x18ftypmp42made up", "audio/mp4" if path.endswith("a") else "video/mp4", [("Access-Control-Allow-Origin", "*")]

    def lets_in(self, path):
        return not path.startswith(("/accounts/login", "/challenge"))

    def lets(self):
        return "Set-Cookie", f"{self.cookie[0]}=made-up-session; Path=/; Domain={self.cookie[1]}; Secure; Max-Age=86400"

    def login(self, b, more):
        step = b["step"]
        right = b["says"] == [self.me, PASSWORD] if step == "password" else self.asks_digits in (True, b["says"])
        self.did.append({"did": "login", **b, "right": right})
        if not right:
            return {"error": "Sorry, your password was incorrect. Please double-check your password." if step == "password" else "Please check the security code and try again."}
        if step == "password" and self.asks_digits:
            return {"next": "app" if self.asks_digits is True else "email"}
        more.append(self.lets())
        self.signed_in = True
        return {"in": True}

    def does(self, what, b):
        one = lambda had: [x for x in had if x != b["id"]] if b["id"] in had else [*had, b["id"]]     # noqa: E731
        of = lambda: next((r["messages"], m) for r in self.rooms.values() for m in r["messages"] if m["id"] == b["id"])    # noqa: E731
        if what == "send":
            room = b["room"] if b["room"] in self.rooms else self.with_(b["room"])
            name = b.get("file") or ""
            kind = {"voice": "voice"} if name.endswith((".wav", ".m4a", ".ogg")) else {"image": f"{CDN}/sent.jpg"} if name else {}
            self.rooms[room]["messages"].append(self.message(self.me, b["text"], quote=b.get("quote", ""), **({"voice": f"{CDN}/sent.m4a"} if "voice" in kind else kind)))
            return {"room": room}
        if what == "react":
            m, had = of()[1], b["emoji"]
            m["reactions"] = [x for x in m.get("reactions", []) if x != had] if had in m.get("reactions", []) else [*m.get("reactions", []), had]
        if what == "unsend":
            (of()[0]).remove(of()[1])
        if what == "request":
            if b["yes"]:
                self.rooms[b["room"]]["invite"] = False
            else:
                del self.rooms[b["room"]]
        if what == "post":
            self.n += 1
            self.posts.insert(0, {**post(900 + self.n, self.me, b["text"], reel=b["file"].endswith(".mp4"))})
        if what == "comment":
            p = next(p for p in self.posts if p["id"] == b["id"])
            p["comments"].append({"id": f"c9{len(p['comments'])}", "by": self.me, "text": b["text"]})
        if what == "like":
            self.likes = one(self.likes)
        if what == "save":
            self.saves = one(self.saves)
        if what == "follow":
            self.follows = one(self.follows)
        if what == "let in":
            self.asks = [x for x in self.asks if x != b["id"]]
            self.followers.append(b["id"])
        if what == "note":
            self.note = b["text"]
        if what == "active":
            self.active = b["on"]
