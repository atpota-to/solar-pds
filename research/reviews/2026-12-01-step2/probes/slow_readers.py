#!/usr/bin/env python3
"""Four slow readers hold every place for long answers, so every other
request for a blob over 64 KiB, and every repo export, is refused with 503
for as long as they keep reading a little.

Usage: slow_readers.py <host:port> <did> <cid of a large blob, or "repo" for an export> <cid of another blob over 64 KiB> [seconds] [bytes per 5 s]

Each slow reader reads 16 KiB every 5 seconds (about 3 KB/s), which is
enough to keep the server's 30-second allowance per 64 KiB slice from ever
running out. Together they use about 13 KB/s.
"""
import socket
import sys
import threading
import time

host, port = sys.argv[1].rsplit(":", 1)
port = int(port)
did, big, other = sys.argv[2], sys.argv[3], sys.argv[4]
duration = int(sys.argv[5]) if len(sys.argv) > 5 else 60
CHUNK = int(sys.argv[6]) if len(sys.argv) > 6 else 16384
stop = threading.Event()
got = [0, 0, 0, 0]


def slow(i):
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
    s.connect((host, port))
    target = f"/xrpc/com.atproto.sync.getRepo?did={did}" if big == "repo" else f"/xrpc/com.atproto.sync.getBlob?did={did}&cid={big}"
    s.sendall(f"GET {target} HTTP/1.1\r\nHost: pds.test\r\n\r\n".encode())
    s.settimeout(30)
    while not stop.is_set():
        want = CHUNK
        while want > 0:
            try:
                data = s.recv(want)
            except socket.timeout:
                break
            if not data:
                print(f"slow reader {i}: server closed after {got[i]} bytes", flush=True)
                return
            got[i] += len(data)
            want -= len(data)
        stop.wait(5)
    s.close()


def ask(target):
    s = socket.create_connection((host, port), timeout=20)
    s.sendall(f"GET {target} HTTP/1.1\r\nHost: pds.test\r\nConnection: close\r\n\r\n".encode())
    reply = b""
    while b"\r\n" not in reply:
        chunk = s.recv(4096)
        if not chunk:
            break
        reply += chunk
    s.close()
    return reply.split(b"\r\n", 1)[0].decode()


blob = f"/xrpc/com.atproto.sync.getBlob?did={did}&cid={other}"
repo = f"/xrpc/com.atproto.sync.getRepo?did={did}"
print("before:", ask(blob), "|", ask(repo), flush=True)
threads = [threading.Thread(target=slow, args=(i,), daemon=True) for i in range(4)]
for t in threads:
    t.start()
time.sleep(1)
start = time.time()
while time.time() - start < duration:
    print(f"t={time.time() - start:5.1f}s  blob: {ask(blob)}  | export: {ask(repo)}  | slow readers have read {got}", flush=True)
    time.sleep(10)
stop.set()
for t in threads:
    t.join()
time.sleep(1)
print("after the slow readers left:", ask(blob), "|", ask(repo), flush=True)
