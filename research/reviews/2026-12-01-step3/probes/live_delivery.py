#!/usr/bin/env python3
"""How long a commit made with `solarpds write` takes to reach a live
subscriber that says nothing, and one that pings.

    live_delivery.py <solarpds> <store> <did> <host:port> [wait seconds]
"""
import json
import os
import socket
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(__file__))
import wsprobe

solarpds, store, did, addr = sys.argv[1:5]
wait = float(sys.argv[5]) if len(sys.argv) > 5 else 20
s = wsprobe.connect(addr, timeout=wait)
assert wsprobe.status(wsprobe.read_head(s)) == 101
rec = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False)
json.dump({"$type": "app.bsky.feed.post", "text": "live"}, rec)
rec.close()
out = subprocess.run(
    [solarpds, "write", store, did, "create", "app.bsky.feed.post", rec.name],
    capture_output=True, text=True, check=True,
).stdout.strip()
written = time.time()
print("wrote:", out)
try:
    f = wsprobe.read_frame(s)
    print(f"silent subscriber got it after {time.time() - written:.1f} s: {wsprobe.summary(f[1])}")
except socket.timeout:
    print(f"silent subscriber: nothing after {wait:.0f} s")
    s.sendall(wsprobe.client_frame(0x9, b""))
    t = time.time()
    while True:
        op, payload = wsprobe.read_frame(s)
        if op == 2:
            print(f"after it sent one ping: {wsprobe.summary(payload)} {time.time() - t:.3f} s later")
            break
os.unlink(rec.name)
