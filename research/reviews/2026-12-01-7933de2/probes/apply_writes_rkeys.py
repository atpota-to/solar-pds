#!/usr/bin/env python3
"""applyWrites with creates that give no rkey, against the release binary:
`next_rkey` (crates/server/src/respond/procedure.rs) makes each key from the
clock alone, so two writes read within one microsecond get the same key and
the batch is refused. Batches of 2, 10 and 50 small records, ten of each.

Usage: apply_writes_rkeys.py <path to release solarpds> <scratch dir>
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pds_setup import DID, call, serve, setup, sign_in  # noqa: E402

binary, scratch = sys.argv[1], sys.argv[2]
store, password = setup(binary, scratch, "rkeys")
proc, address = serve(binary, store)
try:
    access = sign_in(address, password)["accessJwt"]
    like = {"$type": "app.bsky.feed.like",
            "subject": {"uri": "at://did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/app.bsky.feed.post/3kaaaaaaaaaaa",
                        "cid": "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm"},
            "createdAt": "2026-12-01T00:00:00.000Z"}
    for size in (2, 10, 50):
        writes = [{"$type": "com.atproto.repo.applyWrites#create",
                   "collection": "app.bsky.feed.like", "value": like}] * size
        refused = []
        for _ in range(10):
            status, _, body = call(address, "POST", "com.atproto.repo.applyWrites", access,
                                   {"repo": DID, "writes": writes})
            if status != 200:
                refused.append(f"{status} {body.decode()}")
        print(f"batches of {size:2} likes with no rkey: {10 - len(refused)} of 10 taken")
        for line in sorted(set(refused)):
            print(f"    refused: {line}")
finally:
    proc.kill()
    proc.wait()
