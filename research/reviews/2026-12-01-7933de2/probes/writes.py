#!/usr/bin/env python3
"""Writes over the network against the release binary, case by case:
what is taken, what is refused and with which error, and how many
firehose events each leaves. For comparing with the reference by hand.

Usage: writes.py <path to release solarpds> <scratch dir>
"""
import json
import os
import sqlite3
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pds_setup import DID, call, serve, setup, sign_in  # noqa: E402

binary, scratch = sys.argv[1], sys.argv[2]
store, password = setup(binary, scratch, "writes")
proc, address = serve(binary, store)


def events():
    with sqlite3.connect(f"file:{store}?mode=ro", uri=True) as db:
        return db.execute("select count(*) from event").fetchone()[0]


def show(name, nsid, body, token):
    before = events()
    status, _, out = call(address, "POST", nsid, token, body)
    text = out.decode()
    print(f"{name}\n    -> {status} {text[:150]}  (+{events() - before} events)")
    return json.loads(text) if text else None


post = {"$type": "app.bsky.feed.post", "text": "hi", "createdAt": "2026-12-01T00:00:00.000Z"}
profile = {"$type": "app.bsky.actor.profile", "displayName": "one"}
try:
    access = sign_in(address, password)["accessJwt"]
    A = lambda name, nsid, body: show(name, nsid, body, access)  # noqa: E731
    A("applyWrites with no writes", "com.atproto.repo.applyWrites", {"repo": DID, "writes": []})
    A("createRecord, rkey '.'", "com.atproto.repo.createRecord",
      {"repo": DID, "collection": "app.bsky.feed.post", "rkey": ".", "record": post})
    A("createRecord, rkey '..'", "com.atproto.repo.createRecord",
      {"repo": DID, "collection": "app.bsky.feed.post", "rkey": "..", "record": post})
    A("createRecord, rkey 'self' for a post (the lexicon says tid)", "com.atproto.repo.createRecord",
      {"repo": DID, "collection": "app.bsky.feed.post", "rkey": "self", "record": post})
    A("createRecord twice at the same rkey", "com.atproto.repo.createRecord",
      {"repo": DID, "collection": "app.bsky.feed.post", "rkey": "self", "record": post})
    A("createRecord, post with no createdAt and 5000 characters of text", "com.atproto.repo.createRecord",
      {"repo": DID, "collection": "app.bsky.feed.post", "record": {"$type": "app.bsky.feed.post", "text": "x" * 5000}})
    A("createRecord, collection 'a.b' (not an NSID)", "com.atproto.repo.createRecord",
      {"repo": DID, "collection": "a.b", "record": {"$type": "a.b"}})
    first = A("putRecord creates", "com.atproto.repo.putRecord",
              {"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self", "record": profile})
    A("putRecord, the same record again (the reference leaves out commit)", "com.atproto.repo.putRecord",
      {"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self", "record": profile})
    A("putRecord with swapRecord null on a record that is there", "com.atproto.repo.putRecord",
      {"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self", "record": profile, "swapRecord": None})
    A("putRecord with swapRecord on a record that is not there", "com.atproto.repo.putRecord",
      {"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "other", "record": profile,
       "swapRecord": first["cid"]})
    A("deleteRecord, not there, with a wrong swapCommit (the reference: no-op, 200)", "com.atproto.repo.deleteRecord",
      {"repo": DID, "collection": "app.bsky.feed.post", "rkey": "nothere", "swapCommit": first["cid"]})
    A("deleteRecord with a wrong swapRecord", "com.atproto.repo.deleteRecord",
      {"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self", "swapRecord": first["commit"]["cid"]})
    A("applyWrites update of a record that is not there", "com.atproto.repo.applyWrites",
      {"repo": DID, "writes": [{"$type": "com.atproto.repo.applyWrites#update",
                                "collection": "app.bsky.actor.profile", "rkey": "nope", "value": profile}]})
    A("applyWrites create then delete of one path", "com.atproto.repo.applyWrites",
      {"repo": DID, "writes": [{"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post",
                                "rkey": "3kbbbbbbbbbbb", "value": post},
                               {"$type": "com.atproto.repo.applyWrites#delete", "collection": "app.bsky.feed.post",
                                "rkey": "3kbbbbbbbbbbb"}]})
    A("applyWrites of 201 writes", "com.atproto.repo.applyWrites",
      {"repo": DID, "writes": [{"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post",
                                "rkey": f"3kc{i:010d}", "value": post} for i in range(201)]})
    A("createRecord with a blob that was never uploaded", "com.atproto.repo.createRecord",
      {"repo": DID, "collection": "app.bsky.feed.post", "record": dict(post, embed={
          "$type": "app.bsky.embed.images", "images": [{"alt": "", "image": {
              "$type": "blob", "ref": {"$link": "bafkreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm"},
              "mimeType": "image/png", "size": 10}}]})})
    A("createRecord with a float in it", "com.atproto.repo.createRecord",
      {"repo": DID, "collection": "app.bsky.feed.post", "record": dict(post, x=1.5)})
    A("putPreferences with a non-object", "app.bsky.actor.putPreferences", {"preferences": [1]})
finally:
    proc.kill()
    proc.wait()
