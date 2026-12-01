"""Finding 1 again: 60 connections asking over and over for what is new
since a revision later than any, against the 60 000-record repo, while a
bystander asks for getLatestCommit.

usage: probe_since60.py PORT SECONDS
"""
import socket, sys, threading, time, statistics

PORT = int(sys.argv[1])
SECONDS = float(sys.argv[2])
C = "did:plc:cccccccccccccccccccccccc"
REQ = f"GET /xrpc/com.atproto.sync.getRepo?did={C}&since=bzzzzzzzzzzzz HTTP/1.1\r\nHost: a\r\n\r\n".encode()
stop = threading.Event()
count = [0]
statuses = {}
lock = threading.Lock()


def hammer():
    s = socket.create_connection(("127.0.0.1", PORT), timeout=30)
    buf = b""
    while not stop.is_set():
        s.sendall(REQ)
        while b"\r\n\r\n" not in buf:
            buf += s.recv(65536)
        head, _, buf = buf.partition(b"\r\n\r\n")
        if b"content-length:" in head.lower():
            n = int(head.lower().split(b"content-length:")[1].split(b"\r\n")[0])
            while len(buf) < n:
                buf += s.recv(65536)
            buf = buf[n:]
        else:
            while b"\r\n0\r\n\r\n" not in buf:
                buf += s.recv(65536)
            buf = buf.split(b"\r\n0\r\n\r\n", 1)[1]
        with lock:
            count[0] += 1
            k = head.split(b"\r\n")[0].decode()
            statuses[k] = statuses.get(k, 0) + 1
    s.close()


threads = [threading.Thread(target=hammer) for _ in range(60)]
for t in threads:
    t.start()
lat = []
t0 = time.time()
while time.time() - t0 < SECONDS:
    s = socket.create_connection(("127.0.0.1", PORT), timeout=30)
    t = time.time()
    s.sendall(f"GET /xrpc/com.atproto.sync.getLatestCommit?did={C} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n".encode())
    while s.recv(65536):
        pass
    lat.append((time.time() - t) * 1000)
    s.close()
    time.sleep(0.05)
stop.set()
for t in threads:
    t.join()
lat.sort()
print("60 connections made %d since-requests in %.0fs (%.0f/s); bystander getLatestCommit: median %.1f ms, p90 %.1f ms, max %.1f ms (%d asks)"
      % (count[0], SECONDS, count[0] / SECONDS, statistics.median(lat), lat[int(len(lat) * 0.9)], lat[-1], len(lat)))
print("  their answers:", statuses)
