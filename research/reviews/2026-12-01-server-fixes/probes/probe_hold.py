"""Can every place still be held, and how cheaply? Default Limits.

Phase A: 64 connections that never send a byte (finding 2 as first reported).
Phase B: 64 connections that each keep a request always part-way arrived:
          the first byte of the next request is sent behind each request,
          so the connection is never "waiting" and can never be displaced.
          One request per connection every ROUND seconds (ROUND < head = 30 s).

usage: probe_hold.py PORT [seconds of phase B]
"""
import socket, sys, time

PORT = int(sys.argv[1])
HOLD = float(sys.argv[2]) if len(sys.argv) > 2 else 150
ROUND = 25.0
T0 = time.time()


def log(*a):
    print("[%6.1fs]" % (time.time() - T0), *a, flush=True)


def health():
    """The status line a new client gets, and how its connection ended. A
    refusal is often followed by a reset (the server closes with the request
    unread), after the 503 has arrived."""
    out = b""
    how = "closed"
    try:
        s = socket.create_connection(("127.0.0.1", PORT), timeout=5)
        s.settimeout(5)
        s.sendall(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n")
        while True:
            b = s.recv(4096)
            if not b:
                break
            out += b
        s.close()
    except Exception as e:
        how = type(e).__name__
    status = out.split(b"\r\n")[0].decode() or "no reply"
    return status if how == "closed" else "%s, then %s" % (status, how)


log("before:", health())

# Phase A
idle = [socket.create_connection(("127.0.0.1", PORT)) for _ in range(64)]
time.sleep(0.3)
log("A: 64 silent connections open; a 65th client gets:", health())
for s in idle:
    s.close()
time.sleep(0.5)

# Phase B
REQ = b"ET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\nG"
conns = []
for _ in range(64):
    s = socket.create_connection(("127.0.0.1", PORT))
    s.settimeout(10)
    s.sendall(b"G")  # the first byte of a request: from now on the place is busy
    conns.append(s)
sent = 64
time.sleep(0.3)
log("B: 64 connections, each one byte into a request; a 65th client gets:", health())
start = time.time()
rounds = 0
results = {}
next_round = start + ROUND
while time.time() - start < HOLD:
    now = time.time()
    if now >= next_round:
        for s in conns:
            s.sendall(REQ)
            sent += len(REQ)
        got = 0
        for s in conns:
            buf = b""
            while b"\r\n\r\n" not in buf:
                buf += s.recv(4096)
            head, _, body = buf.partition(b"\r\n\r\n")
            n = int(head.lower().split(b"content-length:")[1].split(b"\r\n")[0])
            while len(body) < n:
                body += s.recv(4096)
            got += 1 if head.startswith(b"HTTP/1.1 200") else 0
        rounds += 1
        log("B: round %d: 64 connections each sent %d bytes and got a 200: %d" % (rounds, len(REQ), got))
        next_round += ROUND
    h = health()
    results[h] = results.get(h, 0) + 1
    time.sleep(2)
elapsed = time.time() - start
log("B: over %.0fs, a 65th client asking every 2s got: %s" % (elapsed, results))
log("B: the 64 connections sent %d bytes in all: %.0f B/s, %.2f B/s per place" % (sent, sent / elapsed, sent / elapsed / 64))
for s in conns:
    s.close()
time.sleep(0.5)
log("after closing them:", health())
