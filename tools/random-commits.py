#!/usr/bin/env python3
"""Makes random commits to an account with `solarpds write`: creates, updates
and deletes, each on a record the account has or has not got, as fits.

    tools/random-commits.py <solarpds> <store> <did> <count> <seed> <scratch dir>

Now and then a post comes with a new image, taken in with `solarpds blobs`
first, as a client uploads one. Now and then a record is updated to what it
already is, which makes no commit and is not counted: `count` is the number
of commits made.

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
    image_file = os.path.join(scratch, f"image-{seed}.png")
    written = {}
    made = 0
    n = 0
    while made < int(count):
        n += 1
        roll = rng.random()
        unchanged = [path for path in have if path in written]
        if unchanged and rng.random() < 0.05:
            # The record it already is: no commit.
            collection, rkey = rng.choice(unchanged)
            with open(record_file, "w") as f:
                json.dump(written[(collection, rkey)], f)
            args = [solarpds, "write", store, did, "update", collection, rkey, record_file]
            done = subprocess.run(args, capture_output=True, text=True)
            if done.returncode != 0 or "nothing was committed" not in done.stdout:
                sys.exit(f"{' '.join(args)}:\n{done.stdout}{done.stderr}")
            continue
        if rng.random() < 0.02:
            # A post with a new image, the image first.
            image = bytes(rng.randrange(256) for _ in range(2000))
            with open(image_file, "wb") as f:
                f.write(image)
            args = [solarpds, "blobs", store, did, image_file]
            done = subprocess.run(args, capture_output=True, text=True)
            if done.returncode != 0:
                sys.exit(f"{' '.join(args)}:\n{done.stdout}{done.stderr}")
            cid = done.stdout.split(" added ")[1].split()[0]
            rkey = "".join(rng.choice("234567abcdefghijklmnopqrstuvwxyz") for _ in range(13))
            record = {
                "$type": "app.bsky.feed.post",
                "text": f"picture {seed}/{n}",
                "embed": {
                    "$type": "app.bsky.embed.images",
                    "images": [
                        {
                            "alt": "",
                            "image": {
                                "$type": "blob",
                                "ref": {"$link": cid},
                                "mimeType": "image/png",
                                "size": len(image),
                            },
                        }
                    ],
                },
            }
            with open(record_file, "w") as f:
                json.dump(record, f)
            args = [solarpds, "write", store, did, "create", "app.bsky.feed.post", rkey, record_file]
            done = subprocess.run(args, capture_output=True, text=True)
            if done.returncode != 0:
                sys.exit(f"{' '.join(args)}:\n{done.stdout}{done.stderr}")
            have.append(("app.bsky.feed.post", rkey))
            written[("app.bsky.feed.post", rkey)] = record
            made += 1
            continue
        if not have or roll < 0.6:
            collection = rng.choice(COLLECTIONS)
            rkey = "".join(rng.choice("234567abcdefghijklmnopqrstuvwxyz") for _ in range(13))
            action = "create"
        else:
            collection, rkey = rng.choice(have)
            action = "update" if roll < 0.85 else "delete"
        args = [solarpds, "write", store, did, action, collection, rkey]
        record = {"$type": collection, "text": f"commit {seed}/{n}", "n": n}
        if action != "delete":
            with open(record_file, "w") as f:
                json.dump(record, f)
            args.append(record_file)
        done = subprocess.run(args, capture_output=True, text=True)
        if done.returncode != 0:
            sys.exit(f"{' '.join(args)}:\n{done.stdout}{done.stderr}")
        made += 1
        if action == "create":
            have.append((collection, rkey))
        if action == "delete":
            have.remove((collection, rkey))
            written.pop((collection, rkey), None)
        else:
            written[(collection, rkey)] = record


if __name__ == "__main__":
    main()
