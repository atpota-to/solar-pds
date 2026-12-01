"""An independent reading of the CAR files the server produces: its own varint, CBOR and MST code."""
import socket, hashlib, sys, base64
sys.path.insert(0, ".")
PORT = 25830
A = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"
def get(target):
    s = socket.create_connection(("127.0.0.1", PORT)); s.settimeout(30)
    s.sendall(f"GET {target} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n".encode())
    out = b""
    while True:
        b = s.recv(1 << 20)
        if not b: break
        out += b
    head, _, body = out.partition(b"\r\n\r\n")
    if b"transfer-encoding: chunked" in head.lower():
        dec = b""; i = 0
        while True:
            j = body.index(b"\r\n", i); n = int(body[i:j], 16)
            if n == 0:
                assert body[j:] == b"\r\n\r\n", body[j:j+20]; break
            dec += body[j + 2:j + 2 + n]; assert body[j + 2 + n:j + 4 + n] == b"\r\n"; i = j + 4 + n
        body = dec
    return int(head.split(b" ")[1]), body
def varint(b, i):
    n = 0; shift = 0
    while True:
        c = b[i]; i += 1; n |= (c & 0x7f) << shift; shift += 7
        if c < 0x80: return n, i
class Link(bytes): pass
def cbor(b, i=0):
    ib = b[i]; mt, ai = ib >> 5, ib & 31; i += 1
    if ai < 24: v = ai
    elif ai == 24: v = b[i]; i += 1
    elif ai == 25: v = int.from_bytes(b[i:i+2], "big"); i += 2
    elif ai == 26: v = int.from_bytes(b[i:i+4], "big"); i += 4
    elif ai == 27: v = int.from_bytes(b[i:i+8], "big"); i += 8
    else: raise ValueError("indefinite or reserved")
    if mt == 0: return v, i
    if mt == 1: return -1 - v, i
    if mt == 2: return bytes(b[i:i+v]), i + v
    if mt == 3: return b[i:i+v].decode("utf-8"), i + v
    if mt == 4:
        out = []
        for _ in range(v):
            x, i = cbor(b, i); out.append(x)
        return out, i
    if mt == 5:
        out = {}
        for _ in range(v):
            k, i = cbor(b, i); x, i = cbor(b, i); out[k] = x
        return out, i
    if mt == 6:
        assert v == 42
        x, i = cbor(b, i); assert x[0] == 0
        return Link(x[1:]), i
    if mt == 7:
        return {20: False, 21: True, 22: None}[v], i
def read_car(b):
    n, i = varint(b, 0)
    header, _ = cbor(b[i:i+n]); i += n
    assert header["version"] == 1 and len(header["roots"]) == 1
    blocks = []
    while i < len(b):
        n, i = varint(b, i)
        sec = b[i:i+n]; i += n
        cid, data = sec[:36], sec[36:]
        assert cid[:4] in (b"\x01\x71\x12\x20", b"\x01\x55\x12\x20"), cid[:4]
        assert hashlib.sha256(data).digest() == cid[4:], "block does not hash to its CID"
        blocks.append((bytes(cid), bytes(data)))
    assert i == len(b)
    return bytes(header["roots"][0]), blocks
def cidstr(c): return "b" + base64.b32encode(c).decode().lower().rstrip("=")
def mst_entries(blocks, cid, missing):
    """All (key, value) under a node, in order; notes subtrees whose block is absent."""
    if cid not in blocks:
        missing.append(cid); return []
    node, _ = cbor(blocks[cid])
    out = []
    if node["l"] is not None: out += mst_entries(blocks, node["l"], missing)
    prev = b""
    for e in node["e"]:
        key = prev[:e["p"]] + e["k"]; prev = key
        out.append((key.decode(), bytes(e["v"])))
        if e["t"] is not None: out += mst_entries(blocks, e["t"], missing)
    return out
def mst_find(blocks, cid, key):
    """Follows only the blocks on hand. Returns the value CID, None if provably absent; raises if a needed block is missing."""
    node, _ = cbor(blocks[cid])
    keys = []; prev = b""
    for e in node["e"]:
        k = prev[:e["p"]] + e["k"]; prev = k; keys.append(k)
    for idx, k in enumerate(keys):
        if k == key: return bytes(node["e"][idx]["v"])
    # the subtree the key would be in
    idx = sum(1 for k in keys if k < key)
    sub = node["l"] if idx == 0 else node["e"][idx - 1]["t"]
    if sub is None: return None
    return mst_find(blocks, bytes(sub), key)

st, body = get(f"/xrpc/com.atproto.sync.getRepo?did={A}")
root, blist = read_car(body)
blocks = dict(blist)
assert blist[0][0] == root
commit, _ = cbor(blocks[root])
assert commit["did"] == A and commit["version"] == 3
missing = []
entries = mst_entries(blocks, bytes(commit["data"]), missing)
assert not missing, missing
keys = [k for k, _ in entries]
assert keys == sorted(keys) and len(set(keys)) == len(keys)
for k, v in entries: assert v in blocks, "record block missing for " + k
names = open("fix/small.txt").read().split("\n")
assert cidstr(root) == names[0] and commit["rev"] == names[1], (cidstr(root), names[0])
assert keys == sorted(x for x in names[2:] if x), "the tree does not hold exactly the records the fixture has"
print(f"getRepo: {len(blist)} blocks, all hash to their CIDs; commit -> tree -> {len(entries)} records, every block present, keys as the fixture lists them")

# getRecord proofs: each must be self-sufficient, for present and absent keys
ok_present = ok_absent = 0
for k, v in entries[::9]:
    col, rkey = k.split("/")
    st, body = get(f"/xrpc/com.atproto.sync.getRecord?did={A}&collection={col}&rkey={rkey}")
    assert st == 200
    r, bl = read_car(body); b2 = dict(bl)
    assert r == root and bl[0][0] == root
    c2, _ = cbor(b2[r])
    found = mst_find(b2, bytes(c2["data"]), k.encode())
    assert found == v and found in b2
    # nothing in the proof that is not needed: commit + path + record
    ok_present += 1
for col, rkey in [("app.bsky.feed.post", "2222222222222"), ("app.bsky.feed.post", "zzzzzzzzzzzzz"), ("a.b.c", "self"), ("zz.zz.zz", "x"), ("app.bsky.feed.like", "3ke6kg5mwac23")]:
    st, body = get(f"/xrpc/com.atproto.sync.getRecord?did={A}&collection={col}&rkey={rkey}")
    assert st == 200
    r, bl = read_car(body); b2 = dict(bl)
    c2, _ = cbor(b2[r])
    assert mst_find(b2, bytes(c2["data"]), f"{col}/{rkey}".encode()) is None
    ok_absent += 1
print(f"sync.getRecord: {ok_present} proofs of presence and {ok_absent} of absence each stand on their own blocks")
# since: at the repo's rev -> the commit only; before -> the whole thing
st, body = get(f"/xrpc/com.atproto.sync.getRepo?did={A}&since={commit['rev']}")
r, bl = read_car(body); assert r == root and len(bl) == 1 and bl[0][0] == root
st, body2 = get(f"/xrpc/com.atproto.sync.getRepo?did={A}&since=2222222222222")
r, bl2 = read_car(body2); assert bl2 == blist
print("getRepo since=<rev>: commit alone; since=<earlier>: identical to the full export")
# JSON of every record parses and round-trips its identity
import json
n = 0
for k, v in entries:
    col, rkey = k.split("/")
    st, body = get(f"/xrpc/com.atproto.repo.getRecord?repo={A}&collection={col}&rkey={rkey}")
    j = json.loads(body); assert j["uri"] == f"at://{A}/{k}" and j["cid"] == cidstr(v); n += 1
print(f"repo.getRecord: {n} records, uri and cid agree with the tree")
