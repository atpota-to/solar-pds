import sys, socket, time, itertools
sys.path.insert(0, sys.argv[0].rsplit("/", 1)[0])
from raw import raw
A = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"
def get(target, method="GET", ver="1.1", extra=b""):
    data = method.encode() + b" " + (target if isinstance(target, bytes) else target.encode()) + b" HTTP/" + ver.encode() + b"\r\nHost: a\r\nConnection: close\r\n" + extra + b"\r\n"
    out, end, dt = raw(data, timeout=10)
    head, _, body = out.partition(b"\r\n\r\n")
    status = head.split(b" ")[1].decode() if head.startswith(b"HTTP/") else "???"
    return status, head, body, end
def alive():
    try:
        s, h, b, e = get("/xrpc/_health")
        return s == "200"
    except Exception as ex:
        return False
bad = [b"%00", b"a%00b", b"%ff", b"%c3%28", b"%ed%a0%80", b"%", b"%4", b"%zz", b"%e2%80%ae", b"+", b"%0d%0a", b"%0a", b"%7f", b"\xc3\xa9", b"%f0%9f%98%80", b"", b"%20", b"a"*5000, b"%00"*3000, b"..%2f..%2f", b"'", b"%22", b"%5c", b"x' OR '1'='1", b"%25", b"-1", b"0", b"9"*30]
endpoints = {
 "com.atproto.sync.getRepo": {"did": A, "since": "3ke6kix7fki22"},
 "com.atproto.sync.getRecord": {"did": A, "collection": "app.bsky.actor.profile", "rkey": "self"},
 "com.atproto.sync.getLatestCommit": {"did": A},
 "com.atproto.sync.getRepoStatus": {"did": A},
 "com.atproto.sync.listRepos": {"limit": "5", "cursor": A},
 "com.atproto.repo.getRecord": {"repo": A, "collection": "app.bsky.actor.profile", "rkey": "self", "cid": "bafyreige325jxddvjayybfbutxk6owiuuu65wx4mr6qk63he2ynf3bjpny"},
 "com.atproto.repo.listRecords": {"repo": A, "collection": "app.bsky.feed.post", "limit": "5", "cursor": "3zzzzzzzzzzzz", "reverse": "true"},
 "com.atproto.server.describeServer": {},
}
import collections
summary = collections.Counter()
odd = []
for nsid, params in endpoints.items():
    for name in list(params) + ["unknown"]:
        for v in bad:
            q = b"&".join((k.encode() + b"=" + (v if k == name else params[k].encode())) for k in params)
            if name == "unknown":
                q += (b"&" if q else b"") + b"unknown=" + v
            st, head, body, end = get(b"/xrpc/" + nsid.encode() + b"?" + q)
            summary[(nsid.split(".")[-1], name, st)] += 1
            if st not in ("200", "400") or (st == "200" and name != "unknown" and v not in (b"",)):
                odd.append((nsid.split(".")[-1], name, v[:30], st, body[:160]))
    if not alive():
        print("SERVER DEAD after", nsid); sys.exit(1)
for k in sorted(summary): print(k, summary[k])
print("--- odd (non-400 on a bad value):")
for o in odd: print(o)
