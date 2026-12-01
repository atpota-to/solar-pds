#!/usr/bin/env python3
"""Makes random commits to an account with `solarpds write`: creates, updates
and deletes, each on a record the account has or has not got, as fits.

    tools/random-commits.py <solarpds> <store> <did> <count> <seed> <scratch dir>

The records the account has are read back from the store first, so that runs
can follow one another. Used by tools/compare-firehose.sh.
"""

import json
import os
import random
import sqlite3
import subprocess
import sys

COLLECTIONS = ["app.bsky.feed.post", "app.bsky.feed.like", "app.bsky.graph.follow"]


def main():
    solarpds, store, did, count, seed, scratch = sys.argv[1:7]
    rng = random.Random(int(seed))
    db = sqlite3.connect(f"file:{store}?mode=ro", uri=True)
    have = [
        (c, r)
        for c, r in db.execute(
            "SELECT collection, rkey FROM record JOIN account ON account.id = record.account WHERE did = ?",
            (did,),
        )
    ]
    db.close()
    record_file = os.path.join(scratch, f"record-{seed}.json")
    for n in range(int(count)):
        roll = rng.random()
        if not have or roll < 0.6:
            collection = rng.choice(COLLECTIONS)
            rkey = "".join(rng.choice("234567abcdefghijklmnopqrstuvwxyz") for _ in range(13))
            action = "create"
        else:
            collection, rkey = rng.choice(have)
            action = "update" if roll < 0.85 else "delete"
        args = [solarpds, "write", store, did, action, collection, rkey]
        if action != "delete":
            with open(record_file, "w") as f:
                json.dump({"$type": collection, "text": f"commit {seed}/{n}", "n": n}, f)
            args.append(record_file)
        done = subprocess.run(args, capture_output=True, text=True)
        if done.returncode != 0:
            sys.exit(f"{' '.join(args)}:\n{done.stdout}{done.stderr}")
        if action == "create":
            have.append((collection, rkey))
        elif action == "delete":
            have.remove((collection, rkey))


if __name__ == "__main__":
    main()
