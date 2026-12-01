#!/usr/bin/env python3
"""Dumps every stored firehose frame of a store, oldest first, as
[u32 big-endian length][frame] records, for invert-go to check.

    dump-frames.py <store.db> <out.bin>
"""
import sqlite3
import struct
import sys

store, out = sys.argv[1:3]
db = sqlite3.connect(f"file:{store}?mode=ro", uri=True)
n = 0
with open(out, "wb") as f:
    for seq, frame in db.execute("SELECT seq, frame FROM event ORDER BY seq"):
        f.write(struct.pack(">I", len(frame)))
        f.write(frame)
        n += 1
print(f"{n} frames")
