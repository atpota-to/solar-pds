"""The other end of the tunnel, as `trials.py tunnel` has it: the program of `deploy/tunnel` in
workerd, which is what Cloudflare runs such programs with, and before it a way there that can be cut,
held up and slowed. All of it is on this computer, in a network that has nothing else in it.

What workerd does is not all that Cloudflare does: see `docs/esp32-c5.md`.
"""

import atexit
import base64
import collections
import contextlib
import hashlib
import os
import re
import select
import shutil
import socket
import ssl
import struct
import subprocess
import threading
import time

import run

# The program. It can be another one, to try that.
PROGRAM = os.environ.get("SOLARPDS_FAR", os.path.join(run.ROOT, "deploy", "tunnel", "far.js"))
AUTHORITY = os.path.join(run.ROOT, "crates", "fetch", "tests", "tls", "authority.der")
ADDRESS = "1.2.3.4"  # as in `world.py`
TUNNEL = "tunnel.example.com"
PUBLIC = "pds.example.com"
BACK = "back.example.com"
KEY = "the-key-of-a-tunnel-that-is-a-test-1"

CONFIG = """using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [(name = "main", worker = .far)],
  sockets = [(name = "https", address = "127.0.0.1:%d", service = "main", https = (
    options = (), tlsOptions = (keypair = (
      privateKey = embed "server.pem", certificateChain = embed "server.pem"))))]
);
const far :Workerd.Worker = (
  modules = [(name = "far.js", esModule = embed "far.js")],
  compatibilityDate = "2026-12-01",
  compatibilityFlags = ["request_signal_passthrough", "no_web_socket_compression"],
  bindings = [
    (name = "TUNNEL_KEY", text = "%s"),
    (name = "BOARD", durableObjectNamespace = "Board")],
  durableObjectNamespaces = [(className = "Board", uniqueKey = "board", enableSql = true)],
  durableObjectStorage = (inMemory = void)
);
"""


class FarEnd:
    """The program, which can be stopped and started with another key."""

    def __init__(self, folder, port):
        self.folder, self.port, self.process = folder, port, None
        os.makedirs(folder, exist_ok=True)
        shutil.copy(PROGRAM, os.path.join(folder, "far.js"))
        import world  # not before the packages that it needs can be found
        world.server_pem(os.path.join(folder, "server.pem"))
        atexit.register(self.stop)
        self.start()

    def start(self, key=KEY):
        config = os.path.join(self.folder, "far.capnp")
        with open(config, "w") as file:
            file.write(CONFIG % (self.port, key))
        with open(os.path.join(self.folder, "far.log"), "ab") as log:
            self.process = subprocess.Popen([run.WORKERD, "serve", config], stdout=log, stderr=log)
        until = time.monotonic() + 30
        while time.monotonic() < until:
            try:
                return socket.create_connection(("127.0.0.1", self.port), timeout=5).close()
            except OSError:
                time.sleep(0.05)
        raise SystemExit(f"workerd did not start: see {self.folder}/far.log")

    def stop(self):
        self.process.kill()
        self.process.wait()


def name_asked(some):
    """The name that a client wants to speak to, from the first thing that it says over TLS."""
    at = 5 + 4 + 2 + 32                     # the record, the message, the version, random bytes
    at += 1 + some[at]                      # the session
    at += 2 + int.from_bytes(some[at:at + 2])  # the ciphers
    at += 1 + some[at]                      # compression
    end = at + 2 + int.from_bytes(some[at:at + 2])
    at += 2
    while at < end:
        kind, size = int.from_bytes(some[at:at + 2]), int.from_bytes(some[at + 2:at + 4])
        if kind == 0:
            return some[at + 9:at + 4 + size].decode()
        at += 4 + size
    return ""


class Link:
    """What is at port 443 of the one address that all names have here. By the name that is asked for,
    a connection goes on to a far end, or else to the small internet of `world.py`. What goes wrong on
    the way can be had for those that boards make, to a name that begins as `TUNNEL`."""

    def __init__(self, ports, world=None):
        self.ports, self.world = ports, world  # by name, and for all others
        self.boards = []      # connections of boards that are open
        self.silent = set()   # names to which nothing comes through, and nobody is told
        self.rate = None      # bytes in a second, each way
        self.delay = 0        # how long all of it is on its way, in seconds
        self.passed = 0       # bytes that went through, both ways
        self.refuses = False  # new connections of boards end at once
        self.back = 0         # how many asked for a name that leads to the board, and is not its own
        server = socket.create_server((ADDRESS, 443), backlog=128)
        threading.Thread(target=self.serve, args=(server,), daemon=True).start()

    def serve(self, server):
        while True:
            threading.Thread(target=self.join, args=(server.accept()[0],), daemon=True).start()

    def join(self, client):
        try:
            client.settimeout(30)
            first = client.recv(65536)
            while len(first) < 5 or len(first) < 5 + int.from_bytes(first[3:5]):
                more = client.recv(65536)
                if not more:
                    return client.close()
                first += more
            name = name_asked(first)
            is_board = name.startswith("tunnel")
            self.back += name == BACK
            if is_board and self.refuses:
                return client.close()
            port = self.ports.get(name, self.world)
            there = socket.create_connection(("127.0.0.1", port), timeout=10)
        except (OSError, IndexError):
            return client.close()
        pair = Pair(self if is_board else None, client, there, first)
        pair.name = name
        if is_board:
            self.boards.append(pair)
        try:
            pair.go()
        finally:
            if is_board:
                self.boards.remove(pair)

    def cut(self, how):
        """Cuts all connections of boards that there are: "rst", "fin", or one end of them only."""
        for pair in list(self.boards):
            pair.ends = how


class Pair:
    """Two connections that are one for who is at their ends."""

    def __init__(self, link, client, there, first):
        self.link, self.name, self.ends = link, "", None
        self.sides = (client, there)
        for side in self.sides:
            side.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            side.setblocking(False)
        # What is on its way to each, and when it is there.
        self.waits = (collections.deque(), collections.deque([(0, first)]))

    def go(self):
        closed, told, allowance, last = [False, False], [False, False], [0, 0], time.monotonic()
        link = self.link
        while not all(told):
            if self.ends:
                return self.end()
            now = time.monotonic()
            silent = link is not None and self.name in link.silent
            rate = link.rate if link else None
            allowance = [min(one + (now - last) * rate, rate / 5 + 1) if rate else 0
                         for one in allowance]
            last = now
            size = [sum(len(some) for _, some in waits) for waits in self.waits]
            reads = [self.sides[n] for n in (0, 1)
                     if not closed[n] and not silent and size[1 - n] < 262144]
            due = [n for n in (0, 1) if self.waits[n] and self.waits[n][0][0] <= now and not silent
                   and (not rate or allowance[n] >= 1)]
            pause = 0.02 if link is None or link.delay or rate or silent else 0.05
            if link and link.delay and not due:
                pause = min([pause] + [max(0, waits[0][0] - now) for waits in self.waits if waits])
            readable, writable, _ = select.select(reads, [self.sides[n] for n in due], [], pause)
            try:
                for n in (0, 1):
                    if self.sides[n] in readable:
                        some = self.sides[n].recv(65536)
                        if some:
                            self.waits[1 - n].append((now + (link.delay if link else 0), some))
                        else:
                            closed[n] = True
                    if self.sides[n] in writable:
                        when, some = self.waits[n].popleft()
                        most = some[:max(1, int(allowance[n]))] if rate else some
                        sent = self.sides[n].send(most)
                        allowance[n] -= sent
                        if link:
                            link.passed += sent
                        if sent < len(some):
                            self.waits[n].appendleft((when, some[sent:]))
                    if closed[1 - n] and not self.waits[n] and not told[n]:
                        told[n] = True
                        self.sides[n].shutdown(socket.SHUT_WR)
            except BlockingIOError:
                pass
            except OSError:
                self.ends = "rst"
        for side in self.sides:
            side.close()

    def end(self):
        for side in self.sides:
            if self.ends == "rst":
                side.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
            side.close()


class Other:
    """Another board with the same key, as far as the far end can see: it has the name until it goes."""

    def __init__(self, name):
        there = socket.create_connection((ADDRESS, 443), timeout=30)
        self.socket = client().wrap_socket(there, server_hostname=name)
        self.socket.sendall(
            f"GET /.tunnel/1 HTTP/1.1\r\nHost: {name}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n"
            "Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
            f"Authorization: Bearer {KEY}\r\nx-tunnel-streams: 6\r\nx-tunnel-readers: 5\r\n"
            "x-tunnel-window: 16384\r\n\r\n".encode())
        said = self.socket.recv(4096)
        if b" 101 " not in said[:20]:
            raise ValueError(f"another board was not let in: {said[:200]}")
        self.stays = True
        threading.Thread(target=self.stay, daemon=True).start()

    def stay(self):
        while self.stays:
            self.socket.sendall(b"\x81\x84\0\0\0\0ping")
            time.sleep(1)

    def go(self):
        self.stays = False
        time.sleep(1.5)
        self.socket.close()


class Odd:
    """A far end that lets a board in and then says these to it, one in each connection."""

    def __init__(self, port, says):
        self.says, self.heard = list(says), []
        settings = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        import world
        settings.load_cert_chain(world.server_pem(os.path.join(run.BUILD, "odd.pem")))
        server = socket.create_server(("127.0.0.1", port))
        threading.Thread(target=self.serve, args=(server, settings), daemon=True).start()

    def serve(self, server, settings):
        while self.says:
            there = server.accept()[0]
            with contextlib.suppress(OSError), settings.wrap_socket(there, server_side=True) as board:
                board.settimeout(20)
                head = b""
                while b"\r\n\r\n" not in head:
                    head += board.recv(4096)
                nonce = re.search(rb"(?i)sec-websocket-key: (\S+)", head)[1]
                accept = base64.b64encode(hashlib.sha1(
                    nonce + b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest()).decode()
                board.sendall(
                    "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n"
                    f"Sec-WebSocket-Accept: {accept}\r\nx-tunnel-window: 65536\r\n\r\n".encode()
                    + self.says.pop(0))
                # What the board says last is why it closes.
                said = b""
                with contextlib.suppress(OSError):
                    while some := board.recv(4096):
                        said += some
                mask, code = said[-6:-2], said[-2:]
                self.heard.append(int.from_bytes(bytes(a ^ b for a, b in zip(mask, code)))
                                  if said[-8:-6] == b"\x88\x82" else None)


def message(kind, flag, stream, rest=b""):
    """A message of the far end's, as it goes over the connection."""
    body = bytes([kind, flag]) + stream.to_bytes(2) + rest
    size = bytes([len(body)]) if len(body) < 126 else b"\x7e" + len(body).to_bytes(2)
    return b"\x82" + size + body


def client():
    """The settings of a client that knows the authority of the repository's tests."""
    settings = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    with open(AUTHORITY, "rb") as file:
        settings.load_verify_locations(cadata=file.read())
    return settings


def on_to_tls(link):
    """Answers at port 80 as the far end does at Cloudflare, which adds the time of day: whoever asks
    there is sent on to the same name with TLS. That is where a board gets a first idea of the time if
    nobody else tells it. It is not workerd that answers, since it does not add the time."""
    def one(asks):
        with asks:
            asks.settimeout(10)
            head = b""
            while b"\r\n\r\n" not in head:
                some = asks.recv(4096)
                if not some:
                    return
                head += some
            lines = head.decode("latin1").split("\r\n")
            name = next(line[5:].strip() for line in lines if line.lower().startswith("host:"))
            if name in link.silent:
                return time.sleep(60)
            date = time.strftime("%a, %d %b %Y %H:%M:%S GMT", time.gmtime())
            asks.sendall(f"HTTP/1.1 308 Permanent Redirect\r\nDate: {date}\r\n"
                         f"Location: https://{name}/\r\nContent-Length: 0\r\n\r\n".encode())

    def serve(server):
        while True:
            threading.Thread(target=one, args=(server.accept()[0],), daemon=True).start()

    threading.Thread(target=serve, args=(socket.create_server((ADDRESS, 80)),), daemon=True).start()
