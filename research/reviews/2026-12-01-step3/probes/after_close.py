#!/usr/bin/env python3
"""RFC 6455 5.5.1: after sending a Close frame, an endpoint must not send
any more data frames. Replays from cursor 0, sends a Close part way, and
reads to the end: counts runs where a data frame followed the server's
Close.

    after_close.py <host:port> [runs]
"""
import sys
import threading

sys.path.insert(0, __import__("os").path.dirname(__file__))
import wsprobe

addr = sys.argv[1]
runs = int(sys.argv[2]) if len(sys.argv) > 2 else 50
bad = 0
stats = []
for run in range(runs):
    s = wsprobe.connect(addr, cursor=0, timeout=10)
    assert wsprobe.status(wsprobe.read_head(s)) == 101
    for _ in range(20):
        wsprobe.read_frame(s)
    s.sendall(wsprobe.client_frame(0x8, b"\x03\xe8"))
    seen_close = False
    after = 0
    before = 0
    while True:
        try:
            f = wsprobe.read_frame(s)
        except Exception:
            break
        if f is None:
            break
        op, _ = f
        if op == 8:
            seen_close = True
        elif op == 2:
            if seen_close:
                after += 1
            else:
                before += 1
    s.close()
    stats.append((seen_close, before, after))
    if after:
        bad += 1
        print(f"run {run}: {before} data frames before the server's Close, {after} after it")
print("runs that saw the server's Close:", sum(1 for c, _, _ in stats if c), "; data frames before it, per run:", sorted(b for _, b, _ in stats)[:: max(1, runs // 10)])
print(f"{bad} of {runs} runs had data frames after the server's Close")
