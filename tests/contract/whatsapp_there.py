"""A made-up WhatsApp for the tests: rust/examples/whatsapp_there.rs, which speaks the real protocol, told what to do from here."""
import base64
import json
import sqlite3
import subprocess
import threading
import time
from pathlib import Path


class There:
    """`said`: what the account did, in order, as WhatsApp saw it."""

    def __init__(self, exe: Path, people=(), groups=()):
        self.said: list[dict] = []
        self.p = subprocess.Popen([str(exe)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        self.at = json.loads(self.p.stdout.readline())["at"]
        threading.Thread(target=self._hears, daemon=True).start()
        self.tell(people=[list(p) for p in people], groups=list(groups))

    def _hears(self):
        for line in self.p.stdout:
            self.said.append(json.loads(line))

    def tell(self, **what):
        self.p.stdin.write(json.dumps(what) + "\n")
        self.p.stdin.flush()

    def wait(self, n: int = 1, seconds: float = 20, **like) -> list[dict]:
        """Until it has seen `n` of these; whatever there is by then."""
        end = time.time() + seconds
        while True:
            got = [s for s in self.said if all(s.get(k) == v for k, v in like.items())]
            if len(got) >= n or time.time() > end:
                return got
            time.sleep(0.02)

    def stop(self):
        self.p.stdin.close()
        try:
            self.p.wait(5)
        except subprocess.TimeoutExpired:
            self.p.kill()


def _fields(b: bytes) -> dict:
    """A protobuf message's own fields: numbers and bytes, by their number."""
    def number(i):
        n = shift = 0
        while True:
            n, shift, i = n | (b[i] & 127) << shift, shift + 7, i + 1
            if b[i - 1] < 128:
                return n, i
    i, got = 0, {}
    while i < len(b):
        tag, i = number(i)
        n, i = number(i)
        if tag & 7 == 2:
            n, i = b[i:i + n], i + n
        got[tag >> 3] = n
    return got


def as_before(folder: Path):
    """A link as the version before this one kept it: Baileys' JSON files, in place of keys.db."""
    plain = lambda b: base64.b64encode(bytes(b)).decode()
    buffer = lambda b: {"type": "Buffer", "data": plain(b)}
    pair = lambda b: {"private": buffer(b[:32]), "public": buffer(b[32:])}
    write = lambda name, what: (folder / f"{name}.json").write_text(json.dumps(what), encoding="utf-8")
    db = sqlite3.connect(folder / "keys.db")
    rows = lambda kind: db.execute("SELECT key, value FROM kept WHERE kind = ?", (kind,)).fetchall()
    d = json.loads(rows(1)[0][1])
    account = _fields(bytes(d["account"]))
    jid = lambda j: j if isinstance(j, str) else f"{j['user']}:{j['device']}@{j['server']}"
    write("creds", {
        "noiseKey": pair(d["noise_key"]), "signedIdentityKey": pair(d["identity_key"]), "pairingEphemeralKeyPair": pair(d["noise_key"]), "registrationId": d["registration_id"], "advSecretKey": plain(d["adv_secret_key"]),
        "signedPreKey": {"keyPair": pair(d["signed_pre_key"]), "signature": buffer(d["signed_pre_key_signature"]), "keyId": d["signed_pre_key_id"]}, "nextPreKeyId": d["next_pre_key_id"], "firstUnuploadedPreKeyId": d["next_pre_key_id"],
        "account": {name: plain(account[n]) for n, name in enumerate(("details", "accountSignatureKey", "accountSignature", "deviceSignature"), 1) if n in account}, "me": {"id": jid(d["pn"]), "lid": jid(d["lid"]), "name": d["push_name"]}, "registered": False})
    for id_, record in rows(4):
        r = _fields(record)
        write(f"pre-key-{int.from_bytes(id_, 'big')}", {"public": buffer(r[2]), "private": buffer(r[3])})
    for lid, e in rows(12):
        number = json.loads(e)["phone_number"]
        write(f"lid-mapping-{number}", lid.decode())
        write(f"lid-mapping-{lid.decode()}_reverse", number)
    db.close()
    for f in folder.glob("keys.db*"):
        f.unlink()
