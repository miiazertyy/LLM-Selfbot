"""What the page asks of TikTok, Instagram, X, Reddit and WhatsApp besides their chats, for contract.py: the answers of the
routes in app/web/routes/{tiktok,instagram,x,reddit,whatsapp}_routes.py and of the cards a link in a chat gets."""
import functools
import json
from urllib.parse import quote

import clips

NOW = 1_800_000_000
VIDEO, POST = "https://www.tiktok.com/@zoe.b/video/7412345678901234567", "https://www.instagram.com/p/DCpostABC/"
TWEET, THREAD = "https://x.com/bea_b/status/1790000000000000001", "https://www.reddit.com/r/cooking/comments/1abc2d"
ACCOUNTS = "TIKTOK_USERNAME_1=made.up.tt\nTIKTOK_USERNAME_2=made.up.tt2\nINSTAGRAM_USERNAME_1=made.up.ig\nX_USERNAME_1=made_up_x\nREDDIT_USERNAME_1=made_up_r\nREDDIT_USERNAME_2=made_up_r2\nWHATSAPP_NUMBER_1=15550100\nMISTRAL_API_KEY=made-up\nGROQ_API_KEY=made-up\n"


def fill() -> None:
    from PIL import Image
    from app.utils import personas
    from app.utils.paths import DATA_DIR
    (DATA_DIR / "config" / ".env").write_text(ACCOUNTS, encoding="utf-8")

    def keep(path, what):
        path = DATA_DIR / "cache" / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(what), encoding="utf-8")
    keep("tiktok_people/contacts_1.json", {"tt_zoe-b": {
        "handle": "zoe.b", "name": "Zoé B", "bio": "é" * 500, "followers": "12.5K", "verified": 1, "newest": VIDEO, "posts_at": NOW - 60, "posts": [
            {"id": "7412345678901234567", "url": VIDEO, "caption": "c" * 400, "views": "1.2M and more", "pinned": 1, "cover": "https://cdn.example/a.png", "kind": "photo"}, {"id": "12", "url": "x"}, "no post",
            {"id": 7412345678901234568, "url": None, "cover": "http://cdn.example/a.png"}, *({"id": f"74123456789012345{i}", "views": i} for i in range(70, 80))]}, "tt_nobody": {}})
    keep("tiktok_videos/7412345678901234567.json", {"seen": "a cat é", "said": "miaow", "likes": 1200.0, "created": NOW - 9})
    keep("tiktok_videos/7412345678901234570.json", {"seen": None, "likes": "many"})
    keep("instagram_people/contacts_1.json", {
        "ig_zoe-b": {"username": "Zoe.B", "name": "Zoé", "bio": None, "followers": 12, "private": True, "posts_at": 1799999940.5, "newest": POST, "story_seen": "s_3412345678901234567", "story_at": NOW - 5, "posts": [
            {"id": "DCpostABC", "url": POST, "caption": "us  two", "kind": "reel", "cover": "https://cdn.example/a.png"}, {"id": "no", "kind": "reel"}, {"id": "DCother_-1", "kind": "story", "pinned": 0}]},
        "ig_quiet": {"story_seen": "s_1", "posts": "none"}, "ig_none": {"followers": None}})
    keep("instagram_videos/DCpostABC.json", {"kind": "post", "seen": "two people", "said": "", "likes": 5, "caption": "us two", "author": "zoe.b", "name": "Zoé B", "thumbnail": "https://cdn.example/a.png", "views": 0})
    keep("instagram_videos/s_3412345678901234567.json", {"seen": "a beach", "url": "https://www.instagram.com/stories/zoe.b/3412345678901234567/"})
    keep("x_people/contacts_1.json", {"x_bea_b": {"username": "Bea_B", "followers": 40200, "posts_at": NOW - 7, "newest": TWEET}, "x_quiet": {"newest": "https://x.com/quiet/status/9"}})
    keep("x_people/watched.json", {"1790000000000000001": {"url": TWEET, "handle": "@Bea_B", "name": "Bea", "text": "tea \n time " * 90, "counts": {"likes": 12.9, "replies": "3"}, "at": NOW - 7, "seen": "a pot",
                                                           "media": ["x", {"kind": "picture"}, {"url": "https://pbs.example/1.jpg", "kind": "picture"}]},
                                   "20": {"text": None, "media": [{"url": "http://pbs.example/1.jpg"}]}})
    keep("reddit_people/contacts_1.json", {"rd_max-m": {"username": "Max-M", "karma": 1500, "posts_at": 0, "newest": THREAD}})
    keep("reddit_people/watched.json", {"1abc2d": {"url": THREAD, "author": "u/Max-M", "subreddit": "r/cooking", "title": "Soup é" * 80, "text": "", "score": 41, "comments": 7, "comments_said": [], "at": NOW - 9, "media": []}})
    for name in ("cat.png", "gone.jpg", "clip.png"):
        Image.new("RGB", (64, 48), (200, 30, 30)).save(DATA_DIR / "cache" / name)
    for folder, names in ((personas.pictures_dir("zoe"), ("IMG_1.mp4", "IMG_2.png")), (personas.pictures_dir(personas.DEFAULT), ("IMG_1.png",))):
        folder.mkdir(parents=True, exist_ok=True)
        for name in names:
            (folder / name).write_bytes(b"not looked at")
    from app.utils import db
    with db._connect() as conn:
        conn.execute("INSERT INTO pictures (persona, filename, description, original) VALUES ('zoe', 'IMG_1.mp4', 'a cat on a red sofa', '')")


def _get(path, **k):
    return {"path": f"/api/{path}", **k}


def _post(path, send, **k):
    return {"method": "POST", "path": f"/api/{path}", "send": send, **k}


def _asks(on, account, *more):
    """The questions of one social: `more` is (what, what is sent)."""
    return [_post(f"{on}/{what}", {"target": account, **send}) for what, send in more]


_NO = {"ok": False, "reason": "Not signed in é"}
SAYS = {
    "tiktok_1": {
        "tiktok_posts": [{"ok": True, "count": 2}, _NO], "tiktok_action": [{"ok": True, "did": "like"}, {"ok": False}, _NO], "tiktok_comment_text": [{"ok": True, "text": "cute é"}], "tiktok_out": [{"ok": True, "at": NOW, "today": {"like": 1}}],
        "tiktok_visit": [{"ok": True, "handle": "zoe.b"}], "tiktok_leave": [{"ok": True}], "tiktok_foryou": [{"ok": True, "posts": []}], "tiktok_post": [{"ok": True, "url": VIDEO}, {"ok": False, "reason": 5}]},
    "instagram_1": {
        "insta_posts": [{"ok": True}], "insta_stories": [{"ok": True, "stories": [{"id": "1"}]}], "insta_story": [{"ok": True}], "insta_action": [{"ok": True}], "insta_comment_text": [{"ok": True, "text": "é"}], "insta_out": [{"ok": True}],
        "insta_reels": [{"ok": True}], "insta_follow": [{"ok": True}], "insta_note": [{"ok": True}, _NO], "insta_post": [{"ok": True, "url": POST}]},
    "x_1": {
        "x_posts": [_NO, {"ok": True}], "x_mentions": [{"ok": True, "mentions": []}], "x_out": [{"ok": True}], "x_action": [{"ok": True}], "x_follow": [{"ok": True}], "x_post": [{"ok": True, "url": TWEET}],
        "x_thread": [{"ok": True, "posts": [{"handle": "Bea_B", "name": "Bea", "text": "look  at\nthis", "counts": {"likes": 3, "replies": 1}, "at": NOW - 90, "media": [{"url": "https://pbs.example/cat.png", "kind": "picture"}]}, {"handle": "max", "text": "nice"}]},
                     {"ok": True, "posts": [{"handle": "zed", "text": "no picture came", "media": [{"url": "https://pbs.example/none.png"}]}]}, {"ok": True, "posts": []}, _NO],
        "x_fetch": [{"ok": True, "file": "{DATA}/cache/cat.png"}, {"ok": False, "reason": "gone"}]},
    "reddit_1": {"reddit_thread": [_NO]},
    "reddit_2": {
        "reddit_posts": [{"ok": True}], "reddit_inbox": [{"ok": True, "inbox": []}], "reddit_subs": [{"ok": True, "subs": ["cooking"]}], "reddit_out": [{"ok": True}], "reddit_action": [{"ok": True}], "reddit_comment": [{"ok": True}],
        "reddit_follow": [{"ok": True}], "reddit_post": [{"ok": True, "url": THREAD}], "reddit_thread": [{"ok": True, "post": {"title": "Soup"}}, {"ok": True, "post": {"id": "9zz", "author": "max", "title": "Soup", "text": "hot", "score": 5, "comments": 2, "media": [{"url": "https://i.example/gone.jpg"}]},
                                                                                                           "comments": [{"author": "bea", "text": "yes", "score": 2}]}, {"ok": True, "post": {}}], "reddit_fetch": [{"ok": True, "file": "{DATA}/cache/gone.jpg"}]},
    "whatsapp_1": {"wa_state": [{"ok": True, "state": "ready"}], "wa_groups": [{"ok": True, "groups": []}], "wa_status": [{"ok": True, "statuses": []}], "wa_group": [{"ok": True}, _NO], "wa_post_status": [{"ok": True}]}}

_SEES = {"bot.groq_image_model": "talk-eyes", "bot.models": {"replies": [{"provider": "mistral", "model": "parrot"}]}}


@functools.cache
def _pages() -> dict:
    return {k: v for k, v in clips.there(b"a", b"b").items() if not k.startswith("cdn.")}


def _people(on, account, chat, *others):
    return [_get(f"{on}/theirs?target={account}&user_id={u}") for u in (chat, *others)] + [_get(f"{on}/theirs?target={on}_9&user_id={chat}"), _get(f"{on}/theirs?target=&user_id={chat}"), *_asks(on, account, *[("theirs/refresh", {"user_id": u}) for u in (chat, chat, "x")])]


TIKTOK = {"filled": "socials", "web": True, "says": {k: SAYS[k] for k in ("tiktok_1",)}, "set": _SEES, "files": ["play/asked.jsonl"], "cases": [
    *_people("tiktok", "tiktok_1", "tt_zoe-b", "tt_nobody", "tt_never", "ig_zoe", ""), _get("tiktok/theirs?target=x_1&user_id=tt_zoe-b"), _get("tiktok/theirs?target=tiktok_2&user_id=tt_zoe-b"),
    *_asks("tiktok", "tiktok_1", ("action", {"url": VIDEO + "?a=1", "action": "like"}), ("action", {"url": VIDEO, "action": "comment", "text": " so \n cute " * 30}), ("action", {"url": VIDEO, "action": "save"}), ("action", {"url": VIDEO, "action": "comment", "text": " "}),
           ("action", {"url": VIDEO, "action": "share"}), ("action", {"url": "https://example.com/" + VIDEO, "action": "like"}), ("comment-text", {"url": VIDEO}), ("comment-text", {}), ("visit", {"handle": " @Zoe.B "}), ("visit", {"handle": "no one"}), ("visit", {}), ("leave", {}), ("foryou", {}),
           ("caption", {"persona": "zoe", "name": "IMG_1.mp4"}), ("caption", {"persona": "zoe", "name": "IMG_2.png"}), ("caption", {"persona": "nobody", "name": "IMG_1.mp4"}), ("caption", {"persona": "zoe", "name": "../IMG_1.mp4"}), ("caption", {"persona": "zoe", "name": "IMG_9.mp4"}),
           ("post", {"persona": "zoe", "name": "IMG_1.mp4", "caption": " " + "é" * 2100, "dry_run": 1}), ("post", {"persona": "zoe", "name": "IMG_1.mp4", "privacy": "only_me"}), ("post", {"persona": "zoe", "name": "IMG_1.mp4", "privacy": "mum"}), ("post", {"name": "IMG_1.mp4"}), ("post", {})),
    _post("tiktok/leave", {"target": "tiktok_9"}), _post("tiktok/leave", {}), _get("tiktok/out?target=tiktok_1"), _get("tiktok/out?target=tiktok_2"), _get("tiktok/out?target="), _get("tiktok/posting")]}
INSTAGRAM = {"filled": "socials", "web": True, "says": {k: SAYS[k] for k in ("instagram_1",)}, "set": _SEES, "files": ["play/asked.jsonl"], "cases": [
    *_people("instagram", "instagram_1", "ig_zoe-b", "ig_quiet", "ig_none", "ig_never", "tt_zoe", ""),
    _get("instagram/stories?target=instagram_1&user_id=ig_zoe-b"), _get("instagram/stories?target=instagram_1&user_id=5"), _get("instagram/out?target=instagram_1"), _get("instagram/posting"),
    *_asks("instagram", "instagram_1", ("story", {"user_id": "ig_zoe-b"}), ("story", {"user_id": "ig_zoe-b", "action": "reply", "text": " nice \n one"}), ("story", {"user_id": "ig_zoe-b", "action": "reply", "emoji": "🔥" * 9}), ("story", {"user_id": "ig_zoe-b", "action": "reply"}),
           ("story", {"user_id": "ig_zoe-b", "action": "like"}), ("action", {"url": POST + "?igsh=1", "action": "like"}), ("action", {"url": POST, "action": "comment"}), ("action", {"url": "https://www.instagram.com/zoe.b/", "action": "like"}), ("comment-text", {"url": POST}), ("reels", {}),
           ("follow", {"username": "@Zoe.B"}), ("follow", {"username": "zoe b"}), ("note", {"text": "é " * 50}), ("note", {}), ("caption", {"persona": "zoe", "name": "IMG_2.png", "as": "story"}), ("caption", {"persona": "zoe", "name": "IMG_1.mp4", "as": "book"}), ("caption", {"name": "IMG_1.gif"}),
           ("caption", {"name": "a/b.png"}), ("caption", {}), ("post", {"persona": "zoe", "name": "IMG_2.png", "caption": "hey"}), ("post", {"persona": "zoe", "name": "IMG_1.mp4", "as": "reel", "dry_run": True}), ("post", {"persona": "zoe", "name": "IMG_2.png", "as": "reel"}),
           ("post", {"persona": "zoe", "name": "IMG_2.png", "as": "book"}), ("post", {"persona": "zoe", "name": "IMG_7.png"}), ("post", {"persona": "nobody", "name": "IMG_2.png"}))]}
FEEDS = {"filled": "socials", "says": {k: SAYS[k] for k in ("x_1", "reddit_2")}, "set": {"reddit.enabled": True, "reddit.subreddits": "r/Cooking, soup;Soup"}, "files": ["play/asked.jsonl"], "cases": [
    *_people("x", "x_1", "x_bea_b", "x_quiet", "x_never", "x_a-b", ""), _get("x/mentions?target=x_1&since=5"), _get("x/mentions?target=x_1"), _get(f"x/thread?target=x_1&url={TWEET}"), _get("x/thread?target=x_1&url=nothing"), _get(f"x/thread?target=&url={TWEET}"),
    _get("x/out?target=x_1"), _get("x/posting"),
    *_asks("x", "x_1", ("action", {"url": TWEET, "action": "like"}), ("action", {"url": TWEET, "action": "quote", "text": "é" * 200}), ("action", {"url": TWEET, "action": "save"}), ("action", {"url": TWEET}), ("action", {"url": "x", "action": "like"}), ("follow", {"username": " @Bea_B"}), ("follow", {"username": "b-b"}),
           ("post", {"text": " hey \n é ", "dry_run": True}), ("post", {"text": "with one", "picture": "IMG_2.png", "persona": "zoe"}), ("post", {"text": "his", "picture": "IMG_1.png"}), ("post", {"text": "his", "picture": "IMG_2.png"}), ("post", {"text": "his", "picture": "../IMG_1.png"}), ("post", {"text": " "})),
    *_people("reddit", "reddit_2", "rd_max-m", "rd_never", "rd_x", ""), _get("reddit/theirs?target=reddit_1&user_id=rd_max-m"), _get("reddit/inbox?target=reddit_2"), _get("reddit/subs?target=reddit_2"), _get("reddit/out?target=reddit_2"), _get(f"reddit/thread?target=reddit_2&url={THREAD}"),
    _get("reddit/thread?target=reddit_2&url=x"), _get("reddit/posting"),
    *_asks("reddit", "reddit_2", ("action", {"url": THREAD, "action": "upvote"}), ("action", {"url": THREAD, "action": "like"}), ("comment", {"url": THREAD, "text": " good "}), ("comment", {"url": THREAD}), ("comment", {"url": "x", "text": "good"}), ("follow", {"username": "u/Max-M"}), ("follow", {"username": "ab"}),
           ("post", {"title": " Soup ", "text": "hot", "where": "r/cooking", "flair": "Food"}), ("post", {"title": "Soup", "where": "Soup", "link": "https://example.com", "dry_run": 1}), ("post", {"title": "Soup", "where": "tea"}), ("post", {"title": "Soup", "where": "u_made_up"}),
           ("post", {"title": "Soup", "where": "a b"}), ("post", {"title": "Soup", "picture": "IMG_2.png", "persona": "zoe"}), ("post", {"title": "Soup", "picture": "IMG_2.png"}), ("post", {"text": "no title"}))]}
WHATSAPP = {"filled": "socials", "says": {k: SAYS[k] for k in ("whatsapp_1",)}, "set": {"whatsapp.status.post": True}, "files": ["play/asked.jsonl"], "cases": [
    *[_get(f"whatsapp/{w}?target=whatsapp_1") for w in ("state", "groups", "statuses")], _get("whatsapp/state?target="), _get("whatsapp/posting"),
    *_asks("whatsapp", "whatsapp_1", ("group/leave", {"chat": "wag_15550100-1"}), ("group/leave", {"chat": "wag_15550100-1"}), ("group/leave", {"chat": "wa_15550100"}), ("status", {"text": " hey "}), ("status", {"text": "é" * 900, "picture": "IMG_2.png", "persona": "zoe", "dry_run": True}),
           ("status", {"picture": "IMG_1.png"}), ("status", {"picture": "IMG_1.png", "persona": "nobody"}), ("status", {}))]}


def _card(on, url, **k):
    return _get(f"chats/{on}-card?url={quote(url)}", **k)


CARDS = {"filled": "socials", "web": True, "sites": _pages(), "says": {k: SAYS[k] for k in ("x_1", "reddit_2")}, "set": {"reddit.enabled": True, **_SEES}, "files": ["play/asked.jsonl", "cache/*.png", "cache/*.jpg"], "cases": [
    *[_card("tiktok", u) for u in (clips.A_CAT, clips.A_LOST, f"look {clips.A_LOST}", f" {clips.A_LOST}. ", "https://example.com/", "")],
    *[_card("instagram", u) for u in (POST, clips.REEL, clips.LOOKS, clips.STORY, "https://www.instagram.com/p/DCnothing/", "https://www.instagram.com/zoe.b/", f"see {POST}")],
    *[_card("x", u) for u in (TWEET, "https://twitter.com/quiet/status/20?s=1", *(f"https://x.com/bea_b/status/{i}" for i in (31, 32, 33, 34)), "https://x.com/bea_b", "")],
    # Read before: what is said of it now is when that was.
    _card("x", "https://x.com/bea_b/status/31", changes=["at"]),
    *[_card("reddit", u) for u in (THREAD, "https://www.reddit.com/r/tea/comments/8yy", "https://redd.it/9zz", "https://redd.it/7xx", "https://www.reddit.com/r/tea/")], _card("reddit", "https://redd.it/9zz", changes=["at"])]}
# Nobody is signed in: what isn't known says so at once.
ALONE = {"filled": "socials", "set": {"tiktok.posting.enabled": False, "tiktok.posting.privacy": "friends", "instagram.posting.enabled": False, "reddit.posting.where": "tea", "reddit.posting.max_chars": 500, "x.posting.max_chars": "90"}, "cases": [
    _card("x", "https://x.com/bea_b/status/31"), _card("reddit", "https://redd.it/9zz"), _card("reddit", THREAD), *[_get(f"{on}/posting") for on in ("tiktok", "instagram", "x", "reddit", "whatsapp")],
    *_asks("tiktok", "tiktok_1", ("post", {"persona": "zoe", "name": "IMG_1.mp4"}), ("foryou", {})), *_asks("instagram", "instagram_1", ("post", {"persona": "zoe", "name": "IMG_2.png"}))]}

GROUPS = {"socials_tiktok": TIKTOK, "socials_instagram": INSTAGRAM, "socials_feeds": FEEDS, "socials_whatsapp": WHATSAPP, "socials_cards": CARDS, "socials_alone": ALONE}
