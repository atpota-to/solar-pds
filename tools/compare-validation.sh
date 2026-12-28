#!/bin/sh
# Writes the same records to the reference PDS and to Solar PDS and compares
# the answers: the status, the error's name, and what the lexicon check
# found. Where the reference's message is plain and fixed, such as for a
# `$type` that is not the collection's, the message is compared too.
#
# Then gives the account on each the same birth dates, some a day before and a
# day after the birthdays that count, and compares what an app that is signed
# in with an app password is told of its preferences.
#
# Then has that app list and revoke the app passwords on each, and asks each what
# anybody may ask about the server itself.
#
#   tools/compare-validation.sh
#
# Needs Node and Python 3. Fetches the reference packages from npm the first
# time, as tools/compare-moving.sh does.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
oracle=tests/oracles/reference-pds
tools/oracle-packages.sh reference-pds
cargo build --release --locked -p solarpds
bin="$built/solarpds"
work="$(mktemp -d)"
runner=
server=
trap '[ -z "$runner" ] || kill "$runner" 2>/dev/null; [ -z "$server" ] || kill "$server" 2>/dev/null; rm -rf "$work"' EXIT

mkfifo "$work/ready"
# In UTC: the reference goes by the day where it runs, and this server by that.
TZ=UTC node "$oracle/run.mjs" "$work/reference" > "$work/ready" &
runner=$!
read -r _ _ _ reference < "$work/ready"

did=did:plc:validationcheck222222222
"$bin" create-account "$work/store.db" "$did" > /dev/null
password="$("$bin" app-password "$work/store.db" "$did" create oracle | awk -F': ' '/^app password/{print $2}')"
mkfifo "$work/out"
"$bin" serve "$work/store.db" --hostname pds.test --listen 127.0.0.1:0 > "$work/out" &
server=$!
read -r _ _ address < "$work/out"

python3 -I - "$reference" "http://$address" "$did" "$password" "$bin" "$work/store.db" <<'PY'
import datetime, http.client, json, subprocess, sys, urllib.error, urllib.request

reference, solar, solar_did, solar_password, solar_bin, solar_store = sys.argv[1:7]

def xrpc(base, nsid, body, token=None, method="POST"):
    data = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(f"{base}/xrpc/{nsid}", data=data, method=method)
    request.add_header("content-type", "application/json")
    if token:
        request.add_header("authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request) as answer:
            return answer.status, json.loads(answer.read() or b"null")
    except urllib.error.HTTPError as e:
        text = e.read()
        try:
            return e.code, json.loads(text)
        except ValueError:
            return e.code, {"raw": text[:200].decode(errors="replace")}

made = xrpc(reference, "com.atproto.server.createAccount",
            {"handle": "checker.test", "email": "checker@example.com", "password": "checker-pass"})[1]
servers = {
    "reference": (reference, made["did"], made["accessJwt"]),
    "solar": (solar, solar_did, xrpc(solar, "com.atproto.server.createSession",
                                    {"identifier": solar_did, "password": solar_password})[1]["accessJwt"]),
}

NOW = "2026-12-01T00:00:00.000Z"
CID = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm"
def post(**fields):
    return {"$type": "app.bsky.feed.post", "text": "hi", "createdAt": NOW, **fields}
def like(subject):
    return {"$type": "app.bsky.feed.like", "subject": subject, "createdAt": NOW}
def profile(**fields):
    return {"$type": "app.bsky.actor.profile", **fields}
image = {"$type": "blob", "ref": {"$link": "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"},
         "mimeType": "image/png", "size": 1000}

# (name, collection, record, extra fields, compare messages too)
cases = [
    ("a post", "app.bsky.feed.post", post(), {}, False),
    ("a post, check asked for", "app.bsky.feed.post", post(), {"validate": True}, False),
    ("a post, no check", "app.bsky.feed.post", post(), {"validate": False}, False),
    ("301 graphemes", "app.bsky.feed.post", post(text="a" * 301), {}, False),
    ("300 family emoji", "app.bsky.feed.post", post(text="\U0001F468‍\U0001F469‍\U0001F467" * 300), {}, False),
    ("no createdAt", "app.bsky.feed.post", {"$type": "app.bsky.feed.post", "text": "hi"}, {}, False),
    ("no createdAt, no check", "app.bsky.feed.post", {"$type": "app.bsky.feed.post", "text": "hi"}, {"validate": False}, False),
    ("a date, not a datetime", "app.bsky.feed.post", post(createdAt="2026-12-01"), {}, False),
    ("text a number", "app.bsky.feed.post", post(text=5), {}, False),
    ("a field no lexicon names", "app.bsky.feed.post", post(extra={"a": 1}), {}, False),
    ("nine tags", "app.bsky.feed.post", post(tags=["t"] * 9), {}, False),
    ("a bad language", "app.bsky.feed.post", post(langs=["en", "not a tag"]), {}, False),
    ("good languages", "app.bsky.feed.post", post(langs=["en", "pt-BR", "zh-Hant"]), {}, False),
    ("a facet byteEnd of 2^53 - 1", "app.bsky.feed.post",
     post(facets=[{"index": {"byteStart": 0, "byteEnd": 2**53 - 1},
                   "features": [{"$type": "app.bsky.richtext.facet#tag", "tag": "x"}]}]), {}, False),
    ("a facet byteEnd of 2^53", "app.bsky.feed.post",
     post(facets=[{"index": {"byteStart": 0, "byteEnd": 2**53},
                   "features": [{"$type": "app.bsky.richtext.facet#tag", "tag": "x"}]}]), {}, False),
    ("a like whose subject says it is a post", "app.bsky.feed.like",
     like({"$type": "app.bsky.feed.post", "uri": f"at://{solar_did}/app.bsky.feed.post/3kaaaaaaaaaa2", "cid": CID}), {}, False),
    ("an embed named with #main", "app.bsky.feed.post", post(embed={"$type": "app.bsky.embed.images#main"}), {}, False),
    ("a profile description of 257 graphemes", "app.bsky.actor.profile",
     profile(description="d" * 257), {}, False),
    ("a facet byteStart below 0", "app.bsky.feed.post",
     post(facets=[{"index": {"byteStart": -1, "byteEnd": 2},
                   "features": [{"$type": "app.bsky.richtext.facet#tag", "tag": "x"}]}]), {}, False),
    ("a facet of an unknown feature", "app.bsky.feed.post",
     post(facets=[{"index": {"byteStart": 0, "byteEnd": 2}, "features": [{"$type": "com.example.feature"}]}]), {}, False),
    ("a reply with no parent", "app.bsky.feed.post",
     post(reply={"root": {"uri": f"at://{solar_did}/app.bsky.feed.post/3kaaaaaaaaaa2", "cid": CID}}), {}, False),
    ("an embed of an unknown type", "app.bsky.feed.post", post(embed={"$type": "com.example.embed"}), {}, False),
    ("an image with no alt", "app.bsky.feed.post",
     post(embed={"$type": "app.bsky.embed.images", "images": [{"image": image}]}), {}, False),
    ("an image as video", "app.bsky.feed.post",
     post(embed={"$type": "app.bsky.embed.images", "images": [{"alt": "", "image": {**image, "mimeType": "video/mp4"}}]}), {}, False),
    ("a like", "app.bsky.feed.like",
     like({"uri": f"at://{solar_did}/app.bsky.feed.post/3kaaaaaaaaaa2", "cid": CID}), {}, False),
    ("a like with no cid", "app.bsky.feed.like",
     like({"uri": f"at://{solar_did}/app.bsky.feed.post/3kaaaaaaaaaa2"}), {}, False),
    ("a like of a web page", "app.bsky.feed.like", like({"uri": "https://example.com/", "cid": CID}), {}, False),
    ("a follow of a handle", "app.bsky.graph.follow",
     {"$type": "app.bsky.graph.follow", "subject": "alice.test", "createdAt": NOW}, {}, False),
    ("a follow", "app.bsky.graph.follow",
     {"$type": "app.bsky.graph.follow", "subject": "did:plc:ewvi7nxzyoun6zhxrhs64oiz", "createdAt": NOW}, {}, False),
    ("a feed generator", "app.bsky.feed.generator",
     {"$type": "app.bsky.feed.generator", "did": "did:web:feed.test", "displayName": "Feed", "createdAt": NOW}, {}, False),
    ("an unknown type", "com.example.thing", {"$type": "com.example.thing", "x": [1, 2]}, {}, True),
    ("an unknown type, check asked for", "com.example.thing", {"$type": "com.example.thing"}, {"validate": True}, True),
    ("an unknown type, no check", "com.example.thing", {"$type": "com.example.thing"}, {"validate": False}, False),
    ("a type the reference knows only compiled", "site.standard.document",
     {"$type": "site.standard.document", "site": "https://example.com", "title": "t", "publishedAt": NOW}, {}, False),
    ("no $type", "app.bsky.feed.post", {"text": "untyped", "createdAt": NOW}, {}, False),
    ("another $type", "app.bsky.feed.like", post(), {}, True),
    ("another $type, no check", "app.bsky.feed.like", post(), {"validate": False}, True),
    ("not an object", "app.bsky.feed.post", "text", {}, False),
    ("validate not a boolean", "app.bsky.feed.post", post(), {"validate": "yes"}, False),
]

# Where Solar PDS is known to answer differently, and why.
EXPECTED = {
    "a type the reference knows only compiled":
        "the reference holds this lexicon as compiled code, and no document of it is here",
}

def answer(got):
    status, body = got
    body = body or {}
    return (status, body.get("error"), body.get("validationStatus"))

differ = 0
for name, collection, record, extra, messages in cases:
    got = {}
    for server, (base, did, token) in servers.items():
        got[server] = xrpc(base, "com.atproto.repo.createRecord",
                           {"repo": did, "collection": collection, "record": record, **extra}, token)
    same = answer(got["reference"]) == answer(got["solar"])
    if same and messages:
        same = (got["reference"][1] or {}).get("message") == (got["solar"][1] or {}).get("message")
    mark = "same" if same else "expected" if name in EXPECTED else "DIFFERENT"
    print(f"{mark:9} {name}: {answer(got['reference'])}")
    if same and name in EXPECTED:
        differ += 1
        print("            listed as different, and is not")
    elif not same and name in EXPECTED:
        print(f"            solar: {answer(got['solar'])}, as {EXPECTED[name]}")
    elif not same:
        differ += 1
        for server in got:
            print(f"            {server}: {got[server][0]} {json.dumps(got[server][1])[:300]}")

# Profiles, which only ever have the key `self`, and names of at most 64
# graphemes.
for rkey, length in [("self", 64), ("self", 65), ("other", 1)]:
    got = {}
    for server, (base, did, token) in servers.items():
        got[server] = xrpc(base, "com.atproto.repo.putRecord",
                           {"repo": did, "collection": "app.bsky.actor.profile", "rkey": rkey,
                            "record": profile(displayName="x" * length)}, token)
    same = answer(got["reference"]) == answer(got["solar"])
    print(f"{'same' if same else 'DIFFERENT':9} a profile under {rkey}, a name of {length}: {answer(got['reference'])}")
    if not same:
        differ += 1
        for server in got:
            print(f"            {server}: {got[server][0]} {json.dumps(got[server][1])[:300]}")

# A batch: each result's check, and one bad record refusing all, and one
# of more than 200 writes.
for name, writes in [
    ("a batch of 201", [{"$type": "com.atproto.repo.applyWrites#create", "collection": "com.example.thing",
                         "value": {"n": n}} for n in range(201)]),
    ("a batch", [{"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post", "value": post()},
                 {"$type": "com.atproto.repo.applyWrites#create", "collection": "com.example.thing", "value": {"x": 1}}]),
    ("a batch with a bad record", [{"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post", "value": post()},
                                   {"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post", "value": post(text=1)}]),
]:
    got = {}
    for server, (base, did, token) in servers.items():
        status, body = xrpc(base, "com.atproto.repo.applyWrites", {"repo": did, "writes": writes}, token)
        got[server] = (status, (body or {}).get("error"),
                       [r.get("validationStatus") for r in (body or {}).get("results", [])])
    same = got["reference"] == got["solar"]
    print(f"{'same' if same else 'DIFFERENT':9} {name}: {got['reference']}")
    if not same:
        differ += 1
        print(f"            solar: {got['solar']}")

# Birth dates: given to the reference by whoever has the account's password, and
# to this server by its command. An app with an app password is told an age,
# worked out as it asks, before and after it has saved a setting.
app_password = xrpc(reference, "com.atproto.server.createAppPassword", {"name": "oracle"}, made["accessJwt"])[1]["password"]
apps = {"solar": (solar, servers["solar"][2]),
        "reference": (reference, xrpc(reference, "com.atproto.server.createSession",
                                      {"identifier": "checker.test", "password": app_password})[1]["accessJwt"])}
today = datetime.datetime.now(datetime.timezone.utc).date()
def years_ago(years):
    try:
        return today.replace(year=today.year - years)
    except ValueError:
        return today.replace(year=today.year - years, day=28)
day = datetime.timedelta(days=1)
births = [years_ago(years) + days for years in (13, 16, 18) for days in (-day, 0 * day, day)]
births += [today, datetime.date(1990, 5, 17), datetime.date(2008, 2, 29), datetime.date(1899, 12, 31)]
setting = {"$type": "app.bsky.actor.defs#adultContentPref", "enabled": False}
for born in births:
    xrpc(reference, "app.bsky.actor.putPreferences", {"preferences": [
        {"$type": "app.bsky.actor.defs#personalDetailsPref", "birthDate": f"{born}T00:00:00.000Z"}]}, made["accessJwt"])
    subprocess.run([solar_bin, "birth-date", solar_store, solar_did, str(born)], check=True, stdout=subprocess.DEVNULL)
    got = {}
    for server, (base, token) in apps.items():
        read = lambda: xrpc(base, "app.bsky.actor.getPreferences", None, token, "GET")
        first = read()
        saved = xrpc(base, "app.bsky.actor.putPreferences",
                     {"preferences": (first[1] or {}).get("preferences", []) + [setting]}, token)
        got[server] = (first, saved[0], read())
        xrpc(base, "app.bsky.actor.putPreferences", {"preferences": []}, token)
    same = got["reference"] == got["solar"]
    ages = [p for p in got["reference"][0][1]["preferences"] if p["$type"].endswith("#declaredAgePref")]
    over = [years for years in (13, 16, 18) if ages and ages[0][f"isOverAge{years}"]]
    print(f"{'same' if same else 'DIFFERENT':9} born {born}, asked on {today}: over {over or 'none of them'}")
    if not same:
        differ += 1
        for server in got:
            print(f"            {server}: {json.dumps(got[server])[:400]}")

# App passwords: another one made on each, and then all of them listed, and that one
# revoked, and one that is not there, and at last the one that asks.
second = {"reference": xrpc(reference, "com.atproto.server.createAppPassword",
                            {"name": "second", "privileged": True}, made["accessJwt"])[1]["password"]}
said = subprocess.run([solar_bin, "app-password", solar_store, solar_did, "create", "second", "--privileged"],
                      check=True, capture_output=True, text=True).stdout
second["solar"] = next(line.split(": ")[1] for line in said.splitlines() if ": " in line)
got = {}
for server, (base, token) in apps.items():
    def names():
        status, body = xrpc(base, "com.atproto.server.listAppPasswords", None, token, "GET")
        made_at = [datetime.datetime.fromisoformat(one.pop("createdAt")) for one in body["passwords"]]
        return status, body, made_at == sorted(made_at, reverse=True)
    def short(answer):
        return answer[0], (answer[1] or {}).get("error")
    def revoke(body, token=token):
        return short(xrpc(base, "com.atproto.server.revokeAppPassword", body, token))
    who = "checker.test" if server == "reference" else solar_did
    opened = xrpc(base, "com.atproto.server.createSession", {"identifier": who, "password": second[server]})[1]
    got[server] = {
        "all of them": names(),
        "one revoked by nobody": revoke({"name": "second"}, None),
        "one without a name": revoke({}),
        "one that is not there": revoke({"name": "other"}),
        "one that is": revoke({"name": "second"}),
        "and once more": revoke({"name": "second"}),
        "all that are left": names(),
        "its session refreshed": short(xrpc(base, "com.atproto.server.refreshSession", None, opened["refreshJwt"])),
        "its access token": short(xrpc(base, "com.atproto.server.getSession", None, opened["accessJwt"], "GET")),
        "the one that asks": revoke({"name": "oracle"}),
    }
ENDS_AT_ONCE = {"its access token": "revoking ends it here at once, and at the reference it goes on for its two hours"}
for step, answer in got["reference"].items():
    same, known = answer == got["solar"][step], ENDS_AT_ONCE.get(step)
    print(f"{'same' if same else 'expected' if known else 'DIFFERENT':9} app passwords, {step}: {answer}")
    if not same:
        print(f"            solar: {got['solar'][step]}{f', as {known}' if known else ''}")
    differ += same == bool(known)

# What each says of itself: what there is, and of what kind.
def kinds(value):
    return {name: kinds(one) if isinstance(one, dict) else type(one).__name__ for name, one in value.items()}
for name in ["com.atproto.server.describeServer", "_health"]:
    answers = [xrpc(base, name, None, None, "GET") for base in (reference, solar)]
    # How far a migration of its own has come, which there is none of here.
    answers[0][1].pop("spacesMigration", None)
    got = [(status, kinds(body)) for status, body in answers]
    same = got[0] == got[1]
    differ += not same
    print(f"{'same' if same else 'DIFFERENT':9} {name}: {got[0]}")
    if not same:
        print(f"            solar: {got[1]}")

# Whoever is to change a password is led to a page, which is another one on each. With GET:
# the reference has nothing there for HEAD.
got = []
for base in (reference, solar):
    connection = http.client.HTTPConnection(base.removeprefix("http://"))
    connection.request("GET", "/.well-known/change-password")
    answer = connection.getresponse()
    got.append((answer.status, "/account" in (answer.getheader("location") or "")))
differ += got[0] != got[1]
print(f"{'same' if got[0] == got[1] else 'DIFFERENT':9} /.well-known/change-password: {got[0]}")
if got[0] != got[1]:
    print(f"            solar: {got[1]}")

print(f"{differ} different, {len(EXPECTED) + len(ENDS_AT_ONCE)} known to be")
sys.exit(1 if differ else 0)
PY
