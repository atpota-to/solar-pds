#!/usr/bin/env python3
"""Moves accounts whose records refer to many blobs between the reference PDS
(@atproto/pds 0.6.1, started with tests/oracles/reference-pds/run.mjs and its
local PLC directory) and Solar PDS, to see whether the paging bounds of
a4b4901 (next_cursor, blob_pages, something_new) let an honest server's
listBlobs and listMissingBlobs through.

    RUNNER=<runner, relative to the worktree> WORK=<dir> \
        python3 -I reference-many-blobs.py <worktree> <solarpds binary> [blobs]

RUNNER is run.mjs with its directory on localhost rather than 127.0.0.1
(sed 's#http://127.0.0.1:#http://localhost:#' run.mjs > run-localhost.mjs,
beside run.mjs): otherwise the reference cannot check the service token of
the move-out half ("Invalid hostname"). WORK is where the stores go.

1. In: an account on the reference with <blobs> blobs (default 1234), 100 to
   a record in a collection the reference does not check, plus two blobs
   uploaded and referred to by nothing. `move-in` copies it (listBlobs, 500 a
   page) and finishes with the code.
2. Out: an account made here, with <blobs> blobs, moved to the reference,
   where it is new (listMissingBlobs, 500 a page).

Nothing leaves this machine.
"""

import hashlib
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

worktree, solarpds = sys.argv[1], sys.argv[2]
count = int(sys.argv[3]) if len(sys.argv) > 3 else 1234
work = tempfile.mkdtemp(prefix="many-blobs-", dir=os.environ.get("WORK"))


def b32(data):
    import base64
    return base64.b32encode(data).decode().lower().rstrip("=")


def raw_cid(data):
    return "b" + b32(bytes([0x01, 0x55, 0x12, 0x20]) + hashlib.sha256(data).digest())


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


def plc_data(plc, did):
    return json.load(urllib.request.urlopen(f"{plc}/{did}/data"))


runner = subprocess.Popen(
    ["node", os.path.join(worktree, os.environ.get("RUNNER", "tests/oracles/reference-pds/run.mjs")), os.path.join(work, "reference")],
    stdout=subprocess.PIPE, text=True,
)
try:
    _, plc, _, pds = runner.stdout.readline().split()

    # 1. In, from the reference.
    made = xrpc(pds, "POST", "com.atproto.server.createAccount",
                {"handle": "many.test", "email": "many@example.com", "password": "many-pass"})
    did, token = made["did"], made["accessJwt"]
    refs = []
    for i in range(count):
        data = f"blob {i} of the move-in account".encode()
        refs.append(xrpc(pds, "POST", "com.atproto.repo.uploadBlob", data, token, kind="application/octet-stream")["blob"])
    for i in range(2):
        xrpc(pds, "POST", "com.atproto.repo.uploadBlob", f"unreferenced {i}".encode(), token,
             kind="application/octet-stream")
    for start in range(0, count, 100):
        xrpc(pds, "POST", "com.atproto.repo.createRecord", {
            "repo": did, "collection": "test.solar.many",
            "record": {"$type": "test.solar.many", "blobs": refs[start:start + 100],
                       "createdAt": "2026-12-01T00:00:00.000Z"}}, token)
    pages = []
    cursor = None
    while True:
        q = f"?did={did}&limit=500" + (f"&cursor={cursor}" if cursor else "")
        page = xrpc(pds, "GET", "com.atproto.sync.listBlobs", query=q)
        pages.append((len(page["cids"]), "cursor" in page))
        cursor = page.get("cursor")
        if not page["cids"] or not cursor:
            break
    print(f"reference listBlobs, 500 a page: {pages}")

    store = os.path.join(work, "solar.db")
    moving = ["--from", pds, "--handle", "many.test", "--password", "many-pass",
              "--hostname", "pds.solar.test", "--plc", plc]
    code, out = run("move-in", store, *moving)
    print(f"move-in (copy): exit {code}\n  " + out.strip().replace("\n", "\n  "))
    assert code == 0
    blobs = sqlite3.connect(store).execute(
        "SELECT count(*) FROM blob b JOIN account a ON a.id = b.account WHERE a.did = ?", (did,)).fetchone()[0]
    print(f"blobs here for {did}: {blobs}")
    assert blobs == count, blobs
    email = sqlite3.connect(os.path.join(work, "reference/account.sqlite")).execute(
        "SELECT token FROM email_token WHERE purpose = 'plc_operation' AND did = ?", (did,)).fetchone()[0]
    code, out = run("move-in", store, *moving, "--token", email)
    print(f"move-in (finish): exit {code}\n  " + out.strip().replace("\n", "\n  "))
    assert code == 0
    assert plc_data(plc, did)["services"]["atproto_pds"]["endpoint"] == "https://pds.solar.test"

    # 2. Out, to the reference, where the account is new.
    code, out = run("create-account", store, "--handle", "out.test", "--hostname", "pds.solar.test", "--plc", plc)
    assert code == 0, out
    out_did = next(w for w in out.split() if w.startswith("did:plc:")).rstrip(",")
    files = []
    for i in range(count):
        path = os.path.join(work, f"out-{i}.bin")
        with open(path, "wb") as f:
            f.write(f"blob {i} of the move-out account".encode())
        files.append(path)
    # Uploaded first, as a client would, then referred to.
    code, out = run("blobs", store, out_did, *files, "--mime", "application/octet-stream")
    assert code == 0, out
    for start in range(0, count, 100):
        chunk = []
        for i in range(start, min(start + 100, count)):
            data = f"blob {i} of the move-out account".encode()
            chunk.append({"$type": "blob", "ref": {"$link": raw_cid(data)},
                          "mimeType": "application/octet-stream", "size": len(data)})
        record = os.path.join(work, f"record-{start}.json")
        with open(record, "w") as f:
            json.dump({"$type": "test.solar.many", "blobs": chunk, "createdAt": "2026-12-01T00:00:00.000Z"}, f)
        code, out = run("write", store, out_did, "create", "test.solar.many", record)
        assert code == 0, out
    code, out = run("move-out", store, out_did, "--to", pds, "--password", "out-pass",
                    "--email", "out@example.com", "--plc", plc)
    print(f"move-out: exit {code}\n  " + out.strip().replace("\n", "\n  "))
    assert code == 0
    session = xrpc(pds, "POST", "com.atproto.server.createSession", {"identifier": out_did, "password": "out-pass"})
    missing = xrpc(pds, "GET", "com.atproto.repo.listMissingBlobs", token=session["accessJwt"], query="?limit=1000")
    listed = 0
    cursor = None
    while True:
        q = f"?did={out_did}&limit=1000" + (f"&cursor={cursor}" if cursor else "")
        page = xrpc(pds, "GET", "com.atproto.sync.listBlobs", query=q)
        listed += len(page["cids"])
        cursor = page.get("cursor")
        if not page["cids"] or not cursor:
            break
    print(f"at the reference after move-out: {len(missing['blobs'])} missing, {listed} listed, "
          f"endpoint {plc_data(plc, out_did)['services']['atproto_pds']['endpoint']}")
    assert not missing["blobs"] and listed == count
    print("both moves went through")
finally:
    runner.kill()
