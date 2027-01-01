"""A made-up Reddit for bridge_check.py: its chats, inbox, threads, profiles, the page to post from and the one to sign in on, in
the shape Reddit's have: in shadow roots where it has them."""
import time

import web_there
from web_there import DIGITS, PASSWORD, when  # noqa: F401


class Site(web_there.Site):
    script, title, cookie = "reddit_there.js", "Reddit", ("reddit_session", "reddit.com")

    def begins(self, at):
        #: `hidden`: nobody else sees the account at all, or ("said") only not what it says.
        self.hidden, self.asks_digits = False, False
        self.rooms = {"!lou": self.room("lou_l", "See you then", at - 90000), "!grp": {**self.room("bea_b", "hi all", at - 80000), "name": "Soup club", "people": ["bea_b", "lou_l"]}, "!red": {**self.room("reddit", "Welcome to Reddit", at - 70000), "name": "Reddit"}}
        self.posts, self.comments, self.inbox, self.follows = [], [], [], []

    def room(self, who, first="", at=0):
        return {"name": who, "people": [who], "unread": False, "invite": False, "messages": [self.message(who, first, at)] if first else []}

    def with_(self, who):
        room = next((k for k, r in self.rooms.items() if r["people"] == [who]), None)
        if room is None:
            room = f"!{who[:3]}"
            self.rooms[room] = self.room(who)
        return room

    def state(self, mine):
        hide = self.hidden and not mine
        return {"me": self.me if mine else "", "version": self.version, "rooms": self.rooms, "posts": [p for p in self.posts if not (hide and p["author"] == self.me)], "comments": [c for c in self.comments if not (hide and c["author"] == self.me)],
                "inbox": self.inbox, "follows": self.follows, "captcha": self.captcha, "odd": self.odd}

    def file(self, path, mine, _):
        if path.endswith("/about.json"):
            return {"message": "Not Found", "error": 404} if self.hidden is True and not mine else {"kind": "t2", "data": {"name": self.me}}

    def login(self, b, more):
        self.did.append({"did": "login", "name": b["name"], "right": b["password"] == PASSWORD, **({"digits": b["digits"]} if b.get("digits") else {})})
        if b["password"] != PASSWORD:
            return {"error": "Invalid username or password."}
        if self.asks_digits and not b.get("digits"):
            return {"digits": True}
        if self.asks_digits and self.asks_digits is not True and b["digits"] != self.asks_digits:
            return {"error": "That code is not right."}
        more.append(self.lets())
        return {"in": True}

    def does(self, what, b):
        if what == "send":
            room = b["room"]
            if room.startswith("new:"):
                who = room[4:]
                room = f"!{who[:3]}"
                self.rooms[room] = self.room(who)
            self.rooms[room]["messages"].append(self.message(self.me, b["text"], image="https://i.redd.it/sent.png" if b.get("file") else ""))
            return {"room": room}
        if what == "invite":
            if b["yes"]:
                self.rooms[b["room"]]["invite"] = False
            else:
                del self.rooms[b["room"]]
        if what == "comment":
            self.n += 1
            self.comments.append({"id": f"mine{self.n}", "post": b["post"], "under": b.get("under", ""), "author": self.me, "text": b["text"], "at": when(time.time())})
        if what == "post":
            self.n += 1
            sub = b["to"] or f"u_{self.me}"
            self.posts.append({"id": f"new{self.n}", "sub": sub, "author": self.me, "title": b["title"], "text": b["text"], "at": when(time.time())})
            return {"at": f"/r/{sub}/comments/new{self.n}/made_up/"}
        if what in ("follow", "join"):
            self.follows = [f for f in self.follows if f != b["who"]] if b["who"] in self.follows else [*self.follows, b["who"]]
