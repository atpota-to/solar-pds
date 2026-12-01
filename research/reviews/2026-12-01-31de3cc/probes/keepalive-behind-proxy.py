"""Whether the TCP keepalive set on firehose sockets frees the place of a
client that vanished, directly and behind a local proxy.

Starts `solarpds serve` on 0.0.0.0, a plain local TCP forwarder in front of
it (as Caddy or nginx would be, with no timeouts of its own), and two
subscribers: one connected straight to the server's address, one through the
forwarder. Then both clients vanish without a FIN: iptables drops every
packet to and from their ports, as when a NAT forgets the connection or a
cable is cut. Every 60 s it prints the server's established sockets with
their timers (from /proc/net/tcp). With Linux's default of 9 probes, the keepalive
set in serve.rs (120 s, then every 30 s) should give up on a dead peer after
about 390 s.

Usage (root, for iptables): python3 -I keepalive-behind-proxy.py <solarpds> <work dir>
"""

import functools
import os
import socket
import subprocess
import sys
import threading
import time

print = functools.partial(print, flush=True)
BIN, WORK = sys.argv[1], sys.argv[2]
PORT, FWD = 25831, 25832
DID = "did:plc:kkkkkkkkkkkkkkkkkkkkkkkk"
HOST_ADDR = "192.0.2.2"  # this machine's own, non-private address

subprocess.run(["rm", "-rf", WORK], check=True)
os.makedirs(WORK, mode=0o700)
store = os.path.join(WORK, "s.db")
subprocess.run([BIN, "create-account", store, DID], check=True, stdout=subprocess.DEVNULL)
server = subprocess.Popen(
    [BIN, "serve", store, "--hostname", "pds.test", "--listen", f"0.0.0.0:{PORT}"],
    stdout=subprocess.DEVNULL,
    stderr=subprocess.DEVNULL,
)
time.sleep(1)


def pump(a, b):
    try:
        while True:
            data = a.recv(65536)
            if not data:
                break
            b.sendall(data)
    except OSError:
        pass
    for s in (a, b):
        try:
            s.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


def forwarder():
    lst = socket.socket()
    lst.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    lst.bind(("127.0.0.1", FWD))
    lst.listen()
    while True:
        c, _ = lst.accept()
        u = socket.create_connection(("127.0.0.1", PORT))
        threading.Thread(target=pump, args=(c, u), daemon=True).start()
        threading.Thread(target=pump, args=(u, c), daemon=True).start()


threading.Thread(target=forwarder, daemon=True).start()
time.sleep(0.3)

HANDSHAKE = (
    "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: pds.test\r\n"
    "{xff}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n"
    "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
)


def subscribe(addr, xff=""):
    s = socket.create_connection(addr)
    s.sendall(HANDSHAKE.format(xff=xff).encode())
    head = b""
    while b"\r\n\r\n" not in head:
        head += s.recv(1)
    return s, head.split(b"\r\n")[0].decode()


direct, st1 = subscribe((HOST_ADDR, PORT))
proxied, st2 = subscribe(("127.0.0.1", FWD), "X-Forwarded-For: 203.0.113.9\r\n")
dport = direct.getsockname()[1]
pport = proxied.getsockname()[1]
print(f"direct subscriber {HOST_ADDR}:{dport}: {st1}")
print(f"proxied subscriber 127.0.0.1:{pport} -> forwarder :{FWD} -> server: {st2}")

rules = []
for p in (dport, pport):
    rules.append(["INPUT", "-p", "tcp", "--dport", str(p), "-j", "DROP"])
    rules.append(["OUTPUT", "-p", "tcp", "--sport", str(p), "-j", "DROP"])
for r in rules:
    subprocess.run(["iptables", "-I"] + r, check=True)
print("both clients have now vanished: every packet to or from their ports is dropped")


def server_sockets():
    """The server's established sockets on PORT, from /proc/net/tcp: the
    peer, the timer running (2 is keepalive), and keepalive probes sent
    without an answer."""
    out = []
    with open("/proc/net/tcp") as f:
        next(f)
        for line in f:
            fld = line.split()
            local, remote, state = fld[1], fld[2], fld[3]
            if state != "01" or int(local.split(":")[1], 16) != PORT:
                continue
            ip_hex, port_hex = remote.split(":")
            ip = socket.inet_ntoa(bytes.fromhex(ip_hex)[::-1])
            timer, when = fld[5].split(":")
            kind = {"00": "none", "01": "retransmit", "02": "keepalive", "04": "zero-window"}.get(timer, timer)
            out.append(
                f"peer {ip}:{int(port_hex, 16)}  timer {kind} in {int(when, 16) / 100:.0f} s  "
                f"unanswered keepalive probes {int(fld[8])}"
            )
    return out


began = time.time()
try:
    while True:
        t = int(time.time() - began)
        print(f"--- t = {t} s: the server's established sockets on :{PORT}")
        for line in server_sockets():
            print("   ", line)
        if t >= 480:
            break
        time.sleep(60)
finally:
    for r in rules:
        subprocess.run(["iptables", "-D"] + r)
    server.kill()
print("""
Reading the result: the peer of the server's socket for the direct subscriber
is 192.0.2.2:<dport>; for the proxied one it is 127.0.0.1:<forwarder's port>.""")
