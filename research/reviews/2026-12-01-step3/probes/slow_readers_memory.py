#!/usr/bin/env python3
"""Resident memory of the server while N subscribers replay from cursor 0
and read nothing, then read slowly; and whether a reader that stops is
dropped, and when.

    slow_readers_memory.py <host:port> <server pid> [subscribers]
"""
import os
import sys
import time

sys.path.insert(0, os.path.dirname(__file__))
import wsprobe

addr, pid = sys.argv[1], int(sys.argv[2])
n = int(sys.argv[3]) if len(sys.argv) > 3 else 8


def rss():
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            if line.startswith("VmRSS"):
                return line.split()[1] + " KiB"


print("before:", rss())
subs = []
for _ in range(n):
    s = wsprobe.connect(addr, cursor=0, rcvbuf=4096, timeout=60)
    assert wsprobe.status(wsprobe.read_head(s)) == 101
    subs.append(s)
time.sleep(3)
print(f"{n} subscribers replaying from 0, reading nothing, after 3 s:", rss())
# Read slowly: 4 KiB a second each, for 10 s.
for _ in range(10):
    for s in subs:
        try:
            s.recv(4096)
        except Exception:
            pass
    time.sleep(1)
print("after 10 s of slow reading:", rss())
# Stop reading entirely for 45 s, then drain: an EOF means the server gave up.
time.sleep(45)
s = subs[0]
s.settimeout(2)
total = 0
closed = False
try:
    while True:
        d = s.recv(1 << 20)
        if not d:
            closed = True
            break
        total += len(d)
except Exception as e:
    closed = isinstance(e, ConnectionResetError)
print(f"after 45 s without reading: server closed the reader: {closed} (drained {total} bytes); rss", rss())
for s in subs:
    s.close()
