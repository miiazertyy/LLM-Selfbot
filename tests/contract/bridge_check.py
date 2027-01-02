"""One account that runs in the Rust app (rust/src/bridge) against the Python one (app/platforms/snapchat_bridge.py): the same
things come in from the same pretended runner, and the same is asked of both.

    python tests/contract/bridge_check.py <rust/target/debug/examples/bridge> [story ...] [--show]

Telegram has no runner: both talk to the same made-up Telegram (telegram_there.py) instead.

What is left for the runner, what it is told, the answers to commands, what the pages hear, what is kept in the database, what
the models are asked and what is in the log have to be the same.
"""
import base64
import contextlib
import difflib
import hashlib
import io
import itertools
import json
import os
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import quote

import yaml

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
from contract import environment  # noqa: E402
from internet import Internet, alike  # noqa: E402
import clips  # noqa: E402
import insta_there  # noqa: E402
import tiktok_there  # noqa: E402
import mac_there  # noqa: E402
import mail_there  # noqa: E402
import reddit_there  # noqa: E402
import x_there  # noqa: E402
import whatsapp_there  # noqa: E402
from telegram_there import LOU as LOU_T, ME, NEWS, SAM as SAM_T, SMALL, STRANGER, US as US_T, Telegram, Way  # noqa: E402
from telethon.tl import types as t  # noqa: E402

show = "--show" in sys.argv
EXE, *only = [a for a in sys.argv[1:] if a != "--show"]
NOW = 1_800_000_000
SLOW = os.name == "nt"      # there, and on GitHub's Windows most of all, a moment can take a second


def picture(colour=(9, 99, 200)):
    from PIL import Image
    out = io.BytesIO()
    Image.new("RGB", (4, 4), colour).save(out, "PNG")
    return out.getvalue()


# ── The stories ───────────────────────────────────────────────────────────────
# A story: settings, more in .env, and what happens, one after the other. "come": something came in. "ask": a command, and its answer.
# "begin" and "end": the same, with something else in between. "tell": the runner says something. "wait": until there is so much.

M = {"provider": "mistral", "model": "talk-parrot"}
KEYS = {"MISTRAL_API_KEY": "mistral-one", "GROQ_API_KEY_1": "groq-one", "WHATSAPP_NUMBER_1": "33612345678", "WHATSAPP_SPAWN_NODE": "false", "SNAP_USERNAME": "zoe.r", "SNAP_PASSWORD": "made up", "SNAP_SPAWN_NODE": "false", "IMESSAGE_SERVER_1": "https://mac.example", "IMESSAGE_SPAWN_NODE": "false",
        "X_USERNAME_1": "zoe_x", "X_SPAWN_NODE": "false", "REDDIT_USERNAME_1": "zoe_r", "REDDIT_SPAWN_NODE": "false", "TIKTOK_USERNAME_1": "zoe.tt", "TIKTOK_SPAWN_NODE": "false"}
BASE = {"bot": {"mood": {"enabled": False}, "typo_chance": 0, "reactions": {"enabled": False}, "trigger": "zoé", "groq_models": ["talk-a"], "models": {"replies": [M], "small": [{**M, "model": "talk-small-jobs"}]}},
        "whatsapp": {"enabled": True}, "notifications": {"telegram_error_notifications": True}}
SAM, LOU, US = "wa_33600000001", "wa_33600000002", "wag_1203630000@g.us"


def come(n, text, who=SAM, name="Sam", chat=None, at=-5, **more):
    return ["come", {"id": f"{chat or who}:{n}", "user_id": who, "user_name": name, "channel_id": chat or who, "content": text, "ts": NOW + at, "group": False, "photo": False, **more}]


def said(mid, text, mine=False, at=-60, **more):
    return {"mid": mid, "mine": mine, "ts": NOW + at, "text": text, **more}


def ask(cmd, **with_):
    return ["ask", cmd, with_]


def tell(kind, **more):
    return ["tell", {"kind": kind, **more}]


TALK = [said("a1", "yo", at=-400), said("a2", "hey there", True, at=-390), said("a3", "you ok?", at=-380), said("a4", "say:all good", at=-370)]
B64 = base64.b64encode(picture()).decode()


def WA(i, chat="wa_447700900123"):
    """What the panel knows one of the canned WhatsApp messages by."""
    return "w" + hashlib.sha1(f"{chat}|{i}".encode()).hexdigest()[:24]


STORIES = {
    "hello": ({}, {}, [come(1, "say:hi there é"), come(2, "say:and you?"), ask("get_status"), ask("get_leaderboard"), ask("reply_check")]),
    "some": ({}, {}, [come(1, "say:one"), come(2, "say:two", LOU, "Lou"), come(3, "say:three", chat=US, group=True), come(4, "", LOU, "Lou"), come(5, "say:late", at=-900), come(6, "hi", "0", "WhatsApp"),
                      ["come?", come(1, "say:again")[1]], ask("mood_get"), come("call", "[they tried to call, and you could not pick up]"), ["come", {"id": "odd"}], ["come", {"id": "5", "user_id": 7, "content": " say:a number "}], ask("reply_check"),
                      ask("get_leaderboard", filter="1h"), ask("get_leaderboard", filter="nonsense"), ask("get_leaderboard", filter=" 2D ")]),
    "media": ({"bot": {"groq_whisper_model": "ears", "groq_image_model": "talk-eyes"}}, {}, [come(1, "look say:nice", image_url="file://{here}/one.png"), come(2, "", image_url="file://{here}/one.png"), come(3, "", audio_url="file://{here}/voice.ogg"),
                      come(4, "say:hm", audio_url="file://{here}/gone.ogg"), come(5, "", image_url="file://{here}/gone.png")]),
    "paused": ({}, {}, [ask("pause"), come(1, "say:later"), come(2, "x", LOU, "Lou"), ask("get_status"), ask("reply_check"), ask("reply_user", user_id=SAM), ask("pause"), ask("reply_all"), ask("reply_user", user_id="wa_nobody"),
                        ask("pauseuser", user_id=SAM), come(3, "say:quiet"), ask("reply_check"), ask("unpauseuser", user_id=SAM), come(4, "say:back")]),
    "ignored": ({}, {}, [come(1, "say:hi"), ask("ignore_toggle", user_id=SAM), come(2, "say:no"), ask("get_status"), ask("reply_check"), ask("ignore_toggle", user_id=SAM), come(3, "say:yes"), ask("ignore_add", user_id=LOU),
                         ask("ignore_add", user_id=LOU), come(4, "say:no", LOU, "Lou"), ask("ignore_remove", user_id=LOU), ask("reply_all")]),
    "dropped": ({}, {}, [come(1, "say:hi"), ["quiet", "responses"], ask("cancel_reply", user_id=SAM), ask("cancel_reply", user_id=SAM), ask("cancel_reply", user_id=LOU), come(2, "say:again"), ask("ignore_add", user_id=SAM)]),
    "stopped": ({}, {"slow": 0.8}, [["come?", come(1, "say:hi")[1]], ["until", "cooldown"], ask("reply_check"), ask("cancel_reply", user_id=SAM), ["done", f"{SAM}:1"],
                                 ["come?", come(2, "say:hi")[1]], ["until", "cooldown"], ask("send_message", user_id=SAM, text="me"), ["done", f"{SAM}:2"],
                                 ["come?", come(3, "say:hi")[1]], ["until", "cooldown"], ask("ignore_add", user_id=SAM), ["done", f"{SAM}:3"]]),
    "panel": ({}, {}, [come(1, "say:hi"), ask("chat_history", user_id=SAM, limit=3), ask("chat_history", user_id=LOU), ask("send_message", user_id=SAM, text="  from me  "), ask("reply_check"),
                       ask("send_message", user_id=SAM, text=""), ask("send_message", user_id=SAM, files=[{"name": "a.txt", "data": B64}]), ask("send_message", user_id=SAM, files=[{"name": "../b.PNG", "data": "?"}]),
                       ask("send_message", user_id=SAM, files=[{"name": "c.png", "data": ""}]), ask("send_message", user_id=SAM, text="with", files=[{"name": "d.png", "data": B64}, {"name": "e.jpg", "data": B64}], reply_to="a3"),
                       ask("send_message", user_id=LOU, text="no"), ask("react", user_id=SAM, mid="a3", emoji="👍"), ask("react", user_id=SAM, mid="a3", emoji=""), ask("react", user_id=LOU, mid="a3", emoji="🦀"), ask("react", user_id=SAM, mid="zz", emoji="🦀", remove=True)]),
    "friends": ({}, {}, [ask("friends_pending"), ask("friend_accept", user_id="Kim"), ask("friends_pending"), ask("friend_decline", user_id="Ash"), ask("friend_accept"), ask("friend_add", username=" @kim.b ", text="yo"), ask("friend_add", username="@"),
                         ask("friend_add", username="no")]),
    "whatsapp": ({}, {}, [ask("wa_state"), ask("wa_groups"), ask("wa_group", chat=US), ask("wa_group", user_id=US), ask("wa_group", chat=US, leave=True), ask("wa_status", user_id=SAM), ask("wa_post_status", text="hello " * 200), ask("wa_post_status", text="x", dry_run=True), ask("wa_presence", online=1),
                          ask("wa_fetch", url="https://x.example/a", key="k")]),
    "others": ({}, {}, [*(ask(c, user_id=SAM) for c in ("toggle_dm", "voice_join", "set_pfp", "add_friend", "mc_state", "mc_tell", "relay", "tiktok_action", "insta_fetch", "guilds", "reload", "instructions_update", "memory_changed", "config_update",
                                                       "nonsense", "x_post", "reddit_subs", "", "image_dance"))]),
    "tone": ({}, {}, [ask("persona_get", user_id=SAM), ask("persona_set", user_id=SAM, persona="be very posh"), ask("persona_get", user_id=SAM), come(1, "say:good evening"), ask("persona_clear", user_id=SAM), ask("persona_get", user_id=SAM), ask("mood_get"),
                      ask("mood_set", mood="tired"), ask("mood_get"), come(2, "say:yo"), ask("wipe"), come(3, "say:new"), ask("get_status")]),
    "mood": ({"bot": {"mood": {"enabled": True, "shift_interval_min": 7200, "shift_interval_max": 7200, "moods": {"chill": "Be relaxed.", "tired": "Low energy.", "flirty": "Be nice."}}}}, {}, [come(1, "say:hi"), ask("mood_get"), ask("get_status")]),
    "reacts": ({"bot": {"reactions": {"enabled": True, "chance": 1, "react_only_max_ratio": 1, "emojis": ["😂", "👍"]}}}, {"luck": [0.0]}, [come(1, "say:lol"), come(2, "say:nice", react_to="m2"), come(3, "say:ok", LOU, "Lou")]),
    "skips": ({"bot": {"ignore_chance": 1}}, {}, [come(1, "say:hi"), come(2, "say:hi", chat=US, group=True), ask("reply_check"), ask("reply_user", user_id=SAM)]),
    "typos": ({"bot": {"typo_chance": 1}}, {"luck": [0.3]}, [["come", {**come(1, "say:the weather is nice today")[1]}]]),
    "breaks": ({"bot": {"models": {"replies": [{**M, "model": "missing"}]}, "groq_models": ["missing"]}}, {}, [come(1, "say:hi"), ask("reply_check"), ask("reply_user", user_id=SAM), ask("summarize_user", user_id=SAM), ask("analyse_user", user_id=SAM)]),
    "refuses": ({}, {}, [come(1, "say:I'm sorry, but I can't help with that."), come(2, "say:I cannot assist with that request."), come(3, "say:")]),
    "wont-load": ({"bot": {"models": {"replies": [{"provider": "local", "model": "wont-load"}]}, "local": {"base_url": "https://mine.example/v1", "enabled": True}}}, {}, [come(1, "say:hi"), ask("reply_check")]),
    "heard": ({}, {}, [tell("transcript", chat=SAM, name="Sam", messages=TALK), tell("transcript", chat=SAM, name="Sam", messages=[*TALK, said("a5", "new", at=-2), said("a6", "", at=-1, media=[{"kind": "photo", "url": "x"}])]), tell("typing", chat=SAM), tell("typing"),
                       tell("edited", key="a3", text="you okay?"), tell("edited", key="zz", text="?"), tell("unsent", key="a1"), tell("unsent", key="a1"), tell("unsent", key="zz"), tell("call", chat=SAM, state="ringing"), tell("call", chat=SAM, state="in_call"),
                       tell("call", chat=SAM, state="ended"), tell("call", chat=LOU, state="ringing"), tell("posts", chat=SAM, newest="p1", fresh=True), tell("posts", chat=SAM, newest="p1", fresh=False), tell("posts", chat=SAM, fresh=True), tell("reaction", chat=SAM), tell("left"),
                       tell("attention", what="captcha"), tell("attention", what="code"), tell("attention", what="verify"), tell("attention", what="?"), ["raw", "not json"], ask("chat_history", user_id=SAM), come(9, "say:after all that"), ask("summarize_user", user_id=SAM)]),
    "sums": ({}, {}, [ask("summarize_user", user_id=SAM), ask("analyse_user", user_id=SAM), tell("transcript", chat=SAM, name="Sam", messages=TALK), ask("summarize_user", user_id=SAM, count=2, length="short", language="fr"), ask("summarize_user", user_id=SAM, count=500, include_mine=False),
                      ask("analyse_user", user_id=SAM), come(1, "say:hi"), come(2, "say:hm"), ask("analyse_user", user_id=SAM), ask("summarize_user", user_id=SAM)]),
    "seeds": ({}, {}, [tell("transcript", chat=SAM, name="Sam", messages=TALK[:2]), ask("mood_get"), come(1, "say:we go on")]),
    "pictures": ({"bot": {"groq_image_model": "talk-eyes"}}, {}, [ask("image_analyse", name="IMG_7.png", b64=B64, ext=".png"), ask("image_analyse", name="gone.png"), ask("image_setdesc", name="1", description=" me at the beach "), ask("image_setdesc", name="99", description="x"),
                           ask("image_setdesc", name="1", description=" "), ask("image_delete", name="99"), ask("image_delete", name="1"), ask("image_delete_multi", names=["1", "44"]), ask("image_delete_all"), ask("image_delete_all")]),
    "touches": ({"bot": {"models": {"small": [{"provider": "mistral", "model": "talk-a"}]}, "pictures": {"enabled": True, "touches": {"accounts": ["whatsapp_1"], "chance": 1, "kinds": ["caption", "time", "emoji"]}}}}, {"luck": [0.0]}, [ask("image_setdesc", name="1", description="me at the beach"), come(1, "send me a pic of you say:here"), come(2, "say:hm")]),
    "touches-not-here": ({"bot": {"models": {"small": [{"provider": "mistral", "model": "talk-a"}]}, "pictures": {"enabled": True, "touches": {"accounts": ["whatsapp_2", "snapchat_1"], "chance": 1}}}}, {"luck": [0.0]}, [come(1, "send me a pic of you say:here")]),
    "touches-none": ({"bot": {"models": {"small": [{"provider": "mistral", "model": "talk-a"}]}, "pictures": {"enabled": True, "touches": {"accounts": ["whatsapp_1"], "chance": 1, "kinds": ["look"]}}}}, {"luck": [0.0]}, [come(1, "send me a pic of you say:here")]),
    "sends-one": ({"bot": {"pictures": {"enabled": True}}}, {"luck": [0.0]}, [ask("image_setdesc", name="1", description="me at the beach"), come(1, "send me a pic of you say:here"), come(2, "say:hm")]),
    "nudges": ({"bot": {"nudge": {"enabled": True, "threshold_days": 0.0001, "send_during_hours": [0, 24], "check_interval_hours": 1}}}, {"slow": 0.001}, [come(1, "say:hi"), ["wait", "outgoing", 1], ask("reply_check")]),
    "night": ({"whatsapp": {"quiet_hours": "0-23"}}, {}, [ask("get_status"), come(1, "say:in the morning")]),
    "by-itself": ({}, {"told": False}, [ask("mood_get"), ask("persona_get", user_id=SAM)]),
    "restarts": ({}, {}, [come(1, "say:hi"), ["ask", "restart", {}], ["gone"]]),
    "shuts": ({}, {}, [["ask", "shutdown", {}], ["gone"]]),
}


# ── And Snapchat's ────────────────────────────────────────────────────────────
KIM, ASH, AI = "0aa1-kim", "0bb2-ash", "0cc3-ai"


def snap(n, text, who=KIM, name="Kim", **more):
    return come(n, text, who, name, **more)


def on_snapchat(steps, how=None, **settings):
    return settings, {"on": "snapchat", **(how or {})}, steps


#: Starts its runner, which only says what it was started with.
STARTS = {"env": {"SNAP_SPAWN_NODE": "true", "NODE_OPTIONS": f"--import={(HERE / 'shows_env.mjs').as_uri()}", "SHOWS_ENV": "{here}/shown.json"}, "shows": True}
BROWSER = {"PUPPETEER_EXECUTABLE_PATH": "{here}/one.png"}
FRAMES = ["file://{here}/one.png", "file://{here}/two.png"]
EYES = {"groq_image_model": "talk-eyes"}
SNAPCHAT = {
    "snap-hello": on_snapchat([snap(1, "say:hi there é"), snap(2, "", image_url="file://{here}/one.png"), snap(3, "hello", AI, "My AI"), snap(4, "hi", AI, "Team Snapchat"), snap(5, "say:hey", ASH, "Ash"), ask("get_status"), ask("reply_check"), ask("get_leaderboard"),
                              ask("chat_history", user_id=KIM), ask("send_message", user_id=KIM, text="from me"), ask("send_message", user_id=KIM, text="with", files=[{"name": "d.png", "data": B64}]), ask("react", user_id=KIM, mid="a3", emoji="🤯"), ask("react", user_id=KIM, mid="a3", emoji="🦀"),
                              ask("react", user_id=KIM, mid="a3", emoji=""), tell("transcript", chat=KIM, name="Kim", messages=TALK), tell("typing", chat=KIM), tell("attention", what="verify"), tell("attention", what="captcha"), ask("friends_pending"), ask("friend_accept", user_id="Kim"),
                              ask("friend_decline", user_id="Ash"), ask("friend_add", username="@kim.b"), ask("friends_pending"), ask("guilds"), ask("wa_state"), ask("relay"), ask("summarize_user", user_id=KIM)], bot=EYES),
    "snap-calls": on_snapchat([snap(1, "say:hi"), snap("c1", "", call=True), tell("call", chat=KIM, state="ringing"), tell("call", chat=KIM, state="in_call"), tell("call", chat=KIM, state=""), ask("pauseuser", user_id=KIM), snap("c2", "", call=True), ask("unpauseuser", user_id=KIM),
                              ask("ignore_add", user_id=ASH), snap("c3", "", ASH, "Ash", call=True), ask("pause"), snap("c4", "", call=True), ask("pause"), snap("c5", "", "0dd4-lee", "Lee", call=True), ask("reply_check")]),
    "snap-no-words": on_snapchat([snap("c1", "", call=True), ask("reply_check")], bot={"models": {"replies": [{**M, "model": "missing"}]}, "groq_models": ["missing"]}),
    "snap-videos": on_snapchat([snap(1, "say:wow", frames=FRAMES), snap(2, "say:again", frames=FRAMES), snap(3, "", frames=FRAMES[:1], image_url="file://{here}/one.png"), snap(4, "say:gone", frames=["file://{here}/gone.png"]), snap(5, "say:still", frames=["file://{here}/gone.png"], image_url="file://{here}/one.png"),
                               snap(6, "say:odd", frames=["https://x.example/a.png", 5]), snap(7, "say:no picture", frames=["file://{here}/voice.ogg"]), snap(8, "say:both", video_url="file://{here}/gone.mp4", frames=FRAMES[::-1])], bot=EYES),
    "snap-unwatched": on_snapchat([snap(1, "say:wow", frames=FRAMES), snap(2, "say:hm", frames=FRAMES, image_url="file://{here}/one.png")], bot={**EYES, "videos": {"enabled": False}}),
    "snap-starts": on_snapchat([["shown"]], {**STARTS, "env": {**STARTS["env"], **BROWSER, "SNAP_PROXY_1": " http://one.example:1 ", "SNAP_MAX_RECIPIENTS": "7"}},
                               snapchat={"poll_interval_ms": 9000, "reload_interval_ms": 600000, "max_recipients": 3, "headless": True, "auto_add_friends": False, "quiet_hours": "1-7", "max_sends_per_hour": 30, "pictures": {"as_chat_picture": True}, "timezone": "Asia/Tokyo"},
                               bot={"locale": "fr-FR", "timezone": "Europe/Paris", "friend_requests": {"accept_delay_min": 60, "accept_delay_max": 900.0}}),
    "snap-careful": on_snapchat([["shown"]], {**STARTS, "env": {**STARTS["env"], **BROWSER}, "luck": [0.2]},
                                snapchat={"poll_interval_ms": 9000, "auto_add_friends": True, "min_send_gap_ms": 1500, "max_send_gap_ms": 4000, "max_sends_per_hour": 30, "verify_wait_ms": 1000}, bot={"conservative": {"enabled": True}}),
    # Links to videos and posts, which are watched before they are answered.
    "tt-links": on_snapchat([snap(1, f"say:cat {clips.A_CAT}?a=1"), snap(2, f"say:again {clips.A_CAT_SHORT}"), snap(3, f"say:trip {clips.A_TRIP}, and {clips.A_TRIP}"), snap(4, f"say:lost {clips.A_LOST} !"), snap(5, f"say:none https://{clips.TIKTOK}/@zoe.b"), snap(6, f"say:gone https://{clips.SHORT}/ZMno/"), snap(7, f"say:still lost {clips.A_LOST}")], {"clips": True}, bot=EYES),
    "ig-links": on_snapchat([snap(1, f"say:post {clips.POST}"), snap(2, f"say:reel {clips.REEL}?igsh=1"), snap(3, f"say:looks {clips.LOOKS}"), snap(4, f"say:hidden {clips.HIDDEN}"), snap(5, f"say:story {clips.STORY}"), snap(6, f"say:again {clips.POST} {clips.STORY}")], {"clips": True}, bot=EYES),
    "spot-links": on_snapchat([snap(1, f"say:cat {clips.SPOT}?a=1"), snap(2, f"say:silent {clips.SILENT}."), snap(3, f"say:both {clips.SPOT} {clips.POST} https://soup.web.example/"), snap(4, "say:gone https://t.snapchat.com/none")], {"clips": True}, bot=EYES),
    "links-unwatched": on_snapchat([snap(1, f"say:cat {clips.A_LOST}"), snap(2, f"say:post {clips.POST}"), snap(3, f"say:spot {clips.SPOT}"), snap(4, f"say:drawn {clips.A_LOST}", image_url="file://{here}/one.png")], {"clips": True}, bot={**EYES, "videos": {"enabled": False}}, tiktok={"watch": {"enabled": False}}, instagram={"watch": {"enabled": False}}),
}
if os.name != "nt":     # a computer that has Node and no browser: on Windows it is looked for in more places
    SNAPCHAT["snap-no-browser"] = on_snapchat([ask("get_status")], {**STARTS, "path": ["node"]})
STORIES.update(SNAPCHAT)


# ── And X's and Reddit's ──────────────────────────────────────────────────────
BEA, IDA, ROOM = "x_bea_b", "x_ida", "xg_123-456"
MAX, EVE = "rd_max_m", "rd_eve"
ZOE, KIM_T, ZOE_G, KIM_G = "tt_zoe-b", "tt_kim", "ig_zoe-b", "ig_kim"
X_AT, R_AT = "https://x.com/bea_b/status/", "https://www.reddit.com/r/cooking/comments/"
KNOWN = {
    "x": {BEA: {"name": "Bea B", "username": "bea_b", "followers": 40200, "verified": True, "bio": "soup,  mostly", "newest": f"{X_AT}11", "posts_at": NOW - 90}, IDA: {"name": "@ida", "private": True, "newest": f"{X_AT}99"}},
    "tiktok": {ZOE: {"name": "Zoé B", "followers": 40200, "verified": True, "bio": "soup,  mostly", "newest": clips.TRIP, "posts_at": NOW - 90, "posts": [{"caption": "my  cat", "views": "458K", "pinned": True}, {"caption": ""}, {"caption": "a " * 80, "views": 0}, {"caption": "a fourth"}]}, KIM_T: {"name": "@kim"}},
    "instagram": {ZOE_G: {"name": "Zoé B", "followers": 1_200_000, "private": True, "bio": "soup", "newest": clips.POST, "posts_at": NOW - 90, "posts": [{"caption": "us two", "kind": "reel"}, {"caption": ""}], "story_seen": clips.STORY}, KIM_G: {"name": "Kim"}},
    "reddit": {MAX: {"name": "u/max_m", "karma": 1_200_000, "years": 4, "moderates": True, "bio": "cooks", "newest": f"{R_AT}1ab/soup/", "posts_at": NOW - 90}, EVE: {"karma": 12}},
}


def on_a_feed(on, steps, how=None, **settings):
    """An account where there are posts. What its runner knows of people, and what its profile says."""
    files = {f"cache/{on}_people/contacts_1.json": json.dumps(KNOWN[on]), f"config/identity_{on}_1.json": json.dumps({"username": "zoe", "followers": 12, "following": 7.0, "posts": True, "videos": "3", "likes": 0})}
    return {**settings, "bot": {**EYES, **settings.get("bot", {})}}, {"on": on, "files": files, **(how or {})}, steps


def dm(n, text, who=BEA, name="Bea", **more):
    return come(n, text, who, name, **more)


def under(n, text, who=BEA, name="@bea_b", kind="comment", **more):
    """Somebody says something under a post, or there is something to be said under one."""
    return ["come", {"id": f"{kind}:{n}", "kind": kind, "user_id": who, "user_name": name, "channel_id": f"{kind}_{n}", "content": text, "ts": NOW - 5, **more}]


FEED = {
    "x-hello": on_a_feed("x", [dm(1, "say:hi"), tell("posts", chat=BEA, newest=f"{X_AT}11", fresh=True), ["read", 1], dm(2, "say:again"), dm(3, "say:and again"), dm(4, "say:hey", IDA, "Ida"), dm(5, "zoé say:all", ROOM, "Us", group=True), dm(6, "hi", "x_grok", "Grok"), dm(7, "say:new here", "x_new_1", "New"),
                               ask("get_status"), ask("reply_check"), ask("chat_history", user_id=BEA), ask("send_message", user_id=BEA, text="from me"), ask("react", user_id=BEA, mid="a3", emoji="🦀"), ask("friends_pending"), ask("friend_add", username="@bea_b"), tell("typing", chat=BEA), tell("transcript", chat=BEA, name="Bea", messages=TALK),
                               tell("attention", what="captcha"), tell("attention", what="code")]),
    "x-public": on_a_feed("x", [under(1, "say:@bea_b @ida that is fair\nand so is this", video=f"{X_AT}20", comment={"id": "77", "name": "bea_b"}), ["wait", "responses", 1], under(2, "say:" + "long " * 90, IDA, "", video=f"{X_AT}21", mention=True), ["wait", "responses", 2], under(3, "  "), under(4, "say:no", video=f"{X_AT}20"), ["wait", "responses", 3],
                                ask("ignore_add", user_id=IDA), under(5, "say:never", IDA), ask("pause"), under(6, "say:never"), ask("pause"), dm(9, "say:in between")]),
    "x-asks": on_a_feed("x", [ask("x_posts", user_id=BEA), ask("x_action", url=f"{X_AT}11", action="like"), ask("x_action", url=f"{X_AT}11", action="reply", text="so " * 90), ask("x_action", url=f"{X_AT}11", action="like", dry_run=True), ask("x_thread", url=f"{X_AT}11"), ask("x_mentions", since="5"), ask("x_out"), ask("x_code", code=" 12345678901234 "),
                              ask("x_follow", username="bea_b"), ask("x_post", text="morning " * 300, images=["a.png", 5, "b.png", "c.png", "d.png"], thread=["one", "two " * 900]), ask("x_post", text="try", dry_run=True, thread="no"), ask("x_post"), ask("reddit_post", title="t"), ask("tiktok_posts"), ask("insta_note", text="t"), ask("wa_state")]),
    "x-posts": on_a_feed("x", [tell("posts", chat=BEA, newest=f"{X_AT}12", fresh=False), ["read", 1], tell("posts", chat=IDA, newest=f"{X_AT}13", fresh=True), ["read", 2], tell("posts", chat=IDA, newest="https://x.com/ida"), tell("posts", chat=IDA, newest=""), tell("posts", chat=IDA, newest=f"{X_AT}404", fresh=True), ["told-of", "404"], tell("posts", chat="x_who", newest=f"{X_AT}14", fresh=True), ["read", 3],
                               tell("posts", chat=BEA, newest=f"{X_AT}12?s=20", fresh=True), dm(1, "say:hm")]),
    "x-unread": on_a_feed("x", [tell("posts", chat=BEA, newest=f"{X_AT}11", fresh=True), dm(1, "say:hi"), dm(2, "say:hi")], x={"watch": {"enabled": False}}),
    "x-alone": on_a_feed("x", [tell("posts", chat=BEA, newest=f"{X_AT}11", fresh=True), ["read", 1], dm(1, "say:hi")], x={"watch": {"threads": False}}),
    "x-no-words": on_a_feed("x", [under(1, "say:hm", video=f"{X_AT}20"), dm(1, "say:hi")], {"mixed": True}, bot={"models": {"replies": [{**M, "model": "missing"}]}, "groq_models": ["missing"]}),
    "reddit-hello": on_a_feed("reddit", [tell("posts", chat=MAX, newest=f"{R_AT}1ab/soup/", fresh=True), ["read", 1], dm(1, "say:hi", MAX, "Max"), dm(2, "say:again", MAX, "Max"), dm(3, "say:hey", EVE, "u/eve"), dm(4, "hi", "rd_automoderator", "AutoModerator"), dm(5, "hi", "rd_reddit", "u/Reddit"), ask("get_status"), ask("chat_history", user_id=MAX),
                                         ask("send_message", user_id=MAX, text="from me"), tell("attention", what="code"), tell("attention", what="shadowbanned"), ask("friends_pending"), ask("friend_accept", user_id="Kim")]),
    "reddit-public": on_a_feed("reddit", [under(1, "say:u/max_m /u/eve  that is fair", MAX, "u/max_m", video=f"{R_AT}1ab/soup/c9/", comment={"id": "t1_c9"}, mention=True), ["wait", "responses", 1], under(2, "say:hm", EVE, "eve", video="https://redd.it/1ab"), ["wait", "responses", 2],
                                          under(3, "", MAX, kind="post_comment", video=f"{R_AT}2cd/", why="theirs"), ["wait", "responses", 3], under(4, "", MAX, kind="post_comment", video=f"{R_AT}404/"), under(5, "", MAX, kind="post_comment"), under(6, "", MAX, kind="video_comment", video=f"{R_AT}2cd/"), ["wait", "responses", 4], dm(9, "say:in between", MAX, "Max")], {"mixed": True}),
    "reddit-asks": on_a_feed("reddit", [ask("reddit_posts", user_id=MAX), ask("reddit_action", url=f"{R_AT}1ab/", action="upvote"), ask("reddit_thread", url=f"{R_AT}1ab/"), ask("reddit_inbox"), ask("reddit_subs", more=1), ask("reddit_out"), ask("reddit_comment", url=f"{R_AT}1ab/", text="same", dry_run=1), ask("reddit_code", code="1"), ask("reddit_follow", username="max_m"),
                                        ask("reddit_post", title="Soup " * 90, text="so", link="https://soup.example", images=["a.png", "b.png"], where="r/cooking", flair="Help " * 20), ask("reddit_post", title="t", dry_run=True), ask("x_post", text="t")]),
}
if os.name != "nt":     # the certificate of the made-up mailbox can't be trusted there without changing the computer
    m = mail_there.mail
    FEED["x-mail-code"] = on_a_feed("x", [tell("attention", what="code"), tell("attention", what="code"), ["hunted"], tell("attention", what="code"), ["wait-told", 1], tell("attention", what="captcha")], {"mail": True, "mailbox": [
        ("INBOX", 11, NOW - 3600, m("X <info@x.com>", "Your X confirmation code is 1old1code", "1old1code")), ("INBOX", 12, NOW - 5, m("Netflix <info@netflix.com>", "Your code 999999", "999999")), ("INBOX", 13, NOW - 4, m('"verify@x.com" <a@evil.example>', "Your code 888888", "888888")),
        ("To the bin", 14, NOW - 30, m("X <verify@mail.x.com>", "Votre code X", "<style>p { a: 1 }</style><p>Votre code de vérification&nbsp;:</p><p>4hdk2pqx</p><p>Copyright 2026</p>", "text/html")), ("Work", 15, NOW - 1, m("X <info@x.com>", "Your code 777777", "777777"))]})
    FEED["reddit-mail-code"] = on_a_feed("reddit", [tell("attention", what="code"), ["hunted"], tell("attention", what="code"), ["wait-told", 1], tell("attention", what="shadowbanned")], {"mail": True, "mailbox": [
        ("INBOX", 3, NOW - 9, m("Reddit <noreply@redditmail.com>", "=?utf-8?q?V=C3=A9rification?=", "The code is not hard to see: AB12cd")), ("Ind&AOk-sirables", 4, NOW - 90, m("noreply@reddit.com", "Your code: 135791", "135791"))]})
STORIES.update(FEED)


# ── TikTok's and Instagram's: what is there is watched, not read ─────────────

SEEN = [{"id": clips.CAT, "url": clips.A_CAT, "handle": "zoe.b", "at": NOW - 200_000, "liked": True}, {"id": clips.LOST, "url": clips.A_LOST, "handle": "zoe.b", "at": NOW - 100}, {"id": clips.TRIP, "url": clips.A_TRIP, "handle": "zoe.b", "at": NOW - 300, "liked": True}, {"id": "9", "url": "", "at": NOW}]
SEEN_G = [{"id": "DClooksABC", "url": clips.LOOKS, "handle": "zoe.b", "at": NOW - 100}, {"id": "DCpostABC", "url": clips.POST, "handle": "zoe.b", "at": NOW - 300, "liked": True}]


def on_tiktok(steps, how=None, **settings):
    settings, how, steps = on_a_feed("tiktok", steps, how, **settings)
    return settings, {"clips": True, **how, "files": {**how["files"], "cache/tiktok_people/seen_1.json": json.dumps(SEEN), **(how.get("more files") or {})}}, steps


def on_instagram(steps, how=None, **settings):
    settings, how, steps = on_a_feed("instagram", steps, how, **settings)
    # Only here: another account asks one there is to open a post for it, and Python waits a minute and a half for one that isn't on.
    return settings, {"clips": True, **how, "env": {"INSTAGRAM_USERNAME_1": "zoe.ig", "INSTAGRAM_SPAWN_NODE": "false", **how.get("env", {})}, "files": {**how["files"], "cache/instagram_people/seen_1.json": json.dumps(SEEN_G)}}, steps


def live(event, name="Sam", text="", **more):
    return tell("live", event=event, name=name, text=text, **more)


def there(event, name="", text="", host="kim.live"):
    return tell("visit", event=event, name=name, text=text, host=host)


LIVE = {"enabled": True, "voice": False, "per_minute": 30, "viewer_cooldown": 0}
ON = tell("live_state", live=True)
WATCHED = {
    "tt-hello": on_tiktok([dm(1, "say:hi", ZOE, "Zoé"), tell("posts", chat=ZOE, newest=clips.A_TRIP, fresh=True), ["watched", 1], tell("seen_video", url=clips.A_LOST), tell("seen_video"), ["logged", 1], dm(2, "say:again", ZOE, "Zoé"), dm(3, "say:and again", ZOE, "Zoé"), dm(4, "say:hey", KIM_T, "Kim"), dm(5, "zoé say:all", ROOM, "Us", group=True),
                           dm(6, "hi", "tt_x", "System Notifications"), dm(7, "send me a tiktok say:no", ZOE, "Zoé"), ask("get_status"), ask("chat_history", user_id=ZOE), ask("send_message", user_id=ZOE, text="from me"), ask("react", user_id=ZOE, mid="a3", emoji="🙈"), ask("react", user_id=ZOE, mid="a3", emoji="🦀"), ask("friends_pending"),
                           tell("attention", what="captcha"), tell("attention", what="verify")]),
    "tt-public": on_tiktok([under(1, "say:that is fair\nand so is this", ZOE, "@zoe.b", video=clips.A_CAT, comment={"id": "77", "name": "zoe.b"}), ["wait", "responses", 1], under(2, "say:" + "long " * 90, KIM_T, "", video=clips.A_CAT, mention=True), ["wait", "responses", 2], under(3, "  "),
                            under(4, "", ZOE, kind="video_comment", video=clips.A_TRIP, why="theirs"), ["wait", "responses", 3], under(5, "", ZOE, kind="video_comment", video=f"https://{clips.TIKTOK}/@zoe.b"), ["logged", 1], under(6, "", ZOE, kind="video_comment", video=clips.A_LOST, why="foryou"), ["logged", 1], under(7, "", ZOE, kind="post_comment", video=clips.A_TRIP, why="sent"), ["wait", "responses", 4],
                            ask("ignore_add", user_id=KIM_T), under(8, "say:never", KIM_T), ask("pause"), under(9, "say:never", ZOE), ask("pause"), dm(9, "say:in between", ZOE, "Zoé")], {"mixed": True}),
    "tt-asks": on_tiktok([ask("tiktok_posts", user_id=ZOE), ask("tiktok_action", url=clips.A_CAT, action="like"), ask("tiktok_action", url=clips.A_CAT, action="comment", text="so " * 90), ask("tiktok_action", url=clips.A_CAT, action="like", dry_run=True), ask("tiktok_visit", handle="@kim.live"), ask("tiktok_leave"), ask("tiktok_foryou"), ask("tiktok_out"), ask("tiktok_post", file="/a.mp4", caption="hey " * 900), ask("tiktok_post", file="/a.mp4", privacy="friends", dry_run=True),
                          ask("tiktok_post"), ask("tiktok_comment_text", url=clips.A_TRIP), ask("tiktok_comment_text", url=clips.A_TRIP, why="sent"), ask("tiktok_comment_text", url=f"https://{clips.TIKTOK}/@zoe.b"), ask("tiktok_comment_text"), ask("insta_note", text="t"), ask("x_post", text="t")]),
    "tt-shares": on_tiktok([dm(1, "got any good tiktoks? say:here", ZOE, "Zoé"), ["wait", "outgoing", 1], dm(2, "send me a tiktok say:another", ZOE, "Zoé"), ["wait", "outgoing", 2], dm(3, "send me a tiktok say:none left", ZOE, "Zoé"), dm(4, "send me a tiktok say:all of you", ROOM, "Us", group=True), dm(5, "envoie moi un tik tok say:tiens", KIM_T, "Kim"), ["wait", "outgoing", 3], dm(6, "say:hm", KIM_T, "Kim")], tiktok={"share": {"enabled": True}}),
    "tt-pictures": on_tiktok([ask("image_setdesc", name="1", description="me at the beach"), dm(1, "send me a pic of you say:no", ZOE, "Zoé"), dm(2, "send me a pic of you say:here", ZOE, "Zoé", photo=True), dm(3, "look say:nice", ZOE, "Zoé", image_url="file://{here}/two.png", cover=True)], {"luck": [0.0]}, bot={"pictures": {"enabled": True}}),
    "tt-live": on_tiktok([live("comment", text="say:not on yet"), ["wait", "responses", 1], ON, live("comment", text="say:hi all", handle="Sam.R"), ["said", 2], live("comment", text="say:" + "word " * 40), ["said", 3], live("gift", "Kim", "sent a Rosa x3"), ["said", 4], live("follow", ""), ["said", 5], live("share", "Lou"), ["said", 6],
                          live("join", "Ash"), live("like", "Ash"), live("dance", "Ash"), live("comment", "Ash", "😀 !"), live("comment", "Troll", "say:no"), live("comment", "Ash", "this is spam"), live("comment", "Ash", ""), ["on the page", "this is spam"], ask("pause"), live("comment", text="say:paused"), ["logged", 1], ask("pause"), live("comment", "Ash", "say:last"), ["said", 7], tell("live_state", live=False), dm(1, "say:hi", ZOE, "Zoé")],
                         {"mixed": True}, tiktok={"live": {**LIVE, "ignore_viewers": ["@troll"], "blocked_words": "spam, eggs"}}),
    "tt-live-named": on_tiktok([ON, live("comment", text="say:nobody in particular"), live("comment", text="hey Zoe say:yes"), ["said", 1], live("comment", "Ash", "zoey say:no"), live("gift", "Ash", "Rose"), live("gift", "Ash", "Galaxy"), ["said", 2], live("join", "Lou"), ["said", 3], live("like", "Kim"), ["said", 4], live("comment", "Max", "yo zoe say:one too many")],
                               {"mixed": True}, tiktok={"live": {**LIVE, "per_minute": 4, "answer_mode": "named", "gift_min_coins": 10, "greet_joins": True, "thank_likes": True, "language": "persona", "tone": "hype", "topic": "soup", "use_names": False, "emoji": False, "max_words": 5}}, bot={"default_language": "fr"}),
    "tt-live-aloud": on_tiktok([ON, live("comment", text="are you there? say:yes i am"), ["said", 1], live("follow", "Kim"), ["said", 2]], {"mixed": True}, tiktok={"live": {**LIVE, "voice": True, "chat": False, "read_comment": True, "answer_mode": "questions"}}),
    "tt-live-off": on_tiktok([ON, live("comment", text="say:hi"), dm(1, "say:hi", ZOE, "Zoé")], tiktok={"live": {"enabled": False}}),
    "tt-live-quiet": on_tiktok([ON, ["said", 1, 60], tell("live_state", live=False)], {"mixed": True}, tiktok={"live": {**LIVE, "fill_silence": True, "silence_seconds": 15}}),
    "tt-live-no-words": on_tiktok([ON, live("comment", text="say:hi"), ["logged", 1], tell("visit_state", on=True, host="kim.live"), there("arrive"), ["logged", 2]], {"mixed": True}, tiktok={"live": LIVE}, bot={"models": {"replies": [{**M, "model": "missing"}]}, "groq_models": ["missing"]}),
    "tt-visits": on_tiktok([there("comment", "Ash", "zoe say:not there yet"), ["logged", 1], tell("visit_state", on=True, host="kim.live", name="Kim", why="shared"), there("arrive"), ["said", 1], there("arrive"), there("comment", "Ash", "nice stream"), there("join", "Lou"), there("comment", "Ash", "zoe say:hi back"), ["said", 2], there("comment", "Lou", "@zoe.tt say:hello"), ["said", 3],
                            there("comment", "Lou", "zoe say:enough"), there("comment", "Lou", "zoe say:elsewhere", host="max.live"), ["logged", 1], tell("visit_said", host="kim.live", text="hi back"), tell("visit_state", on=False, host="kim.live"), dm(1, "say:hi", ZOE, "Zoé")], {"mixed": True}),
    "ig-hello": on_instagram([dm(1, "say:hi", ZOE_G, "Zoé"), tell("posts", chat=ZOE_G, newest=clips.POST, fresh=True), ["watched", 1], tell("story", chat=ZOE_G, url=clips.STORY), ["watched", 2], tell("story", chat=ZOE_G), tell("seen_video", url=clips.LOOKS), ["watched", 3], dm(2, "say:again", ZOE_G, "Zoé"), dm(3, "say:and again", ZOE_G, "Zoé"), dm(4, "say:hey", KIM_G, "Kim"), dm(5, "hi", "ig_meta", "Meta AI"),
                              dm(6, "[they tried to call, and you could not pick up]", ZOE_G, "Zoé", call=True), ask("get_status"), ask("chat_history", user_id=ZOE_G), ask("send_message", user_id=ZOE_G, text="from me"), ask("react", user_id=ZOE_G, mid="a3", emoji="🦀"), tell("attention", what="code")], {"mixed": True}),
    "ig-public": on_instagram([under(1, "say:that is fair", ZOE_G, "@zoe.b", video=clips.POST, comment={"id": "77"}), ["wait", "responses", 1], under(2, "", ZOE_G, kind="post_comment", video=clips.POST, why="theirs"), ["wait", "responses", 2], under(3, "", ZOE_G, kind="post_comment", video=clips.LOOKS, why="mine"), ["wait", "responses", 3], under(4, "", ZOE_G, kind="post_comment", video="https://www.instagram.com/zoe.b/"), ["logged", 1],
                               under(5, "", ZOE_G, "Zoé", kind="story_reply", story=clips.STORY), ["wait", "responses", 4], under(6, "", ZOE_G, "", kind="story_reply", story=""), under(7, "", ZOE_G, "Zoé", kind="story_reply", story="https://www.instagram.com/zoe.b/"), ["logged", 2], under(8, "", "", kind="note"), ["wait", "responses", 5],
                               ask("pauseuser", user_id=ZOE_G), under(9, "", ZOE_G, "Zoé", kind="story_reply", story=clips.STORY), ask("unpauseuser", user_id=ZOE_G), ask("ignore_add", user_id=ZOE_G), under(10, "", ZOE_G, "Zoé", kind="story_reply", story=clips.STORY), ask("pause"), under(11, "", "", kind="note"), ask("pause"), dm(9, "say:in between", KIM_G, "Kim")], {"mixed": True}),
    "ig-asks": on_instagram([ask("insta_posts", user_id=ZOE_G), ask("insta_stories", user_id=ZOE_G), ask("insta_action", url=clips.POST, action="like"), ask("insta_action", url=clips.POST, action="comment", text="so " * 90), ask("insta_story", user_id=ZOE_G), ask("insta_story", user_id=ZOE_G, action="reply", text="t " * 300, emoji="😂"), ask("insta_reels"), ask("insta_out"), ask("insta_post", file="/a.png", caption="hey"), ask("insta_post", file="/a.mp4", dry_run=True, **{"as": "reel"}),
                             ask("insta_note", text="soup " * 30), ask("insta_code", code="12345678901234"), ask("insta_fetch", url="https://x.example/a"), ask("insta_follow", username="zoe.b"), ask("insta_comment_text", url=clips.POST), ask("insta_comment_text", url="https://www.instagram.com/zoe.b/"), ask("insta_visit", handle="t")]),
    "ig-shares": on_instagram([dm(1, "got any good reels? say:here", ZOE_G, "Zoé"), ["wait", "outgoing", 1], dm(2, "send me an insta say:another", ZOE_G, "Zoé"), ["wait", "outgoing", 2], dm(3, "send me a reel say:none left", ZOE_G, "Zoé")], instagram={"share": {"enabled": True}}),
    "ig-voice": on_instagram([dm(1, "send me a voice note say:hi", ZOE_G, "Zoé", voice=True), dm(2, "send me a voice note say:words", ZOE_G, "Zoé")]),
}
STORIES.update(WATCHED)


# ── And Telegram's ────────────────────────────────────────────────────────────

def says(chat, text="", **more):
    """Somebody writes: `media` is what makes it, given the made-up Telegram."""
    def there(a):
        a.last = a.tg.message(chat, text, **{k: v(a.tg) if callable(v) else v for k, v in more.items()})
        a.tg.comes(a.last)
    there.__name__ = f"says {text!r}"
    return ["there", there]


def then(what, name=""):
    what.__name__ = name or "then"
    return ["there", what]


#: So many messages went out, and what is said of the last one has been said.
def out(n):
    return ["out", n]


PNG, WAV = picture(), b"RIFF made up"
#: What sends a message, on Telegram and on a Mac.
SENDS = ("SendMessageRequest", "SendMediaRequest", "message/text", "message/attachment", "chat/new", "sent")
NOTE = t.DocumentAttributeAudio(duration=3, voice=True)
S, L, G, G2, N = "tg_5001", "tg_5002", "tgg_1200", "tgg_300", "tgg_1300"
FAST = {"min_send_gap_ms": 0, "max_send_gap_ms": 0, "burst_ms": 0}


def on_telegram(steps, how=None, **settings):
    return {"telegram": {"enabled": True, **FAST, **settings.pop("telegram", {})}, **settings}, {"on": "telegram", **(how or {})}, steps


TELEGRAM = {
    "tg-hello": on_telegram([says(SAM_T, "say:hi there é *you*"), out(1), says(LOU_T, "say:one\ntwo"), out(3), ask("get_status"), ask("chat_history", user_id=S), ask("guilds"), ask("get_leaderboard"), ask("reply_check")]),
    "tg-files": on_telegram([says(SAM_T, "look say:nice", media=lambda a: a.photo(71, PNG)), out(1), says(SAM_T, "", media=lambda a: a.photo(72, PNG)), out(2), says(SAM_T, media=lambda a: a.document(73, b"OggS made up", "audio/ogg", NOTE)), out(3),
                             says(SAM_T, media=lambda a: a.document(74, PNG, "image/webp", t.DocumentAttributeSticker(alt="😀", stickerset=t.InputStickerSetEmpty()))), out(4),
                             says(SAM_T, media=lambda a: a.document(75, b"x", "application/x-tgsticker", t.DocumentAttributeSticker(alt="🦀", stickerset=t.InputStickerSetEmpty()))), out(5),
                             says(SAM_T, "say:where", media=t.MessageMediaGeo(geo=t.GeoPoint(long=1.0, lat=2.0, access_hash=1))), out(6), says(SAM_T, media=lambda a: a.document(76, b"%PDF", "application/pdf", t.DocumentAttributeFilename("a.pdf"))), out(7), ask("chat_history", user_id=S)],
                            bot={"groq_whisper_model": "ears", "groq_image_model": "talk-eyes"}),
    # Asked for a voice note on a computer with no ffmpeg: words, and why.
    "tg-no-ffmpeg": on_telegram([says(SAM_T, "send me a voice note say:hi"), out(1)], how={"env": {"PATH": ""}}),
    "tg-groups": on_telegram([says(US_T, "nobody in particular", who=LOU_T), says(US_T, "zoé say:yes?", who=LOU_T), out(1), says(US_T, "and @zoe_r say:you", who=SAM_T), out(2), then(lambda a: a.tg.comes(a.tg.message(US_T, "say:to that", who=LOU_T, reply_to=t.MessageReplyHeader(reply_to_msg_id=a.sent_id()))), "answers it"), out(3),
                              says(SMALL, "zoé say:small", who=SAM_T), out(4), says(NEWS, "zoé, news", ago=100), ask("chat_history", user_id=G), ask("guilds"), ask("reply_check")], telegram={"groups": True}),
    "tg-channels": on_telegram([says(NEWS, "say:news zoé"), out(1), says(NEWS, "nothing"), ask("chat_history", user_id=N)], telegram={"channels": True}),
    "tg-changes": on_telegram([says(SAM_T, "say:hi"), out(1), then(lambda a: a.tg.comes(a.edited(a.last, "say:hi you"), edited=True), "edits"), then(lambda a: a.tg.comes(a.edited(a.last, "say:hi you", edit_hide=True, reactions=REACTED), edited=True), "reacts"),
                               then(lambda a: a.tg.updates(t.UpdateMessageReactions(peer=t.PeerUser(SAM_T), msg_id=a.sent_id(), reactions=REACTED)), "reacts to it"), then(lambda a: a.tg.updates(t.UpdateUserTyping(user_id=SAM_T, action=t.SendMessageTypingAction())), "types"),
                               then(lambda a: a.tg.updates(t.UpdateChatUserTyping(chat_id=SMALL, from_id=t.PeerUser(SAM_T), action=t.SendMessageTypingAction())), "types there"), says(US_T, "one"), then(lambda a: a.tg.deleted(US_T, a.last.id), "deletes there"),
                               says(SAM_T, "say:gone"), out(2), then(lambda a: a.tg.deleted(SAM_T, a.last.id), "deletes"), ["there-is", "deleted"], ask("chat_history", user_id=S), ask("chat_history", user_id=G)], telegram={"groups": True}),
    "tg-panel": on_telegram([then(lambda a: [a.tg.message(SAM_T, f"earlier {i}", at=NOW - 900 + i, mine=i % 2 == 1) for i in range(4)], "were said"), ask("chat_history", user_id=S), ask("send_message", user_id=S, text=" from me *b* \n and this "), ask("send_message", user_id=S, text="as an answer", reply_to="t901"),
                             ask("send_message", user_id=S, text="with", files=[{"name": "d.png", "data": B64}]), ask("react", user_id=S, mid="t901", emoji="❤️"), ask("react", user_id=S, mid="t901", emoji="❤️", remove=True), ask("react", user_id=S, mid="t901", emoji="😂"), ask("react", user_id=S, mid="t901", emoji=""),
                             ask("send_message", user_id="tg_404", text="?"), ask("friends_pending"), ask("friend_accept", user_id="Kim"), ask("friend_add", username="@sammy", text="yo"), ask("friend_add", username="+33 6 00 00 00 09", text="hey"), ask("friend_add", username="nobody_x"), ask("friend_add", username="12"),
                             ask("chat_history", user_id=S), ask("chat_history", user_id=L), ask("persona_get", user_id=S), ask("summarize_user", user_id=S)]),
    "tg-by-hand": on_telegram([["later", says(SAM_T, "say:hi")], ["until", "cooldown"], says(SAM_T, "me, from my phone", mine=True), ["done"], says(LOU_T, "say:yes"), out(1), ask("chat_history", user_id=S), ask("reply_check")], how={"slow": 0.2}),
    "tg-quiet": on_telegram([ask("pauseuser", user_id=S), says(SAM_T, "say:no"), ["until", "skipped"], ask("ignore_toggle", user_id=L), says(LOU_T, "say:no"), ["done"], ask("reply_check"), then(lambda a: a.tg.updates(calls(SAM_T)), "calls"), then(lambda a: a.tg.updates(t.UpdateUserTyping(user_id=LOU_T, action=t.SendMessageTypingAction())), "types"), ["there-is", "typing"], ask("unpauseuser", user_id=S), ask("reply_user", user_id=S), out(1)]),
    "tg-calls": on_telegram([then(lambda a: a.tg.updates(calls(SAM_T), peers=(t.PeerUser(SAM_T),)), "calls"), out(1), ask("chat_history", user_id=S)]),
    "tg-no-words": on_telegram([then(lambda a: a.tg.updates(calls(SAM_T), peers=(t.PeerUser(SAM_T),)), "calls"), says(SAM_T, "say:hi"), out(1)], telegram={"call_text": False, "typing_indicator": False, "read_receipts": False, "keep_media": False}),
    "tg-reacts": on_telegram([says(SAM_T, "say:lol\n[[REACT:👍]]"), out(1), says(LOU_T, "say:[[REACT_ONLY:❤️]]"), ["reacted", 1], says(LOU_T, "say:ok"), out(2), ask("chat_history", user_id=S)]),
    "tg-typos": on_telegram([says(SAM_T, "say:the weather is nice today"), ["did", "EditMessageRequest"], ask("chat_history", user_id=S)], how={"luck": [0.3]}, bot={"typo_chance": 1}),
    "tg-flood": on_telegram([then(lambda a: a.tg.refuse.update(SendMessageRequest=(420, "FLOOD_WAIT_2")), "asks to wait"), says(SAM_T, "say:hi"), ["is", "needs-you"], then(lambda a: a.tg.refuse.clear(), "lets it"), out(1), ["is", "ready"],
                             then(lambda a: a.tg.refuse.update(SendMessageRequest=(420, "FLOOD_WAIT_4000")), "asks for long"), says(LOU_T, "say:lost"), ["until", "failed"], ask("send_message", user_id=S, text="me")]),
    "tg-refused": on_telegram([then(lambda a: a.tg.refuse.update(SendMessageRequest=(400, "USER_IS_BLOCKED")), "blocks it"), says(SAM_T, "say:hi"), ["until", "failed"], then(lambda a: a.tg.refuse.update(SendMessageRequest=(400, "PEER_FLOOD")), "limits it"), says(LOU_T, "say:hi"), ["is", "needs-you"], ["until", "failed"]]),
    "tg-dry": on_telegram([says(SAM_T, "say:hi"), ["settled"], ask("send_message", user_id=S, text="me")], telegram={"dry_run": True}),
    "tg-night": on_telegram([ask("get_status"), ask("send_message", user_id=S, text="you may"), says(SAM_T, "say:in the morning"), ["until", "cooldown"]], telegram={"quiet_hours": "0-23"}),
    "tg-signed-out": on_telegram([["is", "logged-out"], ask("chat_history", user_id=S), ask("send_message", user_id=S, text="me")], how={"before": lambda tg: setattr(tg, "known", False), "state": "logged-out"}),
    "tg-no-login": on_telegram([["is", "needs-you"], ask("chat_history", user_id=S), ask("guilds")], how={"env": {"TELEGRAM_SESSION_1": ""}, "state": "needs-you", "mixed": True}),
}
REACTED = t.MessageReactions(results=[t.ReactionCount(reaction=t.ReactionEmoji("🔥"), count=2, chosen_order=0), t.ReactionCount(reaction=t.ReactionEmoji("❤"), count=1)])


def calls(who):
    return t.UpdatePhoneCall(t.PhoneCallRequested(id=88, access_hash=99, date=NOW, admin_id=who, participant_id=ME, g_a_hash=b"x" * 32, protocol=t.PhoneCallProtocol(min_layer=65, max_layer=92, library_versions=["1"])))


STORIES.update(TELEGRAM)


# ── iMessage: through a made-up Mac, which Python's real runner and the Rust app both talk to, and through an iPhone ─────────────
TOM, KIM, US_I = "im_p447700900111", "im_kim_40_made_2e_up", "img_123456789"


def on_imessage(steps, how=None, **settings):
    return {**settings, "imessage": {"enabled": True, **settings.get("imessage", {})}}, {"on": "imessage", **(how or {})}, steps


def on_a_mac(steps, how=None, **settings):
    return on_imessage(steps, {"mac": True, **(how or {})}, **{**settings, "imessage": {**FAST, **settings.get("imessage", {})}})


def on_an_iphone(steps, how=None, **settings):
    how = {"phone": True, **(how or {})}
    return on_imessage(steps, {**how, "env": {"IMESSAGE_SERVER_1": "phone", "IMESSAGE_RELAY_1": "made-up-secret-0123456789", **how.get("env", {})}}, **{**settings, "imessage": {"burst_ms": 0, **settings.get("imessage", {})}})


def texts(chat, text="", **more):
    """Somebody writes on iMessage. Who, in a group: `who`."""
    def there(a):
        a.last = a.mac.message(chat, text, **{k: v(a) if callable(v) else v for k, v in more.items()})
        a.mac.comes(a.last)
    there.__name__ = f"texts {text!r}"
    return ["there", there]


def on_the_mac(name, *what):
    """The Mac says that something happened: what of it, given the account."""
    return then(lambda a: a.mac.says(name, *(w(a) if callable(w) else w for w in what)), name)


def tap(kind, of=None, **more):
    """A tapback on the last thing it sent, or on `of`."""
    return lambda a: a.mac.comes(a.mac.message(mac_there.TO_TOM, **{"text": "Loved a message", "associatedMessageGuid": f"p:0/{of or a.mac_sent()}", "associatedMessageType": kind, **more}))


def changed(a, **more):
    a.last.update(more)
    a.mac.says("updated-message", a.mac.shown(a.last))


def passes(who, text):
    return ask("relay", **{"from": who, "text": text})


TO_TOM, TO_KIM, TO_US, HEIC = mac_there.TO_TOM, mac_there.TO_KIM, mac_there.US, ("IMG_1.HEIC", "image/jpeg", PNG)
APPLE = {
    "im-hello": on_a_mac([texts(TO_TOM, "say:hi there"), out(1), texts(TO_TOM, "say:lol\n[[REACT:👍]]"), out(2), texts(TO_KIM, "say:[[REACT_ONLY:❤️]]"), ["tapped", 2], texts(TO_TOM, "say:[[REACT:🔥]] nice"), out(3), texts(TO_KIM, "say:one\ntwo\n\nthree"), out(6), ask("get_status"), ask("reply_check"),
                          ask("chat_history", user_id=TOM), ask("chat_history", user_id=KIM), ask("get_leaderboard"), ask("mood_get"), ask("guilds"), ask("wa_state"), ask("set_bio")], bot={"reactions": {"enabled": True, "chance": 1}}),
    "im-effects": on_a_mac([texts(TO_TOM, "say:happy birthday [[EFFECT:confetti]]"), out(1), texts(TO_TOM, "say:wow [[EFFECT:lasers]] [[REACT:❤️]]"), out(2), texts(TO_TOM, "say:hm [[EFFECT:nothing]]"), out(3)], how={"luck": [0.09]}, bot={"reactions": {"enabled": True, "chance": 1}}),
    "im-off": on_a_mac([texts(TO_TOM, "say:the weather is nice today [[EFFECT:confetti]] [[REACT:👍]]"), out(1)], how={"luck": [0.3]}, bot={"typo_chance": 1}, imessage={"tapbacks": False, "effects": False, "fix_typos": False, "read_receipts": False, "typing_indicator": False}),
    "im-typos": on_a_mac([texts(TO_TOM, "say:the weather is nice today"), ["did", "edit"], ["there-is", "edited"], texts(TO_KIM, "say:and tomorrow it rains"), out(2), ask("chat_history", user_id=TOM)], how={"luck": [0.3]}, bot={"typo_chance": 1}),
    # With what they had said before, and nothing of it answered.
    "im-before": on_a_mac([out(1), texts(TO_TOM, "say:now"), out(2), ask("chat_history", user_id=TOM)], how={"before": lambda m: [m.message(TO_TOM, f"earlier {i}", ago=900 - i, mine=i % 2 == 1) for i in range(4)] and m.message(TO_TOM, "say:while it was off", ago=60) and m.message(TO_KIM, "Loved “x”", ago=50, associatedMessageGuid="M-9", associatedMessageType="love")}),
    "im-people": on_a_mac([ask("friend_add"), ask("friend_add", username=" +44 (7700) 900222 ", text="hello you"), ask("friend_add", username="no"), ask("friend_add", username=mac_there.STRANGER, text="by sms\nthis is"), ask("friend_add", username="New@Made.up"), ask("friends_pending"), ask("friend_accept", user_id="Kim"),
                           ask("send_message", user_id="im_new_40_made_2e_up", text="first\nsecond"), ask("chat_history", user_id="im_new_40_made_2e_up"), ask("chat_history", user_id=KIM), ask("chat_history", user_id="wa_1"), ask("send_message", user_id="im_nobody", text="?"), passes("Tom", "hi"), ask("reply_user", user_id=TOM)]),
    # Its feed says nothing of what goes out, or too late: it is on the page all the same.
    "im-people-late": on_a_mac([ask("friend_add", username=mac_there.STRANGER, text="by sms"), ask("friend_add", username="New@Made.up"), ask("send_message", user_id="im_new_40_made_2e_up", text="first\nsecond"), ask("chat_history", user_id="im_new_40_made_2e_up")], how={"before": lambda mac: setattr(mac, "echoes", False)}),
    "im-panel": on_a_mac([texts(TO_TOM, "say:hi", guid="AA-1"), out(1), ask("chat_history", user_id=TOM), ask("send_message", user_id=TOM, text=" from me \n and this "), ask("send_message", user_id=TOM, text="as an answer", reply_to="bAA-1"), ask("send_message", user_id=TOM, text="with", files=[{"name": "d.png", "data": B64}]),
                          ask("send_message", user_id=TOM, text="", files=[{"name": "d.png", "data": B64}]), ask("react", user_id=TOM, mid="bAA-1", emoji="👍"), ask("react", user_id=TOM, mid="bAA-1", emoji="👍", remove=True), ask("react", user_id=TOM, mid="bAA-1", emoji="🤣"), ask("react", user_id=TOM, mid="bAA-1", emoji="🔥"),
                          ask("react", user_id=TOM, mid="bAA-1", emoji=""), ask("react", user_id=TOM, mid="AA-1", emoji="👍"), ask("chat_history", user_id=TOM, limit=5), ask("summarize_user", user_id=TOM)]),
    "im-changes": on_a_mac([texts(TO_TOM, "say:hi"), out(1), then(tap("love"), "taps"), then(tap("-love"), "takes it back"), then(tap("2006", text="Reacted 🦀 to “hi”"), "taps a crab"), then(tap("laugh"), "laughs"), then(tap("like", of="NOT-KNOWN"), "taps something old"),
                            then(lambda a: changed(a, text="say:hi you", dateEdited=1), "edits"), ["there-is", "edited"], texts(TO_TOM, "say:gone"), out(2), then(lambda a: changed(a, text="", dateRetracted=1), "unsends"), ["there-is", "deleted"],
                            on_the_mac("typing-indicator", {"display": True, "guid": TO_TOM}), on_the_mac("typing-indicator", {"display": False, "guid": TO_TOM}), ["there-is", "typing"], on_the_mac("message-send-error", lambda a: {**a.mac.shown(a.last), "error": 22}), on_the_mac("hello-world", {}), ask("chat_history", user_id=TOM)]),
    "im-calls": on_a_mac([texts(TO_TOM, "say:hi"), out(1), on_the_mac("incoming-facetime", '{"caller": "+447700900111", "uuid": "1"}'), out(2), on_the_mac("ft-call-status-changed", {"address": mac_there.TOM, "status": "disconnected"}), on_the_mac("ft-call-status-changed", {"handle": {"address": mac_there.KIM}, "status": "incoming"}),
                          on_the_mac("ft-call-status-changed", {"address": mac_there.TOM, "is_outgoing": True}), texts(TO_KIM, "say:last"), out(3), ask("chat_history", user_id=TOM)], how={"excused": True}),
    "im-no-words": on_a_mac([texts(TO_TOM, "say:hi"), out(1), on_the_mac("incoming-facetime", {"caller": mac_there.TOM}), texts(mac_there.TO_STRANGER, "say:sms"), texts(TO_US, "zoé say:group", who=mac_there.TOM), texts(TO_KIM, "say:last"), out(2)], imessage={"facetime_text": False, "answer_sms": False, "groups": False}),
    "im-groups": on_a_mac([texts(TO_US, "nobody in particular", who=mac_there.TOM), ["heard", 1], texts(TO_US, "zoé say:yes?", who=mac_there.TOM), out(1), texts(TO_US, "say:to that", who=mac_there.KIM, threadOriginatorGuid=lambda a: a.mac_sent()), out(2), texts(TO_US, "Zoéline is somebody else", who=mac_there.LOU),
                           then(lambda a: a.mac.groups[TO_US].update(displayName="The four"), "is named"), on_the_mac("group-name-change", lambda a: a.mac.shown(a.mac.message(TO_US, who=mac_there.TOM, itemType=2, groupTitle="The four"))), on_the_mac("participant-added", lambda a: a.mac.shown(a.mac.message(TO_US, who=mac_there.TOM, itemType=1, groupActionType=0, otherHandle="+15550123"))),
                           on_the_mac("participant-removed", lambda a: a.mac.shown(a.mac.message(TO_US, who=mac_there.KIM, itemType=1, groupActionType=1, otherHandle="+15550123"))), on_the_mac("participant-left", lambda a: a.mac.shown(a.mac.message(TO_US, who="+15550123", itemType=3, groupActionType=0))),
                           on_the_mac("new-message", lambda a: a.mac.shown(a.mac.message(TO_US, mine=True, itemType=3, groupActionType=1))), texts(TO_US, "say:named, zoé", who=mac_there.LOU), out(3), ask("chat_history", user_id=US_I), ask("reply_check")]),
    "im-voice": on_a_mac([texts(TO_TOM, "send me a voice note say:hi"), out(1)]),
    "im-voice-off": on_a_mac([texts(TO_TOM, "send me a voice note say:hi"), out(1)], imessage={"voice_notes": False}),
    "im-pictures": on_a_mac([texts(TO_TOM, "look say:nice", media=[HEIC]), out(1), texts(TO_KIM, "\ufffc", media=[("Audio Message.caf", "audio/mpeg", b"ID3 made up")], isAudioMessage=True), out(2), texts(TO_TOM, "\ufffc", media=[("a.pdf", "application/pdf", b"%PDF")]), out(3), texts(TO_TOM, "", media=[("x.png", "image/png", PNG), ("s.png", "image/png", PNG)]), out(4),
                             texts(TO_KIM, "", balloonBundleId="com.gamerdelights.gamepigeon.ext"), out(5), texts(TO_KIM, "say:big", subject="Hey", expressiveSendStyleId="com.apple.MobileSMS.expressivesend.impact"), out(6), ask("chat_history", user_id=TOM), ask("chat_history", user_id=KIM)], bot={"groq_whisper_model": "ears", "groq_image_model": "talk-eyes"}),
    # Nothing of it can be fetched: told what it was, all the same.
    "im-gone": on_a_mac([then(lambda a: a.mac.refuse.update({"attachment/": [500, "it is gone", 9]}), "loses it"), texts(TO_TOM, "say:look", media=[HEIC]), out(1), texts(TO_TOM, "", media=[HEIC]), out(2)]),
    # By Apple's own means only: no dots, no tapbacks, no threads, no effects.
    "im-script": on_a_mac([texts(TO_TOM, "say:lol [[REACT:👍]] [[EFFECT:lasers]]", guid="AA-1"), out(1), ask("get_status"), ask("react", user_id=TOM, mid="bAA-1", emoji="👍"), ask("send_message", user_id=TOM, text="me", reply_to="bAA-1"), ask("friend_add", username=mac_there.STRANGER, text="yo")], how={"before": lambda m: m.info.update(private_api=False), "luck": [0.09]}, bot={"reactions": {"enabled": True, "chance": 1}}),
    "im-no-helper": on_a_mac([texts(TO_TOM, "say:hi"), out(1), ask("get_status")], how={"before": lambda m: m.info.update(helper_connected=False, detected_imessage="", os_version="")}),
    "im-by-script": on_a_mac([texts(TO_TOM, "say:hi"), out(1), ask("send_message", user_id=TOM, text="me")], imessage={"send_method": "apple-script"}),
    "im-threads": on_a_mac([texts(TO_TOM, "say:hi"), out(1), texts(TO_TOM, "say:one\ntwo"), out(3)], imessage={"thread_replies": "always"}),
    "im-by-hand": on_a_mac([["later", texts(TO_TOM, "say:hi")], ["until", "cooldown"], texts(TO_TOM, "me, from my phone", mine=True), ["done"], texts(TO_KIM, "say:yes"), out(1), ask("chat_history", user_id=TOM), ask("reply_check")], how={"slow": 0.2}),
    "im-quiet": on_a_mac([ask("pauseuser", user_id=TOM), texts(TO_TOM, "say:no"), ["until", "skipped"], ask("ignore_toggle", user_id=KIM), texts(TO_KIM, "say:no"), ["wait", "processed", 2], ask("reply_check"), ask("unpauseuser", user_id=TOM), ask("reply_user", user_id=TOM), out(1)]),
    "im-dry": on_a_mac([texts(TO_TOM, "say:one\ntwo [[EFFECT:lasers]]"), ["dried"], ask("send_message", user_id=TOM, text="me"), ask("friend_add", username=mac_there.STRANGER, text="yo")], how={"luck": [0.09], "dry": True}, bot={"reactions": {"enabled": True, "chance": 1}}, imessage={"dry_run": True}),
    # Its connection breaks: made again at once, and what came meanwhile isn't lost.
    "im-breaks-off": on_a_mac([texts(TO_TOM, "say:hi"), out(1), then(lambda a: a.mac.message(TO_KIM, "say:in between") and a.mac.hangs_up(), "breaks off"), out(2), texts(TO_TOM, "say:still here"), out(3)]),
    "im-wrong-password": on_a_mac([["because", "refused its password"], ask("guilds"), then(lambda a: setattr(a.mac, "password", mac_there.PASSWORD), "it is right"), ["is", "ready"], ["hears"], texts(TO_TOM, "say:hi"), out(1)], how={"before": lambda m: setattr(m, "password", "another"), "state": "needs-you"}),
    "im-starts-late": on_a_mac([["because", "tries again in 10 s"], then(lambda a: a.mac.refuse.clear(), "is up"), ["is", "ready"], ["hears"], texts(TO_TOM, "say:hi"), out(1)], how={"before": lambda m: m.refuse.update({"ping": [502, "Bad Gateway", 99]}), "state": "logged-out"}),
    # It was on before: what it had dealt with is left alone, and what came since isn't.
    "im-again": on_a_mac([out(1), texts(TO_KIM, "say:now"), out(2), ask("chat_history", user_id=TOM)], how={"before": lambda m: (m.message(TO_TOM, "say:done with", ago=40), m.message(TO_TOM, "say:not yet", ago=30), m.message(TO_TOM, "say:long ago", ago=900), m.knew(["M-1"], 40, {TOM: {"name": "Tommy", "guid": TO_TOM, "seen": 1}}))}),
    "im-phone": on_an_iphone([passes("+44 7700 900111", "say:hi you"), passes("  Kim   Made-Up ", "say:one\n\ntwo "), passes("+44 7700 900111", "say:again"), passes("", "x"), passes("Kim", "  "), ask("get_status"), ask("chat_history", user_id=TOM), ask("get_leaderboard"),
                              ask("send_message", user_id=TOM, text="me"), ask("friend_add", username="+447700900222"), ask("friends_pending"), ask("react", user_id=TOM, mid="a1", emoji="👍"), ask("reply_user", user_id=TOM), ask("reply_check")]),
    "im-phone-quiet": on_an_iphone([ask("ignore_toggle", user_id=TOM), passes("+447700900111", "say:no"), ask("pauseuser", user_id=KIM), passes("kim@made.up", "say:no"), ask("pause"), passes("Lou", "say:no"), ask("pause"), ask("reply_all")]),
    "im-phone-in-a-row": on_an_iphone([["begin", "relay", {"from": "Tom", "text": "hey"}], ["begin", "relay", {"from": "Lou", "text": "say:to lou"}], ["begin", "relay", {"from": "Tom", "text": "say:all of it"}], ["end"]], how={"at_once": True}, imessage={"burst_ms": 1500}),
    "im-phone-breaks": on_an_iphone([passes("Tom", "say:hi")], bot={"models": {"replies": [{**M, "model": "missing"}]}, "groq_models": ["missing"]}),
    "im-phone-typos": on_an_iphone([passes("Tom", "say:the weather is nice today")], how={"luck": [0.3]}, bot={"typo_chance": 1}),
}
STORIES.update(APPLE)


def went_through(a):
    """Everything it said to Telegram went through the proxy, and the proxy was told to go nowhere else."""
    where = f"127.0.0.1:{a['tg'].port}"
    return a["way"].went and set(a["way"].went) == {where} and a["tg"].came == len(a["way"].went)


def sent(a):
    return [d["message"] for d in a["did"] if d["_"] == "SendMessageRequest"]


def on_mac(a):
    return [d["with"]["message"] for d in a["did"] if d["_"] == "message/text"]


# What only the Rust app does (Python's side stays as it is until this one takes over), and what has to come of it.
ALONE = {
    "tg-in-a-row": (on_telegram([says(SAM_T, "hey"), says(LOU_T, "say:to lou"), says(SAM_T, "you there?"), says(SAM_T, "say:all of it"), out(2)], telegram={"burst_ms": 700}),
                    lambda a: sorted(sent(a)) == ["all of it", "to lou"] and "▸ hey\\nyou there?\\nsay:all of it" in json.dumps(a["log"], ensure_ascii=False).replace('", "', "\\n")),
    "tg-two-pictures": (on_telegram([says(SAM_T, "say:one", media=lambda a: a.photo(71, PNG)), says(SAM_T, "say:two", media=lambda a: a.photo(72, PNG)), out(2)], telegram={"burst_ms": 700}), lambda a: sent(a) == ["one", "two"]),
    # A connection that breaks is made again at once, and nothing that came meanwhile is lost.
    "tg-breaks-off": (on_telegram([says(SAM_T, "say:hi"), out(1), then(lambda a: a.tg.hang_up(), "breaks off"), says(LOU_T, "say:in between"), out(2), ["is", "ready"], says(SAM_T, "say:still here"), out(3)]),
                      lambda a: sent(a) == ["hi", "in between", "still here"] and a["tg"].came == 2 and not any("Lost its connection" in line for line in a["log"])),
    "tg-away": (on_telegram([says(SAM_T, "say:hi"), out(1), then(lambda a: a.tg.away(), "goes away"), ["because", "Lost its connection"], says(LOU_T, "say:in between"), then(lambda a: a.tg.back(), "is back"), out(2), ["is", "ready"], says(SAM_T, "say:still here"), out(3)]),
                lambda a: sent(a) == ["hi", "in between", "still here"] and [sum(what in line for line in a["log"]) for what in ("Lost its connection", "Connected again.")] == [1, 1]),
    "tg-socks": (on_telegram([says(SAM_T, "say:hi", media=lambda a: a.photo(71, PNG)), out(1)], how={"way": "socks5"}), lambda a: sent(a) == ["hi"] and went_through(a)),
    "tg-http-proxy": (on_telegram([says(SAM_T, "say:hi"), out(1)], how={"way": "http"}), lambda a: sent(a) == ["hi"] and went_through(a)),
    # Without a way through it never goes by itself.
    "tg-bad-proxy": (on_telegram([["is", "needs-you"]], how={"env": {"TELEGRAM_PROXY_1": "nonsense://"}, "state": "needs-you"}), lambda a: a["tg"].came == 0),
    "im-in-a-row": (on_a_mac([texts(TO_TOM, "hey"), texts(TO_KIM, "say:to kim"), texts(TO_TOM, "you there?"), texts(TO_TOM, "say:all of it"), out(2)], imessage={"burst_ms": 700}),
                    lambda a: sorted(on_mac(a)) == ["all of it", "to kim"] and r"hey\nyou there?\nsay:all of it" in json.dumps(a["asked"])),
    # A bubble that wouldn't go is tried again, and the ones that went aren't sent twice.
    "im-one-refused": (on_a_mac([texts(TO_TOM, "say:one\ntwo\nthree"), ["tried", 4]], how={"before": lambda m: m.refuse.update({"message/text": [500, "Messages is busy", 1, "two"]})}),
                       lambda a: on_mac(a) == ["one", "two", "two", "three"] and [m[4]["text"] for m in a["chats"] if m[2]] == ["one", "two", "three"]),
    "im-refused": (on_a_mac([then(lambda a: a.mac.refuse.update({"message/text": [500, "Messages is busy", 99]}), "is busy"), texts(TO_TOM, "say:hi"), ["until", "failed"], ask("send_message", user_id=TOM, text="me"), then(lambda a: a.mac.refuse.clear(), "is well"), ask("send_message", user_id=TOM, text="me")]),
                   lambda a: on_mac(a) == ["hi", "hi", "hi", "me", "me"] and [x["ok"] for cmd, x in a["answers"] if cmd == "send_message"] == [False, True] and any("Not sent to Tom Made: Messages is busy." in line for line in a["log"])),
    # Python's starts again and again, its runner having ended.
    "im-no-server": (on_a_mac([["is", "needs-you"], ask("chat_history", user_id=TOM), ask("guilds")], how={"env": {"IMESSAGE_SERVER_1": "ftp://no"}, "state": "needs-you"}), lambda a: a["code"] == 0 and not a["did"] and "No BlueBubbles server" in a["state"]["detail"]),
    "im-no-password": (on_a_mac([["is", "needs-you"], ask("guilds")], how={"env": {"IMESSAGE_PASSWORD_1": ""}, "state": "needs-you"}), lambda a: a["code"] == 0 and not a["did"] and "password is not saved" in a["state"]["detail"]),
    "tg-no-proxy": (on_telegram([["is", "starting"], ["because", "could not be reached"]], how={"env": {"TELEGRAM_PROXY_1": "socks5://127.0.0.1:9"}, "state": "starting"}), lambda a: a["tg"].came == 0),
}


# ── WhatsApp, which the Rust app speaks to by itself ──────────────────────────
# The one in the tests is made up, but what goes through the air is not: whatsapp_there.py.
ZOE, THEO, FAR, ANA = "447711111111", "447700900123", "447733333333", "447700900555"
W_THEO, W_ANA, FIVE, W_FIVE = f"wa_{THEO}", f"wa_{ANA}", "120363045@g.us", "wag_120363045"
#: Who there is, and by what WhatsApp hides their number.
PEOPLE = [(ZOE, "Zoe", "9000"), (THEO, "Theo", "9001"), (FAR, "Who knows", "9002"), (ANA, "Ana", "9003")]
GROUPS = [{"id": FIVE, "subject": "Five a side", "people": [ZOE, THEO, ANA], "admins": [ANA]}]


def on_whatsapp(steps, how=None, **settings):
    how = {**(how or {}), "env": {"WHATSAPP_SPAWN_NODE": "true", "WHATSAPP_NUMBER_1": ZOE, **(how or {}).get("env", {})}}
    return {"whatsapp": {"burst_ms": 300, "min_send_gap_ms": 0, "max_send_gap_ms": 0, "quiet_hours": "0-0", **settings.pop("whatsapp", {})}, **settings}, {"wa": True, "files": {"cache/whatsapp_people/contacts_1.json": json.dumps({W_THEO: {"name": "Theo", "seen": 1}})}, **how}, steps


def writes(n, what, who=THEO, group=None, to=THEO, ago=1, **more):
    """A message on WhatsApp: words, or what there is in it. Written by `ZOE`, it is one of the account's own, from its phone."""
    key = {"remoteJid": group or f"{to if who == ZOE else who}@s.whatsapp.net", "id": n, "fromMe": who == ZOE, **({"participant": f"{who}@s.whatsapp.net"} if group else {})}
    return ["whats", {"say": {"key": key, "message": {"conversation": what} if isinstance(what, str) else what, "messageTimestamp": int(time.time()) - ago, **more}}]


def saw(a, what):
    """What WhatsApp saw the account do."""
    return [d for d in a["did"] if d.get("did") == what]


def wrote(a):
    return [(d["to"].split("@")[0], d["text"]) for d in saw(a, "sent") if d.get("text")]


def tells(a, what):
    return [e for e in a["events"] if e["t"] == what]


def says_so(a, words):
    return any(words in line for line in a["log"])


def shown(a):
    """How many pictures the model was given."""
    return sum("image_url" in json.dumps(b["sent"]) or "input_image" in json.dumps(b["sent"]) for b in a["asked"] if b.get("sent"))


def kinds(a, mine):
    """What was kept besides words, by who sent it."""
    return [b.get("kind", "") for _, _, by, _, b in a["chats"] if by == mine]


def spoke(a):
    """An Ogg file, sent as a voice note. Without ffmpeg (GitHub's Linux machines) there is none to send: in words, and why."""
    sent = saw(a, "sent")
    if not shutil.which("ffmpeg"):
        return [d.get("text") for d in sent] == ["hi"] and "ffmpeg" in json.dumps(a["log"])
    return [(d["voice"]["ptt"], d["voice"]["file"]["begins"]) for d in sent if d.get("voice")] == [(True, "4f676753")] and len(sent) == 1 and kinds(a, 1) == ["voice"]


def heard_it(a):
    return any("audio/transcriptions" in b["ask"] for b in a["asked"])


def by_its_proxy(a):
    """The line, and every file that came or went."""
    return wrote(a) == [(THEO, "hi")] and a["way"].went and set(a["way"].went) == {a["wa"].at} and len(saw(a, "at the door")) == len(a["way"].went)


def on_the_page(a):
    got = [r for _, r in a["answers"]]
    wrote_ = [(THEO, "hi"), (THEO, "me myself"), (THEO, "and this"), ("120363045", "all of you")]
    ok = [True, True, True, True, False, True, True, True, True, True, False, True, True]
    return (wrote(a) == wrote_ and [r["ok"] for r in got] == ok and [d["reacts"] for d in saw(a, "reacted")] == [["P1", "👍"], ["P1", ""]] and [d["quotes"] for d in saw(a, "sent") if d.get("text") == "and this"] == ["P1"]
            and [d["to"].split("@")[0] for d in saw(a, "sent") if d.get("picture")] == [THEO, "status"] and got[8]["group"]["people"] == 3 and len(saw(a, "group")) == 1)


WHATS = {
    # Two in a row are one thought, and a file beside them is looked at or heard.
    "wa-talk": (on_whatsapp([writes("T1", "hey"), writes("T2", "say:one\n\ntwo"), out(1), writes("T3", "say:lol\n[[REACT:👍]]"), out(2)], {"env": {"WHATSAPP_READ_RECEIPTS": "true"}}), lambda a: wrote(a) == [(THEO, "one\n\ntwo"), (THEO, "lol")] and [d["ids"] for d in saw(a, "read")] == [["T1", "T2"], ["T3"]] and len(saw(a, "composing")) == 2 and [e["text"] for e in tells(a, "msg")] == ["hey", "say:one\n\ntwo", "say:lol\n[[REACT:👍]]"] and len(tells(a, "sent")) == 2),
    "wa-files": (on_whatsapp([writes("F1", {"imageMessage": {"file": "{here}/one.png", "mimetype": "image/png", "caption": "say:nice one"}}), out(1), writes("F2", {"audioMessage": {"file": "{here}/voice.ogg", "mimetype": "audio/ogg; codecs=opus", "ptt": True, "seconds": 3}}), out(2), writes("F3", {"stickerMessage": {"file": "{here}/two.png", "mimetype": "image/webp"}}), out(3),
                             writes("F4", {"ephemeralMessage": {"message": {"viewOnceMessage": {"message": {"imageMessage": {"file": "{here}/two.png", "mimetype": "image/png"}}}}}}), out(4)]), lambda a: [w for _, w in wrote(a)][:1] == ["nice one"] and len(saw(a, "sent")) == 4 and shown(a) >= 3 and heard_it(a) and sorted(kinds(a, 0)) == ["photo", "photo", "sticker", "voice"]),
    "wa-changed": (on_whatsapp([writes("C1", "say:the old one"), writes("C2", {"protocolMessage": {"key": {"id": "C1"}, "editedMessage": {"conversation": "say:the new one"}}}), out(1), writes("C3", "say:never"), writes("C4", {"protocolMessage": {"key": {"id": "C3"}}}), writes("C5", "say:this"), out(2), writes("C6", {"protocolMessage": {"key": {"id": "C5"}}}), ["there-is", "deleted"]]), lambda a: wrote(a) == [(THEO, "the new one"), (THEO, "this")] and [e["mid"] for e in tells(a, "deleted")][-1:] == [WA("C5", W_THEO)]),
    "wa-hidden": (on_whatsapp([["whats", {"say": {"key": {"remoteJid": "9001@lid", "id": "H1"}, "message": {"conversation": "say:with my number"}}}], out(1), ["whats", {"say": {"key": {"remoteJid": "9001@lid", "id": "H2"}, "message": {"conversation": "say:without it"}, "quiet": True}}], out(2), ["whats", {"say": {"key": {"remoteJid": "9002@lid", "id": "H3"}, "message": {"conversation": "say:no"}, "quiet": True}}],
                              ["whats", {"say": {"key": {"remoteJid": FIVE, "id": "H4", "participant": "9003@lid"}, "message": {"extendedTextMessage": {"text": "@9000 say:me?", "contextInfo": {"mentionedJid": ["9000@lid"]}}}}}], out(3)]), lambda a: wrote(a) == [(THEO, "with my number"), (THEO, "without it"), ("120363045", "me?")] and not any("say:no" in json.dumps(c) for c in a["chats"])),
    "wa-own": (on_whatsapp([writes("O1", "my own words", ZOE, to=ANA), ["there-is", "sent"], writes("O2", "say:hi ana here", ANA), out(1), ask("chat_history", user_id=W_ANA)]), lambda a: wrote(a) == [(ANA, "hi ana here")] and [e["text"] for e in tells(a, "sent")][0] == "my own words" and [m["mine"] for m in a["answers"][0][1]["messages"]] == [True, False, True]),
    "wa-dropped": (on_whatsapp([writes("D1", "say:before"), out(1), ["whats", {"keep": True}], ["whats", {"drop": True}], ["is", "logged-out"], writes("D2", "say:while it was gone"), ["whats", {"keep": False}], ["is", "ready"], out(2)]), lambda a: wrote(a) == [(THEO, "before"), (THEO, "while it was gone")] and len(saw(a, "came in")) == 2 and says_so(a, "Connected again.")),
    "wa-unlinked": (on_whatsapp([["whats", {"unlink": True}], ["gone"]]), lambda a: a["code"] == 4 and a["state"]["state"] == "needs-you" and "Link it again on the Accounts page" in a["state"]["detail"] and not saw(a, "sent")),
    "wa-replaced": (on_whatsapp([["whats", {"replace": True}], ["is", "logged-out"]]), lambda a: a["state"]["detail"] == "The same link is being used somewhere else." and len(saw(a, "came in")) == 1),
    "wa-page": (on_whatsapp([writes("P1", "say:hi"), out(1), ask("chat_history", user_id=W_THEO), ask("send_message", user_id=W_THEO, text="me myself"), ask("react", user_id=W_THEO, mid=WA("P1", W_THEO), emoji="👍"), ask("react", user_id=W_THEO, mid=WA("P1", W_THEO), emoji="👍", remove=True), ask("react", user_id=W_THEO, mid="gone", emoji="👍"),
                            ask("send_message", user_id=W_THEO, text="and this", reply_to=WA("P1", W_THEO), files=[{"name": "d.png", "data": B64}]), ask("wa_state"), ask("wa_groups"), ask("wa_group", chat=W_FIVE), ask("wa_post_status", text="out today", picture="{here}/one.png"), ask("wa_post_status", text="again"), ask("send_message", user_id=W_FIVE, text="all of you"), ask("wa_group", chat=W_FIVE, leave=True)],
                           {"env": {"WHATSAPP_STATUS_POST": "true", "WHATSAPP_LEAVE_ON_REQUEST": "true"}}), on_the_page),
    "wa-call": (on_whatsapp([["whats", {"call": {"id": "CALL1", "from": THEO}}], out(1), ["whats", {"call": {"id": "CALL1", "from": THEO}}]]), lambda a: len(saw(a, "reject")) == 1 and [to for to, _ in wrote(a)] == [THEO] and len(tells(a, "call")) == 1),
    "wa-not-linked": (on_whatsapp([["gone"]], {"link": False, "state": "needs-you"}), lambda a: a["state"] == {**a["state"], "state": "needs-you", "detail": "It has not been linked to a phone yet. Link it on the Accounts page."} and not a["did"]),
    # Linked by the version before this one: the same device goes on, with the keys others were given for it.
    "wa-from-before": (on_whatsapp([writes("B1", "say:still you"), out(1)], {"before_rust": True}), lambda a: wrote(a) == [(THEO, "still you")] and len(saw(a, "came in")) == 1 and not saw(a, "linked")),
    "wa-socks": (on_whatsapp([writes("S1", {"imageMessage": {"file": "{here}/one.png", "mimetype": "image/png", "caption": "say:hi"}}), out(1), ask("send_message", user_id=W_THEO, files=[{"name": "d.png", "data": B64}])], {"way": "socks5"}), by_its_proxy),
    "wa-http-proxy": (on_whatsapp([writes("S1", "say:hi"), out(1)], {"way": "http"}), by_its_proxy),
    # What is set on the page, each as it isn't by itself.
    "wa-settings": (on_whatsapp([writes("N1", "say:who are you", FAR), out(1), writes("N2", "say:unasked", ANA, FIVE), out(2), ["whats", {"call": {"id": "CALL2", "from": THEO}}], out(3), ask("wa_post_status", text="x"), ask("wa_group", chat=W_FIVE, leave=True)],
                                whatsapp={"accept_unknown": True, "presence": {"online": True, "typing": False, "read_receipts": True}, "groups": {"only_when_named": False}, "calls": {"text": "busy"}}),
                    lambda a: wrote(a) == [(FAR, "who are you"), ("120363045", "unasked"), (THEO, "busy")] and saw(a, "available") and not saw(a, "composing") and len(saw(a, "read")) == 2 and len(saw(a, "reject")) == 1 and [r["reason"] for _, r in a["answers"]] == ["putting up statuses is switched off", "leaving groups is switched off"]),
    "wa-dry": (on_whatsapp([writes("Y1", "say:hi"), ["dried"], ask("send_message", user_id=W_THEO, text="me")], {"env": {"WHATSAPP_DRY_RUN": "true"}}), lambda a: not saw(a, "sent") and not saw(a, "composing") and not saw(a, "read") and says_so(a, "DRY RUN, not sent to Theo: hi") and a["answers"][0][1]["ok"] is False),
    "wa-voice": (on_whatsapp([writes("V1", "send me a voice note say:hi"), out(1)]), spoke),
    "wa-day": (on_whatsapp([["whats", {"say": {**m, "messageTimestamp": None}}] for m in json.loads((ROOT / "tests" / "fixtures" / "whatsapp_events.json").read_text(encoding="utf-8"))["messages"]] + [out(2)], {"env": {"WHATSAPP_TRIGGER": "Alicia, Ali"}}), lambda a: {to for to, _ in wrote(a)} == {THEO, "120363045"} and len(wrote(a)) == 2 and [b["text"] for *_, b in a["chats"]] == ["hey", "one of its own", "are you around?", "[voice note]", "parrot says hi", "Alicia what do you think", "parrot says hi"]
               and a["chats"][0][4]["reactions"] == [{"name": "👍", "count": 1, "mine": False}] and says_so(a, "Not answering 447733333333")),
}
ALONE.update(WHATS)


# ── In a Chrome of its own ────────────────────────────────────────────────────
# Rust has no runner for these: it drives Chrome itself. That is a real one here, on a site that is made up (reddit_there.py, x_there.py).

ALICE, BEA_R, LOU_R = "aliciamwwoff", "rd_bea_b", "rd_lou_l"


def in_chrome(steps, how=None, on="reddit", at="u/", **settings):
    how = {**(how or {}), "env": {f"{on.upper()}_SPAWN_NODE": "true", f"{on.upper()}_USERNAME_1": f"{at}{ALICE}", **(how or {}).get("env", {})}}
    return {on: {"min_send_gap_ms": 0, "max_send_gap_ms": 0, "max_sends_per_hour": 1000, **settings.pop(on, {})}, **settings}, {"on": on, "site": {"reddit": reddit_there, "x": x_there, "instagram": insta_there, "tiktok": tiktok_there}[on], **how}, [*steps, ["done", 0]]


def on_x(steps, how=None, **settings):
    return in_chrome(steps, how, "x", "@", **settings)


def chats(text, by="bea_b", **more):
    return ["site", {"say": [{"by": by, "text": text, **more}]}]


def there(what, n=1):
    return ["on there", what, n]


def went(a, what, *of):
    return [tuple(d.get(k) for k in of) for d in a["did"] if d["did"] == what]


RESTS = ["there", lambda a: time.sleep(1.5)]


def presses_on(who, words, emoji, **more):
    def there(a):
        m = next(m for m in a.answer(a.leave("chat_history", {"user_id": who}))["messages"] if m["text"] == words)
        a.answers.append(["react", a.answer(a.leave("react", {"user_id": who, "mid": m["mid"], "emoji": emoji, **more}))])
    return ["there", there]


def quotes(who, words, text, **more):
    def there(a):
        m = next(m for m in a.answer(a.leave("chat_history", {"user_id": who}))["messages"] if m["text"] == words)
        a.answers.append(["send_message", a.answer(a.leave("send_message", {"user_id": who, "text": text, "reply_to": m["mid"], **more}))])
    return ["there", there]


def says_under(a, n, *what):
    with a.site.moved:
        p = next(p for p in a.site.posts if p["id"] == insta_there.code(n))
        p["comments"].extend({"id": f"d{i}", "by": by, "text": text} for i, (by, text) in enumerate(what))
        a.site.changed()


def says_on(a, n, *what):
    with a.site.moved:
        next(p for p in a.site.posts if p["id"] == tiktok_there.number(n))["comments"].extend({"by": by, "text": text} for by, text in what)
        a.site.changed()


def again(a, chat):
    """As if it had last looked at what somebody posted yesterday."""
    at = a.folder / "cache" / "tiktok_people" / "contacts_1.json"
    all_ = json.loads(at.read_text(encoding="utf-8"))
    all_[chat]["posts_at"] -= 90000
    at.write_text(json.dumps(all_), encoding="utf-8")


def all_it_was_asked(a):
    did = [{k: v for k, v in d.items() if k != "file"} for d in a["did"]]
    got = {(w, i): r for i, (w, r) in enumerate(a["answers"])}
    ok = [r["ok"] for _, r in a["answers"]]
    of = lambda what: [r for (w, _), r in got.items() if w == what]
    return (did == [{"did": "send", "room": "!lou", "text": ""}, {"did": "send", "room": "!lou", "text": "me myself"}, {"did": "send", "room": "new:eve", "text": "hello eve"}, {"did": "react", "id": "e1", "emoji": "👍"}, {"did": "invite", "room": "!ida", "yes": True}, {"did": "follow", "who": "max_m"},
                    {"did": "upvote", "id": "1ab"}, {"did": "save", "id": "1ab"}, {"did": "comment", "post": "1ab", "under": "", "text": "so good"}, {"did": "comment", "post": "1ab", "under": "kk1", "text": "you too"}, {"did": "post", "to": "soup", "title": "My day", "text": "was\n\nfine"}]
            and a["did"][0]["file"].endswith(".png") and ok == [True] * 16 + [False, False, True] and [p["id"] for p in of("reddit_posts")[0]["posts"]] == ["1ab", "1ac"] and of("reddit_thread")[0]["comments"][0]["text"] == "nice" and [r["id"] for r in of("reddit_inbox")[0]["inbox"]] == ["kk1"]
            and [s["name"] for s in of("reddit_subs")[0]["subreddits"]] == ["soup", "cooking"] and of("reddit_out")[0]["used"] == {"upvotes": 1, "joins": 0, "follows": 0, "replies": 0, "comments": 2, "posts": 1} and a["chats"][1][4].get("reactions") == [{"name": "👍", "count": 1, "mine": True}])


def kills_its_chrome(a):
    """As when somebody closes the window, or it crashes."""
    port, at = next(a.folder.glob(f"config/*-{ALICE}-profile/DevToolsActivePort")).read_text().split()
    with socket.create_connection(("127.0.0.1", int(port))) as s:
        s.sendall(f"GET {at} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: bWFkZSB1cCBieSBtZSE9PQ==\r\n\r\n".encode())
        s.recv(4096)
        word = b'{"id":1,"method":"Browser.close"}'
        s.sendall(bytes([0x81, 0x80 | len(word)]) + bytes(4) + word)
        s.recv(4096)


CHROME = {
    # Two in a row, one while its chat is open and nothing marks it as new, and one with a picture.
    "rd-talk": (in_chrome([chats("say:hi there"), there("send"), chats("say:one more\nwith two lines"), there("send", 2), chats("", image="https://i.redd.it/cat.png"), there("send", 3)]),
                lambda a: went(a, "send", "room", "text")[:2] == [("!bea", "hi there"), ("!bea", "one more with two lines")] and shown(a) == 1 and [e["text"] for e in tells(a, "msg") if e["uid"] == BEA_R] == ["say:hi there", "say:one more with two lines", "[photo]"]
                and len(tells(a, "sent")) == 3 and a["who"]["karma"] == 1234 and a["who"]["picture"] and a["contacts"][BEA_R]["file"] and sorted(a["contacts"]) == ["rd_bea_b", "rd_lou_l", "rd_reddit", "rdg_grp"]),
    # A few at once from two people and in a group. Reddit's own is never answered, and what was there before it started neither.
    "rd-many": (in_chrome([["site", {"say": [{"by": "lou_l", "text": "first"}, {"by": "lou_l", "text": "say:for lou"}, {"by": "bea_b", "room": "!grp", "text": f"u/{ALICE} say:for all"}, {"by": "reddit", "text": "say:no"}]}], there("send", 2), chats("say:for bea"), there("send", 3)]),
                lambda a: sorted(went(a, "send", "room", "text")) == [("!bea", "for bea"), ("!grp", "for all"), ("!lou", "for lou")]),
    # Its inbox: each answer goes under what it answers, a stranger sees it, and nothing is answered twice or after two days.
    "rd-inbox": (in_chrome([["site", {"posts": [{"id": "1ab", "sub": "soup", "author": ALICE, "title": "My soup", "text": "is good"}], "comments": [{"id": "kk1", "post": "1ab", "author": "max_m", "text": "say:thanks max"}, {"id": "kk2", "post": "1ab", "author": "eve", "text": f"u/{ALICE} say:hi eve"}],
                                      "inbox": [{"id": "kk1", "post": "1ab", "by": "max_m", "text": "say:thanks max"}, {"id": "kk2", "post": "1ab", "by": "eve", "kind": "username mention", "text": f"u/{ALICE} say:hi eve"}, {"id": "kk0", "post": "1ab", "by": "old_one", "text": "say:no", "ago": 400000}]}], there("comment", 2), RESTS]),
                 lambda a: sorted(went(a, "comment", "post", "under", "text")) == [("1ab", "kk1", "thanks max"), ("1ab", "kk2", "hi eve")] and a["state"]["state"] == "ready"),
    # Only it can see what it says: everything public stops, its chats go on.
    "rd-hidden": (in_chrome([["site", {"hidden": "said", "posts": [{"id": "1ab", "sub": "soup", "author": "max_m", "title": "Soup", "text": "yes"}], "comments": [{"id": "kk1", "post": "1ab", "author": "max_m", "text": "say:one"}], "inbox": [{"id": "kk1", "post": "1ab", "by": "max_m", "text": "say:one"}]}], there("comment"),
                              ["because", "Reddit is hiding this account. What it just said is not there when signed out."], ["site", {"inbox": [{"id": "kk3", "post": "1ab", "by": "max_m", "text": "say:two"}]}], chats("say:still here"), there("send"), RESTS, ask("reddit_out")]),
                  lambda a: len(went(a, "comment")) == 1 and [e["what"] for e in tells(a, "attention")] == ["shadowbanned"] and a["answers"][0][1]["hidden"] is True),
    "rd-hidden-before": (in_chrome([["because", "Its profile is not there when signed out."]], {"state": "needs-you", "before": lambda s: s.tell(hidden=True)}), lambda a: says_so(a, "Everything public stays off.")),
    # Signed out, with a password for that: by itself, with the six digits of its key, or with a code out of its mail.
    "rd-sign-in": (in_chrome([chats("say:back"), there("send")], {"before": lambda s: s.tell(signed_in=False), "env": {"REDDIT_PASSWORD_1": reddit_there.PASSWORD}}), lambda a: went(a, "login", "name", "right") == [(ALICE, True)] and went(a, "send", "text") == [("back",)] and says_so(a, "Signed itself back in.")),
    "rd-digits": (in_chrome([], {"before": lambda s: s.tell(signed_in=False, asks_digits=True), "env": {"REDDIT_PASSWORD_1": reddit_there.PASSWORD, "REDDIT_TOTP_1": "JBSW Y3DP EHPK 3PXP"}}), lambda a: [len(d or "") for d, in went(a, "login", "digits")] == [0, 6]),
    "rd-code": (in_chrome([ask("reddit_code", code="424242"), ["is", "ready"]], {"state": "needs-code", "before": lambda s: s.tell(signed_in=False, asks_digits=reddit_there.DIGITS), "env": {"REDDIT_PASSWORD_1": reddit_there.PASSWORD}}), lambda a: went(a, "login", "digits")[1:] == [("424242",)] and [e["what"] for e in tells(a, "attention")] == ["code"]),
    "rd-wrong-password": (in_chrome([["gone"]], {"state": "needs-you", "before": lambda s: s.tell(signed_in=False), "env": {"REDDIT_PASSWORD_1": "no"}}), lambda a: a["code"] == 4 and a["state"]["detail"] == "Invalid username or password." and len(went(a, "login")) == 1),
    "rd-no-password": (in_chrome([["gone"]], {"state": "needs-you", "before": lambda s: s.tell(signed_in=False)}), lambda a: a["code"] == 4 and "no password was saved" in a["state"]["detail"]),
    "rd-never-signed-in": (in_chrome([["gone"]], {"state": "needs-you", "profile": False}), lambda a: a["code"] == 4 and "It has not been signed in yet" in a["state"]["detail"] and not a["site"].asked),
    "rd-bad-proxy": (in_chrome([["gone"]], {"state": "needs-you", "env": {"REDDIT_PROXY_1": "what is this"}}), lambda a: a["code"] == 4 and "proxy" in a["state"]["detail"] and not a["site"].asked),
    # A check that only a person can pass, and that one does.
    "rd-check": (in_chrome([["site", {"captcha": True}], ["is", "needs-you"], ["site", {"captcha": False}], ["is", "ready"]]), lambda a: [e["what"] for e in tells(a, "attention")] == ["captcha"]),
    # Told to slow down it waits and sends it later; told no, it leaves it.
    "rd-slower": (in_chrome([["site", {"says": [["send", "You're doing that too much. Try again in 5 minutes."]]}], chats("say:later"), there("refused"), there("send")]), lambda a: went(a, "send", "text") == [("later",)] and says_so(a, "minutes.") and not any((e["state"] or {}).get("state") == "failed" for e in tells(a, "state"))),
    "rd-refused": (in_chrome([["site", {"says": [["send", "This account has been suspended"]]}], chats("say:no"), there("refused"), RESTS, chats("say:yes", by="lou_l"), there("send")]), lambda a: went(a, "send", "text") == [("yes",)] and any((e["state"] or {}).get("state") == "failed" for e in tells(a, "state"))),
    "rd-dry": (in_chrome([chats("say:hi"), ["dried"], ask("send_message", user_id=BEA_R, text="me"), ask("reddit_post", title="T", text="x")], {"env": {"REDDIT_DRY_RUN": "true"}}), lambda a: not [d for d in a["did"] if d["did"] != "open"] and says_so(a, "DRY RUN, not sent to bea_b: hi") and [r["ok"] for _, r in a["answers"]] == [False, True]),
    # What the page asks for.
    "rd-page": (in_chrome([ask("chat_history", user_id="rd_lou_l"), ask("send_message", user_id="rd_lou_l", text="me myself", files=[{"name": "d.png", "data": B64}]), ask("send_message", user_id="rd_eve", text="hello eve"), presses_on("rd_lou_l", "See you then", "👍"),
                           ask("friends_pending"), ask("friend_accept", user_id="ida"), ask("friend_add", username="u/Max_M"), ask("reddit_posts", user_id="rd_max_m", n=2), ask("reddit_thread", url="https://www.reddit.com/r/soup/comments/1ab/x/"), ask("reddit_inbox"), ask("reddit_subs"),
                           ask("reddit_action", url="https://www.reddit.com/r/soup/comments/1ab/x/", action="upvote"), ask("reddit_action", url="https://www.reddit.com/r/soup/comments/1ab/x/", action="save"), ask("reddit_comment", url="https://www.reddit.com/r/soup/comments/1ab/x/", text="so good"), ask("reddit_comment", url="https://www.reddit.com/r/soup/comments/1ab/x/kk1/", text="you too"),
                           ask("reddit_post", title="My day", text="was\n\nfine", where="soup"), ask("reddit_post", title="No", text="x", where="elsewhere"), ask("reddit_action", url="https://evil.example/r/soup/comments/1ab/x/"), ask("reddit_out")],
                          {"before": lambda s: (s.rooms.update({"!ida": {**s.room("ida", "can we talk?", time.time()), "invite": True}}), s.tell(posts=[{"id": "1ab", "sub": "soup", "author": "max_m", "title": "Soup", "text": "yes"}, {"id": "1ac", "sub": "soup", "author": "max_m", "title": "More", "text": ""}], comments=[{"id": "kk1", "post": "1ab", "author": "eve", "text": "nice"}], inbox=[{"id": "kk1", "post": "1ab", "by": "eve", "text": "nice"}]))},
                          reddit={"subreddits": "r/Soup, cooking", "inbox": {"enabled": False}}), all_it_was_asked),
    # What it does by itself once it is switched on: an invitation, a comment where it takes part, joining, following, an upvote.
    "rd-by-itself": (in_chrome([there("invite"), there("comment"), there("join"), there("follow"), there("upvote")],
                               {"luck": [0.1], "before": lambda s: (s.rooms.update({"!ida": {**s.room("ida", "hi", time.time() - 99), "invite": True}}), s.tell(posts=[{"id": "1ab", "sub": "soup", "author": "max_m", "title": "say:good soup", "text": ""}, {"id": "1ad", "sub": "soup", "author": "shop", "title": "say:no", "text": "", "promoted": True}, {"id": "1ae", "sub": "soup", "author": "eve", "title": "say:no", "text": "", "score": 1}, {"id": "1af", "sub": "soup", "author": "eve", "title": "say:no", "text": "", "locked": True}, {"id": "1ag", "sub": "u_lou_l", "author": "lou_l", "title": "My cat", "text": ""}]))},
                               reddit={"subreddits": "soup", "accept_chat_invites": True, "comments": {"enabled": True}, "engage": {"join_subs": True, "follow_users": True, "upvote_theirs": True}}), lambda a: went(a, "invite", "room", "yes") == [("!ida", True)] and went(a, "comment", "post", "under")[0] == ("1ab", "") and went(a, "join", "who") == [("soup",)] and went(a, "upvote", "id") == [("1ag",)] and went(a, "follow", "who")[0][0] != "reddit"),
    # What it looks for isn't where it was: its card says what, until it is there again.
    "rd-moved": (in_chrome([["site", {"odd": "chats"}], then(lambda a: a.until(lambda: (a.file("reddit_state.json") or {}).get("site"), "what is missing", 60), "looks"), ["site", {"odd": ""}], then(lambda a: a.until(lambda: not (a.file("reddit_state.json") or {}).get("site"), "that it is back", 60), "looks")], {"slow": 0.003}, reddit={"reload_interval_ms": 0}), lambda a: a["state"] == {**a["state"], "state": "ready"}),
    "rd-closed": (in_chrome([then(kills_its_chrome, "kills"), ["gone"]]), lambda a: a["code"] == 3 and a["state"]["state"] == "logged-out"),
}


def all_x_was_asked(a):
    did = [{k: v for k, v in d.items() if k != "file"} for d in a["did"]]
    of = lambda what: [r for w, r in a["answers"] if w == what]
    at = lambda n: str(x_there.FIRST + n)
    right = [{"did": "send", "room": "500-601", "text": ""}, {"did": "send", "room": "500-601", "text": "me myself"}, {"did": "send", "room": "eve", "text": "hello eve"}, {"did": "react", "id": "e1", "emoji": "👍"}, {"did": "request", "room": "500-650", "yes": True}, {"did": "follow", "id": "max_m"},
             {"did": "like", "id": at(2)}, {"did": "repost", "id": at(2)}, {"did": "post", "texts": [f"look\n{x_there.link(2, 'max_m')}"], "files": 0}, {"did": "post", "texts": ["my day"], "files": 1}]
    bad = {"did": [d for d in did if did.count(d) > right.count(d)], "missing": [d for d in right if did.count(d) < right.count(d)], "ok": [r.get("ok") for _, r in a["answers"]], "posts": [p["id"] for p in of("x_posts")[0]["posts"]], "thread": [p["text"] for p in of("x_thread")[0]["posts"]], "mentions": [m["id"] for m in of("x_mentions")[0]["mentions"]], "out": of("x_out")[0].get("used")}
    fine = {"did": [], "missing": [], "ok": [True] * 17 + [False] * 3 + [True], "posts": [at(2), at(1)], "thread": ["yes", "and more"], "mentions": [at(5)], "out": {"likes": 1, "reposts": 1, "follows": 1, "replies": 0, "posts": 2}}
    if bad != fine:
        print("   ", bad)
    return bad == fine and of("x_follow")[1].get("already") is True and a["chats"][1][4].get("reactions") == [{"name": "👍", "count": 1, "mine": True}]


def far_up(a):
    """All that was said, in its order, though the page only ever has a part of it."""
    got = [m["text"] for m in a["answers"][0][1]["messages"]]
    return got == [f"line {i}" for i in range(40 - len(got), 40)] and len(got) > 15


X_POSTS = [x_there.post(1, "max_m", "Soup", ago=300, pinned=True), x_there.post(2, "max_m", "yes", ago=200), x_there.post(3, "max_m", "and more", under=x_there.post(2, "", "")["id"], to=["eve"]), x_there.post(4, "eve", "nice", under=x_there.post(2, "", "")["id"], to=["max_m"]), x_there.post(5, "eve", f"hey @{ALICE} hi")]

ON_X = {
    "x-talk": (on_x([chats("say:hi 😂 there"), there("send"), chats("say:one more\nwith two lines"), there("send", 2), chats("", image="https://pbs.twimg.com/media/cat.png"), there("send", 3)]),
               lambda a: went(a, "send", "text")[:2] == [("hi 😂 there",), ("one more with two lines",)] and shown(a) == 1 and [e["text"] for e in tells(a, "msg") if e["uid"] == "x_bea_b"] == ["say:hi 😂 there", "say:one more with two lines", "[photo]"]
               and len(tells(a, "sent")) == 3 and a["who"]["followers"] == 1200 and a["who"]["picture"] and a["contacts"]["x_bea_b"]["file"] and sorted(a["contacts"]) == ["x_bea_b", "x_grok", "x_lou_l", "xg_1700000000000000077"]),
    # A few at once from two people and in a group. X's own is never answered, and what was there before it started neither.
    "x-many": (on_x([["site", {"say": [{"by": "lou_l", "text": "first"}, {"by": "lou_l", "text": "say:for lou"}, {"by": "bea_b", "room": "1700000000000000077", "text": f"@{ALICE} say:for all"}, {"by": "grok", "text": "say:no"}]}], there("send", 2), chats("say:for bea"), there("send", 3)]),
               lambda a: sorted(went(a, "send", "text")) == [("for all",), ("for bea",), ("for lou",)] and {r for r, in went(a, "send", "room")} >= {"1700000000000000077", "500-601"}),
    # More was said than is on the page at once.
    "x-far": (on_x([ask("chat_history", user_id="x_lou_l", limit=100)], {"before": lambda s: s.rooms["500-601"].update(messages=[s.message("lou_l" if i % 3 else ALICE, f"line {i}", time.time() - 9000 + i * 60) for i in range(40)])}), far_up),
    # What is said to it in public: what was there already is only noted, a stranger who doesn't name it is left alone, and each answer
    # goes under the one it answers, though the one that answers stands above it.
    "x-mentions": (on_x([then(lambda a: a.until(lambda: a.config("../cache/x_people/mentions_1.json"), "that it noted them"), "looks"), ["site", {"posts": [x_there.post(21, "max_m", f"@{ALICE} say:thanks max", under=x_there.post(20, "", "")["id"], to=[ALICE]), x_there.post(22, "eve", "say:no", under=x_there.post(20, "", "")["id"])]}], there("reply"), RESTS],
                        {"before": lambda s: s.tell(posts=[x_there.post(19, "old_one", f"@{ALICE} say:no"), x_there.post(20, ALICE, "My soup")])}, x={"mentions": {"enabled": True, "per_hour": 9}}),
                   lambda a: went(a, "reply", "id", "text") == [(str(x_there.FIRST + 21), "thanks max")] and a["state"]["state"] == "ready"),
    # Signed out, with a password for that: a step at a time, and never twice.
    "x-sign-in": (on_x([chats("say:back"), there("send")], {"before": lambda s: s.tell(signed_in=False), "env": {"X_PASSWORD_1": x_there.PASSWORD}}), lambda a: went(a, "login", "step", "right") == [("name", True), ("password", True)] and went(a, "send", "text") == [("back",)] and says_so(a, "Signed itself back in.")),
    "x-digits": (on_x([], {"before": lambda s: s.tell(signed_in=False, asks_digits=True), "env": {"X_PASSWORD_1": x_there.PASSWORD, "X_TOTP_1": "JBSW Y3DP EHPK 3PXP"}}), lambda a: [s for s, in went(a, "login", "step")] == ["name", "password", "digits"] and len(went(a, "login", "says")[2][0]) == 6),
    "x-email": (on_x([], {"before": lambda s: s.tell(signed_in=False, asks_email="a@b.example"), "env": {"X_PASSWORD_1": x_there.PASSWORD, "X_EMAIL_1": "a@b.example"}}), lambda a: went(a, "login", "step", "right") == [("name", True), ("email", True), ("password", True)]),
    "x-code": (on_x([ask("x_code", code="424242"), ["is", "ready"]], {"state": "needs-code", "before": lambda s: s.tell(signed_in=False, asks_digits=x_there.DIGITS), "env": {"X_PASSWORD_1": x_there.PASSWORD}}), lambda a: went(a, "login", "step", "says")[2:] == [("digits", "424242")] and [e["what"] for e in tells(a, "attention")] == ["code"]),
    "x-wrong-password": (on_x([["gone"]], {"state": "needs-you", "before": lambda s: s.tell(signed_in=False), "env": {"X_PASSWORD_1": "no"}}), lambda a: a["code"] == 4 and "Wrong password!" in a["state"]["detail"] and len(went(a, "login")) == 2),
    "x-no-password": (on_x([["gone"]], {"state": "needs-you", "before": lambda s: s.tell(signed_in=False)}), lambda a: a["code"] == 4 and "no password was saved" in a["state"]["detail"]),
    "x-locked": (on_x([["gone"]], {"state": "needs-you", "before": lambda s: s.tell(signed_in=False, locked=True), "env": {"X_PASSWORD_1": x_there.PASSWORD}}), lambda a: a["code"] == 4 and "X has locked this account" in a["state"]["detail"] and not went(a, "login")),
    "x-never-signed-in": (on_x([["gone"]], {"state": "needs-you", "profile": False}), lambda a: a["code"] == 4 and "It has not been signed in yet" in a["state"]["detail"] and not a["site"].asked),
    "x-check": (on_x([["site", {"captcha": True}], ["is", "needs-you"], ["site", {"captcha": False}], ["is", "ready"]]), lambda a: [e["what"] for e in tells(a, "attention")] == ["captcha"]),
    "x-slower": (on_x([["site", {"says": [["send", "Rate limit exceeded."]]}], chats("say:later"), there("refused"), there("send")]), lambda a: went(a, "send", "text") == [("later",)] and says_so(a, "minutes.") and not any((e["state"] or {}).get("state") == "failed" for e in tells(a, "state"))),
    "x-refused": (on_x([["site", {"says": [["send", "You cannot send messages to this user."]]}], chats("say:no"), there("refused"), RESTS, chats("say:yes", by="lou_l"), there("send")]), lambda a: went(a, "send", "text") == [("yes",)] and any((e["state"] or {}).get("state") == "failed" for e in tells(a, "state"))),
    "x-dry": (on_x([chats("say:hi"), ["dried"], ask("send_message", user_id="x_bea_b", text="me"), ask("x_post", text="x"), ask("x_action", url=x_there.link(2), action="like")], {"env": {"X_DRY_RUN": "true"}}), lambda a: not [d for d in a["did"] if d["did"] != "open"] and says_so(a, "DRY RUN, not sent to bea_b: hi") and [r["ok"] for _, r in a["answers"]] == [False, True, True]),
    # What the page asks for.
    "x-page": (on_x([ask("chat_history", user_id="x_lou_l"), ask("send_message", user_id="x_lou_l", text="me myself", files=[{"name": "d.png", "data": B64}]), ask("send_message", user_id="x_eve", text="hello eve"), presses_on("x_lou_l", "See you then", "👍"),
                     ask("friends_pending"), ask("friend_accept", user_id="ida"), ask("friend_add", username="@Max_M"), ask("x_follow", username="eve"), ask("x_follow", username="eve"), ask("x_posts", user_id="x_max_m"), ask("x_thread", url=x_there.link(3, "max_m")), ask("x_mentions"),
                     ask("x_action", url=x_there.link(2, "max_m"), action="like"), ask("x_action", url=x_there.link(2, "max_m"), action="like"), ask("x_action", url=x_there.link(2, "max_m"), action="repost"), ask("x_action", url=x_there.link(2, "max_m"), action="quote", text="look"), ask("x_post", text="my day", images=["{here}/two.png"]), ask("x_post", text="no", images=["{here}/gone.png"]),
                     ask("x_action", url="https://evil.example/a/status/12345678", action="like"), ask("x_follow", username="shut_one"), ask("x_out")],
                    {"before": lambda s: (s.rooms.update({"500-650": s.room(["ida"], "can we talk?", time.time(), invite=True)}), s.tell(posts=X_POSTS, shut=["shut_one"], follows=["eve"]))}), all_x_was_asked),
    # What it does by itself once it is switched on.
    "x-by-itself": (on_x([there("request"), there("follow"), there("like", 2), there("repost")], {"luck": [0.1], "before": lambda s: (s.rooms.update({"500-650": s.room(["ida"], "hi", time.time() - 99, invite=True)}), s.tell(followers=["new_one", "eve"], follows=["eve"], posts=[x_there.post(31, "lou_l", "My cat"), x_there.post(2, "max_m", "yes")]), s.tell(say=[{"by": "bea_b", "text": "look", "link": x_there.link(2, "max_m")}]))},
                         x={"accept_message_requests": True, "engage": {"like_sent": True, "follow_back": True, "like_theirs": True, "repost_theirs": True}}),
                    lambda a: went(a, "request", "room", "yes") == [("500-650", True)] and went(a, "follow", "id") == [("new_one",)] and sorted(went(a, "like", "id")) == [(str(x_there.FIRST + n),) for n in (2, 31)] and went(a, "repost", "id") == [(str(x_there.FIRST + 31),)]),
    # Careful: it still answers, and does nothing in public, whatever is switched on.
    "x-careful": (on_x([chats("say:hi", link=x_there.link(2, "max_m")), there("send"), RESTS, ask("x_out")], {"luck": [0.1], "before": lambda s: s.tell(followers=["new_one"], posts=[x_there.post(2, "max_m", "yes"), x_there.post(19, "old_one", f"@{ALICE} say:no")])},
                       x={"accept_message_requests": True, "mentions": {"enabled": True}, "engage": {"like_sent": True, "follow_back": True, "like_theirs": True, "repost_theirs": True}}, bot={"conservative": {"enabled": True}}),
                  lambda a: {d["did"] for d in a["did"]} == {"send"} and says_so(a, "Careful mode is on")),
    "x-moved": (on_x([["site", {"odd": "chats"}], then(lambda a: a.until(lambda: (a.file("x_state.json") or {}).get("site"), "what is missing", 60), "looks"), ["site", {"odd": ""}], then(lambda a: a.until(lambda: not (a.file("x_state.json") or {}).get("site"), "that it is back", 60), "looks")], {"slow": 0.003}, x={"reload_interval_ms": 0}), lambda a: a["state"] == {**a["state"], "state": "ready"}),
    "x-closed": (on_x([then(kills_its_chrome, "kills"), ["gone"]]), lambda a: a["code"] == 3 and a["state"]["state"] == "logged-out"),
}
CHROME.update(ON_X)


def on_insta(steps, how=None, **settings):
    return in_chrome(steps, how, "instagram", "@", **settings)


def whom(a, kind):
    """Who it was handed something public of this kind about, as far as the answers say."""
    return [d for d in a["did"] if d["did"] == kind]


def all_insta_was_asked(a):
    did = [{k: v for k, v in d.items() if k not in ("file", "quote")} for d in a["did"]]
    of = lambda what: [r for w, r in a["answers"] if w == what]     # noqa: E731
    at = insta_there.code
    right = [{"did": "send", "room": "100770001", "text": ""}, {"did": "send", "room": "100770001", "text": "me myself"}, {"did": "send", "room": "eve.x", "text": "hello eve"}, {"did": "react", "id": "e1", "emoji": "🍜"}, {"did": "react", "id": "e1", "emoji": "🍜"}, {"did": "request", "room": "100770050", "yes": True}, {"did": "follow", "id": "max.m"},
             {"did": "like", "id": at(2)}, {"did": "save", "id": at(2)}, {"did": "comment", "id": at(2), "text": "so good"}, {"did": "note", "text": "soup day"}, {"did": "story", "id": "31000001", "text": "nice one"}]
    bad = {"did": [d for d in did if d not in right], "missing": [d for d in right if d not in did], "ok": [r.get("ok") for _, r in a["answers"]], "posts": [(p["id"], p["pinned"]) for p in of("insta_posts")[0]["posts"]], "stories": [of("insta_stories")[0]["story"], [s["id"] for s in of("insta_story")[0]["seen"]]],
           "already": [r.get("already") for r in of("insta_follow") + of("insta_action")], "out": of("insta_out")[0].get("used"), "reactions": [r["reactions"] for r in of("react")], "facts": of("insta_fetch")[0]["facts"]}
    fine = {"did": [], "missing": [], "ok": [True] * 20 + [False] * 4 + [True], "posts": [(at(1), True), (at(2), False), (at(4), False)], "stories": [True, ["31000001", "31000002"]], "already": [None, True, None, None, True, None, None, None, None], "out": {"likes": 1, "comments": 1, "reels": 0, "posts": 0, "stories": 0, "story_replies": 1},
            "reactions": [[{"name": "🍜", "count": 1, "mine": True}], []], "facts": {"author": "max.m", "caption": "yes"}}
    if bad != fine:
        print("   ", bad)
    return bad == fine and next(d for d in a["did"] if d.get("text") == "me myself")["quote"] == "See you then"


def says_it_all(a):
    """What it was shown and heard of what somebody sent, and what was only said in words."""
    asked = json.dumps(a["asked"], ensure_ascii=False)
    return shown(a) == 1 and all(w in asked for w in ("[shared a reel: https://www.instagram.com/reel/", "[tapped the heart]", "[answering your story] that one")) and "[sent a photo]" not in asked


I_POSTS = [insta_there.post(1, "max.m", "Soup", pinned=True), insta_there.post(2, "max.m", "yes", comments=[("eve.x", "nice")]), insta_there.post(3, "eve.x", "and more", reel=True), insta_there.post(4, "max.m", "a reel", reel=True), insta_there.post(5, "bea_b", "soup in a pan", reel=True)]
I_STORIES = {"max.m": [{"id": "31000001", "words": "my lunch"}, {"id": "31000002", "video": True}]}

ON_INSTA = {
    "ig-talk": (on_insta([chats("say:hi 😂 there"), there("send"), chats("say:one more\nwith two lines"), there("send", 2), chats("", image=f"{insta_there.CDN}/cat.jpg"), there("send", 3)]),
                lambda a: went(a, "send", "text")[:2] == [("hi 😂 there",), ("one more\nwith two lines",)] and shown(a) == 1 and [e["text"] for e in tells(a, "msg") if e["uid"] == "ig_bea_b"][:2] == ["say:hi 😂 there", "say:one more\nwith two lines"] and len(tells(a, "sent")) == 3
                and a["who"]["followers"] == 1200 and a["who"]["picture"] and {k: a["contacts"]["ig_bea_b"].get(k) for k in ("name", "bio", "verified", "followers")} == {"name": "Bea", "bio": "I am bea_b", "verified": True, "followers": 1200} and a["contacts"]["ig_bea_b"]["file"] and sorted(a["contacts"]) == ["ig_bea_b"]),
    # A few at once, in a group too. Instagram's own is never answered, and what was there before it started neither.
    "ig-many": (on_insta([["site", {"say": [{"by": "lou.l", "text": "first"}, {"by": "lou.l", "text": "say:for lou"}, {"by": "bea_b", "room": "100770002", "text": "Zoé say:for all"}, {"by": "meta ai", "text": "say:no"}]}], there("send", 2), chats("say:for bea"), there("send", 3)]),
                lambda a: sorted(went(a, "send", "text")) == [("for all",), ("for bea",), ("for lou",)] and {r for r, in went(a, "send", "room")} >= {"100770002", "100770001"} and sorted(a["contacts"]) == ["ig_bea_b", "ig_lou-l", "igg_100770002"]),
    # In a group only when its name is said, as a word of its own.
    "ig-group": (on_insta([["site", {"say": [{"by": "bea_b", "room": "100770002", "text": "say:no alicias"}]}], RESTS, ["site", {"say": [{"by": "lou.l", "room": "100770002", "text": "Alicia? say:yes"}]}], there("send")], instagram={"trigger": ""}, bot={"trigger": "alicia, ali"}), lambda a: [t for t, in went(a, "send", "text")][0].endswith("yes") and len(went(a, "send")) == 1),
    # What can be in a message besides words.
    "ig-sees": (on_insta([["site", {"say": [{"by": "bea_b", "text": "❤️"}, {"by": "bea_b", "link": insta_there.link(4, "reel"), "title": "a reel"}, {"by": "bea_b", "text": "say:seen", "image": f"{insta_there.CDN}/cat.jpg"}]}], there("send")]), lambda a: went(a, "send", "text") == [("seen",)] and shown(a) == 1 and "[shared a reel: https://www.instagram.com/reel/" in json.dumps(a["asked"]) and "[tapped the heart]" in json.dumps(a["asked"])),
    "ig-hears": (on_insta([chats("", voice=f"{insta_there.CDN}/a.m4a"), RESTS, RESTS]), lambda a: any("transcriptions" in x["ask"] for x in a["asked"])),
    # An older build of its page, where the rows are marked and the whole chat is one article.
    "ig-rows": (on_insta([chats("say:hi"), there("send"), quotes("ig_bea_b", "say:hi", "me"), presses_on("ig_bea_b", "say:hi", "🍜")], {"before": lambda s: s.tell(odd="rows")}), lambda a: went(a, "send", "text", "quote") == [("hi", ""), ("me", "say:hi")] and went(a, "react", "emoji") == [("🍜",)]),
    # More was said than is on the page at once.
    "ig-far": (on_insta([ask("chat_history", user_id="ig_lou-l", limit=100)], {"before": lambda s: s.rooms["100770001"].update(messages=[s.message("lou.l" if i % 3 else ALICE, f"line {i}", time.time() - 9000 + i * 60) for i in range(40)])}), far_up),
    # Signed out, with a password for that: by itself, with the six digits of its key, or with a code out of its mail.
    "ig-sign-in": (on_insta([chats("say:back"), there("send")], {"before": lambda s: s.tell(signed_in=False), "env": {"INSTAGRAM_PASSWORD_1": insta_there.PASSWORD}}), lambda a: went(a, "login", "step", "right") == [("password", True)] and went(a, "send", "text") == [("back",)] and says_so(a, "Signed itself back in.")),
    "ig-digits": (on_insta([], {"before": lambda s: s.tell(signed_in=False, asks_digits=True), "env": {"INSTAGRAM_PASSWORD_1": insta_there.PASSWORD, "INSTAGRAM_TOTP_1": "JBSW Y3DP EHPK 3PXP"}}), lambda a: [s for s, in went(a, "login", "step")] == ["password", "digits"] and len(went(a, "login", "says")[1][0]) == 6),
    "ig-code": (on_insta([ask("insta_code", code="424242"), ["is", "ready"]], {"state": "needs-code", "before": lambda s: s.tell(signed_in=False, asks_digits=insta_there.DIGITS), "env": {"INSTAGRAM_PASSWORD_1": insta_there.PASSWORD}}), lambda a: went(a, "login", "step", "says")[1:] == [("digits", "424242")] and [e["what"] for e in tells(a, "attention")] == ["code"]),
    "ig-wrong-password": (on_insta([["gone"]], {"state": "needs-you", "before": lambda s: s.tell(signed_in=False), "env": {"INSTAGRAM_PASSWORD_1": "no"}}), lambda a: a["code"] == 4 and "your password was incorrect" in a["state"]["detail"] and len(went(a, "login")) == 1),
    "ig-no-password": (on_insta([["gone"]], {"state": "needs-you", "before": lambda s: s.tell(signed_in=False)}), lambda a: a["code"] == 4 and "no password was saved" in a["state"]["detail"]),
    "ig-shut": (on_insta([["gone"]], {"state": "needs-you", "before": lambda s: s.tell(signed_in=False, shut=True), "env": {"INSTAGRAM_PASSWORD_1": insta_there.PASSWORD}}), lambda a: a["code"] == 4 and "suspended" in a["state"]["detail"] and not went(a, "login")),
    "ig-never-signed-in": (on_insta([["gone"]], {"state": "needs-you", "profile": False}), lambda a: a["code"] == 4 and "It has not been signed in yet" in a["state"]["detail"] and not a["site"].asked),
    "ig-check": (on_insta([["site", {"captcha": True}], ["is", "needs-you"], ["site", {"captcha": False}], ["is", "ready"]]), lambda a: [e["what"] for e in tells(a, "attention")] == ["captcha"]),
    "ig-slower": (on_insta([["site", {"says": [["send", "Try Again Later. We restrict certain activity to protect our community."]]}], chats("say:later"), there("refused"), there("send")]), lambda a: went(a, "send", "text") == [("later",)] and says_so(a, "minutes.") and not any((e["state"] or {}).get("state") == "failed" for e in tells(a, "state"))),
    "ig-refused": (on_insta([["site", {"says": [["send", "This message goes against our Community Guidelines"]]}], chats("say:no"), there("refused"), RESTS, chats("say:yes", by="lou.l"), there("send")]), lambda a: went(a, "send", "text") == [("yes",)] and any((e["state"] or {}).get("state") == "failed" for e in tells(a, "state"))),
    "ig-dry": (on_insta([chats("say:hi"), ["dried"], ask("send_message", user_id="ig_bea_b", text="me"), ask("insta_post", file="{here}/one.png", caption="x"), ask("insta_action", url=insta_there.link(2), action="like"), ask("insta_note", text="x")], {"env": {"INSTAGRAM_DRY_RUN": "true"}}),
               lambda a: not [d for d in a["did"] if d["did"] != "open"] and says_so(a, "DRY RUN, not sent to Bea: hi") and [r["ok"] for _, r in a["answers"]] == [False, True, True, True]),
    # What the page asks for.
    "ig-page": (on_insta([ask("chat_history", user_id="ig_lou-l"), quotes("ig_lou-l", "See you then", "me myself", files=[{"name": "d.png", "data": B64}]), ask("send_message", user_id="ig_eve-x", text="hello eve"), presses_on("ig_lou-l", "See you then", "🍜"), presses_on("ig_lou-l", "See you then", "🍜", remove=True),
                          ask("friends_pending"), ask("friend_accept", user_id="ida"), ask("insta_follow", username="@Max.M"), ask("insta_follow", username="bea_b"), ask("insta_posts", user_id="ig_max-m"), ask("insta_stories", user_id="ig_max-m"), ask("insta_story", user_id="ig_max-m"), ask("insta_story", user_id="ig_max-m", action="reply", text="nice one"),
                          ask("insta_action", url=insta_there.link(2), action="like"), ask("insta_action", url=insta_there.link(2), action="like"), ask("insta_action", url=insta_there.link(2), action="save"), ask("insta_action", url=insta_there.link(2), action="comment", text="so good"), ask("insta_note", text="soup day"), ask("insta_fetch", url=insta_there.link(2)), ask("chat_history", user_id="igg_100770002"),
                          ask("insta_action", url="https://evil.example/p/DMsoup0002/", action="like"), ask("insta_follow", username="shut_one"), ask("insta_story", user_id="ig_lou-l"), ask("insta_action", url=insta_there.link(77), action="like"), ask("insta_out")],
                         {"before": lambda s: (s.rooms.update({"100770050": s.room(["ida"], "can we talk?", time.time(), invite=True)}), s.tell(posts=I_POSTS, stories=I_STORIES, follows=["bea_b"]))}), all_insta_was_asked),
    # Its own posts and its story, and what a window for a new post does when Instagram doesn't take it.
    "ig-posts": (on_insta([ask("insta_post", file="{here}/one.png", caption="my day"), ask("insta_post", file="{here}/two.png", **{"as": "story"}), ask("insta_post", file="{here}/gone.png", caption="no"), ask("insta_post", file="{here}/two.png", caption="two"), ask("insta_post", file="{here}/two.png", caption="three"), ask("insta_out"), chats("say:still here"), there("send")],
                          {"before": lambda s: s.tell(posts=[insta_there.post(9, ALICE, "pinned", pinned=True)])}, instagram={"posting": {"per_day": 2}}),
                 lambda a: [(d["text"], d["file"]) for d in whom(a, "post")] == [("my day", "one.png"), ("two", "two.png")] and [d["file"] for d in whom(a, "put up")] == ["two.png"] and [r["ok"] for _, r in a["answers"]] == [True, True, False, True, False, True] and a["answers"][0][1]["url"].startswith("https://www.instagram.com/p/") and a["answers"][5][1]["used"]["posts"] == 2 and went(a, "send", "text") == [("still here",)]),
    # What people say under its posts: what was there already is only noted, and each answer goes under the one it answers.
    "ig-comments": (on_insta([then(lambda a: a.until(lambda: a.config("../cache/instagram_people/comments_1.json"), "that it noted them"), "looks"), then(lambda a: says_under(a, 20, ("max.m", "say:thanks max"), (ALICE, "say:no")), "says"), there("comment"), RESTS],
                             {"before": lambda s: s.tell(posts=[insta_there.post(20, ALICE, "My soup", comments=[("old_one", "say:no")])])}, instagram={"comments": {"enabled": True, "per_hour": 9}}), lambda a: went(a, "comment", "id", "text") == [(insta_there.code(20), "@max.m thanks max")] and a["state"]["state"] == "ready"),
    # What it does by itself once it is switched on.
    "ig-by-itself": (on_insta([there("request"), there("like"), there("comment"), there("story"), there("note"), there("follow"), there("let in")],
                              {"luck": [0.1], "before": lambda s: (s.rooms.update({"100770050": s.room(["ida"], "hi", time.time() - 99, invite=True)}), s.tell(followers=["new_one", "eve.x"], follows=["eve.x"], asks=["shy_one"], posts=I_POSTS, stories={"bea_b": [{"id": "31000009", "words": "my lunch"}]}), s.tell(say=[{"by": "bea_b", "text": "look", "link": insta_there.link(2)}]))},
                              instagram={"accept_message_requests": True, "accept_follow_requests": True, "follow_back": True, "stories": {"watch": True, "reply": True}, "notes": {"enabled": True}, "engage": {"like_sent": True, "comment_sent": True}}),
                     lambda a: went(a, "request", "room", "yes") == [("100770050", True)] and {i for i, in went(a, "follow", "id")} <= {"new_one", "shy_one"} and ("new_one",) in went(a, "follow", "id") and went(a, "let in", "id") == [("shy_one",)] and insta_there.code(2) in [i for i, in went(a, "like", "id")] and went(a, "comment", "id") == [(insta_there.code(2),)] and went(a, "story", "id")[0] == ("31000009",) and a["contacts"]["ig_bea_b"]["story_seen"] == "story_bea_b_31000009"),
    # Reels: some watched, and its chats go first.
    "ig-reels": (on_insta([ask("insta_reels"), chats("say:in between"), there("send"), then(lambda a: a.until(lambda: a.config("../cache/instagram_people/seen_1.json"), "what it watched", 60), "looks")], {"slow": 0.02, "luck": [0.05], "before": lambda s: s.tell(posts=I_POSTS)}, instagram={"reels": {"minutes": 3, "like_percent": 100}}),
                 lambda a: went(a, "send", "text") == [("in between",)] and {i for i, in went(a, "like", "id")} <= {insta_there.code(n) for n in (3, 4, 5)} and len(went(a, "like")) >= 1 and says_so(a, "Reels: ")),
    # They ring, which Instagram's website can't pick up; and nobody sees that it is there at night.
    "ig-rings": (on_insta([["site", {"calling": ["lou.l"]}], chats("say:hi", by="lou.l"), there("send"), ["there-is", "call"], then(lambda a: (a.site.calling.clear(), a.site.tell()), "stops ringing"), then(lambda a: a.until(lambda: any(e["t"] == "call" and not e["call"] for e in a.events), "that it stopped"), "looks")]), lambda a: went(a, "send", "text") == [("hi",)] and [bool(e["call"]) for e in tells(a, "call") if e["uid"] == "ig_lou-l"] == [True, False]),
    # Careful: nothing public. An answer to a story is only seen by whose it is.
    "ig-careful": (on_insta([chats("say:hi", link=insta_there.link(2)), there("send"), there("story"), RESTS, ask("insta_out")], {"luck": [0.1], "before": lambda s: s.tell(followers=["new_one"], posts=I_POSTS, stories={"bea_b": [{"id": "31000009"}]})},
                            instagram={"accept_message_requests": True, "follow_back": True, "stories": {"reply": True}, "reels": {"enabled": True}, "notes": {"enabled": True}, "comments": {"enabled": True}, "engage": {"like_sent": True, "comment_sent": True, "like_theirs": True}}, bot={"conservative": {"enabled": True}}), lambda a: {d["did"] for d in a["did"]} == {"send", "story"} and says_so(a, "Careful mode is on")),
    "ig-moved": (on_insta([["site", {"odd": "chats"}], then(lambda a: a.until(lambda: (a.file("insta_state.json") or {}).get("site"), "what is missing", 60), "looks"), ["site", {"odd": ""}], then(lambda a: a.until(lambda: not (a.file("insta_state.json") or {}).get("site"), "that it is back", 60), "looks")], {"slow": 0.003}, instagram={"reload_interval_ms": 0}), lambda a: a["state"] == {**a["state"], "state": "ready"}),
    "ig-closed": (on_insta([then(kills_its_chrome, "kills"), ["gone"]]), lambda a: a["code"] == 3 and a["state"]["state"] == "logged-out"),
}
CHROME.update(ON_INSTA)


def on_tik(steps, how=None, **settings):
    return in_chrome(steps, how, "tiktok", "@", **settings)


def on_air(host, *lines):
    """What comes in the chat of somebody's LIVE, or that it is over: (who, what, kind)."""
    def there(a):
        with a.site.moved:
            if lines:
                a.site.lives.setdefault(host, []).extend({"by": by, "text": text, "kind": kind} for by, text, kind in lines)
            else:
                a.site.lives.pop(host, None)
            a.site.changed()
    return ["there", there]


def heads(a):
    """The first line of all it sent: what it was told of a video it watched comes after that here."""
    return [t.split("\n")[0] for t, in went(a, "send", "text")]


def knows(what, has=lambda v: True, secs=20):
    """Until there is something in one of its files about people, or something of that."""
    return then(lambda a: a.until(lambda: (v := a.config(f"../cache/tiktok_people/{what}_1.json")) is not None and has(v), f"what it knows of {what}", secs), f"knows {what}")


def is_told(what, n=1):
    return then(lambda a: a.until(lambda: sum(e["t"] == what for e in a.events) >= n, f"{n} {what}"), f"hears of {what}")


def all_tik_was_asked(a):
    did = [{k: v for k, v in d.items() if k not in ("file", "quote", "host")} for d in a["did"]]
    of = lambda what: [r for w, r in a["answers"] if w == what]     # noqa: E731
    at = tiktok_there.number
    right = [{"did": "writes to", "id": "lou.l"}, {"did": "send", "room": "r1", "text": ""}, {"did": "send", "room": "r1", "text": "me myself"}, {"did": "writes to", "id": "eve.x"}, {"did": "react", "id": "e1", "emoji": "👍"}, {"did": "react", "id": "e1", "emoji": "👍"}, {"did": "request", "room": "r50", "yes": True}, {"did": "follow", "id": "max.m"},
             {"did": "like", "id": at(2)}, {"did": "save", "id": at(2)}, {"did": "comment", "id": at(2), "text": "so good", "to": ""}]
    sent_ = [d for d in did if d not in right]
    bad = {"did": [{k: v for k, v in d.items() if k != "room"} for d in sent_], "missing": [d for d in right if d not in did], "ok": [r.get("ok") for _, r in a["answers"]], "posts": [(p["id"], p["pinned"], p["views"]) for p in of("tiktok_posts")[0]["posts"]], "already": [r.get("already") for r in of("friend_add") + of("tiktok_action")],
           "out": {k: of("tiktok_out")[0].get(k) for k in ("used", "busy", "visiting")}, "reactions": [r["reactions"] for r in of("react")], "asks": [r["id"] for r in of("friends_pending")[0]["requests"]]}
    fine = {"did": [{"did": "send", "text": "hello eve"}], "missing": [], "ok": [True] * 14 + [False] * 5 + [True], "posts": [(at(1), True, "1.2M"), (at(2), False, "1.2M"), (at(4), False, "1.2M")], "already": [None] * 5 + [True] + [None] * 4,
            "out": {"used": {"likes": 1, "comments": 1, "visits": 0, "foryou": 0, "posts": 0}, "busy": False, "visiting": ""}, "reactions": [[{"name": "👍", "count": 1, "mine": True}], []], "asks": ["Ida"]}
    if bad != fine:
        print("   ", bad)
    return bad == fine and next(d for d in a["did"] if d.get("text") == "me myself")["quote"] == "See you then"


CAT_POST = {**tiktok_there.post(1, "zoe.b", "my cat", comments=[("eve.x", "nice")]), "id": clips.CAT}
T_POSTS = [tiktok_there.post(1, "max.m", "Soup", pinned=True), tiktok_there.post(2, "max.m", "yes", comments=[("eve.x", "nice")]), tiktok_there.post(3, "eve.x", "and more"), tiktok_there.post(4, "max.m", "a pan"), tiktok_there.post(5, "bea_b", "soup in a pan")]
BEA_T, LOU_I = "tt_bea_b", "tt_lou-l"

ON_TIK = {
    "tt-talk": (on_tik([chats("say:hi 😂 there"), there("send"), chats("say:one more\nwith two lines"), there("send", 2), chats("", image=f"{tiktok_there.CDN}/cat.jpg"), there("send", 3)]),
                lambda a: went(a, "send", "text")[:2] == [("hi 😂 there",), ("one more\nwith two lines",)] and shown(a) == 1 and [e["text"] for e in tells(a, "msg") if e["uid"] == BEA_T][:2] == ["say:hi 😂 there", "say:one more\nwith two lines"] and len(tells(a, "sent")) == 3
                and {k: a["who"].get(k) for k in ("username", "display_name", "bio", "followers", "likes")} == {"username": ALICE, "display_name": "Alicia", "bio": f"I am {ALICE}", "followers": 1200, "likes": 3400} and a["who"]["picture"]
                and {k: a["contacts"][BEA_T].get(k) for k in ("name", "bio", "verified", "followers")} == {"name": "Bea", "bio": "I am bea_b", "verified": True, "followers": 1200} and a["contacts"][BEA_T]["file"]),
    # A few at once, in a group too. TikTok's own is never answered, and what was there before it started neither.
    "tt-many": (on_tik([["site", {"say": [{"by": "lou.l", "text": "first"}, {"by": "lou.l", "text": "say:for lou"}, {"by": "bea_b", "room": "r2", "text": "Zoé say:for all"}, {"by": "tiktok", "text": "say:no"}]}], there("send", 2), chats("say:for bea"), there("send", 3)]),
                lambda a: sorted(went(a, "send", "text")) == [("for all",), ("for bea",), ("for lou",)] and {r for r, in went(a, "send", "room")} >= {"r1", "r2"} and {*a["contacts"]} >= {BEA_T, LOU_I, "ttg_" + hashlib.sha1(b"Bea, Lou").hexdigest()[:10]}),
    # In a group only when its name is said, as a word of its own.
    "tt-group": (on_tik([["site", {"say": [{"by": "bea_b", "room": "r2", "text": "say:no zoés"}]}], RESTS, ["site", {"say": [{"by": "lou.l", "room": "r2", "text": "Zoé? say:yes"}]}], there("send")]), lambda a: [t for t, in went(a, "send", "text")][0].endswith("yes") and len(went(a, "send")) == 1),
    # What can be in a message besides words: a video whose card says which one it is, a LIVE, an answer to what was said.
    "tt-sees": (on_tik([["site", {"say": [{"by": "bea_b", "video": clips.A_CAT, "title": "a cat"}, {"by": "bea_b", "live": "kim.live"}, {"by": "bea_b", "text": "say:seen", "quote": "See you"}]}], there("send")], {"clips": True}),
                lambda a: heads(a) == ["seen"] and all(w in json.dumps(a["asked"], ensure_ascii=False) for w in (f"[shared a TikTok: {clips.A_CAT} (a cat)]", "[shared a LIVE (kim.live is LIVE)]", '[replying to: \\"See you\\"] say:seen'))),
    # One whose card doesn't say it is opened, wherever that shows: over the chat, in a tab of its own, or instead of the page.
    **{f"tt-found{odd and '-' + odd}": (on_tik([["site", {"say": [{"by": "bea_b", "video": clips.A_CAT, "title": "a cat", "hidden": True}, {"by": "bea_b", "text": "say:seen"}]}], there("send"), chats("say:still here"), there("send", 2)], {"clips": True, "before": lambda s, odd=odd: s.tell(odd=odd)}),
                                        lambda a: heads(a) == ["seen", "still here"] and f"/video/{clips.CAT} (a cat)]" in json.dumps(a["asked"])) for odd in ("", "tab", "goes")},
    # Nothing but a name over the chat: whose it is then says who wrote in it.
    "tt-names": (on_tik([chats("say:hi"), there("send"), ask("send_message", user_id=BEA_T, text="me"), ask("send_message", user_id="tt_eve-x", text="hello eve")], {"before": lambda s: s.tell(odd="names")}), lambda a: went(a, "send", "text") == [("hi",), ("me",), ("hello eve",)] and len({r for r, in went(a, "send", "room")}) == 2 and [r["ok"] for _, r in a["answers"]] == [True, True]),
    # Its faces to choose from only come when the button is pressed, and a chat may take no pictures.
    "tt-pressed": (on_tik([presses_on(LOU_I, "See you then", "❤️")], {"before": lambda s: s.tell(odd="pressed")}), lambda a: went(a, "react", "emoji") == [("❤️",)]),
    "tt-words-only": (on_tik([ask("send_message", user_id=LOU_I, text="", files=[{"name": "d.png", "data": B64}]), ask("send_message", user_id=LOU_I, text="me")], {"before": lambda s: s.tell(odd="words only")}), lambda a: [r["ok"] for _, r in a["answers"]] == [False, True] and "does not let pictures" in a["answers"][0][1]["reason"] and went(a, "send", "text") == [("me",)]),
    "tt-far": (on_tik([ask("chat_history", user_id=LOU_I, limit=100)], {"before": lambda s: s.rooms["r1"].update(messages=[s.message("lou.l" if i % 3 else ALICE, f"line {i}", time.time() - 9000 + i * 60) for i in range(40)])}), far_up),
    # Signed out: TikTok is only signed in to by a person.
    "tt-signed-out": (on_tik([["gone"]], {"state": "needs-you", "before": lambda s: s.tell(signed_in=False)}), lambda a: a["code"] == 4 and "TikTok has signed it out" in a["state"]["detail"]),
    "tt-never-signed-in": (on_tik([["gone"]], {"state": "needs-you", "profile": False}), lambda a: a["code"] == 4 and "It has not been signed in yet" in a["state"]["detail"] and not a["site"].asked),
    "tt-check": (on_tik([["site", {"captcha": True}], ["is", "needs-you"], ["site", {"captcha": False}], ["is", "ready"]]), lambda a: [e["what"] for e in tells(a, "attention")] == ["captcha"]),
    "tt-slower": (on_tik([["site", {"says": [["send", "You are sending messages too fast. Take a rest."]]}], chats("say:later"), there("refused"), there("send")]), lambda a: went(a, "send", "text") == [("later",)] and len(whom(a, "refused")) == 1 and says_so(a, "minutes.") and not any((e["state"] or {}).get("state") == "failed" for e in tells(a, "state"))),
    "tt-refused": (on_tik([["site", {"says": [["send", "This message violated our Community Guidelines"]]}], chats("say:no"), there("refused"), RESTS, chats("say:yes", by="lou.l"), there("send")]), lambda a: went(a, "send", "text") == [("yes",)] and len(whom(a, "refused")) == 1 and any((e["state"] or {}).get("state") == "failed" for e in tells(a, "state"))),
    "tt-dry": (on_tik([chats("say:hi"), ["dried"], ask("send_message", user_id=BEA_T, text="me"), ask("tiktok_post", file="{here}/one.png", caption="x"), ask("tiktok_action", url=tiktok_there.link(2), action="like"), ask("friend_add", username="max.m")], {"env": {"TIKTOK_DRY_RUN": "true"}, "before": lambda s: s.tell(posts=T_POSTS)}),
               lambda a: not [d for d in a["did"] if d["did"] not in ("open", "drop")] and len(whom(a, "drop")) == 1 and says_so(a, "DRY RUN, not sent to Bea: hi") and [r["ok"] for _, r in a["answers"]] == [False, True, True, True]),
    # What the page asks for.
    "tt-page": (on_tik([ask("chat_history", user_id=LOU_I), quotes(LOU_I, "See you then", "me myself", files=[{"name": "d.png", "data": B64}]), ask("send_message", user_id="tt_eve-x", text="hello eve"), presses_on(LOU_I, "See you then", "👍"), presses_on(LOU_I, "See you then", "👍", remove=True),
                        ask("friends_pending"), ask("friend_accept", user_id="Ida"), ask("friend_add", username="@Max.M"), ask("friend_add", username="bea_b"), ask("tiktok_posts", user_id="tt_max-m"), ask("tiktok_action", url=tiktok_there.link(2), action="like"), ask("tiktok_action", url=tiktok_there.link(2), action="like"),
                        ask("tiktok_action", url=tiktok_there.link(2), action="save"), ask("tiktok_action", url=tiktok_there.link(2), action="comment", text="so good"), ask("tiktok_action", url="https://evil.example/@max.m/video/7412345678901200002", action="like"), ask("tiktok_action", url=tiktok_there.link(77), action="like"), ask("friend_add", username="nobody_1"), ask("friend_add", username="shut_one"), ask("tiktok_leave"), ask("tiktok_out")],
                       {"before": lambda s: (s.rooms.update({"r50": {**s.room(["ida"], "can we talk?", time.time()), "invite": True}}), s.tell(posts=T_POSTS, follows=["bea_b"], gone=["nobody_1"]))}), all_tik_was_asked),
    # A video of its own, for those who may see it, and as many of them in a day as Settings has.
    "tt-posts": (on_tik([ask("tiktok_post", file="{here}/one.png", caption="my day"), ask("tiktok_post", file="{here}/gone.png", caption="no"), ask("tiktok_post", file="{here}/two.png", caption="two", privacy="only_me"), ask("tiktok_post", file="{here}/two.png", caption="three"), ask("tiktok_out"), chats("say:still here"), there("send")], tiktok={"posting": {"per_day": 2}}),
                 lambda a: [(d["text"], d["file"], d["who"]) for d in whom(a, "post")] == [("my day", "one.png", "Everyone"), ("two", "two.png", "Only you")] and not whom(a, "checks on") and [r["ok"] for _, r in a["answers"]] == [True, False, True, False, True] and a["answers"][4][1]["used"]["posts"] == 2 and went(a, "send", "text") == [("still here",)]),
    # What people say under its videos: what was there already is only noted, and each answer goes to the one it answers.
    "tt-comments": (on_tik([knows("comments", lambda v: v["videos"]), then(lambda a: says_on(a, 20, ("max.m", "say:thanks max"), (ALICE, "say:no")), "says"), there("comment"), RESTS], {"before": lambda s: s.tell(posts=[tiktok_there.post(20, ALICE, "My soup", comments=[("old_one", "say:no")])])}, tiktok={"comments": {"enabled": True, "per_hour": 9}}),
                    lambda a: went(a, "comment", "id", "text", "to") == [(tiktok_there.number(20), "thanks max", "max.m|say:thanks max")] and a["state"]["state"] == "ready"),
    # Somebody names it under a video of somebody else's.
    "tt-mentions": (on_tik([knows("out", lambda v: v.get("mentions_started")), then(lambda a: (says_on(a, 3, ("max.m", "say:me too")), a.site.tell(mentions=[{"by": "max.m", "text": "say:me too", "of": "eve.x", "video": tiktok_there.number(3)}])), "names it"), there("comment"), RESTS],
                           {"before": lambda s: s.tell(posts=T_POSTS, mentions=[{"by": "old_one", "text": "say:no", "of": "eve.x", "video": tiktok_there.number(3)}])}, tiktok={"engage": {"mentions": True}}), lambda a: went(a, "comment", "id", "text", "to") == [(tiktok_there.number(3), "me too", "max.m|say:me too")]),
    # What it does by itself once it is switched on.
    "tt-by-itself": (on_tik([there("request"), there("like"), there("comment"), there("follow"), there("active"), RESTS],
                            {"clips": True, "luck": [0.1], "before": lambda s: (s.rooms.update({"r50": {**s.room(["ida"], "hi", time.time() - 99), "invite": True}}), s.tell(followers=["new_one", "eve.x", "shut_one"], follows=["eve.x"], posts=[CAT_POST, *T_POSTS]), s.tell(say=[{"by": "bea_b", "text": "look", "video": clips.A_CAT}]))},
                            tiktok={"accept_message_requests": True, "follow_back": True, "night_activity_status": True, "engage": {"like_sent": True, "comment_sent": True}}, bot={"night_invisible": {"hours": "{0}-{1}".format(*((int(time.time() + tiktok_there.ZONE) // 3600 + k) % 24 for k in (0, 2)))}}),
                     lambda a: went(a, "request", "room", "yes") == [("r50", True)] and went(a, "follow", "id") == [("new_one",)] and went(a, "like", "id") == [(clips.CAT,)] and went(a, "comment", "id", "to") == [(clips.CAT, "")] and went(a, "active", "on") == [(False,)] and sorted(a["tried"]) == ["new_one", "shut_one"]),
    # Somebody it talks to puts up a new one.
    "tt-theirs": (on_tik([chats("say:hi", by="zoe.b"), there("send"), knows("contacts", lambda v: v["tt_zoe-b"].get("posts_at")), then(lambda a: (a.site.posts.insert(0, CAT_POST), a.site.tell()), "puts one up"), then(lambda a: again(a, "tt_zoe-b"), "a day goes by"), there("like"), there("comment"), is_told("posts")], {"clips": True, "before": lambda s: s.tell(posts=[tiktok_there.post(7, "zoe.b", "old")])}, tiktok={"engage": {"like_theirs": True, "comment_theirs": True}}),
                  lambda a: went(a, "like", "id") == [(clips.CAT,)] and went(a, "comment", "id") == [(clips.CAT,)] and a["contacts"]["tt_zoe-b"]["newest"] == clips.CAT),
    # For You: some watched, and its chats go first.
    "tt-foryou": (on_tik([ask("tiktok_foryou"), chats("say:in between"), there("send"), knows("seen", secs=60)], {"slow": 0.02, "luck": [0.05], "before": lambda s: s.tell(posts=T_POSTS)}, tiktok={"foryou": {"minutes": 3, "like_percent": 100}}),
                  lambda a: went(a, "send", "text") == [("in between",)] and {i for i, in went(a, "like", "id")} <= {tiktok_there.number(n) for n in range(1, 6)} and len(went(a, "like")) >= 1 and says_so(a, "For You: ")),
    # Its own LIVE: whoever speaks there is answered in its chat while it goes on, and somebody who writes to it as ever.
    "tt-on-live": (on_tik([on_air(ALICE, ("old_one", "say:no", "chat")), is_told("live_state"), on_air(ALICE, ("max.m", "say:hi max", "chat"), ("eve.x", "joined", "join")), there("says"), chats("say:in between"), there("send"), on_air(ALICE, ("eve.x", "say:hi eve", "chat")), there("says", 2), on_air(ALICE), is_told("live_state", 2), on_air(ALICE, ("max.m", "say:late", "chat"))], tiktok={"live": LIVE}),
                   lambda a: went(a, "says", "host", "text") == [(ALICE, "hi max"), (ALICE, "hi eve")] and went(a, "send", "text") == [("in between",)] and [e["live"] for e in tells(a, "live_state")][:2] == [True, False] and ("join", "Eve.X") in [(e["event"], e["name"]) for e in tells(a, "live")]),
    # Somebody else's: it says hello, answers who means it, and goes when it is told to.
    "tt-visits-one": (on_tik([ask("tiktok_visit", handle="eve.x"), ask("tiktok_visit", handle="@Kim.Live"), there("says"), on_air("kim.live", ("max.m", "hey Alicia say:what", "chat"), ("eve.x", "say:nobody", "chat")), there("says", 2), there("heart"), ask("tiktok_out"), ask("tiktok_visit", handle="kim.live"), chats("say:in between"), there("send"), ask("tiktok_leave"), is_told("visit_state", 2), ask("tiktok_out")],
                             {"slow": 0.02, "before": lambda s: s.tell(lives={"kim.live": [{"by": "old_one", "text": "Alicia say:no", "kind": "chat"}]})}, tiktok={"live": LIVE, "visits": {"stay_minutes": 30}}),
                      lambda a: [r["ok"] for _, r in a["answers"]] == [False, True, True, True, True, True] and went(a, "says", "host")[:2] == [("kim.live",)] * 2 and went(a, "says", "text")[1] == ("what",) and a["answers"][2][1]["visiting"] == "kim.live" and a["answers"][3][1]["already"] is True and a["answers"][5][1]["visiting"] == "" and went(a, "send", "text") == [("in between",)]),
    # One it was sent, where it follows its host, and which then ends.
    "tt-visits-shared": (on_tik([chats("say:hi", live="kim.live"), there("send"), there("follow"), is_told("visit_state"), on_air("kim.live"), is_told("visit_state", 2)], {"before": lambda s: s.tell(lives={"kim.live": []})}, tiktok={"live": LIVE, "visits": {"enabled": True, "follow_host": True, "stay_minutes": 600}}),
                  lambda a: went(a, "follow", "id") == [("kim.live",)] and [(e["on"], e["why"]) for e in tells(a, "visit_state")] == [(True, "shared"), (False, "shared")] and says_so(a, "@kim.live's LIVE ended.")),
    # Careful: nothing public, nor any LIVE.
    "tt-careful": (on_tik([chats("say:hi", video=tiktok_there.link(2)), there("send"), RESTS, ask("tiktok_out")], {"luck": [0.1], "before": lambda s: s.tell(followers=["new_one"], posts=T_POSTS, lives={"bea_b": []})},
                                tiktok={"follow_back": True, "foryou": {"enabled": True}, "visits": {"enabled": True}, "comments": {"enabled": True}, "engage": {"like_sent": True, "comment_sent": True, "like_theirs": True, "mentions": True}}, bot={"conservative": {"enabled": True}}), lambda a: {d["did"] for d in a["did"]} == {"send"} and says_so(a, "Careful mode is on")),
    "tt-moved": (on_tik([["site", {"odd": "chats"}], then(lambda a: a.until(lambda: (a.file("tiktok_state.json") or {}).get("site"), "what is missing", 60), "looks"), ["site", {"odd": ""}], then(lambda a: a.until(lambda: not (a.file("tiktok_state.json") or {}).get("site"), "that it is back", 60), "looks")], {"slow": 0.003}, tiktok={"reload_interval_ms": 0}), lambda a: a["state"] == {**a["state"], "state": "ready"}),
    "tt-closed": (on_tik([then(kills_its_chrome, "kills"), ["gone"]]), lambda a: a["code"] == 3 and a["state"]["state"] == "logged-out"),
}
CHROME.update(ON_TIK)
ALONE.update(CHROME)
STORIES.update({name: (*story, right) for name, (story, right) in ALONE.items()})


# ── The pretended runner ──────────────────────────────────────────────────────

SOUP = {"ok": True, "post": {"id": "1ab", "author": "max_m", "subreddit": "r/cooking", "title": "How do I save this soup?", "text": "It is\n\ntoo salty.", "media": [], "score": 1000, "comments": 2_500_000, "at": 5}, "comments": [{"author": "eve", "text": "a potato", "score": 4}, {"author": "", "text": "same"}, {"author": "x", "text": ""}]}


def runs(op, a):
    """What it says to whatever the panel wants done."""
    who = a.get("chat") or a.get("name") or a.get("username") or ""
    if LOU in who or who == "no":
        return {"ok": False, "reason": "" if op == "send" else "made up, and it can't"}
    if op == "history":
        return {"ok": True, "messages": TALK}
    if op == "send":
        n = len(a["text"])
        return {"ok": True, "sent": f"s{n}", "messages": [*TALK, said(f"s{n}", a["text"], True, at=-1)], **({"replied": True} if a.get("reply_to") else {})}
    if op == "react":
        return {"ok": True, "reactions": [{"emoji": a["emoji"], "who": "me", "mine": True}] if not a["remove"] else []}
    if op == "friends":
        return {"ok": True, "requests": [{"name": "Kim", "username": "kim.b", "avatar": "https://faces.example/kim"}, {"name": "Ash"}, {"name": ""}]}
    if op == "code" and a["code"] == "135791":
        return {"ok": False, "reason": ""}
    if op == "thread":
        return {"ok": False, "reason": "made up, and it is gone"} if "404" in a["url"] else SOUP if "reddit" in a["url"] else {"ok": True, "posts": [
            {"handle": "@bea_b", "name": "Bea B", "text": "look  at\nthis soup", "media": [{"kind": "photo", "url": "https://pics.example/gone.png" if a["url"].endswith("13") else "https://pics.example/a.png"}], "counts": {"likes": 40200}, "at": 5}, {"handle": "@ida", "text": "aw"}, {"handle": "@lou", "text": ""}, {"handle": "@max", "text": "is that\nbasil"}]}
    if op == "state":
        return {"ok": True, "linked": True, "number": "33612345678", "name": "Zoé", "live": True, "since": NOW - 100, "more": 1}
    return {"ok": True, "op": op, "groups": [{"id": US, "name": "Us"}], **({"dry": True} if a.get("dry_run") else {})}


class Account:
    def __init__(self, folder: Path, cmd: list, settings: dict, how: dict):
        self.web, self.folder, self.ipc, self.heard, self.how, self.knew, self.mac = Internet(sites=clips.there(picture(), picture((200, 9, 9))) if how.get("clips") else None), folder, folder / "ipc", [], how, {}, None
        self.wa = self.site = None
        self.on = how.get("on", "whatsapp")
        self.key, self.log_at, self.tg = {"whatsapp": ("wa", 9001, None), "imessage": ("imsg", 5001, None), "snapchat": ("snap", 1001, None), "x": ("x", 7001, None), "reddit": ("reddit", 8001, None), "tiktok": ("tiktok", 2001, None), "instagram": ("insta", 3001, None), "telegram": ("tg", 6001, Telegram(NOW, {61: PNG}) if self.on == "telegram" else None)}[self.on]
        env = {**environment(folder, self.web.at), "LLMSELFBOT_OURS": self.on, "LLMSELFBOT_WAITS": str(how.get("slow", 0.01)), "LLMSELFBOT_SINCE": str(self.tg.began if self.tg else time.time())}
        if self.tg:
            env.update(TELEGRAM_API_ID_1="1", TELEGRAM_API_HASH_1="a" * 32, TELEGRAM_SESSION_1=self.tg.session)
            for i, who in enumerate((SAM_T, LOU_T, US_T)):      # it knows them already
                self.tg.message(who, "long ago", ago=90000 - i, mid=800 + i, who=LOU_T if who == US_T else None)
            self.tg.mid = 900
            how.get("before", lambda _: None)(self.tg)
            self.way = Way(how["way"]) if "way" in how else None
            if self.way:
                env["TELEGRAM_PROXY_1"] = self.way.url
        elif "way" in how:
            self.way = Way(how["way"])
            env["WHATSAPP_PROXY_1"] = self.way.url
        if how.get("mac"):
            self.mac = mac_there.Mac(how["at"], PNG)
            env["NODE_OPTIONS"] = f"--import={(HERE / 'quick.mjs').as_uri()}"
            self.mac.people = folder / "cache" / "imessage_people"
            how.get("before", lambda _: None)(self.mac)
        if how.get("wa"):
            self.wa = whatsapp_there.There(Path(EXE).with_name("whatsapp_there" + Path(EXE).suffix), PEOPLE, GROUPS)
            env["LLMSELFBOT_WHATSAPP"] = self.wa.at
        if how.get("site"):
            self.site = how["site"].Site(folder.parent / f"{folder.name} site", ALICE, PNG, how["at"])
            how.get("before", lambda _: None)(self.site)
            env["LLMSELFBOT_CHROME_ARGS"] = self.site.chrome
            if "PUPPETEER_EXECUTABLE_PATH" in os.environ:
                env["PUPPETEER_EXECUTABLE_PATH"] = os.environ["PUPPETEER_EXECUTABLE_PATH"]
            if how.get("profile", True):
                (folder / "config" / f"{self.on}-{ALICE}-profile").mkdir(parents=True)
        if self.mac or self.wa or self.site:     # Node has the real time, and so has WhatsApp
            env["LLMSELFBOT_NOW"] = env["LLMSELFBOT_SINCE"] = str(how["at"])
        if how.get("shows"):
            (folder / "snapchat" / "node_modules").mkdir(parents=True)
        if how.get("path"):
            (folder / "bin").mkdir(parents=True)
            for program in how["path"]:
                (folder / "bin" / program).symlink_to(shutil.which(program))
            env["PATH"] = str(folder / "bin")
        subprocess.run([sys.executable, "-c", f"import sys; sys.path[:0] = [{str(HERE)!r}, {str(ROOT)!r}]; import cases; cases.make_data()"], env=env, check=True, stdout=subprocess.DEVNULL)
        shutil.rmtree(self.ipc, ignore_errors=True)
        self.ipc.mkdir()
        for name, text in how.get("files", {}).items():
            (folder / name).parent.mkdir(parents=True, exist_ok=True)
            (folder / name).write_text(text, encoding="utf-8")
        (folder / "one.png").write_bytes(picture())
        (folder / "two.png").write_bytes(picture((200, 9, 9)))
        (folder / "voice.ogg").write_bytes(b"OggS made up")
        more = {k: v.replace("{here}", folder.as_posix()) for k, v in {**KEYS, **({"IMESSAGE_SPAWN_NODE": "true", **self.mac.env} if self.mac else {}), **how.get("env", {})}.items()}
        (folder / "config" / "config.yaml").write_text(yaml.safe_dump(settings, allow_unicode=True, sort_keys=False), encoding="utf-8")
        (folder / "config" / ".env").write_text("".join(f"{k}={v}\n" for k, v in more.items()), encoding="utf-8")
        (self.ipc / f"{self.key}_incoming.json").write_text("[]")
        self.mail = None
        if "mailbox" in how:
            self.mail = mail_there.Mail(folder.parent / f"{folder.name} mail", how["mailbox"])
            env["SSL_CERT_FILE"] = str(self.mail.trusts)
            boxes = {"1": ("zoe@old.example", "forgotten", self.mail.server), "2": ("Zoe@made.example", mail_there.PASSWORD, self.mail.server), "3": ("zoe@unset.example", "", self.mail.server), "10": ("zoe@far.example", "x", "")}
            with open(folder / "config" / ".env", "a", encoding="utf-8") as f:
                f.writelines(f"MAIL_{n}={address}\nMAIL_PASSWORD_{n}={word}\nMAIL_SERVER_{n}={server}\n" for n, (address, word, server) in boxes.items())
        self.err = open(folder.parent / f"{folder.name}.log", "w+b")
        if self.wa and how.get("link", True):
            p = subprocess.Popen([*cmd, "link"], env={**env, **more}, cwd=ROOT, stdout=subprocess.PIPE, stderr=self.err)
            self.wa.tell(agree=p.stdout.readline().decode().strip())
            if p.wait(20):
                self.err.seek(0)
                raise RuntimeError(f"not linked: {self.err.read().decode(errors='replace')}")
            self.wa.said.clear()
            if how.get("before_rust"):
                whatsapp_there.as_before(folder / "config" / f"whatsapp-{ZOE}-auth")
        self.p = subprocess.Popen([*cmd, self.on, "1", json.dumps(how.get("luck", [0.5]))], env={**env, **more}, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.err)
        self.lines, self.events, self.answers, self.moved = [], [], [], threading.Condition()
        self.reads = threading.Thread(target=self._read, daemon=True)
        self.reads.start()
        if self.tg:
            self.step("is", how.get("state", "ready"))
            if "state" not in how:
                self.until(lambda: len(self.config("../cache/telegram_people/contacts_1.json") or {}) > 2, "the ones it knows")
            # It looks again now and then, and how many of a story's people it finds depends on how long that took.
            self.knew = {"contacts": self.config("../cache/telegram_people/contacts_1.json"), "faces": sorted(p.name for p in self.folder.glob("cache/telegram_people/*.jpg"))}
            return
        if how.get("phone"):
            self.until(lambda: (self.file("imsg_state.json") or {}).get("state") == "ready", "its state")
            return
        if self.mac:
            self.step("is", how.get("state", "ready"))
            if "state" not in how:
                self.step("hears")
            return
        if self.wa or self.site:
            self.step("is", how.get("state", "ready"))
            return
        port = self.ipc / f"{self.key}_port"
        self.until(lambda: port.exists() and port.read_text().strip(), "its port")
        if how.get("shows"):
            return
        self.s = socket.create_connection(("127.0.0.1", int(port.read_text())))
        threading.Thread(target=self._runner, daemon=True).start()
        self.say({"kind": "typing", "chat": "anybody"})     # it is let in a moment after it is there
        self.until(lambda: any(e.get("uid") == "anybody" for e in self.events), "a word from it")
        with self.moved:
            self.events = [e for e in self.events if e.get("uid") != "anybody"]

    def _read(self):
        for line in self.p.stdout:
            line = line.decode("utf-8", "replace").rstrip("\r\n")
            with self.moved:
                (self.events if line.startswith("\x1eCHAT ") else self.lines).append(json.loads(line[6:]) if line.startswith("\x1eCHAT ") else line)
                self.moved.notify_all()

    def _runner(self):
        try:
            self._runs()
        except OSError:     # it is gone, which is how Windows says so
            pass

    def _runs(self):
        for line in self.s.makefile("rb"):
            v = json.loads(line)
            n = v.pop("id", None)
            self.heard.append(v)
            if v["kind"] == "panel":
                for f in v.get("images") or []:
                    v["had"] = v.get("had", []) + [len(Path(f).read_bytes()) if Path(f).exists() else None]
                got = runs(v["op"], v)
                if v["op"] == "fetch" and "gone" not in v["url"] and self.on != "whatsapp":      # what its browser saved, which is there to be looked at once
                    (self.folder / "saved.png").write_bytes(picture((9, 200, 9)))
                    got = {"ok": True, "file": str(self.folder / "saved.png")}
                self.say({"kind": "panel_result", "id": n, **got})

    def say(self, v):
        self.s.sendall((v if isinstance(v, str) else json.dumps(v)).encode() + b"\n")

    def until(self, there, what, secs=20):
        end = time.monotonic() + secs
        while not (got := there()):
            if time.monotonic() > end or self.p.poll() is not None and what != "its end":
                left = {f.name: f.read_text(encoding="utf-8")[:600] for f in self.ipc.iterdir()}
                self.p.stdin.close()        # the Rust one says its log at the end
                time.sleep(1)
                self.err.seek(0)
                raise RuntimeError(f"no {what() if callable(what) else what}: {left}\nlast {self.events[-3:]}\n" + "\n".join(line for line in self.lines[-40:] if "WORK {" not in line and "MODEL {" not in line) + self.err.read().decode(errors="replace")[-3000:])
            time.sleep(0.01)
        return got

    def file(self, name, other=None):
        for _ in range(50):
            try:
                return json.loads((self.ipc / name).read_text(encoding="utf-8"))
            except FileNotFoundError:
                return other
            except (ValueError, OSError):      # being written
                time.sleep(0.01)
        return other

    def write(self, name, v):
        to = self.ipc / f"{name}.mine"
        to.write_text(json.dumps(v), encoding="utf-8")
        for _ in range(50):
            try:
                return to.replace(self.ipc / name)
            except OSError:                     # Windows, while the other one reads it
                time.sleep(0.01)

    def done(self, n):
        self.until(lambda: n in (self.file(f"{self.key}_processed.json") or []) and not any(m.get("id") == n for m in self.file(f"{self.key}_incoming.json") or []), f"end of {n}")
        # What there was to remember in it is asked afterwards, and the next answer goes by that.
        self.until(lambda: self.web.still(0.4 if SLOW else 0.12), "end of what it asks")
        # And what came of that is written down a moment later: on a busy computer the next one was sooner.
        if any("Extract anything the USER" in m["content"] for a in self.web.asked for m in (a.get("sent") or {}).get("messages", ()) if isinstance(m["content"], str)):
            end = time.monotonic() + (8 if SLOW else 2)
            while not self.remembers() and time.monotonic() < end:
                time.sleep(0.02)

    def remembers(self):
        """Whether anything is known of anyone by now."""
        try:
            with contextlib.closing(sqlite3.connect(f"{(self.folder / 'config' / 'bot_data.db').as_uri()}?mode=ro", uri=True)) as c:
                return c.execute("SELECT 1 FROM user_memory LIMIT 1").fetchone()
        except sqlite3.Error:
            return None

    # What a Telegram story looks at.
    def sent_id(self):
        """The number of the last one it sent."""
        return max(mid for (_, mid), m in self.tg.kept.items() if m.out)

    def edited(self, m, text, **more):
        self.tg.kept[(SAM_T, m.id)] = one = t.Message(id=m.id, peer_id=m.peer_id, date=m.date, message=text, out=m.out, edit_date=NOW + 60, **more)
        return one

    def mac_sent(self):
        return next(guid for guid, m in reversed(self.mac.kept.items()) if m["isFromMe"])

    def did(self, *what):
        return [d for d in self.wa.said if d["did"] in what] if self.wa else [d for d in (self.tg or self.mac).did() if d["_"] in what]

    def queued(self):
        return any(self.file(f"{self.key}_{f}.json") for f in ("incoming", "responses", "outgoing"))

    def leave(self, cmd, with_):
        self.n = getattr(self, "n", 0) + 1
        self.write(f"tg_commands_{self.key}.json", [*(self.file(f"tg_commands_{self.key}.json") or []), {"id": f"c{self.n}", "cmd": cmd, "payload": json.loads(json.dumps(with_).replace("{here}", self.folder.as_posix())), "ts": NOW}])
        if self.how.get("told", True):
            try:
                self.p.stdin.write(b"look\n")
                self.p.stdin.flush()
            except OSError:
                pass
        return f"c{self.n}"

    def answer(self, n):
        return self.until(lambda: (self.file(f"tg_results_{self.key}.json") or {}).get(n) or None, f"answer to {n}")

    def step(self, what, *a):
        if what in ("come", "come?"):
            e = json.loads(json.dumps(a[0]).replace("{here}", self.folder.as_posix()))
            self.write(f"{self.key}_incoming.json", [*(self.file(f"{self.key}_incoming.json") or []), e])
            self.say({"kind": "incoming"})
            if what == "come":
                self.done(e["id"])
        elif what == "there":
            a[0](self)
            time.sleep(0.05)
        elif what == "later":
            a[0][1](self)
        elif what == "out":
            self.until(lambda: len(self.did(*SENDS)) >= a[0] and not self.queued(), lambda: f"{a[0]} out, only {self.did(*SENDS)}")
            self.until(lambda: sum(e["t"] == "sent" for e in self.events) >= a[0], f"{a[0]} said to be out")
            if self.mac:            # its dots stop a moment after that, before or after the next thing it is asked
                end = time.monotonic() + 1
                while (dots := [d["ask"].split()[0] for d in self.did("typing")]).count("POST") > dots.count("DELETE") and time.monotonic() < end:
                    time.sleep(0.005)
        elif what == "did":
            self.until(lambda: self.did(a[0]) and not self.queued(), a[0])
        elif what == "reacted":
            self.until(lambda: sum(e["t"] == "reactions" for e in self.events) >= a[0], f"{a[0]} reactions")
        elif what == "heard":       # so many messages, each by itself
            self.until(lambda: len(self.kept()["chats"]) >= a[0], f"{a[0]} heard")
            time.sleep(0.15)
        elif what == "hears":       # it is told of everything from now on, and has looked at what there was before that
            self.until(lambda: self.mac.feeds and self.mac.looked > 1, "its feed")
        elif what == "tried":
            self.until(lambda: len(self.did(*SENDS)) >= a[0] and not self.queued(), f"{a[0]} tried")
        elif what == "tapped":
            self.until(lambda: len(self.did("react")) >= a[0], f"{a[0]} tapbacks")
        elif what == "dried":       # it would have been sent: Python's page isn't told
            self.until(lambda: any("sent to" in line for line in self.lines) or next((not e["state"] for e in reversed(self.events) if e["t"] == "state"), False), "end of it")
        elif what == "there-is":
            self.until(lambda: any(e["t"] == a[0] for e in self.events), a[0])
        elif what == "is":
            self.until(lambda: (self.file(f"{self.key}_state.json") or {}).get("state") == a[0], f"state {a[0]}")
        elif what == "because":
            self.until(lambda: a[0] in (self.file(f"{self.key}_state.json") or {}).get("detail", ""), a[0])
        elif what == "settled":     # nothing is on its way any more
            self.until(lambda: next((not e["state"] for e in reversed(self.events) if e["t"] == "state"), False) and not self.queued(), "end of it")
        elif what == "whats":       # something happens on WhatsApp
            self.wa.tell(**json.loads(json.dumps(a[0]).replace("{here}", self.folder.as_posix())))
        elif what == "site":        # something happens there
            self.site.tell(**json.loads(json.dumps(a[0])))
        elif what == "on there":    # so many of them
            self.until(lambda: len([1 for d in self.site.did if d["did"] == a[0]]) >= a[1], lambda: f"{a[1]} of {a[0]}, only {self.site.did}; asked for {self.site.asked[-30:]}")
        elif what == "seen":        # so many times, by WhatsApp
            self.until(lambda: len([1 for s in self.wa.said if all(s.get(k) == v for k, v in a[1].items())]) >= a[0], lambda: f"{a[0]} of {a[1]}, only {self.wa.said}")
        elif what == "done" and (self.tg or self.mac or self.wa or self.site):
            self.until(lambda: not self.queued(), "end")
        elif what == "done":
            self.done(a[0])
        elif what == "ask":
            self.answers.append([a[0], self.answer(self.leave(*a))])
        elif what == "begin":
            self.begun = [*getattr(self, "begun", []), (a[0], self.leave(*a))]
            # It empties the file it took this from: the next one written at that moment would be gone.
            self.until(lambda: self.file(f"tg_commands_{self.key}.json") == [], "it to take that")
        elif what == "end":
            for cmd, n in self.begun:
                self.answers.append([cmd, self.answer(n)])
            self.begun = []
        elif what == "tell":
            told = lambda: sum(c["cmd"] == "send_error_notification" for c in self.file(f"tg_commands_{self.key}.json") or [])  # noqa: E731
            before = told()
            self.say(a[0])
            # Its owner is told through the file commands are left in: one left at that moment would be gone.
            if a[0]["kind"] == "attention" and a[0]["what"] in ("captcha", "code", "verify", "shadowbanned") and not self.how.get("mail"):
                self.until(lambda: told() > before, "what its owner is told")
        elif what == "raw":
            self.say(a[0])
        elif what == "until":
            self.until(lambda: next((True for e in reversed(self.events) if e["t"] == "state" and e["state"]), None) and self.events[-1].get("state", {}) and self.events[-1]["state"]["state"] == a[0], a[0])
        elif what == "wait":
            self.until(lambda: len(self.file(f"{self.key}_{a[0]}.json") or []) >= a[1], a[0])
        elif what == "read":        # so many posts
            self.until(lambda: len(self.config(f"../cache/{self.on}_people/watched.json") or {}) >= a[0], f"{a[0]} read")
        elif what == "watched":
            self.until(lambda: len(list(self.folder.glob("cache/*_watched/*.json"))) >= a[0], f"{a[0]} watched")
            time.sleep(0.1)
        elif what == "said":        # so many lines on a LIVE. It is ready for another a moment after that
            self.until(lambda: sum(e["t"] in ("live_say", "visit_say") for e in self.events) >= a[0], f"{a[0]} said", *a[1:])
            time.sleep(0.1)
        elif what == "on the page":  # something with these words
            self.until(lambda: any(a[0] in json.dumps(e, ensure_ascii=False) for e in self.events), a[0])
        elif what == "logged":        # the Rust one's log is only there at the end
            time.sleep(1)
        elif what == "hunted":      # through with the mailboxes, one way or the other
            self.until(lambda: any(v.get("op") == "code" for v in self.heard), "a code typed")
            self.until(lambda: self.config("../cache/mail_codes.json") and self.web.still(0.2), "its end")
        elif what == "wait-told":   # so many notices for the owner
            self.until(lambda: len(self.file(f"tg_commands_{self.key}.json") or []) >= a[0], f"{a[0]} notices")
        elif what == "told-of":     # its runner
            self.until(lambda: any(a[0] in json.dumps(v) for v in self.heard), a[0])
        elif what == "sent":
            self.until(lambda: len(self.sent()) >= a[0], f"{a[0]} sent, only {self.sent()}")
        elif what == "shown":
            self.until((self.folder / "shown.json").exists, "what its runner was started with")
        elif what == "gone":
            self.until(lambda: self.p.poll() is not None, "its end")

    def sent(self):
        """What the stand-in for WhatsApp was told."""
        f = self.folder / "sent.jsonl"
        return [json.loads(line) for line in f.read_text(encoding="utf-8").splitlines() if line.strip()] if f.exists() else []

    def end(self):
        """Everything there is to see of it afterwards."""
        time.sleep(0.3)         # what it still writes down about someone
        if self.p.poll() is None:
            self.answer(self.leave("mood_get", {}))
            self.leave("shutdown", {})
        code = self.p.wait(20)
        self.reads.join(5)
        self.web.stop()
        for far in (self.tg, self.mac, self.wa, self.site):
            if far:
                far.stop()
        people = "cache/imessage_people"
        more = {"did": self.mac.did(), "state": self.file("imsg_state.json"), "who": self.config("identity_imessage_1.json"), "contacts": self.config(f"../{people}/contacts_1.json"), "faces": sorted(p.name for p in self.folder.glob(f"{people}/*.[pjw]*g"))} if self.mac else {"did": self.tg.did(), "state": self.file("tg_state.json"), "who": self.config("identity_telegram_1.json"), **self.knew} if self.tg else {"did": self.wa.said, "state": self.file("wa_state.json"), "who": self.config("identity_whatsapp_1.json"), "contacts": self.config("../cache/whatsapp_people/contacts_1.json")} if self.wa else {}
        if self.on in KNOWN:
            more = {"mail": self.mail and [json.loads(a) for a in dict.fromkeys(json.dumps(a) for a in self.mail.asked)], "gave": self.config("../cache/mail_codes.json")} | {n: self.config(f"../cache/{self.on}_people/{n}.json") for n in ("watched", "told_1")} | {"left": (self.folder / "saved.png").exists(), "started with": self.config("../shown.json")}
        self.there = {"tg": self.tg, "mac": self.mac, "way": getattr(self, "way", None), "wa": self.wa, "site": self.site, **({"did": self.site.did, "state": self.file(f"{self.key}_state.json"), "who": self.config(f"identity_{self.on}_1.json"), "contacts": self.config(f"../cache/{self.on}_people/contacts_1.json"), "tried": self.config(f"../cache/{self.on}_followback_1.json")} if self.site else {})}
        if self.how.get("clips"):
            more = {**more, "watched": {p.relative_to(self.folder).as_posix(): {k: "now" if k == "watched" else v for k, v in json.loads(p.read_text(encoding="utf-8")).items()} for p in sorted(self.folder.glob("cache/*_watched/*.json"))}}
            more["aloud"] = sorted([re.sub(r"[0-9a-f]{32}", "ID", p.name), p.stat().st_size] for p in self.folder.glob("cache/live_audio/*"))
            more["sent them"] = [self.config(f"../cache/{self.on}_people/{n}.json") for n in ("shared", "told_1")]
        touched = sorted(self.folder.glob("config/temp/touched/*"))
        if touched:
            from PIL import Image
            more = {**more, "touched": [[re.sub(r"_[0-9a-f]{10}\.", "_ID.", p.name), *Image.open(p).size] for p in touched]}
        if self.how.get("shows"):
            more = {"started with": self.config("../shown.json")}
        return {"code": code, **more, "answers": self.answers, "events": self.events, "runner": self.heard, "sent": self.sent(), "log": self.log(), **self.kept(),
                **{n: self.file(f"{self.key}_{n}.json") for n in ("incoming", "responses", "outgoing", "processed", "unanswered")}, "notes": self.file(f"tg_commands_{self.key}.json") or [],
                "asked": sorted((alike(a) for a in self.web.told()), key=lambda a: json.dumps(a, sort_keys=True))}

    def config(self, name):
        try:
            return json.loads((self.folder / "config" / name).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None

    def log(self):
        rust = [json.loads(line[5:])["text"] for line in self.lines if line.startswith("\x1eLOG ")]
        # Node writes right into it, in between two words of Python's too.
        lines = [part for line in rust or self.lines for part in (re.split(r"(?<=.)(?=\d\d:\d\d:\d\d \[iMessage\])", line) if self.mac else [line])]
        all_ = [re.sub(r"^(\d\d:\d\d:\d\d ?)+", "", re.sub(r"\x1b\[[0-9;]*m", "", line)) for line in lines]
        # From where it starts: Python has a banner.
        return [line.strip("⚙✗⚠ ") for line in all_[next((i for i, line in enumerate(all_) if "Initialising" in line), 0):] if line.strip("─▸ \n")]

    def kept(self):
        c = sqlite3.connect(self.folder / "config" / "bot_data.db")
        try:
            tables = {t for t, in c.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
            table = {"snapchat": "snap"}.get(self.on, self.on)
            rows = lambda t, what, more="": c.execute(f"SELECT {what} FROM {t} {more}").fetchall() if t in tables else []
            return {"chats": rows("chat_log", "uid, mid, mine, ts, body", f"WHERE account = {self.log_at} ORDER BY uid, ts, mid"), "counted": rows(f"user_stats_{table}", "chat_id, username, message_count", "ORDER BY chat_id"),
                    "log rows": rows(f"message_log_{table}", "chat_id, username, account", "ORDER BY chat_id, username"), "ignored": rows(f"ignored_users_{table}", "id", "ORDER BY id"), "memory": rows("user_memory", "*", "ORDER BY 1, 2, 3"),
                    "pictures": rows("pictures", "*", "ORDER BY 1, 2"), "files": sorted(p.name for p in (self.folder / "config").rglob("*") if p.suffix in (".png", ".jpg", ".webp", ".gif"))}
        finally:
            c.close()


# ── The same? ─────────────────────────────────────────────────────────────────

def tidy(v, folder):
    if isinstance(v, dict):
        return {k: tidy(x, folder) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [tidy(x, folder) for x in v]
    if isinstance(v, float) and NOW - 0.5 <= v < NOW + 7200 or isinstance(v, (int, float)) and min(abs(v - time.time()), abs(v / 1000 - time.time())) < 100:
        return "now"
    if isinstance(v, str):
        if v[:1] in "{[" and v[-1:] in "}]":
            try:
                return tidy(json.loads(v), folder)
            except ValueError:
                pass
        v = re.sub(r"Error code: \d+ - \{.*\}|[A-Z]\w+ · \S+ answered \d+: .*", "NOT ANSWERED", v)
        # Python opens a file and asks for one in two ways, and on Windows they say it differently.
        v = v.replace("[WinError 2] The system cannot find the file specified", "[Errno 2] No such file or directory")
        v = v.replace(str(folder), "HERE").replace(folder.as_posix(), "HERE")
        v = re.sub(r"\?v=\d+", "", v)
        v = re.sub(r"(?<=imsg_1_)(photo|voice|video)_[0-9a-f]+", r"\1_ID", v)
        v = re.sub(r"\btg_[0-9a-f]{12}\b|(?<=_voice_)[0-9a-f]{10}", "ID", v).replace("ID.oga", "ID.ogg")
        v = re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|\b(tg|r)?[0-9a-f]{32}\b|\br[0-9a-f]{16}\b|panel_[0-9a-f]{10}|(err|info)_1[78]\d{8}\.?\d*", "ID", v)
        v = re.sub(r"(?<=/touched/)(.*)_[0-9a-f]{10}(?=\.)", r"\1_ID", v)
        v = re.sub(r"(?<=^1_)[0-9a-f]{32}(?=_\d\.wav$)", "ID", v)
        v = re.sub(r"(?<=^Watched )(.*?) \(\d+s\)(?=: )", r"\1", v)
        v = re.sub(r"(?<=feed dropped )\(.*\)(?=;)", "N", v)
        return re.sub(r"\(\d+s old\)|PID \d+|127\.0\.0\.1:\d+|\bin \d+s\b|_1[78]\d{8}(\.\d+)?", "N", v)
    return v


# What only one of them says, and needn't.
# What a provider's error is called, and that another one is asked, is ai_check.py's to look at.
ONE = ("Remembered for", "AI Error: ", "AI error: ", "Model fallback", "using Groq instead", "Telegram IPC bridge started", "Hourly cleanup", "wake channel listening", " Groq API key(s), ", "\x1e", "Replies: ", "Also: ", "Node runner started", "Snapchat runner updated from this build")


NAMES = {"snapchat": "Snapchat", "whatsapp": "WhatsApp", "telegram": "Telegram", "imessage": "iMessage", "x": "X", "reddit": "Reddit", "tiktok": "TikTok", "instagram": "Instagram"}


def by_number(v):
    """A chat's messages by their number. Telegram says when only to the second, and two can be in one."""
    if isinstance(v, dict):
        return {k: by_number(x) for k, x in v.items()}
    if isinstance(v, list):
        return sorted(v, key=lambda m: m["mid"]) if v and all(isinstance(m, dict) and "mid" in m for m in v) else [by_number(x) for x in v]
    return v


def facts_sorted(v):
    if isinstance(v, dict):
        return {k: facts_sorted(x) for k, x in v.items()}
    if isinstance(v, list):
        return [facts_sorted(x) for x in v]
    if isinstance(v, str) and "\n- " in v:
        rows = [(is_fact, list(r)) for is_fact, r in itertools.groupby(v.split("\n"), lambda line: re.match(r"- \w+: ", line) is not None)]
        return "\n".join(line for is_fact, r in rows for line in (sorted(r) if is_fact else r))
    return v


def alike_all(got: dict, folder: Path, how: dict):
    if how.get("mac"):       # a minute can be over in between the two
        got["asked"] = json.loads(re.sub(r"It is currently [^\"]{5,60}? in France", "It is NOW in France", json.dumps(got["asked"])))
    got = tidy(got, folder)
    if how.get("on") == "telegram":
        got["answers"], got["chats"] = by_number(got["answers"]), sorted(got["chats"], key=lambda m: m[:2])
    # What is known of somebody is in the order it was last heard in, and two models can be listening at once.
    got["asked"] = sorted((facts_sorted(a) for a in got["asked"]), key=lambda a: json.dumps(a, sort_keys=True))
    if any(how.get(k) for k in ("mac", "at_once", "mixed")):     # what the runner says, or somebody else, comes in between
        got["log"].sort()
    # The Rust app has no runner, nor files to talk to it through that begin empty.
    got["log"] = [line.replace("the iMessage runner", "iMessage") for line in got["log"]]
    if how.get("mac"):
        got.update({n: got[n] or None for n in ("incoming", "responses", "outgoing", "unanswered", "processed")})
    if how.get("dry"):          # Python's page says for ever that it is being sent
        got["events"] = [e for e in got["events"] if e["t"] != "state" or e["state"]]
    if how.get("excused"):      # to a call Python answers as to a message, which the Rust app does by itself
        got["log"], got["processed"] = list(dict.fromkeys(got["log"])), None
    if how.get("at_once"):
        got["events"].sort(key=json.dumps)
        got["processed"].sort()
    if isinstance(got["responses"], dict):      # a line on a LIVE has a number of its own, made up each time
        got["responses"] = [{k: v for k, v in got["responses"].items() if not re.fullmatch(r"[0-9a-f]{32}", k)}, *sorted((v for k, v in got["responses"].items() if re.fullmatch(r"[0-9a-f]{32}", k)), key=json.dumps)]
    # Asked to start again, Python does so itself, and the Rust app's keeper does it for this one.
    got["files"].sort()
    for one in (got.get("contacts") or {}).values():
        one.pop("face", None)       # which picture it is, so that a new one is fetched: only the Rust app keeps that
    if again := next((i for i, line in enumerate(got["log"]) if line.startswith("Restart requested")), 0):
        got["log"], got["code"] = got["log"][:again + 1], 0
    # A computer's own model is asked twice by Python's library, and only the Rust app says on the page why one won't load.
    got["asked"] = [a for i, a in enumerate(got["asked"]) if not (i and a == got["asked"][i - 1] and "mine.example" in a["ask"])]
    got = json.loads(re.sub(r'"reason": "[^"]*will not load: [^"]*"', '"reason": "no reply was generated, see the log"', json.dumps(got)))
    # When it had it remembered is up to the two models.
    got["remembered"] = sorted(line for line in got["log"] if line.startswith("Remembered for"))
    got["log"] = [line.replace("Snap ", f"{NAMES[how.get('on', 'whatsapp')]} ") if re.match(r"Snap (AI|voice read|image read) [Ee]rror", line) else line
                  for line in got["log"] if not any(o in line for o in ONE)]
    return got


def play(name):
    (settings, how, steps), right = STORIES[name][:3], next(iter(STORIES[name][3:]), None)
    how = {**how, "at": int(time.time())}
    whole = json.loads(json.dumps(BASE))
    for k, v in settings.items():
        whole[k] = {**whole.get(k, {}), **v} if isinstance(v, dict) and k in whole else v
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        def one(who, cmd):
            folder = Path(t).resolve() / who
            a = Account(folder, cmd, whole, how)
            try:
                for i, s in enumerate(steps):
                    try:
                        a.step(*s)
                    except RuntimeError as e:
                        raise RuntimeError(f"{who}, step {i + 1} {json.dumps(s, ensure_ascii=False, default=lambda f: getattr(f, "__name__", "?"))[:200]}: {e}") from None
                got = a.end()
                if how.get("mac") and any(p in json.dumps([got["log"], got["answers"], got["events"]], ensure_ascii=False, default=str) for p in (mac_there.PASSWORD, quote(mac_there.PASSWORD, ""))):
                    raise RuntimeError(f"{who}: the Mac's password is shown")
                got = alike_all(got, folder, how)
                return got if not right else {**got, **a.there}
            finally:
                a.p.kill()
        if right:
            try:
                got = one("rust", [EXE])
            except (RuntimeError, subprocess.TimeoutExpired, OSError) as e:
                return name, [str(e)], 0, True
            try:
                fine = right(got)
            except (LookupError, TypeError, ValueError) as e:     # something it looks for isn't there at all
                fine, got["log"] = False, [*got["log"], f"(looking at it: {e!r})"]
            return name, [] if fine and not show else [f"  {k}: {json.dumps(got.get(k), ensure_ascii=False)[:2500]}" for k in ("log", "did", "state", "answers", *(("code", "events", "chats", "who", "contacts", "asked") if show else ()))], len(got["log"]) + len(got["did"]), not fine
        with ThreadPoolExecutor(2) as both:
            theirs, ours = both.submit(one, "python", [sys.executable, str(HERE / "bridge_python.py")]), both.submit(one, "rust", [EXE])
            try:
                theirs, ours = theirs.result(), ours.result()
            except (RuntimeError, subprocess.TimeoutExpired, OSError) as e:
                return name, [str(e)], 0, True
    out, seen, failed = [], 0, False
    for part in theirs:
        a, b = theirs[part], ours[part]
        seen += len(a) if isinstance(a, list) else 1
        if show:
            out.append(f"  {part}: {json.dumps(a, ensure_ascii=False)[:3000]}")
        if a != b:
            failed = True
            text = [json.dumps(x, ensure_ascii=False, indent=1, sort_keys=True).splitlines() for x in (a, b)]
            lines = list(difflib.unified_diff(*text, "Python", "Rust", lineterm="", n=2))[2:60]
            for i, line in enumerate(lines[1:], 1):        # a long one from where it differs
                if len(line) > 400 and line[0] == "+" and lines[i - 1][:1] == "-":
                    at = max(len(os.path.commonprefix([line[1:], lines[i - 1][1:]])) - 80, 0)
                    lines[i - 1:i + 1] = [f"-…{lines[i - 1][1 + at:]}", f"+…{line[1 + at:]}"]
            out += [f"  {part}:"] + [f"    {line[:400]}" for line in lines]
    return name, out, seen, failed


bad = 0
names = [n for n in STORIES if not only or n in only]
with ThreadPoolExecutor(min(4, os.cpu_count() or 2)) as lanes:
    for name, wrong, n, failed in lanes.map(play, names):
        bad += failed
        print(f"{'FAIL' if failed else 'PASS'} {name}" + (f" ({n} things)" if n else ""), *wrong, sep="\n", flush=True)
print(f"{len(names) - bad} of {len(names)} the same")
sys.exit(bool(bad))
