#!/usr/bin/env python3
"""An account moves from the reference PDS (@atproto/pds 0.6.1, started with
tests/oracles/reference-pds/run.mjs and its local PLC directory) to Solar
PDS, deletes its posts with images here, moves back, and moves in again.

    RUNNER=<runner, relative to the worktree> WORK=<dir> \
        python3 -I reference-round-trip.py <worktree> <solarpds binary> [images]

RUNNER is run.mjs with its directory on localhost rather than 127.0.0.1
(sed 's#http://127.0.0.1:#http://localhost:#' run.mjs > run-localhost.mjs,
beside run.mjs), so that the reference can check move-out's service token.

1. On the reference: an account with <images> blobs (default 1100), 100 to
   a record, and a post without one.
2. move-in, both halves, the code read from the reference's database.
3. Here: the records with blobs deleted with `solarpds write ... delete`.
4. move-out, back to the reference, where the account is (deactivated):
   its importRepo applies the deletions.
5. What the reference lists then: listBlobs, and its records.
6. move-in again: the first half.

Nothing leaves this machine.
"""

import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

worktree, solarpds = sys.argv[1], sys.argv[2]
count = int(sys.argv[3]) if len(sys.argv) > 3 else 1100
work = tempfile.mkdtemp(prefix="round-trip-", dir=os.environ.get("WORK"))


def xrpc(base, method, nsid, body=None, token=None, kind="application/json", query=""):
    data = body if isinstance(body, bytes) else (json.dumps(body).encode() if body is not None else None)
    request = urllib.request.Request(f"{base}/xrpc/{nsid}{query}", data=data, method=method)
    if data is not None:
        request.add_header("content-type", kind)
    if token:
        request.add_header("authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request, timeout=60) as answer:
            text = answer.read()
    except urllib.error.HTTPError as e:
        raise SystemExit(f"{nsid}: {e.code} {e.read()[:300]!r}")
    return json.loads(text) if text else None


def run(*args):
    done = subprocess.run([solarpds, *args], capture_output=True, text=True)
    return done.returncode, done.stdout + done.stderr


def show(what, code, out):
    print(f"{what}: exit {code}\n  " + out.strip().replace("\n", "\n  "))


def plc_data(plc, did):
    return json.load(urllib.request.urlopen(f"{plc}/{did}/data"))


def listed(pds, did):
    pages, total, cursor = [], 0, None
    while True:
        q = f"?did={did}&limit=500" + (f"&cursor={cursor}" if cursor else "")
        page = xrpc(pds, "GET", "com.atproto.sync.listBlobs", query=q)
        pages.append(len(page["cids"]))
        total += len(page["cids"])
        cursor = page.get("cursor")
        if not page["cids"] or not cursor:
            return total, pages


runner = subprocess.Popen(
    ["node", os.path.join(worktree, os.environ.get("RUNNER", "tests/oracles/reference-pds/run.mjs")),
     os.path.join(work, "reference")],
    stdout=subprocess.PIPE, text=True,
)
try:
    _, plc, _, pds = runner.stdout.readline().split()

    # 1. On the reference.
    made = xrpc(pds, "POST", "com.atproto.server.createAccount",
                {"handle": "trip.test", "email": "trip@example.com", "password": "trip-pass"})
    did, token = made["did"], made["accessJwt"]
    refs = []
    for i in range(count):
        data = f"image {i} of the round trip".encode()
        refs.append(xrpc(pds, "POST", "com.atproto.repo.uploadBlob", data, token,
                         kind="application/octet-stream")["blob"])
    rkeys = []
    for start in range(0, count, 100):
        made = xrpc(pds, "POST", "com.atproto.repo.createRecord", {
            "repo": did, "collection": "test.solar.many",
            "record": {"$type": "test.solar.many", "blobs": refs[start:start + 100],
                       "createdAt": "2026-12-01T00:00:00.000Z"}}, token)
        rkeys.append(made["uri"].rsplit("/", 1)[1])
    xrpc(pds, "POST", "com.atproto.repo.createRecord", {
        "repo": did, "collection": "app.bsky.feed.post",
        "record": {"$type": "app.bsky.feed.post", "text": "no image",
                   "createdAt": "2026-12-01T00:00:00.000Z"}}, token)
    total, pages = listed(pds, did)
    print(f"1. the reference lists {total} blobs ({pages})")

    # 2. In.
    store = os.path.join(work, "solar.db")
    moving = ["--from", pds, "--handle", "trip.test", "--password", "trip-pass",
              "--hostname", "pds.solar.test", "--plc", plc]
    code, out = run("move-in", store, *moving)
    show("2. move-in (copy)", code, out)
    assert code == 0
    email = sqlite3.connect(os.path.join(work, "reference/account.sqlite")).execute(
        "SELECT token FROM email_token WHERE purpose = 'plc_operation' AND did = ?", (did,)).fetchone()[0]
    code, out = run("move-in", store, *moving, "--token", email)
    show("2. move-in (finish)", code, out)
    assert code == 0

    # 3. The records with images deleted here.
    for rkey in rkeys:
        code, out = run("write", store, did, "delete", "test.solar.many", rkey)
        assert code == 0, out
    print(f"3. deleted {len(rkeys)} records here")

    # 4. Back to the reference.
    code, out = run("move-out", store, did, "--to", pds, "--password", "trip-pass", "--plc", plc)
    show("4. move-out", code, out)
    assert code == 0
    assert plc_data(plc, did)["services"]["atproto_pds"]["endpoint"] == pds

    # 5. What the reference lists now.
    total, pages = listed(pds, did)
    records = xrpc(pds, "GET", "com.atproto.repo.listRecords",
                   query=f"?repo={did}&collection=test.solar.many&limit=100")["records"]
    print(f"5. the reference lists {total} blobs ({pages}); its records in test.solar.many: "
          f"{len(records)}")

    # 6. In again, after a post on the reference, as tools/compare-moving.sh
    # has it: the commit the reference's importRepo leaves keeps the
    # signature of the commit sent, under a revision of its own, and does
    # not verify until it writes one of its own.
    session = xrpc(pds, "POST", "com.atproto.server.createSession",
                   {"identifier": did, "password": "trip-pass"})
    xrpc(pds, "POST", "com.atproto.repo.createRecord", {
        "repo": did, "collection": "app.bsky.feed.post",
        "record": {"$type": "app.bsky.feed.post", "text": "back on the reference",
                   "createdAt": "2026-12-01T00:00:01.000Z"}}, session["accessJwt"])
    code, out = run("move-in", store, *moving)
    show("6. move-in again (copy)", code, out)
finally:
    runner.kill()
