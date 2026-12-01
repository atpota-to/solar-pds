#!/usr/bin/env python3
"""Looks for a lost wake-up: subscribers that never send anything, and
`solarpds write` run from other processes, one at a time and several at
once, with random pauses. Every event must reach every subscriber without
any client frame; reports the worst delay.

    live_delivery_stress.py <solarpds> <store> <did> <host:port> <rounds>
"""
import os
import random
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import wsprobe

binary, store, did, addr, rounds = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5])
record = os.path.join(tempfile.mkdtemp(), "p.json")
with open(record, "w") as f:
    f.write('{"$type":"app.bsky.feed.post","text":"x","createdAt":"2026-12-01T00:00:00.000Z"}')

subs = []
for _ in range(4):
    s = wsprobe.connect(addr)
    assert wsprobe.status(wsprobe.read_head(s)) == 101
    s.settimeout(5)
    subs.append(s)

rng = random.Random(7)
worst = 0.0
total = 0
lost = 0
for r in range(rounds):
    at_once = rng.choice([1, 1, 2, 3, 5])
    procs = [
        subprocess.Popen([binary, "write", store, did, "create", "app.bsky.feed.post", record],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(at_once)
    ]
    began = time.time()
    for p in procs:
        assert p.wait() == 0
    written = time.time()
    total += at_once
    for i, s in enumerate(subs):
        for _ in range(at_once):
            try:
                frame = wsprobe.read_frame(s)
                assert frame is not None and frame[0] == 2
            except TimeoutError:
                lost += 1
                print(f"round {r}: subscriber {i} heard nothing 5 s after {at_once} writes")
                break
        worst = max(worst, time.time() - written)
    time.sleep(rng.choice([0, 0, 0.001, 0.01, 0.05]))
print(f"{rounds} rounds, {total} writes from other processes, 4 silent subscribers: "
      f"{lost} lost wake-ups; worst delay after the last write returned {worst * 1000:.1f} ms")
