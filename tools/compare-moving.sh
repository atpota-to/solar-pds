#!/bin/sh
# Moves an account from the reference PDS to Solar PDS and back, with the
# reference PLC directory between them, all on this machine.
#
#   tools/compare-moving.sh
#
# The reference PDS makes an account and writes to it: two posts, one with
# an image, and preferences, a birth date among them. `solarpds move-in` copies it here, has the
# reference sign the operation that names this server with the code it
# would have emailed (read from its database), and finishes the move. A
# post is written here. `solarpds move-out` moves it back. Then a post is
# written on the reference and the account moves in again, over the copy
# moving out left here. At each end the PLC directory, the account's status
# on both servers, and what each holds are checked. It goes back and comes here
# once more, with something of its spaces at both ends each time.
#
# The account also keeps one space and writes in another, which is kept by
# somebody who stays on the reference. Both go along each way. After each move
# the digests of its repos in the two are held against each other, and its own
# space is looked at for its policy, its members or who writes in it.
#
# Needs Node and Python 3. Fetches the reference packages from npm the first
# time; one of them, better-sqlite3, builds native code if no prebuilt copy
# can be had.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
oracle=tests/oracles/reference-pds
tools/oracle-packages.sh reference-pds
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
import base64, json, sqlite3, subprocess, sys, urllib.error, urllib.request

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
     {"preferences": [{"$type": "app.bsky.actor.defs#adultContentPref", "enabled": False},
                      {"$type": "app.bsky.actor.defs#personalDetailsPref", "birthDate": "1990-05-17T00:00:00.000Z"}]},
     token)
latest = xrpc("GET", "com.atproto.sync.getLatestCommit", query=f"?did={did}")
before = plc_data(did)

# Two spaces, and somebody who stays on the reference and is in both.
friend = xrpc("POST", "com.atproto.server.createAccount",
              {"handle": "stays.test", "email": "friend@example.com", "password": "friend-pass"})
def space(who, key, members):
    made = xrpc("POST", "com.atproto.space.createSpace", {
        "spaceType": "com.example.room", "skey": key,
        "policy": {"$type": "com.atproto.memberspace.policy", "publishPolicy": True, "publishMembers": True},
    }, who["accessJwt"])["space"]
    xrpc("POST", "com.atproto.memberspace.putMembers", {
        "space": made, "members": [{"did": m, "read": True, "write": True} for m in members]}, who["accessJwt"])
    return made
def note(who, where, key, text, picture=None):
    record = {"$type": "com.example.note", "text": text}
    if picture:
        record["picture"] = picture
    xrpc("POST", "com.atproto.space.createRecord", {
        "space": where, "repo": who["did"], "collection": "com.example.note", "rkey": key, "record": record},
        who["accessJwt"])
def notes(who, where):
    listed = xrpc("GET", "com.atproto.space.listRecords", token=who["accessJwt"],
                  query=f"?space={where}&repo={who['did']}&collection=com.example.note")
    return sorted(r["value"]["text"] for r in listed["records"])
def members(who, where):
    listed = xrpc("GET", "com.atproto.memberspace.listMembers", token=who["accessJwt"], query=f"?space={where}")
    return sorted(m["did"] for m in listed["members"])
def head(who, where):
    commit = xrpc("GET", "com.atproto.space.getLatestCommit", token=who["accessJwt"],
                  query=f"?space={where}&repo={who['did']}")["commit"]
    return commit["rev"], commit["data"]["$bytes"]
mover = {"did": did, "accessJwt": token}
seen = bytes((i * 17 + 3) % 249 for i in range(50_000))
seen = xrpc("POST", "com.atproto.repo.uploadBlob", seen, token, kind="image/png")["blob"]
own, theirs = space(mover, "own", [friend["did"]]), space(friend, "theirs", [did])
note(mover, own, "one", "in my own room", seen)
note(mover, theirs, "one", "in a friend's room")
note(friend, own, "one", "in the mover's room")
heads = {where: head(mover, where) for where in (own, theirs)}

# The digest of the account's repo in a space here, and what is kept here of a
# space: whether it has a policy, and how many members and writers.
def here_in(where):
    repo = sqlite3.connect(store).execute(
        "SELECT r.data FROM space_repo r JOIN space s ON s.id = r.space "
        "JOIN account a ON a.id = r.account WHERE s.uri = ? AND a.did = ?", (where, did)).fetchone()
    return repo and base64.b64encode(repo[0]).decode().rstrip("=")
def kept_here(where):
    conn = sqlite3.connect(store)
    return conn.execute("SELECT policy IS NOT NULL, (SELECT count(*) FROM space_member m WHERE m.space = s.id), "
                        "(SELECT count(*) FROM space_writer w WHERE w.space = s.id) FROM space s WHERE uri = ?",
                        (where,)).fetchone()

# In: the copy, the code, the move.
moving = ["--from", pds, "--handle", "mover.test", "--password", "mover-pass",
          "--hostname", "pds.solar.test", "--plc", plc]
solarpds("move-in", store, *moving)
assert status_here(did) == "deactivated"
listed = solarpds("accounts", store)
assert latest["cid"] in listed, (latest, listed)
copied = sqlite3.connect(store).execute("SELECT commit_cid, data_cid FROM account WHERE did = ?", (did,)).fetchone()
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
assert blobs == 2, blobs
# The commit is this store's too, over the same tree: the repo is taken in where
# only the key that the identity names now is believed.
data_root = lambda: here.execute("SELECT commit_cid, data_cid FROM account WHERE did = ?", (did,)).fetchone()
assert data_root()[1] == copied[1] and data_root()[0] != copied[0], (copied, data_root())
solarpds("export", store, did, f"{work}/moved.car")
solarpds("import", f"{work}/checked.db", f"{work}/moved.car", "--did", did,
         "--key", data["verificationMethods"]["atproto"])
# So is the key that others' credentials are read with, and the spaces are here
# as they were there: also what the two servers write themselves of the policy
# and the members.
assert data["verificationMethods"]["atproto_kem"] != before["verificationMethods"]["atproto_kem"], data
for where in (own, theirs):
    assert here_in(where) == heads[where][1], (where, here_in(where), heads[where])
assert kept_here(own)[0] == 1 and kept_here(own)[1] >= 1 and kept_here(own)[2] == 2, kept_here(own)
print("its two spaces came with it, with the digests they had there, the members of its own and their picture")
print(f"moved in: {did} names https://pds.solar.test, is active here and deactivated on the reference, "
      f"with the tree of its commit {latest['cid']}, signed anew, and its image")

# So is the birth date. One that is given here goes along when the account
# leaves, and nothing is asked, since nothing of the kind was changed there.
assert f"birth date of {did}: 1990-05-17\n" in solarpds("birth-date", store, did)
solarpds("birth-date", store, did, "2012-01-01")

# Written to here, then out again.
with open(f"{work}/post.json", "w") as f:
    json.dump({"$type": "app.bsky.feed.post", "text": "written on solar", "createdAt": "2026-12-01T01:00:00.000Z"}, f)
solarpds("write", store, did, "create", "app.bsky.feed.post", f"{work}/post.json")
solarpds("move-out", "--yes", store, did, "--to", pds, "--password", "mover-pass", "--plc", plc)
data = plc_data(did)
assert data["services"]["atproto_pds"]["endpoint"] == pds, data
assert status_here(did) == "deactivated"
assert xrpc("GET", "com.atproto.sync.getRepoStatus", query=f"?did={did}")["active"] is True
texts = sorted(r["value"]["text"] for r in xrpc(
    "GET", "com.atproto.repo.listRecords", query=f"?repo={did}&collection=app.bsky.feed.post")["records"])
assert texts == ["first, on the reference", "with an image", "written on solar"], texts
mover["accessJwt"] = xrpc("POST", "com.atproto.server.createSession",
                          {"identifier": "mover.test", "password": "mover-pass"})["accessJwt"]
kinds = {p["$type"].split("#")[1]: p for p in xrpc(
    "GET", "app.bsky.actor.getPreferences", token=mover["accessJwt"])["preferences"]}
assert kinds["personalDetailsPref"]["birthDate"] == "2012-01-01T00:00:00.000Z", kinds
assert kinds["declaredAgePref"]["isOverAge13"] is True and kinds["declaredAgePref"]["isOverAge18"] is False, kinds
assert notes(mover, own) == ["in my own room"] and notes(mover, theirs) == ["in a friend's room"]
assert friend["did"] in members(mover, own), members(mover, own)
# The digests are the same, and the revisions later than those anybody has seen.
for where in (own, theirs):
    rev, digest = head(mover, where)
    assert digest == heads[where][1] and rev > heads[where][0], (where, rev, digest, heads[where])
# What is here of its own space is let go of.
assert kept_here(own) == (0, 0, 0), kept_here(own)
print(f"moved back: the reference holds all three posts, the one written here among them, "
      f"the PLC directory names it again, and the account is deactivated here")

# And in again, after a post on the reference: the copy left here when it
# moved out is older than the reference's repo now, and is replaced.
token = xrpc("POST", "com.atproto.server.createSession",
             {"identifier": "mover.test", "password": "mover-pass"})["accessJwt"]
post("written on the reference after moving back")
mover["accessJwt"] = token
note(mover, own, "two", "in my own room again")
note(friend, own, "two", "in the mover's room again")
note(mover, theirs, "two", "in a friend's room again")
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
for where in (own, theirs):
    assert here_in(where) == head(mover, where)[1], where
assert kept_here(own)[0] == 1 and kept_here(own)[2] == 2, kept_here(own)
print("moved in again: the copy left here is replaced by the reference's, with all four posts, and so are its repos in the two spaces")

# Back once more. The reference has all of it from before, and is the same or
# older, so nothing is asked: a run that asks ends with 1.
stood = {where: here_in(where) for where in (own, theirs)}
solarpds("move-out", "--yes", store, did, "--to", pds, "--password", "mover-pass", "--plc", plc)
token = xrpc("POST", "com.atproto.server.createSession",
             {"identifier": "mover.test", "password": "mover-pass"})["accessJwt"]
mover["accessJwt"] = token
for where in (own, theirs):
    assert head(mover, where)[1] == stood[where], where
assert friend["did"] in members(mover, own), members(mover, own)
assert kept_here(own) == (0, 0, 0), kept_here(own)

# What is deleted there is deleted here when it comes: its own space, and what it
# wrote in a friend's, both of which are here from when it left. Nothing public
# was written there, so the commit is still the one that this server signed.
xrpc("POST", "com.atproto.space.deleteSpace", {"space": own}, token)
for key in ("one", "two"):
    xrpc("POST", "com.atproto.space.deleteRecord", {
        "space": theirs, "repo": did, "collection": "com.example.note", "rkey": key}, token)
said = solarpds("move-in", store, *moving)
code = sqlite3.connect(f"{work}/reference/account.sqlite").execute(
    "SELECT token FROM email_token WHERE purpose = 'plc_operation' AND did = ?", (did,)).fetchone()[0]
solarpds("move-in", store, *moving, "--token", code)
assert plc_data(did)["services"]["atproto_pds"]["endpoint"] == "https://pds.solar.test"
assert status_here(did) is None
def written_here(where):
    return sqlite3.connect(store).execute(
        "SELECT count(*) FROM space_record c JOIN space_repo r ON r.rows = c.repo JOIN space s ON s.id = r.space "
        "JOIN account a ON a.id = r.account WHERE s.uri = ? AND a.did = ?", (where, did)).fetchone()[0]
assert kept_here(own)[0] == 0 and written_here(own) == 0, (kept_here(own), written_here(own), said)
assert written_here(theirs) == 0, (written_here(theirs), said)
print("moved back and in once more, with nothing asked: what was deleted on the reference meanwhile, "
      "a space and the records in another, is deleted here")
PY
