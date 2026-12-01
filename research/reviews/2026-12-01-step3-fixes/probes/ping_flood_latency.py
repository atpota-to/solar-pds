#!/usr/bin/env python3
"""HTTP latency of a small request, alone and while one firehose subscriber
sends pings as fast as it can with N other subscribers connected: every
client frame wakes every subscriber's sender, and each takes the store's
lock to query it.

    ping_flood_latency.py <host:port> <did> [other subscribers]
"""
import os
import socket
import statistics
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(__file__))
import wsprobe

addr, did = sys.argv[1], sys.argv[2]
others = int(sys.argv[3]) if len(sys.argv) > 3 else 7
host, port = addr.rsplit(":", 1)


def one_request():
    t = time.perf_counter()
    s = socket.create_connection((host, int(port)))
    s.sendall(
        f"GET /xrpc/com.atproto.sync.getLatestCommit?did={did} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".encode()
    )
    data = b""
    while True:
        d = s.recv(4096)
        if not d:
            break
        data += d
    s.close()
    assert data.startswith(b"HTTP/1.1 200"), data[:60]
    return time.perf_counter() - t


def measure(n=200):
    times = [one_request() for _ in range(n)]
    return statistics.median(times) * 1000, max(times) * 1000


print("alone: median %.2f ms, max %.2f ms" % measure())

subs = []
for _ in range(others + 1):
    s = wsprobe.connect(addr)
    assert wsprobe.status(wsprobe.read_head(s)) == 101
    subs.append(s)
stop = False


def flood():
    s = subs[0]
    s.setblocking(False)
    ping = wsprobe.client_frame(0x9, b"")
    pending = b""
    while not stop:
        if not pending:
            pending = ping * 64
        try:
            pending = pending[s.send(pending):]
        except BlockingIOError:
            pass
        try:
            while s.recv(65536):
                pass
        except BlockingIOError:
            pass


t = threading.Thread(target=flood)
t.start()
time.sleep(0.5)
print(f"while one of {others + 1} subscribers pings: median %.2f ms, max %.2f ms" % measure())
stop = True
t.join()
for s in subs:
    s.close()
