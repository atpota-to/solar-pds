#!/usr/bin/env python3
"""Makes one stored #commit frame lie: the CID its op claims for a record is
replaced, in the ops list only, by the CID of a different record. The tree,
the blocks and the signature are untouched. Used to show that the firehose
oracle (tests/oracles/reference-ts/firehose-oracle.mjs) passes such a
commit: @atproto/sync's verifyProofs files the op as "unverified" and the
consumer drops it without an error.

    tamper_op.py <store.db> <seq>
"""
import sqlite3
import sys

store, seq = sys.argv[1], int(sys.argv[2])
db = sqlite3.connect(store)
frame = db.execute("SELECT frame FROM event WHERE seq = ?", (seq,)).fetchone()[0]
# A CID link in DRISL: tag 42 (d8 2a), byte string of 37 (58 25), 00, then
# the 36-byte CID. The first one in the frame is the op's: "ops" sorts
# first among the body's keys.
marker = b"\xd8\x2a\x58\x25\x00"
at = frame.index(marker)
old = frame[at + 5 : at + 41]
other = None
for (f,) in db.execute("SELECT frame FROM event WHERE seq != ?", (seq,)):
    if marker in f:
        cand = f[f.index(marker) + 5 : f.index(marker) + 41]
        if cand != old and cand[:4] == old[:4]:
            other = cand
            break
assert other, "no other record CID found"
tampered = frame[: at + 5] + other + frame[at + 41 :]
db.execute("UPDATE event SET frame = ? WHERE seq = ?", (tampered, seq))
db.commit()
print(f"seq {seq}: op cid {old.hex()[:16]}... replaced with {other.hex()[:16]}...")
