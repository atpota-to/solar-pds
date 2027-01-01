"""The rest of the internet, as `trials.py live` has it for the firmware: a server of names, one
of the time, and behind one address and TLS a PLC directory, an AppView, a relay and an app
that people sign in to with OAuth. It is also what stands in front of a server with TLS, as a
tunnel or a proxy does. All of it is this process, in a network that has nothing else in it
(`run.shut_in`), so none of what is asked here goes anywhere.

It is written from the specifications and shares no code with the server, apart from the
certificate of `crates/fetch/tests/tls`, whose authority only the firmware built for tests
trusts.
"""

import base64
import fcntl
import hashlib
import http.client
import http.server
import json
import os
import socket
import ssl
import struct
import threading
import time
import urllib.parse

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import (
    decode_dss_signature, encode_dss_signature)

import run

# The address behind every name. The server connects only to what could be anybody's when a
# stranger names it, so this is not one that is set aside for tests. In this network it is
# nobody else's.
ADDRESS = "1.2.3.4"
DOMAIN = "example.com"
APPVIEW = "did:web:api.bsky.app"
# How much a timeline is: that of an app with fifty posts in it can be a few hundred KB.
TIMELINE = 300_000


def base64url(some):
    return base64.urlsafe_b64encode(some).rstrip(b"=").decode()


def from_base64url(text):
    return base64.urlsafe_b64decode(text + "=" * (-len(text) % 4))


def server_pem(path):
    """Writes the key and the certificate of `*.example.com` to this file, and returns its name."""
    tls = os.path.join(run.ROOT, "crates", "fetch", "tests", "tls")
    with open(os.path.join(tls, "server.der"), "rb") as file:
        certificate = ssl.DER_cert_to_PEM_cert(file.read())
    with open(os.path.join(tls, "server.key.der"), "rb") as file:
        key = serialization.load_der_private_key(file.read(), None).private_bytes(
            serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
            serialization.NoEncryption()).decode()
    with open(path, "w") as file:
        file.write(key + certificate)
    return path


def add_address():
    """Gives this network the address behind the names."""
    SIOCSIFADDR, SIOCSIFFLAGS, IFF_UP = 0x8916, 0x8914, 1
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as any_socket:
        fcntl.ioctl(any_socket, SIOCSIFADDR, struct.pack(
            "16sHH4s8x", b"lo:1", socket.AF_INET, 0, socket.inet_aton(ADDRESS)))
        fcntl.ioctl(any_socket, SIOCSIFFLAGS, struct.pack("16sH14x", b"lo:1", IFF_UP))


def in_background(work, *given):
    threading.Thread(target=work, args=given, daemon=True).start()


def names(texts):
    """Answers questions about names: every one in the domain has the address, and those in
    `texts` have a TXT record."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as server:
        server.bind(("127.0.0.1", 53))
        while True:
            asked, who = server.recvfrom(2048)
            at, labels = 12, []
            while asked[at]:
                labels.append(asked[at + 1:at + 1 + asked[at]].decode())
                at += 1 + asked[at]
            name, kind = ".".join(labels).lower(), int.from_bytes(asked[at + 1:at + 3])
            question, answers = asked[12:at + 5], []
            if kind == 1 and name.endswith("." + DOMAIN):
                answers = [socket.inet_aton(ADDRESS)]
            elif kind == 16 and name in texts:
                text = texts[name].encode()
                answers = [bytes([len(text)]) + text]
            there = answers or name.endswith("." + DOMAIN) or name in texts
            head = asked[:2] + struct.pack(">HHHHH", 0x8180 if there else 0x8183, 1, len(answers),
                                           0, 0)
            records = b"".join(b"\xc0\x0c" + struct.pack(">HHIH", kind, 1, 60, len(one)) + one
                               for one in answers)
            server.sendto(head + question + records, who)


class Clock:
    """An NTP server, whose time can be made wrong. Before each answer it sends one with a time
    ten years on, such as somebody else on the network could send: it is not to what was asked."""

    def __init__(self):
        self.ahead = 0
        self.knows = True
        self.silent = False
        self.asked = 0
        in_background(self.serve)

    def serve(self):
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as server:
            server.bind((ADDRESS, 123))
            while True:
                asked, who = server.recvfrom(512)
                self.asked += 1
                if self.silent:
                    continue
                right = time.time() + self.ahead + 2_208_988_800 if self.knows else 0
                for now, to in ((right + 315_360_000, b"others.."), (right, asked[40:48])):
                    stamp = struct.pack(">II", int(now) % 2**32, int(now % 1 * 2**32))
                    server.sendto(struct.pack(">BBbb II4s", 0x24, 1, 6, -20, 0, 0, b"TEST") + stamp
                                  + to + stamp + stamp, who)


def cbor(value):
    """An operation as DAG-CBOR: text, lists, maps and nothing are all there is in one."""
    def head(kind, size):
        return bytes([kind << 5 | size]) if size < 24 else bytes([kind << 5 | 24, size]) \
            if size < 256 else bytes([kind << 5 | 25]) + size.to_bytes(2)

    if value is None:
        return b"\xf6"
    if isinstance(value, str):
        return head(3, len(value.encode())) + value.encode()
    if isinstance(value, list):
        return head(4, len(value)) + b"".join(map(cbor, value))
    keys = sorted(value, key=lambda key: (len(key), key))
    return head(5, len(value)) + b"".join(cbor(key) + cbor(value[key]) for key in keys)


def pass_on(port, asked, body):
    """Has a server on this computer answer a request, as a proxy in front of it does. Returns the
    status, the headers and the body."""
    own = ("connection", "content-length", "transfer-encoding", "keep-alive")
    there = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    try:
        headers = {name: value for name, value in asked.headers.items() if name.lower() not in own}
        there.request(asked.command, asked.path, body or None, headers)
        answer = there.getresponse()
        said = answer.read()
        return answer.status, {name: value for name, value in answer.getheaders()
                               if name.lower() not in own}, said
    except (OSError, http.client.HTTPException):
        return 502, {"content-type": "text/plain"}, b"nobody is there"
    finally:
        there.close()


class World:
    """All of it, and what it was asked."""

    def __init__(self, scope, at=(ADDRESS, 443)):
        self.operations = {}  # by DID, as the directory gives them at `/log/audit`
        self.hidden = {}      # how often it is still to say that a DID is not there
        self.asked = []       # the host and the path of each request that came over TLS
        self.crawls = []      # the host names that the relay was asked to read
        self.wrong = []       # what an answer should have been refused for
        self.app = App(f"https://app.{DOMAIN}/client.json", scope)
        self.lock = threading.Lock()
        self.texts = {}       # the TXT record of each name that has one
        self.fronts = {}      # by host name, the port here that what comes for it is passed on to
        self.moods = {}       # what is the matter with a directory, by its host name: see `plc`
        add_address()
        self.clock = Clock()
        in_background(names, self.texts)
        # The program on this computer trusts only the real authorities, so it is given the
        # directory without TLS.
        self.directory = "http://127.0.0.1:2582"
        self.start(("127.0.0.1", 2582), None)
        settings = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        settings.load_cert_chain(server_pem(os.path.join(run.BUILD, "server.pem")))
        self.start(at, settings)

    def start(self, at, tls):
        world = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def setup(self):
                if tls:
                    self.request = tls.wrap_socket(self.request, server_side=True)
                super().setup()

            def answer(self):
                body = self.rfile.read(int(self.headers.get("content-length", 0)))
                host = self.headers["host"].split(":")[0] if tls else f"plc.{DOMAIN}"
                if tls:
                    world.asked.append((host, self.path.split("?")[0]))
                more = {"content-type": "application/json"}
                mood = world.moods.get(host)
                if host in world.fronts:
                    status, more, said = pass_on(world.fronts[host], self, body)
                elif mood == "down":
                    status = None
                else:
                    time.sleep(4 if mood == "slow" else 0)
                    with world.lock:
                        status, said = world.respond(host, self.command, self.path, self.headers,
                                                     body)
                if status is None or mood == "loses" and self.command == "POST":
                    self.close_connection = True  # with no answer
                    return
                said = said if isinstance(said, bytes) else json.dumps(said).encode()
                self.send_response(status)
                for name, value in more.items():
                    self.send_header(name, value)
                self.send_header("content-length", str(len(said)))
                self.end_headers()
                self.wfile.write(said)

            do_GET = do_POST = answer

            def log_message(self, *_):
                pass

        class Server(http.server.ThreadingHTTPServer):
            daemon_threads = True

            def handle_error(self, *_):
                pass  # somebody hung up

        in_background(Server(at, Handler).serve_forever)

    def respond(self, host, method, path, headers, body):
        what = path.split("?")[0]
        if host.startswith("plc"):
            return self.plc(method, what, body, self.moods.get(host))
        if host == f"app.{DOMAIN}" and path == "/client.json":
            return 200, self.app.document()
        if host == f"relay.{DOMAIN}" and what == "/xrpc/com.atproto.sync.requestCrawl":
            self.crawls.append(json.loads(body)["hostname"])
            return 200, {}
        if host == f"appview.{DOMAIN}" and what.startswith("/xrpc/"):
            return self.appview(what.removeprefix("/xrpc/"), headers)
        return 404, {"error": "NotFound"}

    def plc(self, method, path, body, mood=None):
        """The directory. All its names have the same DIDs, and each can have a mood of its own:
        "down", "slow", "refuses" what is sent, "loses" its answer to that, or "late", which is not
        to show what it took the first three times."""
        _, did, *rest = path.split("/")
        if method == "POST":
            operation = json.loads(body)
            whole = hashlib.sha256(cbor(operation)).digest()
            made = b"\x01\x71\x12\x20" + whole
            if mood == "refuses":
                return 400, {"message": "not today"}
            if operation["prev"] is None:
                wrong = self.wrong_with_first(did, operation, whole)
                if wrong:
                    return 400, {"message": wrong}
            if mood == "late":
                self.hidden[did] = 3
            self.operations.setdefault(did, []).append({
                "did": did, "operation": operation, "nullified": False,
                "cid": "b" + base64.b32encode(made).decode().lower().rstrip("="),
                "createdAt": time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime())})
            return 200, {}
        if self.hidden.get(did):
            self.hidden[did] -= 1
            return 404, {"message": f"DID not registered: {did}"}
        if did not in self.operations:
            return 404, {"message": f"DID not registered: {did}"}
        if rest == ["log"]:
            return 200, [one["operation"] for one in self.operations[did]]
        if rest == ["log", "audit"]:
            return 200, self.operations[did]
        last = self.operations[did][-1]["operation"]
        return 200, {
            "id": did, "alsoKnownAs": last["alsoKnownAs"],
            "verificationMethod": [
                {"id": f"{did}#{name}", "type": "Multikey", "controller": did,
                 "publicKeyMultibase": key.removeprefix("did:key:")}
                for name, key in last["verificationMethods"].items()],
            "service": [{"id": f"#{name}", "type": one["type"], "serviceEndpoint": one["endpoint"]}
                        for name, one in last["services"].items()]}

    def wrong_with_first(self, did, operation, whole):
        """Why this cannot be the first operation of a DID, if it cannot. What a server should
        never have sent is also noted."""
        signed = cbor({name: value for name, value in operation.items() if name != "sig"})
        try:
            named = base64.b32encode(whole).decode().lower()[:24]
            if did != f"did:plc:{named}":
                raise ValueError("it is for another DID")
            # The last one is the server's own.
            check(key_of(operation["rotationKeys"][-1]), signed, from_base64url(operation["sig"]))
        except Exception as error:  # whatever is wrong with it
            self.wrong.append(f"the first operation of {did}: {error!r}")
            return "it is not right"
        # Of one that is sent again the real directory says the same.
        return "it is there already" if did in self.operations else None

    def appview(self, method, headers):
        """Answers for an account whose token is signed with the key that the directory has."""
        try:
            head, claims, signature = headers["authorization"].removeprefix("Bearer ").split(".")
            says = json.loads(from_base64url(claims))
            last = self.operations[says["iss"].split("#")[0]][-1]["operation"]
            key = key_of(last["verificationMethods"]["atproto"])
            check(key, f"{head}.{claims}".encode(), from_base64url(signature))
            if says["aud"].split("#")[0] != APPVIEW or says["lxm"] != method \
                    or not time.time() - 60 < says["exp"] < time.time() + 3600:
                raise ValueError(f"a token for something else: {says}")
        except Exception as error:  # whatever is wrong with it
            self.wrong.append(f"{method}: {error!r}")
            return 401, {"error": "AuthMissing"}
        if method == "app.bsky.feed.getTimeline":
            return 200, {"feed": [], "filler": "x" * TIMELINE}
        return 200, {"for": says["iss"]}


def key_of(did_key):
    """The public key, of the kind that Bluesky's accounts have, that a `did:key` names."""
    alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
    number = 0
    for letter in did_key.removeprefix("did:key:z"):
        number = number * 58 + alphabet.index(letter)
    some = number.to_bytes(35)
    if some[:2] != b"\xe7\x01":
        raise ValueError("not a K-256 key")
    return ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256K1(), some[2:])


def check(key, signed, signature):
    r, s = int.from_bytes(signature[:32]), int.from_bytes(signature[32:])
    key.verify(encode_dss_signature(r, s), signed, ec.ECDSA(hashes.SHA256()))


class App:
    """An app that somebody signs in to with OAuth. It has no key of its own but the one that
    its tokens are bound to."""

    def __init__(self, client_id, scope):
        self.id, self.scope = client_id, scope
        self.callback = client_id.replace("client.json", "callback")
        self.key = ec.generate_private_key(ec.SECP256R1())
        self.verifier = base64url(os.urandom(32))
        self.nonce, self.tokens = None, {}

    def document(self):
        return {"client_id": self.id, "redirect_uris": [self.callback], "scope": self.scope,
                "response_types": ["code"], "grant_types": ["authorization_code", "refresh_token"],
                "application_type": "web", "token_endpoint_auth_method": "none",
                "dpop_bound_access_tokens": True}

    def proof(self, method, url):
        """What shows with each request that it is this app's: DPoP, RFC 9449."""
        point = self.key.public_key().public_numbers()
        head = {"typ": "dpop+jwt", "alg": "ES256", "jwk": {
            "kty": "EC", "crv": "P-256", "x": base64url(point.x.to_bytes(32)),
            "y": base64url(point.y.to_bytes(32))}}
        says = {"jti": base64url(os.urandom(16)), "htm": method, "htu": url, "iat": int(time.time())}
        if self.nonce:
            says["nonce"] = self.nonce
        if self.tokens and "/xrpc/" in url:
            says["ath"] = base64url(hashlib.sha256(self.tokens["access_token"].encode()).digest())
        text = ".".join(base64url(json.dumps(part).encode()) for part in (head, says))
        r, s = decode_dss_signature(self.key.sign(text.encode(), ec.ECDSA(hashes.SHA256())))
        return f"{text}.{base64url(r.to_bytes(32) + s.to_bytes(32))}"

    def ask(self, connection, origin, path, method="GET", body=b"", kind=None):
        """Makes a request as the app, once more if it is told to use another nonce."""
        for _ in range(2):
            lines = [f"DPoP: {self.proof(method, origin + path.split('?')[0])}"]
            if self.tokens and "/xrpc/" in path:
                lines.append(f"Authorization: DPoP {self.tokens['access_token']}")
            status, headers, said = connection.ask(path, *lines, method=method, body=body, kind=kind)
            self.nonce = headers.get("dpop-nonce", self.nonce)
            if b"use_dpop_nonce" not in said:
                break
        return status, headers, said

    def form(self, connection, origin, path, **fields):
        body = urllib.parse.urlencode({**fields, "client_id": self.id}).encode()
        return self.ask(connection, origin, path, "POST", body, "application/x-www-form-urlencoded")

    def push(self, connection, origin):
        """Tells the server what it is about to ask a person for: RFC 9126."""
        challenge = base64url(hashlib.sha256(self.verifier.encode()).digest())
        status, _, said = self.form(
            connection, origin, "/oauth/par", response_type="code", redirect_uri=self.callback,
            scope=self.scope, state="the state", code_challenge=challenge,
            code_challenge_method="S256")
        if status != 201:
            raise ValueError(f"/oauth/par: {status} {said[:300]!r}")
        there = {"client_id": self.id, "request_uri": json.loads(said)["request_uri"]}
        return "/oauth/authorize?" + urllib.parse.urlencode(there)

    def take(self, connection, origin, **fields):
        """Gets tokens for a code or a refresh token."""
        status, _, said = self.form(connection, origin, "/oauth/token", **fields)
        if status != 200:
            raise ValueError(f"/oauth/token: {status} {said[:300]!r}")
        self.tokens = json.loads(said)

    def exchange(self, connection, origin, code):
        self.take(connection, origin, grant_type="authorization_code", code=code,
                  redirect_uri=self.callback, code_verifier=self.verifier)

    def refresh(self, connection, origin):
        self.take(connection, origin, grant_type="refresh_token",
                  refresh_token=self.tokens["refresh_token"])
