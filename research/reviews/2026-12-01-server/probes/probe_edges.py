import sys
sys.path.insert(0, ".")
from raw import raw
A = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"
def show(target, method="GET", ver="1.1", extra="", n=300):
    data = f"{method} {target} HTTP/{ver}\r\n" + ("Host: a\r\n" if ver == "1.1" else "") + "Connection: close\r\n" + extra + "\r\n"
    out, end, dt = raw(data.encode(), timeout=10)
    head, _, body = out.partition(b"\r\n\r\n")
    print(f"{method} {target[:150]}\n   -> {head.split(chr(13).encode())[0].decode()} | body[{len(body)}]: {body[:n]!r} | {end}")
LR = f"/xrpc/com.atproto.repo.listRecords?repo={A}&collection=app.bsky.feed.post"
for q in ["", "&limit=1", "&limit=0", "&limit=100", "&limit=101", "&limit=", "&limit=01", "&limit=%31", "&limit=1.0", "&limit=1e1", "&limit=-1", "&limit=+1", "&limit=999999999", "&limit=9999999999", "&limit=1&limit=2",
          "&limit=2&cursor=", "&limit=2&reverse=true&cursor=", "&limit=2&reverse=", "&limit=2&reverse=1", "&limit=2&reverse=TRUE", "&limit=2&reverse=false",
          "&limit=2&cursor=3ke6kg5mwac22", "&limit=2&cursor=zzzz", "&limit=2&cursor=%00", "&limit=2&cursor=3ke6kg5mwac22&reverse=true"]:
    show(LR + q, n=130)
print()
for q in ["", "?limit=1", "?limit=0", "?limit=1000", "?limit=1001", "?limit=1&cursor=", "?limit=1&cursor=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", "?limit=3", "?limit=2&cursor=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb", "?cursor=zzz"]:
    show("/xrpc/com.atproto.sync.listRepos" + q, n=400)
