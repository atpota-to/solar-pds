#!/usr/bin/env python3
"""Creates and deletes records whose keys sit high in the MST (many leading
zero bits in their hash), so that the tree's root moves up and down and
empty intermediate nodes appear and go: the cases a commit's proof is most
likely to miss. One `solarpds write` per change.

    tall_keys.py <solarpds> <store> <did> <changes> <scratch>
"""
import hashlib
import json
import os
import random
import subprocess
import sys

solarpds, store, did, changes, scratch = sys.argv[1:6]
rng = random.Random(9)
COLLECTION = "app.bsky.feed.post"


def height(key):
    digest = hashlib.sha256(key.encode()).digest()
    zeros = 0
    for b in digest:
        if b == 0:
            zeros += 8
            continue
        zeros += 8 - b.bit_length()
        break
    return zeros // 2


pool = {h: [] for h in range(7)}
n = 0
while any(len(v) < 6 for h, v in pool.items() if h < 6) or len(pool[6]) < 2:
    rkey = f"k{n:08d}"
    h = height(f"{COLLECTION}/{rkey}")
    if h in pool and len(pool[h]) < (6 if h < 6 else 2):
        pool[h].append(rkey)
    n += 1
keys = [k for v in pool.values() for k in v]
print("heights:", {h: len(v) for h, v in pool.items()}, "searched", n)
have = set()
rec = os.path.join(scratch, "tall.json")
for i in range(int(changes)):
    rkey = rng.choice(keys)
    if rkey in have:
        args = [solarpds, "write", store, did, "delete", COLLECTION, rkey]
        have.remove(rkey)
    else:
        with open(rec, "w") as f:
            json.dump({"$type": COLLECTION, "text": f"tall {i}"}, f)
        args = [solarpds, "write", store, did, "create", COLLECTION, rkey, rec]
        have.add(rkey)
    done = subprocess.run(args, capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"{args}: {done.stderr}")
print(f"{changes} changes; {len(have)} records left")
