"""A made-up Telegram for bridge_check.py: a server on this computer that speaks its protocol, MTProto, as far as an account that is
signed in needs it. Both libraries (Telethon for Python, grammers for Rust) have the server's address and the key they share with
it in their session, so either one talks to this without knowing better.

    there = Telegram()                   # there.session is what TELEGRAM_SESSION_1 has to be
    there.comes(there.message(SAM, "hi"))
    there.did()                          # what it was asked to do
"""
import base64
import hashlib
import io
import os
import re
import socket
import struct
import threading
import time
import zlib

from telethon import password
from telethon.crypto import AES
from telethon.extensions import BinaryReader
from telethon.tl import functions as f, types as t
from telethon.tl.core import GzipPacked, MessageContainer
from telethon.tl.core.tlmessage import TLMessage

ME, SAM, LOU, STRANGER = 777000111, 5001, 5002, 5009
US, SMALL, NEWS = 1200, 300, 1300
#: What an account asks for by itself, each library in its own way. Nobody notices any of it.
OWN = ("InvokeWithLayer", "GetConfig", "GetState", "GetDifference", "GetChannelDifference", "GetUsers", "GetChannels", "GetChats", "GetDialogs", "GetFile", "GetMessages", "SaveFilePart", "Ping", "PingDelayDisconnect", "GetHistory",
       "Search", "GetFullUser", "GetFullChannel", "GetFullChat", "MsgsAck", "HttpWait", "GetPeerDialogs", "GetFutureSalts", "DestroySession")


class Refused(Exception):
    def __init__(self, code, what):
        super().__init__(what)
        self.code, self.what = code, what


def vector(items) -> bytes:
    return struct.pack("<II", 0x1cb5c415, len(items)) + b"".join(bytes(i) for i in items)


# Two-step verification, as Telegram does it (https://core.telegram.org/api/srp): its own prime, and a made-up password.
PRIME = int(
    "c71caeb9c6b1c9048e6c522f70f13f73980d40238e3e21c14934d037563d930f48198a0aa7c14058229493d22530f4dbfa336f6e0ac925139543aed44cce7c37"
    "20fd51f69458705ac68cd4fe6b6b13abdc9746512969328454f18faf8c595f642477fe96bb2a941d5bcd1d4ac8cc49880708fa9b378e3c4f3a9060bee67cf9a4"
    "a4a695811051907e162753b56b0f6b410dba74d8a84b2a14b3144e0ef1284754fd17ed950d5965b4b9dd46582db1178d169c6bc465b0d6ff9ca3928fef5b9ae4"
    "e418fc15e83ebea0f87fa9ff5eed70050ded2849f47bf959d956850ce929851f0d8115f635b105ee2e4e15d04b2454bf6f4fadf034b10403119cd8e3b92fcc5b", 16)
PASSWORD = "Café 42 "
#: Who can sign in, and what for: the code is always 12345.
PLAIN, LOCKED, NOBODYS = "+15550100001", "+15550100002", "+15550100003"


class SignIns:
    """What a made-up Telegram answers who signs in."""
    out = False         # a code was asked for, and nobody is in yet

    def _in(self):
        self.out = False
        return t.auth.Authorization(user=self.users[ME])

    def _SendCode(self, a):
        if a.api_hash == "0" * 32:
            raise Refused(400, "API_ID_INVALID")
        for ending, code, what in (("9", 400, "PHONE_NUMBER_INVALID"), ("8", 400, "PHONE_NUMBER_BANNED"), ("7", 420, "FLOOD_WAIT_300"), ("6", 400, "PHONE_NUMBER_FLOOD")):
            if a.phone_number.endswith(ending):
                raise Refused(code, what)
        self.signing, self.out = "+" + a.phone_number.lstrip("+"), True      # Telethon leaves the + out
        return t.auth.SentCode(type=t.auth.SentCodeTypeApp(length=5), phone_code_hash="made-up-hash")

    def _SignIn(self, a):
        if a.phone_code_hash != "made-up-hash" or "+" + a.phone_number.lstrip("+") != self.signing:
            raise Refused(400, "PHONE_CODE_HASH_EMPTY")
        if a.phone_code != "12345":
            raise Refused(400, "PHONE_CODE_EXPIRED" if a.phone_code == "99999" else "PHONE_CODE_INVALID")
        if self.signing == LOCKED:
            raise Refused(401, "SESSION_PASSWORD_NEEDED")
        return t.auth.AuthorizationSignUpRequired() if self.signing == NOBODYS else self._in()

    def _GetPassword(self, _):
        self.algo = t.PasswordKdfAlgoSHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow(salt1=b"salt one", salt2=b"salt two", g=3, p=PRIME.to_bytes(256, "big"))
        self.verifier, self.secret = pow(3, int.from_bytes(password.compute_hash(self.algo, PASSWORD), "big"), PRIME), int.from_bytes(os.urandom(256), "big")
        k = int.from_bytes(password.sha256(self.algo.p, password.big_num_for_hash(3)), "big")
        self.b = (k * self.verifier + pow(3, self.secret, PRIME)) % PRIME
        return t.account.Password(new_algo=self.algo, new_secure_algo=t.SecurePasswordKdfAlgoUnknown(), secure_random=os.urandom(256), has_password=True, current_algo=self.algo, srp_B=self.b.to_bytes(256, "big"), srp_id=77)

    def _CheckPassword(self, a):
        """Whether who asks knows the password: only then do both come to the same number."""
        got, b, p = int.from_bytes(a.password.A, "big"), self.b.to_bytes(256, "big"), self.algo.p
        u = int.from_bytes(password.sha256(a.password.A, b), "big")
        both = password.sha256(password.big_num_for_hash(pow(got * pow(self.verifier, u, PRIME), self.secret, PRIME)))
        m = password.sha256(password.xor(password.sha256(p), password.sha256(password.big_num_for_hash(3))), password.sha256(self.algo.salt1), password.sha256(self.algo.salt2), a.password.A, b, both)
        if a.password.srp_id != 77 or m != a.password.M1:
            raise Refused(400, "PASSWORD_HASH_INVALID")
        return self._in()


class Telegram(SignIns):
    def __init__(self, now=None, pictures=None):
        self.began, self.now0 = time.time(), now or time.time()
        self.key = hashlib.sha256(b"made up").digest() * 8
        self.key_id = hashlib.sha1(self.key).digest()[-8:]
        self.s = socket.create_server(("127.0.0.1", 0))
        self.port = self.s.getsockname()[1]
        self.session = "1" + base64.urlsafe_b64encode(struct.pack(">B4sH256s", 2, socket.inet_aton("127.0.0.1"), self.port, self.key)).decode()
        self.lock, self.links, self.asked, self.last_id = threading.RLock(), [], [], 0
        self.pts, self.channel_pts, self.mid, self.refuse, self.known = 100, {US: 50, NEWS: 70}, 900, {}, True
        self.files = pictures or {}
        self.parts, self.came = {}, 0        # how many connections it had
        self.missed = []                     # (state, message), for who comes back and asks what it missed
        self.users = {
            ME: t.User(id=ME, is_self=True, access_hash=11, first_name="Zoé", last_name="Ray", username="zoe_r", phone="33612345678", status=t.UserStatusOffline(0)),
            SAM: t.User(id=SAM, access_hash=22, first_name="Sam", username="sammy", contact=True, photo=t.UserProfilePhoto(photo_id=61, dc_id=2)),
            LOU: t.User(id=LOU, access_hash=33, first_name="Lou", last_name="Bell"),
            STRANGER: t.User(id=STRANGER, access_hash=99, username="stranger_x"),
        }
        when = self.date()
        rights = t.ChatBannedRights(until_date=0)
        self.chats = {
            US: t.Channel(id=US, title="Us  all", photo=t.ChatPhotoEmpty(), date=when, access_hash=44, megagroup=True, default_banned_rights=rights),
            NEWS: t.Channel(id=NEWS, title="News", photo=t.ChatPhotoEmpty(), date=when, access_hash=55, broadcast=True),
            SMALL: t.Chat(id=SMALL, title="Small one", photo=t.ChatPhotoEmpty(), participants_count=3, date=when, version=1),
        }
        self.kept = {}      # every message there is, by chat and number
        self.closed = False
        threading.Thread(target=self._open, daemon=True).start()

    # ── What there is ─────────────────────────────────────────────────────────

    def time(self):
        return self.now0 + (time.time() - self.began)      # never a hair before it

    def date(self, ago=0):
        return int(self.time() - ago)

    def peer(self, chat):
        return t.PeerUser(chat) if chat in self.users else t.PeerChat(chat) if chat == SMALL else t.PeerChannel(chat)

    def message(self, chat, text="", who=None, ago=0, mine=False, mid=None, at=None, **more):
        """One more message in a chat, from the one it is with if nobody else is named."""
        with self.lock:
            self.mid = mid or self.mid + 1
            who = ME if mine else who or (chat if chat in self.users else None)
            m = t.Message(id=self.mid, peer_id=self.peer(chat), date=at or self.date(ago), message=text, out=mine, post=chat == NEWS or None, from_id=self.peer(who) if who and chat not in self.users else None, **more)
            self.kept[(chat, self.mid)] = m
            return m

    def photo(self, n, data, ext="jpg"):
        self.files[n] = data
        return t.MessageMediaPhoto(photo=t.Photo(id=n, access_hash=n, file_reference=b"r", date=self.date(), sizes=[t.PhotoSize(type="x", w=4, h=4, size=len(data))], dc_id=2))

    def document(self, n, data, mime, *attributes):
        self.files[n] = data
        return t.MessageMediaDocument(document=t.Document(id=n, access_hash=n, file_reference=b"r", date=self.date(), mime_type=mime, size=len(data), dc_id=2, attributes=list(attributes)))

    # ── What comes ────────────────────────────────────────────────────────────

    def _about(self, *peers):
        ids = [getattr(p, k) for p in peers if p for k in ("user_id", "chat_id", "channel_id") if hasattr(p, k)]
        return [self.users[i] for i in ids if i in self.users], [self.chats[i] for i in ids if i in self.chats]

    def updates(self, *all_, peers=()):
        users, chats = self._about(*peers)
        self.push(t.Updates(updates=list(all_), users=users, chats=chats, date=self.date(), seq=0))

    def _next(self, chat):
        """The state after one more thing in a chat: the supergroups and channels count for themselves."""
        if chat in self.channel_pts:
            self.channel_pts[chat] += 1
            return self.channel_pts[chat]
        self.pts += 1
        return self.pts

    def comes(self, m, edited=False):
        with self.lock:
            chat = getattr(m.peer_id, "user_id", None) or getattr(m.peer_id, "chat_id", None) or m.peer_id.channel_id
            pts, big = self._next(chat), chat in self.channel_pts
            if not big and not edited:
                self.missed.append((pts, m))
            kind = (t.UpdateEditChannelMessage if big else t.UpdateEditMessage) if edited else t.UpdateNewChannelMessage if big else t.UpdateNewMessage
            self.updates(kind(message=m, pts=pts, pts_count=1), peers=(m.peer_id, m.from_id))

    def deleted(self, chat, *mids):
        with self.lock:
            pts = self._next(chat)
            self.updates(t.UpdateDeleteChannelMessages(channel_id=chat, messages=list(mids), pts=pts, pts_count=1) if chat in self.channel_pts else t.UpdateDeleteMessages(messages=list(mids), pts=pts, pts_count=1),
                         peers=(self.peer(chat),) if chat in self.channel_pts else ())

    # ── The protocol ──────────────────────────────────────────────────────────

    def _open(self):
        while not self.closed:
            try:
                c, _ = self.s.accept()
            except OSError:
                return
            self.came += 1
            threading.Thread(target=self._talk, args=(Link(self, c),), daemon=True).start()

    def _talk(self, link):
        try:
            while True:
                size = struct.unpack("<i", link.read(4))[0]
                packet = link.read(size - 4)
                if packet[4:12] != self.key_id or not self.known:
                    link.packet(struct.pack("<i", -404))        # it doesn't know this key: the sign-in is gone
                    continue
                self._heard(link, packet[4:-4])
        except (OSError, EOFError):
            pass
        finally:
            with self.lock:
                if link in self.links:
                    self.links.remove(link)
            link.c.close()

    def _mix(self, msg_key, x):
        a, b = hashlib.sha256(msg_key + self.key[x:x + 36]).digest(), hashlib.sha256(self.key[x + 40:x + 76] + msg_key).digest()
        return a[:8] + b[8:24] + a[24:], b[:8] + a[8:24] + b[24:]

    def _heard(self, link, body):
        plain = AES.decrypt_ige(body[24:], *self._mix(body[8:24], 0))
        link.about, (n, _seq, size) = plain[:16], struct.unpack("<qii", plain[16:32])
        with self.lock:
            if link not in self.links:
                self.links.append(link)
        self._one(link, n, BinaryReader(plain[32:32 + size]).tgread_object())

    def _one(self, link, n, asked):
        if isinstance(asked, MessageContainer):
            for m in asked.messages:
                self._one(link, m.msg_id, m.obj)
            return
        if isinstance(asked, GzipPacked):
            return self._one(link, n, BinaryReader(asked.data).tgread_object())
        while isinstance(asked, (f.InvokeWithLayerRequest, f.InitConnectionRequest, f.InvokeWithoutUpdatesRequest, f.InvokeAfterMsgRequest)):
            asked = asked.query
        kind = type(asked).__name__
        if kind in ("PingRequest", "PingDelayDisconnectRequest"):
            return link.send(bytes(t.Pong(msg_id=n, ping_id=asked.ping_id)), 1)
        if kind in ("MsgsAck", "HttpWaitRequest"):
            return
        with self.lock:
            if kind.removesuffix("Request") not in OWN:
                self.asked.append(asked)
            try:
                if kind in self.refuse:
                    raise Refused(*self.refuse[kind])
                got = getattr(self, f"_{kind.removesuffix('Request')}")(asked)
            except AttributeError as e:
                if f"_{kind.removesuffix('Request')}" not in str(e):
                    raise
                got = t.RpcError(error_code=400, error_message=f"NOT_MADE_UP_{kind}")
                print("The made-up Telegram has no", kind, flush=True)
            except Refused as e:
                got = t.RpcError(error_code=e.code, error_message=e.what)
            then = None
            if isinstance(got, tuple):
                got, then = got
            if isinstance(got, bool):
                got = struct.pack("<I", 0x997275b5 if got else 0xbc799737)
            link.send(struct.pack("<Iq", 0xf35c6d01, n) + bytes(got), 1)
            if then:
                then()

    def push(self, what):
        with self.lock:
            for link in list(self.links):
                try:
                    link.send(bytes(what), 3)
                except OSError:
                    pass

    def hang_up(self):
        """The connection breaks."""
        with self.lock:
            for link in list(self.links):
                try:
                    link.c.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass

    def away(self):
        """Nobody gets through anymore, until `back`."""
        try:
            self.s.shutdown(socket.SHUT_RDWR)       # on Linux closing it alone leaves the one who waits there waiting
        except OSError:
            pass
        self.s.close()
        self.hang_up()

    def back(self):
        self.s = socket.create_server(("127.0.0.1", self.port))
        threading.Thread(target=self._open, daemon=True).start()

    def stop(self):
        self.closed = True
        self.away()

    # ── What it answers ───────────────────────────────────────────────────────

    def _id(self, peer):
        return ME if type(peer).__name__ in ("InputPeerSelf", "InputUserSelf") else next(getattr(peer, k) for k in ("user_id", "chat_id", "channel_id") if hasattr(peer, k))

    def _GetConfig(self, _):
        return t.Config(date=self.date(), expires=self.date(-3600), test_mode=False, this_dc=2, dc_options=[], dc_txt_domain_name="x", chat_size_max=200, megagroup_size_max=200000, forwarded_count_max=100, online_update_period_ms=210000,
                        offline_blur_timeout_ms=5000, offline_idle_timeout_ms=30000, online_cloud_timeout_ms=300000, notify_cloud_delay_ms=30000, notify_default_delay_ms=1500, push_chat_period_ms=60000, push_chat_limit=2, edit_time_limit=172800,
                        revoke_time_limit=2147483647, revoke_pm_time_limit=2147483647, rating_e_decay=2419200, stickers_recent_limit=200, channels_read_media_period=604800, call_receive_timeout_ms=20000, call_ring_timeout_ms=90000,
                        call_connect_timeout_ms=30000, call_packet_timeout_ms=10000, me_url_prefix="https://t.me/", caption_length_max=1024, message_length_max=4096, webfile_dc_id=4)

    def _GetState(self, _):
        return t.updates.State(pts=self.pts, qts=0, date=self.date(), seq=0, unread_count=0)

    def _GetDifference(self, a):
        missed = [m for pts, m in self.missed if pts > a.pts]
        if not missed:
            return t.updates.DifferenceEmpty(date=self.date(), seq=0)
        users, chats = self._about(*(p for m in missed for p in (m.peer_id, m.from_id)))
        return t.updates.Difference(new_messages=missed, new_encrypted_messages=[], other_updates=[], chats=chats, users=users, state=self._GetState(None))

    def _GetChannelDifference(self, a):
        return t.updates.ChannelDifferenceEmpty(pts=self.channel_pts[a.channel.channel_id], final=True, timeout=30)

    def _GetUsers(self, a):
        if self.out:        # Telethon asks this first, and takes an answer for being signed in already
            raise Refused(401, "AUTH_KEY_UNREGISTERED")
        return vector([self.users.get(self._id(u)) or t.UserEmpty(id=self._id(u)) for u in a.id])

    def _GetFullUser(self, a):
        u = self.users[self._id(a.id)]
        full = t.UserFull(id=u.id, settings=t.PeerSettings(), notify_settings=t.PeerNotifySettings(), common_chats_count=0, about="Likes bikes" if u.id == SAM else None)
        return t.users.UserFull(full_user=full, chats=[], users=[u])

    def _GetChannels(self, a):
        found = [self.chats[c.channel_id] for c in a.id if c.channel_id in self.channel_pts]
        if not found:
            raise Refused(400, "CHANNEL_INVALID")
        return t.messages.Chats(chats=found)

    def _GetChats(self, a):
        if any(i != SMALL for i in a.id):
            raise Refused(400, "CHAT_ID_INVALID")
        return t.messages.Chats(chats=[self.chats[i] for i in a.id])

    def _GetDialogs(self, a):
        last = {}
        for (chat, mid), m in self.kept.items():
            if chat not in last or m.id > last[chat].id:
                last[chat] = m
        order = sorted(last, key=lambda c: (-int(last[c].date), c))
        got = [t.Dialog(peer=self.peer(c), top_message=last[c].id, read_inbox_max_id=0, read_outbox_max_id=0, unread_count=2 if c == SAM else 0, unread_mentions_count=0, unread_reactions_count=0, unread_poll_votes_count=0,
                        notify_settings=t.PeerNotifySettings(), pts=self.channel_pts.get(c)) for c in order]
        if a.offset_id or type(a.offset_peer).__name__ != "InputPeerEmpty":
            got, last = [], {}
        return t.messages.Dialogs(dialogs=got, messages=list(last.values()), chats=[self.chats[c] for c in last if c in self.chats], users=[self.users[c] for c in {*last, ME} if c in self.users])

    def _some(self, a, words=""):
        chat = self._id(a.peer)
        got = sorted((m for (c, _), m in self.kept.items() if c == chat and (not words or words.lower() in m.message.lower()) and (not a.max_id or m.id < a.max_id) and (not a.offset_id or m.id < a.offset_id)), key=lambda m: -m.id)
        all_ = len(got)
        users, chats = self._about(self.peer(chat), *(m.from_id for m in got))
        return t.messages.MessagesSlice(count=all_, messages=got[:a.limit], topics=[], chats=chats, users=[*users, self.users[ME]])

    def _GetHistory(self, a):
        return self._some(a)

    def _Search(self, a):
        return self._some(a, a.q)

    def _GetMessages(self, a):
        chat = getattr(getattr(a, "channel", None), "channel_id", None)
        # "What this one answers", or a message by its number.
        of = lambda i: self.kept[(chat, i.id)].reply_to.reply_to_msg_id if type(i).__name__ == "InputMessageReplyTo" else i.id
        got = [next((m for (c, mid), m in self.kept.items() if mid == of(i) and (c == chat if chat else c not in self.channel_pts)), t.MessageEmpty(id=i.id, peer_id=None)) for i in a.id]
        return t.messages.Messages(messages=got, topics=[], chats=[], users=[self.users[ME]])

    def _sent(self, a, media=None):
        chat = self._id(a.peer)
        m = self.message(chat, a.message, mine=True, media=media, reply_to=t.MessageReplyHeader(reply_to_msg_id=a.reply_to.reply_to_msg_id) if a.reply_to else None)
        pts = self._next(chat)
        if chat in self.users and not media:
            return t.UpdateShortSentMessage(id=m.id, pts=pts, pts_count=1, date=m.date, out=True)
        new = (t.UpdateNewChannelMessage if chat in self.channel_pts else t.UpdateNewMessage)(message=m, pts=pts, pts_count=1)
        users, chats = self._about(m.peer_id, t.PeerUser(ME))
        return t.Updates(updates=[t.UpdateMessageID(id=m.id, random_id=a.random_id), new], users=users, chats=chats, date=m.date, seq=0)

    def _SendMessage(self, a):
        return self._sent(a)

    def _SaveFilePart(self, a):
        self.parts.setdefault(a.file_id, {})[a.file_part] = a.bytes
        return True

    def _SendMedia(self, a):
        n = a.media.file.id
        data = b"".join(self.parts[n][i] for i in sorted(self.parts[n]))
        a.had = len(data)
        return self._sent(a, self.photo(n % 100000, data) if isinstance(a.media, t.InputMediaUploadedPhoto) else self.document(n % 100000, data, a.media.mime_type, *a.media.attributes))

    def _SetTyping(self, _):
        return True

    def _UpdateStatus(self, _):
        return True

    def _ReadHistory(self, a):
        return True if hasattr(a, "channel") else t.messages.AffectedMessages(pts=self.pts, pts_count=0)

    def _ReadContents(self, _):
        return t.messages.AffectedMessages(pts=self.pts, pts_count=0)

    def _nothing(self):
        return t.Updates(updates=[], users=[], chats=[], date=self.date(), seq=0)

    def _SendReaction(self, a):
        return self._nothing()

    def _UpdatePinnedMessage(self, a):
        return self._nothing()

    def _DiscardCall(self, _):
        return self._nothing()

    def _EditMessage(self, a):
        chat = self._id(a.peer)
        m = self.kept.get((chat, a.id))
        if not m:
            raise Refused(400, "MESSAGE_ID_INVALID")
        m.message, m.edit_date = a.message, self.date()
        pts = self._next(chat)
        users, chats = self._about(m.peer_id)
        return t.Updates(updates=[(t.UpdateEditChannelMessage if chat in self.channel_pts else t.UpdateEditMessage)(message=m, pts=pts, pts_count=1)], users=users, chats=chats, date=self.date(), seq=0)

    def _DeleteMessages(self, a):
        chat = getattr(getattr(a, "channel", None), "channel_id", None)
        for key in [k for k in self.kept if k[1] in a.id]:
            del self.kept[key]
        return t.messages.AffectedMessages(pts=self._next(chat), pts_count=1)

    def _ResolveUsername(self, a):
        u = next((u for u in self.users.values() if (u.username or "").lower() == a.username.lower()), None)
        if not u:
            raise Refused(400, "USERNAME_NOT_OCCUPIED")
        return t.contacts.ResolvedPeer(peer=t.PeerUser(u.id), chats=[], users=[u])

    def _ImportContacts(self, a):
        there = a.contacts[0].phone == "+33600000009"
        return t.contacts.ImportedContacts(imported=[t.ImportedContact(user_id=STRANGER, client_id=0)] if there else [], popular_invites=[], retry_contacts=[], users=[self.users[STRANGER]] if there else [])

    def _GetFile(self, a):
        n = getattr(a.location, "photo_id", None) or a.location.id
        data = self.files.get(n)
        if data is None:
            raise Refused(400, "FILE_REFERENCE_EXPIRED")
        return t.upload.File(type=t.storage.FileJpeg(), mtime=0, bytes=data[a.offset:a.offset + a.limit])

    # ── What it was asked ─────────────────────────────────────────────────────

    def did(self):
        """Everything it was asked to do, in order, without the numbers that chance makes."""
        out = []
        with self.lock:
            for a in self.asked:
                d = plain(a)
                if out and d == out[-1] and d["_"] == "SetTypingRequest":
                    continue        # for as long as it types
                out.append(d)
        return out


class Way:
    """A made-up proxy on this computer: SOCKS5 (with a name and a password), or HTTP's CONNECT. `went`: to where, through it."""
    def __init__(self, kind):
        self.kind, self.went, self.s = kind, [], socket.create_server(("127.0.0.1", 0))
        self.url = f"{kind}://me:s%3Acret@127.0.0.1:{self.s.getsockname()[1]}"
        threading.Thread(target=self._open, daemon=True).start()

    def _open(self):
        while True:
            try:
                c, _ = self.s.accept()
            except OSError:
                return
            threading.Thread(target=self._one, args=(c,), daemon=True).start()

    def _one(self, c):
        r, first = c.makefile("rb"), b""
        try:
            if self.kind == "http":
                head = list(iter(lambda: r.readline().decode().strip(), ""))
                to = head[0].split()[1]
                known = "proxy-authorization: basic " + base64.b64encode(b"me:s:cret").decode().lower() in [line.lower() for line in head[1:]]
                # What isn't HTTPS is handed on, not tunnelled.
                plain = to.startswith("http://")
                if not (plain and known):
                    c.sendall(b"HTTP/1.1 200 Yes\r\n\r\n" if known else b"HTTP/1.1 407 Who?\r\n\r\n")
                if plain:
                    to, first = to.split("/")[2], "\r\n".join([*head, "", ""]).encode()
            else:
                r.read(r.read(2)[1])
                c.sendall(b"\x05\x02")
                r.read(1)
                known = [r.read(r.read(1)[0]) for _ in range(2)] == [b"me", b"s:cret"]
                c.sendall(b"\x01\x00" if known else b"\x01\x01")
                kind = r.read(4)[3]
                host = socket.inet_ntoa(r.read(4)) if kind == 1 else r.read(r.read(1)[0]).decode()
                to = f"{host}:{struct.unpack('>H', r.read(2))[0]}"
                c.sendall(b"\x05\x00\x00\x01" + bytes(6))
            if not known:
                return c.close()
            self.went.append(to)
            there = socket.create_connection((to.rsplit(":", 1)[0], int(to.rsplit(":", 1)[1])))
            there.sendall(first)
            threading.Thread(target=self._copy, args=(there.makefile("rb"), c), daemon=True).start()
            self._copy(r, there)
        except (OSError, IndexError, StopIteration):
            c.close()

    @staticmethod
    def _copy(a, b):
        try:
            while part := a.read1(65536):
                b.sendall(part)
        except (OSError, ValueError):
            pass
        try:
            b.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


def plain(v):
    """A request as plain values, without what either library fills in as it likes."""
    if hasattr(v, "to_dict") and not isinstance(v, dict):
        extra = {"had": v.had} if hasattr(v, "had") else {}
        return {**{k: plain(x) for k, x in {**v.to_dict(), **extra}.items() if k not in ("random_id", "file_id", "access_hash", "md5_checksum", "entities", "silent", "background") and x not in (None, False, [])}}
    if isinstance(v, dict) and v.get("_") == "InputFile":
        return {"name": v["name"], "parts": v["parts"]}
    if isinstance(v, dict):
        return {k: plain(x) for k, x in v.items() if k not in ("random_id", "file_id", "access_hash", "md5_checksum", "entities", "silent", "background") and x not in (None, False, [])}
    if isinstance(v, (list, tuple)):
        return [plain(x) for x in v]
    if isinstance(v, bytes):
        return len(v)
    return v


class Link:
    def __init__(self, there, c):
        self.there, self.c, self.n, self.seq, self.about = there, c, 0, 0, b""
        self.r = c.makefile("rb")

    def read(self, n):
        got = self.r.read(n)
        if len(got) < n:
            raise EOFError
        return got

    def packet(self, body):
        head = struct.pack("<ii", len(body) + 12, self.n) + body
        self.n += 1
        self.c.sendall(head + struct.pack("<I", zlib.crc32(head)))

    def send(self, body, kind):
        """One message of the server's: `kind` 1 answers something, 3 comes by itself."""
        th = self.there
        with th.lock:
            th.last_id = max(th.last_id + 4, int(th.time() * (1 << 32)) & ~3)
            seq, self.seq = self.seq * 2 + 1, self.seq + 1
            plain_ = self.about + struct.pack("<qii", th.last_id + kind, seq, len(body)) + body
            plain_ += os.urandom(12 + -(len(plain_) + 12) % 16)
            key = hashlib.sha256(th.key[96:128] + plain_).digest()[8:24]
            self.packet(th.key_id + key + AES.encrypt_ige(plain_, *th._mix(key, 8)))
