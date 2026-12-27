#!/bin/sh
# Has a tool take an account from Solar PDS to the reference PDS over the network, with the
# reference PLC directory between them, all on this machine.
#
#   tools/compare-leaving.sh
#
# `solarpds let-out` opens the door, and the calls are those that goat makes, in its order:
# a token to make the account there, the repo, the preferences and the blobs, what the new
# server recommends for the DID, the signature here for the code, and the operation sent by
# the new server. On the way it is asked for what it must not give: an operation for another
# server, one that keeps a key of this one, one for a code that is old, and a second one for
# the same code. At the end the directory, the account's status at both servers and what
# each holds are checked, and that nobody is signed in here any more.
#
# With GOAT set to the program, goat itself does it a second time with another account, by
# the lines that `let-out` prints.
#
# Needs Node and Python 3. Fetches the reference packages from npm the first time; one of
# them, better-sqlite3, builds native code if no prebuilt copy can be had.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
oracle=tests/oracles/reference-pds
tools/oracle-packages.sh reference-pds
cargo build --release --locked -p solarpds
work="$(mktemp -d)"
runner=
trap '[ -z "$runner" ] || kill "$runner" 2>/dev/null; rm -rf "$work"' EXIT

mkfifo "$work/ready"
node "$oracle/run.mjs" "$work/reference" > "$work/ready" &
runner=$!
read -r _ plc _ pds < "$work/ready"

python3 -I - "$built/solarpds" "$work" "$plc" "$pds" "${GOAT:-}" <<'PY'
import atexit, json, os, re, shlex, subprocess, sys, urllib.error, urllib.request

bin, work, plc, there, goat = sys.argv[1:6]
store = f"{work}/solar.db"
# Its private key is 32 times the byte 1. Nobody needs it here.
MINE = "did:key:zQ3shgVXZLaMzm5S5x7XzGUG6YFHFLtoEMiv9ao2Bqa7hGyg2"

def xrpc(at, method, nsid, body=None, token=None, kind="application/json", fails=None, raw=False):
    data = body if isinstance(body, bytes) else (json.dumps(body).encode() if body is not None else None)
    request = urllib.request.Request(f"{at}/xrpc/{nsid}", data=data, method=method)
    if method == "POST":
        request.add_header("content-type", kind)
    if token:
        request.add_header("authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request) as answer:
            text = answer.read()
        assert fails is None, f"{nsid} was to fail: {text[:300]!r}"
    except urllib.error.HTTPError as e:
        text = e.read().decode()
        assert e.code == fails, f"{nsid}: {e.code} {text[:600]}"
        return json.loads(text)
    return text if raw else json.loads(text) if text else None

def solarpds(*args):
    run = subprocess.run([bin, *args], capture_output=True, text=True)
    assert run.returncode == 0, f"solarpds {' '.join(args[:1])}: {run.stdout}{run.stderr}"
    return run.stdout

def plc_data(did):
    return json.load(urllib.request.urlopen(f"{plc}/{did}/data"))

def sign_in(at, did, password, fails=None):
    body = {"identifier": did, "password": password}
    made = xrpc(at, "POST", "com.atproto.server.createSession", body, fails=fails)
    return made if fails else made["accessJwt"]

served = open(f"{work}/served.log", "w+")
open(store, "w").close(), os.unlink(store)

def account(name):
    said = solarpds("create-account", store, "--handle", f"{name}.test", "--hostname", "solar.test",
                    "--recovery-key", MINE, "--any-handle", "--plc", plc)
    did = re.search(r"did:plc:[a-z2-7]{24}", said)[0]
    made = solarpds("app-password", store, did, "create", "phone", "--privileged")
    return did, re.search(r"[a-z0-9]{4}(-[a-z0-9]{4}){3}", made)[0]

accounts = [account("mover"), account("another")]
server = subprocess.Popen([bin, "serve", store, "--hostname", "solar.test", "--listen", "127.0.0.1:0", "--plc", plc],
                          stdout=served, stderr=subprocess.STDOUT)
atexit.register(server.kill)
def log():
    with open(f"{work}/served.log") as f:
        return f.read()
while not (listens := re.search(r"127\.0\.0\.1:\d+", log())):
    assert server.poll() is None, log()
here = f"http://{listens[0]}"

def fill(did, app):
    """Writes something of each kind to an account, and gives what it then has."""
    token = sign_in(here, did, app)
    def post(text, embed=None):
        record = {"$type": "app.bsky.feed.post", "text": text, "createdAt": "2026-12-01T00:00:00.000Z"}
        record |= {"embed": embed} if embed else {}
        xrpc(here, "POST", "com.atproto.repo.createRecord",
             {"repo": did, "collection": "app.bsky.feed.post", "record": record}, token)
    post("one, at Solar")
    image = bytes((i * 31 + 7) % 251 for i in range(70_000))
    blob = xrpc(here, "POST", "com.atproto.repo.uploadBlob", image, token, "image/png")["blob"]
    post("with an image", {"$type": "app.bsky.embed.images", "images": [{"alt": "a pattern", "image": blob}]})
    prefs = [{"$type": "app.bsky.actor.defs#adultContentPref", "enabled": True}]
    xrpc(here, "POST", "app.bsky.actor.putPreferences", {"preferences": prefs}, token)
    return prefs

def is_there(did, password, prefs, was):
    """Checks that the account has left with all that it had."""
    data = plc_data(did)
    assert data["services"]["atproto_pds"]["endpoint"] == there, data
    assert data["rotationKeys"][0] == MINE and len(data["rotationKeys"]) == 2, data
    assert not set(data["rotationKeys"][1:] + list(data["verificationMethods"].values())) & set(
        was["rotationKeys"] + list(was["verificationMethods"].values())), (was, data)
    token = sign_in(there, did, password)
    status = xrpc(there, "GET", "com.atproto.server.checkAccountStatus", token=token)
    assert status["activated"] and status["validDid"], status
    assert status["importedBlobs"] == status["expectedBlobs"] == 1 and status["indexedRecords"] == 2, status
    listed = xrpc(there, "GET", f"com.atproto.repo.listRecords?repo={did}&collection=app.bsky.feed.post")
    assert sorted(r["value"]["text"] for r in listed["records"]) == ["one, at Solar", "with an image"], listed
    kept = xrpc(there, "GET", "app.bsky.actor.getPreferences", token=token)["preferences"]
    assert [p for p in kept if p in prefs] == prefs, kept
    xrpc(there, "POST", "com.atproto.repo.createRecord", {
        "repo": did, "collection": "app.bsky.feed.post", "record": {
            "$type": "app.bsky.feed.post", "text": "at the new server", "createdAt": "2026-12-01T00:00:00.000Z"}}, token)
    gone = xrpc(here, "GET", f"com.atproto.sync.getRepoStatus?did={did}")
    assert gone["active"] is False and gone["status"] == "deactivated", gone

def signed_out(did, passwords, tokens):
    for password in passwords:
        sign_in(here, did, password, fails=401)
    for token in tokens:
        xrpc(here, "GET", "com.atproto.server.getSession", token=token, fails=400)

# By hand, call after call.
did, app = accounts[0]
prefs, was = fill(did, app), plc_data(did)
phone = sign_in(here, did, app)
said = solarpds("let-out", store, did, "--to", there, "--plc", plc)
passed = re.search(r"Its pass, which is shown this once: (\S+)", said)[1]
code = lambda: re.search(r"shown this once: (\S+)", solarpds("let-out", store, did, "--code"))[1]
old = sign_in(here, did, passed)
# From here on the account holds still.
xrpc(here, "POST", "com.atproto.repo.createRecord", {
    "repo": did, "collection": "app.bsky.feed.post",
    "record": {"$type": "app.bsky.feed.post", "text": "too late", "createdAt": "2026-12-01T00:00:00.000Z"}}, phone, fails=503)
aud = xrpc(there, "GET", "com.atproto.server.describeServer")["did"]
make = "lxm=com.atproto.server.createAccount"
xrpc(here, "GET", f"com.atproto.server.getServiceAuth?aud=did:web:evil.test&{make}", token=old, fails=403)
auth = xrpc(here, "GET", f"com.atproto.server.getServiceAuth?aud={aud}&{make}", token=old)["token"]
new = xrpc(there, "POST", "com.atproto.server.createAccount", {
    "did": did, "handle": "mover.test", "password": "mover-pass", "email": "m@example.com"}, auth)["accessJwt"]
repo = xrpc(here, "GET", f"com.atproto.sync.getRepo?did={did}", token=old, raw=True)
xrpc(there, "POST", "com.atproto.repo.importRepo", repo, new, "application/vnd.ipld.car")
mine = xrpc(here, "GET", "app.bsky.actor.getPreferences", token=old)
xrpc(there, "POST", "app.bsky.actor.putPreferences", mine, new)
for cid in xrpc(here, "GET", f"com.atproto.sync.listBlobs?did={did}", token=old)["cids"]:
    blob = xrpc(here, "GET", f"com.atproto.sync.getBlob?did={did}&cid={cid}", token=old, raw=True)
    xrpc(there, "POST", "com.atproto.repo.uploadBlob", blob, new, "*/*")
wanted = xrpc(there, "GET", "com.atproto.identity.getRecommendedDidCredentials", token=new)
xrpc(here, "POST", "com.atproto.identity.requestPlcOperationSignature", token=old)
assert "a tool asks for the code" in log()

def sign(token, change=lambda wish: None, fails=None):
    wish = json.loads(json.dumps(wanted)) | {"token": token}
    change(wish)
    answer = xrpc(here, "POST", "com.atproto.identity.signPlcOperation", wish, old, fails=fails)
    return answer["message"] if fails else answer["operation"]

first, second = code(), code()
sign(first, fails=400)
evil = lambda wish: wish["services"]["atproto_pds"].update(endpoint="https://evil.test")
assert "this door leads to" in sign(second, evil, fails=400)
ours = lambda wish: wish["rotationKeys"].append(was["rotationKeys"][1])
assert "does not go along" in sign(second, ours, fails=400)
assert plc_data(did) == was and xrpc(here, "GET", f"com.atproto.sync.getRepoStatus?did={did}")["active"]
operation = sign(second)
assert sign(second) == operation
other = lambda wish: wish["rotationKeys"].insert(0, "did:key:zQ3shNo6gfZDXBsYujhKVSMcTNYuR4TwqijVkQDvugH4kGKjy")
sign(second, other, fails=400)
assert operation["rotationKeys"] == [MINE, *wanted["rotationKeys"]], operation
assert xrpc(here, "GET", f"com.atproto.sync.getRepoStatus?did={did}")["active"] is False

xrpc(there, "POST", "com.atproto.identity.submitPlcOperation", {"operation": operation}, new)
xrpc(there, "POST", "com.atproto.server.activateAccount", token=new)
xrpc(here, "POST", "com.atproto.server.deactivateAccount", {}, old)
is_there(did, "mover-pass", prefs, was)
signed_out(did, [passed], [phone, old])
assert "the account has left" in log()
print(f"by hand: {did} left Solar PDS for the reference with its posts, image and preferences, and got no "
      "operation but the one for the server that its door led to")

if goat:
    did, app = accounts[1]
    prefs, was = fill(did, app), plc_data(did)
    said = solarpds("let-out", store, did, "--to", there, "--plc", plc)
    lines = [shlex.split(line) for line in said.splitlines() if re.match(r"  (solarpds|goat) ", line)]
    assert [line[:3] for line in lines] == [
        ["solarpds", "let-out", store], ["goat", "account", "login"], ["goat", "account", "migrate"]], said
    code = re.search(r"shown this once: (\S+)", solarpds(*lines[0][1:]))[1]
    given = {"<another password>": "another-pass", "<your mail>": "a@example.com", "<the code>": code}
    env = {"HOME": work, "XDG_STATE_HOME": f"{work}/state", "ATP_PLC_HOST": plc, "PATH": os.environ["PATH"]}
    # The DID names https://solar.test, which is nowhere.
    for line, more in ((lines[1], ["--pds-host", here]), (lines[2], [])):
        words = [given.get(word, word) for word in line[1:]]
        run = subprocess.run([goat, *words, *more], env=env, capture_output=True, text=True, timeout=120)
        assert run.returncode == 0, f"{line[:3]}: {run.stdout}{run.stderr}\n{log()}"
    is_there(did, "another-pass", prefs, was)
    print(f"goat: {did} left the same way, by the lines that let-out prints")
PY
