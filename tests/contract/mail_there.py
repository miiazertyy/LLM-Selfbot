"""A made-up mailbox for bridge_check.py: a mail server over TLS, with a certificate made on the spot that only this check
trusts (SSL_CERT_FILE). It answers the way one does, lets nobody change a thing, and keeps what it was asked."""
import re
import socket
import ssl
import subprocess
import threading
import time
from pathlib import Path

PASSWORD = 'made "up" é\\1'


def certificate(folder: Path) -> Path:
    """What signed it, for SSL_CERT_FILE; cert.pem beside it is the server's own."""
    folder.mkdir(parents=True, exist_ok=True)
    make = ["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "2"]
    signs = ["-keyout", folder / "ca.key", "-out", folder / "ca.pem", "-subj", "/CN=Made up", "-addext", "keyUsage=critical,keyCertSign"]
    own = ["-keyout", folder / "own.key", "-out", folder / "own.pem", "-subj", "/CN=mail", "-CA", folder / "ca.pem", "-CAkey", folder / "ca.key",
           "-addext", "subjectAltName=IP:127.0.0.1", "-addext", "basicConstraints=critical,CA:FALSE", "-addext", "extendedKeyUsage=serverAuth"]
    for more in (signs, own):
        subprocess.run([*make, *map(str, more)], check=True, capture_output=True)
    (folder / "cert.pem").write_text((folder / "own.pem").read_text() + (folder / "own.key").read_text())
    return folder / "ca.pem"


class Mail:
    """`held`: folder, number, when it came, and the message as it was sent."""
    def __init__(self, folder: Path, held: list):
        self.held, self.asked = held, []
        self.trusts = certificate(folder)
        self.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.tls.load_cert_chain(folder / "cert.pem")
        self.door = socket.create_server(("127.0.0.1", 0))
        self.server = f"127.0.0.1:{self.door.getsockname()[1]}"
        threading.Thread(target=self._opens, daemon=True).start()

    def _opens(self):
        while True:
            try:
                s, _ = self.door.accept()
            except OSError:
                return
            threading.Thread(target=self._serves, args=(s,), daemon=True).start()

    def _serves(self, s):
        try:
            with self.tls.wrap_socket(s, server_side=True) as s, s.makefile("rb") as reads:
                s.sendall(b"* OK ready\r\n")
                there = None
                while line := reads.readline():
                    line = line.rstrip(b"\r\n")
                    while whole := re.search(rb"\{(\d+)\}$", line):     # the rest of it comes once it is told to go on
                        s.sendall(b"+ go on\r\n")
                        said = reads.read(int(whole[1])).decode().replace("\\", "\\\\").replace('"', '\\"')
                        line = line[:whole.start()] + f'"{said}"'.encode() + reads.readline().rstrip(b"\r\n")
                    tag, _, ask = line.decode().partition(" ")
                    what, _, rest = ask.partition(" ")
                    out = b""
                    if what == "UID":
                        what, _, rest = rest.partition(" ")
                    if what == "LOGIN":
                        name, word = (re.sub(r"\\(.)", r"\1", m.strip('"') if m[0] != '"' else m[1:-1]) for m in re.findall(r'"(?:[^"\\]|\\.)*"|\S+', rest))
                        self.asked.append(["LOGIN", name, "let in" if word == PASSWORD else "refused"])
                        if word != PASSWORD:
                            s.sendall(f"{tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n".encode())
                            continue
                    elif what not in ("CAPABILITY", "LOGOUT"):
                        self.asked.append([what, re.sub(r"^(\d+) .*", r"\1", rest) if what == "FETCH" else rest.replace('"" *', '"" "*"').strip('"')])
                    if what == "CAPABILITY":
                        out = b"* CAPABILITY IMAP4rev1\r\n"
                    elif what == "LIST":
                        out = b'* LIST (\\HasNoChildren) "/" "INBOX"\r\n* LIST (\\HasNoChildren \\Junk) "/" "To the bin"\r\n* LIST (\\HasNoChildren) "/" Ind&AOk-sirables\r\n* LIST (\\HasNoChildren) "/" Work\r\n'
                    elif what in ("EXAMINE", "SELECT"):
                        there = rest.strip('"')
                        out = b"* 3 EXISTS\r\n"
                    elif what == "SEARCH":
                        sender = re.search(r'FROM "([^"]+)"', rest)[1]
                        out = f"* SEARCH {' '.join(str(n) for folder, n, _, m in self.held if folder == there and sender in m.split('Subject:')[0])}\r\n".encode()
                    elif what == "FETCH":
                        n = int(rest.split()[0])
                        for folder, m, at, text in self.held:
                            if folder == there and m == n:
                                text = text.encode()
                                part = "<0>" if "<0." in rest else ""
                                out = f'* 1 FETCH (UID {n} INTERNALDATE "{time.strftime("%d-%b-%Y %H:%M:%S +0000", time.gmtime(at))}" RFC822.SIZE {len(text)} BODY[]{part} {{{len(text)}}}\r\n'.encode() + text + b")\r\n"
                    elif what == "LOGOUT":
                        s.sendall(f"* BYE\r\n{tag} OK bye\r\n".encode())
                        return
                    elif what != "LOGIN":
                        s.sendall(f"{tag} NO it is only read here\r\n".encode())
                        continue
                    s.sendall(out + f"{tag} OK done\r\n".encode())
        except (OSError, ValueError):
            pass


def mail(sender, subject, text, kind="text/plain"):
    return f"From: {sender}\r\nSubject: {subject}\r\nContent-Type: {kind}; charset=utf-8\r\n\r\n{text}"
