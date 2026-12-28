#!/bin/sh
# Writes the same records to the reference PDS and to Solar PDS and compares
# the answers: the status, the error's name, and what the lexicon check
# found. Where the reference's message is plain and fixed, such as for a
# `$type` that is not the collection's, the message is compared too.
#
# Then uploads the same files to both, under right names and wrong ones, and
# compares what each is kept as; makes likes, reposts, follows and blocks
# twice, and compares how many are left; saves a profile whose picture is named
# as in the network's first months; and writes a record as large as may be, and
# one a byte larger.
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

def xrpc(base, nsid, body, token=None, method="POST", kind="application/json"):
    data = body if body is None or isinstance(body, bytes) else json.dumps(body).encode()
    request = urllib.request.Request(f"{base}/xrpc/{nsid}", data=data, method=method)
    request.add_header("content-type", kind)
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
    "a QuickTime film as video/mp4":
        "a post shows no video but video/mp4, and most of these play as one",
    "a sound file as audio/mp4": "only the header says that there is no picture to it",
    "a HEIC as image/heif": "it is one, so what the app said stands",
    "a PNG that moves as image/png": "the reference's name for it is not one that a profile takes",
    "a Matroska film with no name": "only the files that posts and profiles show are known by their bytes",
    "a PDF with no name": "only the files that posts and profiles show are known by their bytes",
    "a like at the place of the first":
        "the reference deletes and makes the same place in one commit, which relays do not take",
    "a picture of the old form under another type": "a blob has one type here, and every record gives that",
    "a picture of the old form that is not here": "BlobNotFound says what is wrong, as it does of the new form",
    "a write of 1,000,001 bytes": "what is too large is refused here like any other request that is no good, but in spaces",
}

def answer(got):
    status, body = got
    body = body or {}
    return (status, body.get("error"), body.get("validationStatus"))

differ = 0
def compare(name, got):
    global differ
    same = got["reference"] == got["solar"]
    known = EXPECTED.get(name)
    print(f"{'same' if same else 'expected' if known else 'DIFFERENT':9} {name}: {got['reference']}")
    if same == bool(known):
        differ += 1
        print("            listed as different, and is not" if same else f"            solar: {got['solar']}")
    elif known:
        print(f"            solar: {got['solar']}, as {known}")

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

# Files, each sent under a name that its app has for it and kept under one that the
# server has. Each is the beginning of one, made by hand, and no two are the same.
def png(*chunks):
    out = b"\x89PNG\r\n\x1a\n"
    for name, data in ((b"IHDR", bytes([0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0])), *chunks, (b"IDAT", b"\0" * 16)):
        out += len(data).to_bytes(4) + name + data + bytes(4)
    return out
def branded(brand):
    return b"\0\0\0\x18ftyp" + brand + b"\0\0\0\0mif1isom" + b"\0\0\0\x08mdat"
def ebml(name):
    fields = b"\x42\x86\x81\x01\x42\xf7\x81\x01\x42\xf2\x81\x04\x42\xf3\x81\x08\x42\x82"
    fields += bytes([0x80 | len(name)]) + name + b"\x42\x87\x81\x04\x42\x85\x81\x02"
    return b"\x1a\x45\xdf\xa3" + bytes([0x80 | len(fields)]) + fields
def checked(body):
    return b"\x1a\x45\xdf\xa3" + bytes([0x86 + len(body)]) + b"\xbf\x84\x01\x02\x03\x04" + body
jpeg = b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0\xff\xd9"
gif = b"GIF89a\x01\0\x01\0\0\0\0;"
webp = b"RIFF\x1a\0\0\0WEBPVP8L\r\0\0\0"
plain, form = "application/octet-stream", "application/x-www-form-urlencoded"
sent = 0
def upload(file, kind):
    global sent
    sent += 1
    got = {}
    for server, (base, did, token) in servers.items():
        got[server] = xrpc(base, "com.atproto.repo.uploadBlob", file + b"%064d" % sent, token, kind=kind)
    return got
for name, file, kind in [
    ("a JPEG as a form", jpeg, form),
    ("a JPEG as image/png", jpeg, "image/png"),
    ("a JPEG as image/jpg", jpeg, "image/jpg"),
    ("a JPEG as image/jpeg", jpeg, "image/jpeg"),
    ("a PNG as image/jpeg", png(), "image/jpeg"),
    ("a PNG as text/html", png(), "text/html"),
    ("a PNG that moves as image/apng", png((b"acTL", bytes(8))), "image/apng"),
    ("a PNG that moves as image/png", png((b"acTL", bytes(8))), "image/png"),
    ("a GIF with no name", gif, plain),
    ("an older GIF with no name", gif.replace(b"89", b"87"), plain),
    ("a WebP as image/jpeg", webp, "image/jpeg"),
    ("an AVIF as image/jpeg", branded(b"avif"), "image/jpeg"),
    ("an AVIF as image/heic", branded(b"avif"), "image/heic"),
    ("an AVIF that moves with no name", branded(b"avis"), plain),
    ("a HEIC with no name", branded(b"heic"), plain),
    ("a HEIC as image/heif", branded(b"heic"), "image/heif"),
    ("a HEIC as image/avif", branded(b"heix"), "image/avif"),
    ("an HEIF with no name", branded(b"mif1"), plain),
    ("an MP4 as a form", branded(b"isom"), form),
    ("an MP4 as video/mp4", branded(b"mp42"), "video/mp4"),
    ("an MP4 as image/png", branded(b"avc1"), "image/png"),
    ("an MP4 as video/quicktime", branded(b"isom"), "video/quicktime"),
    ("an MP4 as video/x-matroska", branded(b"mp42"), "video/x-matroska"),
    ("an MP4 as audio/mpeg", branded(b"iso5"), "audio/mpeg"),
    *((f"an MP4 of the brand {brand} with no name", branded(brand.encode()), plain)
      for brand in ("dash", "cmfc", "MSNV", "XAVC", "hvc1", "av01")),
    ("a sound file with no name", branded(b"M4A "), plain),
    ("a sound file as audio/mp4", branded(b"isom"), "audio/mp4"),
    ("a QuickTime film with no name", branded(b"qt  "), plain),
    ("a QuickTime film as video/mp4", branded(b"qt  "), "video/mp4"),
    ("a film of Apple's with no name", branded(b"M4V "), plain),
    ("a film of a phone with no name", branded(b"3gp4"), plain),
    ("a film of another phone with no name", branded(b"3g2a"), plain),
    ("a WebM as video/mp4", ebml(b"webm"), "video/mp4"),
    ("a WebM with no name", ebml(b"webm"), plain),
    ("a WebM with a checksum and no name", checked(b"\x42\x82\x84webm\x42\x87\x81\x04"), plain),
    ("a Matroska film with no name", ebml(b"matroska"), plain),
    ("a PDF with no name", b"%PDF-1.7\n", plain),
    ("a text as text/plain", b"RIFF, GIF and ftyp are words.\n", "text/plain"),
    ("a text with no name", b"Nothing of the kind.\n", plain),
]:
    got = upload(file, kind)
    compare(name, {server: (status, (body.get("blob") or {}).get("mimeType"), body.get("error"))
                   for server, (status, body) in got.items()})

# What there can be one of for each post or account, made twice.
someone = "did:plc:ewvi7nxzyoun6zhxrhs64oiz"
a_post = {"uri": f"at://{someone}/app.bsky.feed.post/3kbbbbbbbbbb2", "cid": CID}
def twice(name, kind, subject, more={}, again={}):
    got = {}
    for server, (base, did, token) in servers.items():
        record = {"$type": kind, "subject": subject, "createdAt": NOW}
        make = {"repo": did, "collection": kind, "record": record}
        statuses = [xrpc(base, "com.atproto.repo.createRecord", {**make, **it}, token)[0] for it in (more, again)]
        listed = xrpc(base, f"com.atproto.repo.listRecords?repo={did}&collection={kind}&limit=100", None, method="GET")[1]
        got[server] = (*statuses, sum(1 for it in listed["records"] if it["value"]["subject"] == subject))
    compare(name, got)
    return got
twice("a like made twice", "app.bsky.feed.like", a_post)
twice("a repost made twice", "app.bsky.feed.repost", a_post)
twice("a follow made twice", "app.bsky.graph.follow", someone)
twice("a block made twice", "app.bsky.graph.block", someone)
other = {**a_post, "uri": a_post["uri"].replace("bbb2", "bbb3")}
twice("a like made twice, no check", "app.bsky.feed.like", other, {"validate": False}, {"validate": False})
twice("a like of what is liked twice", "app.bsky.feed.like", other)
other = {**a_post, "uri": a_post["uri"].replace("bbb2", "bbb4")}
place = {"rkey": "3kbbbbbbbbbb4"}
twice("a like at the place of the first", "app.bsky.feed.like", other, place, place)

# Pictures of profiles: named as they were in the network's first months, with a type or a
# size that is not theirs, and not here at all. An old profile cannot be brought to the
# reference, so one of today is there first.
right = upload(png(), "image/png")
def old(blob, **more):
    return {"cid": blob["ref"]["$link"], "mimeType": blob["mimeType"], **more}
gone = {"$link": "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"}
for name, avatar in [
    ("a picture under another type", lambda blob: {**blob, "mimeType": "image/jpeg"}),
    ("a picture of another size", lambda blob: {**blob, "size": 7}),
    ("a picture that is not here", lambda blob: {**blob, "ref": gone}),
    ("a picture", lambda blob: blob),
    ("a picture of the old form", old),
    ("a picture of the old form, with more to it", lambda blob: old(blob, alt="me")),
    ("a picture of the old form under another type", lambda blob: old({**blob, "mimeType": "image/jpeg"})),
    ("a picture of the old form that is not here", lambda blob: old({**blob, "ref": gone})),
]:
    got = {}
    for server, (base, did, token) in servers.items():
        blob = right[server][1]["blob"]
        # Another name each time, so that there is something to change.
        record = profile(displayName=name, avatar=avatar(blob))
        status, body = xrpc(base, "com.atproto.repo.putRecord",
                            {"repo": did, "collection": "app.bsky.actor.profile", "rkey": "self", "record": record}, token)
        kept = xrpc(base, f"com.atproto.repo.getRecord?repo={did}&collection=app.bsky.actor.profile&rkey=self",
                    None, method="GET")[1]["value"]
        kept = kept["avatar"] if kept.get("displayName") == name else {}
        got[server] = (status, body.get("error"), kept.get("mimeType"), kept.get("size"), sorted(kept) == sorted(blob))
    compare(name, got)

# A write as large as may be, and one a byte larger.
for size in (1_000_000, 1_000_001):
    got = {}
    for server, (base, did, token) in servers.items():
        body = lambda text: {"repo": did, "collection": "com.example.thing", "record": {"$type": "com.example.thing", "text": text}}
        text = "a" * (size - len(json.dumps(body(""))))
        status, said = xrpc(base, "com.atproto.repo.createRecord", body(text), token)
        got[server] = (status, said.get("error"))
    compare(f"a write of {size:,} bytes", got)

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
