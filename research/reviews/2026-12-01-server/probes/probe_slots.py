"""Slot-holding probes against a server with the default limits (port 25831)."""
import socket, time, threading, sys
PORT = 25831
T0 = time.time()
def log(*a):
    print("[%6.1fs]" % (time.time() - T0), *a, flush=True)
def health():
    try:
        s = socket.create_connection(("127.0.0.1", PORT), timeout=5)
        s.settimeout(5)
        s.sendall(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n")
        out = s.recv(4096)
        s.close()
        return out.split(b"\r\n")[0].decode()
    except Exception as e:
        return "ERR %r" % e

log("before:", health())
# (f) 64 connections that send nothing at all.
idle = [socket.create_connection(("127.0.0.1", PORT)) for _ in range(64)]
time.sleep(0.3)
log("64 silent connections open; a 65th client gets:", health())
# watch how long the lockout lasts
denied_until = None
while time.time() - T0 < 135:
    h = health()
    if "200" in h:
        denied_until = time.time() - T0
        break
    time.sleep(1)
log("service came back after %.1fs of 64 connections that never sent a byte" % (denied_until or -1))
for s in idle: s.close()
time.sleep(0.5)

# (g) the same 64 connections, but each sends a 40-byte request every 100 s: held for good.
conns = [socket.create_connection(("127.0.0.1", PORT)) for _ in range(64)]
req = b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n"
start = time.time()
rounds = 0
while time.time() - start < 250:
    for s in conns:
        s.sendall(req)
    for s in conns:
        s.settimeout(5); s.recv(4096)
    rounds += 1
    log("round %d: 64 connections each sent %d bytes; a 65th client gets: %s" % (rounds, len(req), health()))
    time.sleep(100)
log("after %.0fs the 64 keep-alive connections still hold every slot: %s" % (time.time() - start, health()))
for s in conns: s.close()
time.sleep(0.5)
log("after closing them:", health())
