#!/bin/sh
# Moves an account from the reference PDS to Solar PDS and back, with the
# reference PLC directory between them, all on this machine.
#
#   tools/compare-moving.sh
#
# The reference PDS makes an account and writes to it: two posts, one with
# an image, and preferences. `solarpds move-in` copies it here, has the
# reference sign the operation that names this server with the code it
# would have emailed (read from its database), and finishes the move. A
# post is written here. `solarpds move-out` moves it back. Then a post is
# written on the reference and the account moves in again, over the copy
# moving out left here. At each end the PLC directory, the account's status
# on both servers, and what each holds are checked.
#
# Needs Node and Python 3. Fetches the reference packages from npm the first
# time; one of them, better-sqlite3, builds native code if no prebuilt copy
# can be had.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
oracle=tests/oracles/reference-pds
[ -d "$oracle/node_modules/@atproto/pds" ] || (cd "$oracle" && npm ci)
cargo build --release --locked -p solarpds
bin="$built/solarpds"
work="$(mktemp -d)"
runner=
trap '[ -z "$runner" ] || kill "$runner" 2>/dev/null; rm -rf "$work"' EXIT

mkfifo "$work/ready"
node "$oracle/run.mjs" "$work/reference" > "$work/ready" &
runner=$!
read -r _ plc _ pds < "$work/ready"

python3 -I - "$bin" "$work" "$plc" "$pds" <<'PY'
import json, sqlite3, subprocess, sys, urllib.error, urllib.request

bin, work, plc, pds = sys.argv[1:5]
store = f"{work}/solar.db"

def xrpc(method, nsid, body=None, token=None, kind="application/json", query=""):
    data = body if isinstance(body, bytes) else (json.dumps(body).encode() if body is not None else None)
    request = urllib.request.Request(f"{pds}/xrpc/{nsid}{query}", data=data, method=method)
    if data is not None:
        request.add_header("content-type", kind)
    if token:
        request.add_header("authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request) as answer:
            text = answer.read()
    except urllib.error.HTTPError as e:
        raise SystemExit(f"{nsid}: {e.code} {e.read()[:300]!r}")
    return json.loads(text) if text else None

def solarpds(*args):
    run = subprocess.run([bin, *args], capture_output=True, text=True)
    if run.returncode != 0:
        raise SystemExit(f"solarpds {' '.join(args[:1])}: {run.stdout}{run.stderr}")
    return run.stdout

def plc_data(did):
    return json.load(urllib.request.urlopen(f"{plc}/{did}/data"))

def status_here(did):
    row = sqlite3.connect(store).execute("SELECT status FROM account WHERE did = ?", (did,)).fetchone()
    return row and row[0]

# An account on the reference, written to.
made = xrpc("POST", "com.atproto.server.createAccount",
            {"handle": "mover.test", "email": "mover@example.com", "password": "mover-pass"})
did, token = made["did"], made["accessJwt"]
def post(text, embed=None):
    record = {"$type": "app.bsky.feed.post", "text": text, "createdAt": "2026-12-01T00:00:00.000Z"}
    if embed:
        record["embed"] = embed
    xrpc("POST", "com.atproto.repo.createRecord",
         {"repo": did, "collection": "app.bsky.feed.post", "record": record}, token)
post("first, on the reference")
image = bytes((i * 31 + 7) % 251 for i in range(70_000))
blob = xrpc("POST", "com.atproto.repo.uploadBlob", image, token, kind="image/png")["blob"]
post("with an image", {"$type": "app.bsky.embed.images", "images": [{"alt": "a pattern", "image": blob}]})
xrpc("POST", "app.bsky.actor.putPreferences",
     {"preferences": [{"$type": "app.bsky.actor.defs#adultContentPref", "enabled": False}]}, token)
latest = xrpc("GET", "com.atproto.sync.getLatestCommit", query=f"?did={did}")
before = plc_data(did)

# In: the copy, the code, the move.
moving = ["--from", pds, "--handle", "mover.test", "--password", "mover-pass",
          "--hostname", "pds.solar.test", "--plc", plc]
solarpds("move-in", store, *moving)
assert status_here(did) == "deactivated"
listed = solarpds("accounts", store)
assert latest["cid"] in listed, (latest, listed)
code = sqlite3.connect(f"{work}/reference/account.sqlite").execute(
    "SELECT token FROM email_token WHERE purpose = 'plc_operation' AND did = ?", (did,)).fetchone()[0]
solarpds("move-in", store, *moving, "--token", code)
data = plc_data(did)
assert data["services"]["atproto_pds"]["endpoint"] == "https://pds.solar.test", data
# The keys are this store's now: a rotation key and a repo key of its own.
assert data["rotationKeys"] != before["rotationKeys"] and len(data["rotationKeys"]) == 1, data
assert data["verificationMethods"]["atproto"] != before["verificationMethods"]["atproto"], data
assert status_here(did) is None
assert xrpc("GET", "com.atproto.sync.getRepoStatus", query=f"?did={did}")["active"] is False
here = sqlite3.connect(store)
blobs = here.execute("SELECT count(*) FROM blob b JOIN account a ON a.id = b.account WHERE a.did = ?", (did,)).fetchone()[0]
assert blobs == 1, blobs
print(f"moved in: {did} names https://pds.solar.test, is active here and deactivated on the reference, "
      f"with its commit {latest['cid']} unchanged and its image")

# Written to here, then out again.
with open(f"{work}/post.json", "w") as f:
    json.dump({"$type": "app.bsky.feed.post", "text": "written on solar", "createdAt": "2026-12-01T01:00:00.000Z"}, f)
solarpds("write", store, did, "create", "app.bsky.feed.post", f"{work}/post.json")
solarpds("move-out", store, did, "--to", pds, "--password", "mover-pass", "--plc", plc)
data = plc_data(did)
assert data["services"]["atproto_pds"]["endpoint"] == pds, data
assert status_here(did) == "deactivated"
assert xrpc("GET", "com.atproto.sync.getRepoStatus", query=f"?did={did}")["active"] is True
texts = sorted(r["value"]["text"] for r in xrpc(
    "GET", "com.atproto.repo.listRecords", query=f"?repo={did}&collection=app.bsky.feed.post")["records"])
assert texts == ["first, on the reference", "with an image", "written on solar"], texts
print(f"moved back: the reference holds all three posts, the one written here among them, "
      f"the PLC directory names it again, and the account is deactivated here")

# And in again, after a post on the reference: the copy left here when it
# moved out is older than the reference's repo now, and is replaced.
token = xrpc("POST", "com.atproto.server.createSession",
             {"identifier": "mover.test", "password": "mover-pass"})["accessJwt"]
post("written on the reference after moving back")
solarpds("move-in", store, *moving)
code = sqlite3.connect(f"{work}/reference/account.sqlite").execute(
    "SELECT token FROM email_token WHERE purpose = 'plc_operation' AND did = ?", (did,)).fetchone()[0]
solarpds("move-in", store, *moving, "--token", code)
data = plc_data(did)
assert data["services"]["atproto_pds"]["endpoint"] == "https://pds.solar.test", data
assert status_here(did) is None
posts = sqlite3.connect(store).execute(
    "SELECT count(*) FROM record r JOIN account a ON a.id = r.account "
    "WHERE a.did = ? AND r.collection = 'app.bsky.feed.post'", (did,)).fetchone()[0]
assert posts == 4, posts
print("moved in again: the copy left here is replaced by the reference's, with all four posts")
PY
