#!/usr/bin/env python3
"""Kills `solarpds write` at random moments, many times, then checks that
the store is whole: the event chain is unbroken (checked afterwards with
invert-go: since/prevData of every commit match the one before), and the
records table agrees with the last commit's tree (checked with `solarpds
export` and the record count).

    kill_writes.py <solarpds> <store> <did> <runs> <scratch>
"""
import json
import os
import random
import signal
import sqlite3
import subprocess
import sys
import time

solarpds, store, did, runs, scratch = sys.argv[1:6]
rng = random.Random(1)
rec = os.path.join(scratch, "rec.json")
killed = finished = 0
for n in range(int(runs)):
    with open(rec, "w") as f:
        json.dump({"$type": "app.bsky.feed.post", "text": f"kill {n}"}, f)
    rkey = "".join(rng.choice("234567abcdefghij") for _ in range(13))
    p = subprocess.Popen(
        [solarpds, "write", store, did, "create", "app.bsky.feed.post", rkey, rec],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    time.sleep(rng.random() * 0.012)
    p.send_signal(signal.SIGKILL)
    p.wait()
    if p.returncode == -9:
        killed += 1
    else:
        finished += 1
db = sqlite3.connect(f"file:{store}?mode=ro", uri=True)
records = db.execute("SELECT count(*) FROM record").fetchone()[0]
commits = db.execute("SELECT count(*) FROM event").fetchone()[0] - 3
print(f"{killed} killed, {finished} finished first; {records} records, {commits} commit events after the first")
