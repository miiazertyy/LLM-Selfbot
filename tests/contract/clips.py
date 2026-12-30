"""The pages of a made-up TikTok, Instagram and Snapchat, for bridge_check.py: {address: [status, what is there, its headers]}."""
import functools
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

NOW = 1_800_000_000
TIKTOK, SHORT, GRAM = "www.tiktok.com", "vm.tiktok.com", "www.instagram.com"
CAT, TRIP, LOST = "7412345678901234567", "7412345678901234568", "7412345678901234569"


@functools.cache
def film() -> bytes:
    """Three seconds of a colour that changes, with a tone. Only where there is ffmpeg to make and to read it."""
    if not shutil.which("ffmpeg"):
        return b"no video"
    with tempfile.TemporaryDirectory() as t:
        to = Path(t) / "a.mp4"
        subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=c=0x0963c8:s=320x240:d=3:r=10", "-f", "lavfi", "-i", "sine=frequency=440:duration=3", "-shortest", "-pix_fmt", "yuv420p", str(to)], check=True)
        return to.read_bytes()


def page(data=None, head="", body=""):
    script = f'<script id="__UNIVERSAL_DATA_FOR_REHYDRATION__" type="application/json">{json.dumps(data)}</script>' if data else ""
    return f"<!doctype html><html><head>{head}</head><body>{body}{script}</body></html>"


def tiktok(n, who="zoe.b", *, stats=None, more=None, **post):
    item = {"id": n, "desc": "my  cat\n#cat é", "createTime": str(NOW - 3 * 86400), "author": {"uniqueId": who, "nickname": "Zoé B", "verified": True}, "music": {"title": "original sound", "authorName": "zoe"},
            "stats": {"playCount": 458300, "diggCount": 1200, "commentCount": 0, **(stats or {})}, "statsV2": {"shareCount": "12"}, **post}
    return page({"__DEFAULT_SCOPE__": {"webapp.app-context": {"x": 1}, "webapp.video-detail": {"itemInfo": {"itemStruct": item}}, **(more or {})}})


def og(**says):
    return "".join(f'<meta data-x="1" property="og:{k}" content="{v}"/>' for k, v in says.items())


def gram(code, **post):
    media = {"shortcode": code, "owner": {"username": "Zoe.B", "full_name": "Zoé B"}, "edge_media_to_caption": {"edges": [{"node": {"text": "us two\n:)"}}]}, "edge_media_preview_like": {"count": 12000}, "edge_media_to_comment": {"count": 4}, "taken_at_timestamp": NOW - 86400 * 40, **post}
    return f"<html><script>window.__additionalDataLoaded('extra',{json.dumps({'shortcode_media': media})});</script></html>"


def there(png: bytes, red: bytes) -> dict:
    """Everything there is. `png` and `red`: two pictures."""
    picture = lambda raw: [200, raw, {"content-type": "image/png"}]  # noqa: E731
    video = [200, film(), {"content-type": "video/mp4"}]
    moves = {"video": {"duration": 3, "cover": "https://cdn.example/cover.png", "playAddr": "https://cdn.example/full.mp4",
                       "bitrateInfo": [{"Bitrate": 900, "PlayAddr": {"DataSize": 5, "UrlList": ["https://cdn.example/big.mp4"]}}, {"Bitrate": 300, "PlayAddr": {"DataSize": "9", "UrlList": ["http://cdn.example/no.mp4", "https://cdn.example/gone.mp4", "https://cdn.example/small.mp4"]}},
                                       {"Bitrate": 1, "PlayAddr": {"DataSize": 50_000_000, "UrlList": ["https://cdn.example/huge.mp4"]}}]}}
    photos = {"imagePost": {"images": [{"imageURL": {"urlList": [u]}} for u in ("https://cdn.example/a.png", "https://cdn.example/b.png", "https://cdn.example/gone.png")]}}
    return {
        f"{TIKTOK}/@zoe.b/video/{CAT}": [200, tiktok(CAT, **moves), {"set-cookie": "tt_chain_token=abc; Path=/; Secure"}],
        f"{SHORT}/ZMcat/": [301, "", {"location": f"https://{TIKTOK}/@zoe.b/video/{CAT}"}],
        f"{TIKTOK}/@zoe.b/photo/{TRIP}": [200, tiktok(TRIP, stats={"diggCount": 9_999, "playCount": 1_250_000}, **photos), {}],
        f"{SHORT}/ZMtrip/": [302, "", {"location": f"https://{TIKTOK}/@zoe.b/photo/{TRIP}"}],
        f"{TIKTOK}/@zoe.b/video/{LOST}": [200, page(body="<h1>Verify to continue</h1>"), {}],
        f"{TIKTOK}/oembed?url=https%3A%2F%2F{TIKTOK}%2F%40zoe.b%2Fvideo%2F{LOST}": [200, {"author_unique_id": "zoe.b", "title": "gone  soon " + "long " * 60, "thumbnail_url": "https://cdn.example/cover.png"}, {}],
        "cdn.example/cover.png": picture(red), "cdn.example/a.png": picture(png), "cdn.example/b.png": picture(red), "cdn.example/gone.png": [404, "", {}],
        "cdn.example/small.mp4": video, "cdn.example/gone.mp4": [403, "", {}],
        f"{GRAM}/p/DCpostABC/embed/captioned/": [200, gram("DCpostABC", edge_sidecar_to_children={"edges": [{"node": {"display_url": "https://cdn.example/a.png"}}, {"node": {"display_url": "https://cdn.example/b.png"}}]}), {}],
        f"{GRAM}/p/DCreelABC/embed/captioned/": [200, gram("DCreelABC", is_video=True, video_url="https://cdn.example/small.mp4", display_url="https://cdn.example/a.png", video_view_count=33_000_000, edge_media_preview_like={"count": -1}), {}],
        f"{GRAM}/p/DClooksABC/embed/captioned/": [200, page(head=og(title="Zoé (@zoe.b) on Instagram", image="https://cdn.example/a.png?x=1&amp;y=2"), body='<a class="UsernameText">zoe.b</a><div class="Caption"><a>zoe.b</a> a &amp; b<br/>so</div>'), {}],
        "cdn.example/a.png?x=1&y=2": picture(png),
        f"{GRAM}/p/DChiddenABC/embed/captioned/": [200, gram("DChiddenABC", is_video=True, display_url="https://cdn.example/b.png"), {}],
        "www.snapchat.com/spotlight/W7_catcatcat": [200, page(head=og(title="1.2K likes, 40 comments, 3 shares | My cat | Zoé (@zoe.b) | Date 1/2/26", video="https://cdn.example/small.mp4", description="A cat, and more.") + '<link rel="canonical" href="https://www.snapchat.com/spotlight/W7_catcatcat">'), {}],
        "www.snapchat.com/spotlight/W7_silentone": [200, page(head=og(title="Only this", description="Nothing here moves.")), {}],
    }


def at(where: str) -> str:
    return f"https://{where}"


#: Links to them, by what comes of each.
A_CAT, A_CAT_SHORT, A_TRIP, A_LOST = at(f"{TIKTOK}/@zoe.b/video/{CAT}"), at(f"{SHORT}/ZMcat/"), at(f"{SHORT}/ZMtrip/"), at(f"{TIKTOK}/@zoe.b/video/{LOST}")
POST, REEL, LOOKS, HIDDEN = (at(f"{GRAM}/{k}/DC{n}ABC/") for k, n in (("p", "post"), ("reel", "reel"), ("p", "looks"), ("reel", "hidden")))
STORY = at(f"{GRAM}/stories/zoe.b/3412345678901234567/")
SPOT, SILENT = at("www.snapchat.com/spotlight/W7_catcatcat"), at("www.snapchat.com/spotlight/W7_silentone")
