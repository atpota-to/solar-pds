"""A flood of new connections that never send anything: each displaces the
connection that has waited longest. Does a client that connects and sends
its request at once still get answered?

usage: probe_flood.py PORT SECONDS [flooders]
"""
import socket, sys, threading, time, collections

PORT = int(sys.argv[1])
SECONDS = float(sys.argv[2])
FLOODERS = int(sys.argv[3]) if len(sys.argv) > 3 else 2
stop = threading.Event()
opened = [0]


def flood():
    held = collections.deque()
    while not stop.is_set():
        try:
            s = socket.create_connection(("127.0.0.1", PORT), timeout=2)
        except Exception:
            continue
        held.append(s)
        opened[0] += 1
        if len(held) > 300:
            held.popleft().close()
    for s in held:
        s.close()


def ask():
    out = b""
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
        return (out.split(b"\r\n")[0].decode() or "nothing") + ", then " + type(e).__name__
    return out.split(b"\r\n")[0].decode() or "closed with no answer"


threads = [threading.Thread(target=flood) for _ in range(FLOODERS)]
for t in threads:
    t.start()
time.sleep(1)
results = collections.Counter()
t0 = time.time()
while time.time() - t0 < SECONDS:
    results[ask()] += 1
    time.sleep(0.02)
stop.set()
for t in threads:
    t.join()
print("%d flooding threads opened %d silent connections in %.0fs (%.0f/s)" % (FLOODERS, opened[0], SECONDS + 1, opened[0] / (SECONDS + 1)))
print("a client asking meanwhile got:", dict(results))
