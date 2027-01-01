"""A made-up X for bridge_check.py: its messages, requests, mentions, threads, profiles, followers, the page to post from and the steps
of signing in, with the marks X's own have (data-testid)."""
import time

import web_there
from web_there import DIGITS, PASSWORD, when  # noqa: F401

#: The number of a post, and of one a story speaks of.
FIRST = 1900000000000000000


def post(n, by, text, **more):
    return {"id": str(FIRST + n), "author": by, "text": text, "under": "", "to": [], **more}


def link(n, by="i"):
    return f"https://x.com/{by}/status/{FIRST + n}"


class Site(web_there.Site):
    script, title, cookie = "x_there.js", "X", ("auth_token", "x.com")

    def begins(self, at):
        #: `asks_email`: it wants to know who it is first. `locked`: a person has to unlock it.
        self.asks_digits, self.asks_email, self.locked = False, "", False
        self.rooms = {"500-601": self.room(["lou_l"], "See you then", at - 90000), "1700000000000000077": {**self.room(["bea_b", "lou_l"], "hi all", at - 80000), "name": "Soup club"}, "500-603": self.room(["grok"], "Ask me anything", at - 70000)}
        self.posts, self.followers, self.follows, self.likes, self.reposts, self.shut = [], [], [], [], [], []

    def room(self, people, first="", at=0, **more):
        return {"name": people[0], "people": people, "unread": False, "invite": False, "messages": [self.message(people[0], first, at)] if first else [], **more}

    def with_(self, who):
        room = next((k for k, r in self.rooms.items() if r["people"] == [who]), None)
        if room is None:
            self.n += 1
            room = f"500-7{self.n:02}"
            self.rooms[room] = self.room([who])
        return room

    def state(self, mine):
        if not mine:
            return {"me": "", "version": self.version, "captcha": self.captcha, "locked": self.locked}
        return {"me": self.me, "version": self.version, **{k: getattr(self, k) for k in ("rooms", "posts", "followers", "follows", "likes", "reposts", "shut", "captcha", "odd", "locked")}}

    def lets_in(self, path):
        return not path.startswith("/i/")

    def login(self, b, more):
        """A step at a time. What was right before isn't asked again."""
        step = b["step"]
        self.did.append({"did": "login", **b, "right": {"name": b["says"] == self.me, "email": b["says"] == self.asks_email, "password": b["says"] == PASSWORD}.get(step, self.asks_digits in (True, b["says"]))})
        if not self.did[-1]["right"]:
            return {"error": {"password": "Wrong password!", "digits": "Incorrect. Please try again."}.get(step, "Sorry, we could not find your account.")}
        steps = ["name", *(["email"] if self.asks_email else []), "password", *(["digits"] if self.asks_digits else [])]
        if step != steps[-1]:
            return {"next": steps[steps.index(step) + 1]}
        more.append(self.lets())
        self.signed_in = True
        return {"in": True}

    def does(self, what, b):
        one = lambda had: [x for x in had if x != b["id"]] if b["id"] in had else [*had, b["id"]]     # noqa: E731
        if what == "send":
            room = b["room"] if b["room"] in self.rooms else self.with_(b["room"])
            self.rooms[room]["messages"].append(self.message(self.me, b["text"], image="https://pbs.twimg.com/media/sent.png" if b.get("file") else ""))
            return {"room": room}
        if what == "react":
            m = next(m for r in self.rooms.values() for m in r["messages"] if m["id"] == b["id"])
            m["reactions"] = [*m.get("reactions", []), b["emoji"]]
        if what == "request":
            if b["yes"]:
                self.rooms[b["room"]]["invite"] = False
            else:
                del self.rooms[b["room"]]
        if what == "post":
            for text in b["texts"]:
                self.n += 1
                self.posts.insert(0, {**post(900 + self.n, self.me, text), "at": when(time.time())})
        if what == "reply":
            self.n += 1
            self.posts.append({**post(900 + self.n, self.me, b["text"], under=b["id"]), "at": when(time.time())})
        if what == "like":
            self.likes = one(self.likes)
        if what == "repost":
            self.reposts = one(self.reposts)
        if what == "follow":
            self.follows = one(self.follows)
