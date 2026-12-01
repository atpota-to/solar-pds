"""Random hostile parameter values against the debug build (overflow checks on, panics unwind and print)."""
import socket, random, sys, urllib.parse, time
PORT = int(sys.argv[1]); N = int(sys.argv[2])
random.seed(int(sys.argv[3]) if len(sys.argv) > 3 else 1)
A = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"
valid = {
 "did": [A, "did:web:example.com", "did:plc:cccccccccccccccccccccccc"],
 "repo": [A, "alice.test", "did:web:a.b"],
 "collection": ["app.bsky.feed.post", "app.bsky.actor.profile", "a.b.c"],
 "rkey": ["self", "3ke6kg5mwac22", "a:b", "~._-"],
 "cid": ["bafyreige325jxddvjayybfbutxk6owiuuu65wx4mr6qk63he2ynf3bjpny", "bafkreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku"],
 "since": ["3ke6kix7fki22", "2222222222222", "bzzzzzzzzzzzz", "jzzzzzzzzzzzz", "3n74wodl22222"],
 "limit": ["1", "50", "100", "1000"],
 "cursor": ["3ke6kg5mwac22", A, ""],
 "reverse": ["true", "false"],
}
endpoints = {
 "com.atproto.sync.getRepo": ["did", "since"],
 "com.atproto.sync.getRecord": ["did", "collection", "rkey"],
 "com.atproto.sync.getLatestCommit": ["did"],
 "com.atproto.sync.getRepoStatus": ["did"],
 "com.atproto.sync.listRepos": ["limit", "cursor"],
 "com.atproto.repo.getRecord": ["repo", "collection", "rkey", "cid"],
 "com.atproto.repo.listRecords": ["repo", "collection", "limit", "cursor", "reverse"],
}
alpha = "abcdefghijklmnopqrstuvwxyz234567ABCDEFZ0189.:-_~%/+ =&\x00\x7fé‮\U0001f600"
def mutate(v):
    r = random.random()
    b = list(v)
    if r < 0.25:
        for _ in range(random.randint(1, 3)):
            i = random.randint(0, len(b)); b.insert(i, random.choice(alpha))
    elif r < 0.45 and b:
        for _ in range(random.randint(1, 3)):
            if b: del b[random.randrange(len(b))]
    elif r < 0.6 and b:
        i = random.randrange(len(b)); b[i] = random.choice(alpha)
    elif r < 0.7:
        b = b * random.randint(2, 40)
    elif r < 0.8:
        b = [random.choice(alpha) for _ in range(random.randint(0, 80))]
    elif r < 0.9:
        b = list(random.choice(["b" + "a" * random.randint(0, 200), "b" + "7" * random.randint(1, 120), "z" * random.randint(1, 100), "did:" + ":" * random.randint(0, 50), "." * random.randint(1, 300), "a." * random.randint(1, 200) + "a", "9" * random.randint(1, 40), "bafy" + "".join(random.choice("abcdefghijklmnopqrstuvwxyz234567") for _ in range(random.randint(0, 120)))]))
    else:
        b = list(v.upper())
    return "".join(b)
def enc(v):
    if random.random() < 0.2:
        return "".join("%%%02x" % c for c in v.encode("utf-8", "surrogatepass"))
    return urllib.parse.quote(v, safe=":.~-_" if random.random() < 0.5 else "")
s = None
def send(target):
    global s
    for attempt in range(2):
        try:
            if s is None:
                s = socket.create_connection(("127.0.0.1", PORT)); s.settimeout(20)
            s.sendall(b"GET " + target.encode("latin1", "replace") + b" HTTP/1.1\r\nHost: a\r\n\r\n")
            buf = b""
            while b"\r\n\r\n" not in buf:
                d = s.recv(65536)
                if not d: raise ConnectionError("closed")
                buf += d
            head, _, rest = buf.partition(b"\r\n\r\n")
            hl = head.lower()
            if b"content-length:" in hl:
                n = int(hl.split(b"content-length:")[1].split(b"\r\n")[0])
                while len(rest) < n:
                    d = s.recv(65536)
                    if not d: raise ConnectionError("closed in body")
                    rest += d
            elif b"transfer-encoding: chunked" in hl:
                while not rest.endswith(b"\r\n0\r\n\r\n"):
                    d = s.recv(1 << 20)
                    if not d: raise ConnectionError("closed in chunks")
                    rest += d
            if b"connection: close" in hl:
                s.close(); s = None
            return int(head.split(b" ")[1]), rest
        except (ConnectionError, socket.timeout, OSError) as e:
            try: s.close()
            except Exception: pass
            s = None
            if attempt == 1: return -1, repr(e).encode()
import collections
stats = collections.Counter(); bad = []
t0 = time.time()
for i in range(N):
    nsid = random.choice(list(endpoints))
    names = endpoints[nsid]
    parts = []
    target_param = random.choice(names)
    for nme in names:
        if nme in ("since", "cid", "cursor", "reverse", "limit") and random.random() < 0.3 and nme != target_param: continue
        v = random.choice(valid[nme])
        if nme == target_param or random.random() < 0.1: v = mutate(v)
        if nme == "did" and nsid.endswith("getRepo") and random.random() < 0.7: v = A   # keep exports small
        parts.append(nme + "=" + enc(v))
    random.shuffle(parts)
    st, body = send("/xrpc/" + nsid + "?" + "&".join(parts))
    stats[(nsid.split(".")[-1], st)] += 1
    if st not in (200, 400):
        bad.append((nsid, parts, st, body[:200]))
print("%d requests in %.1fs" % (N, time.time() - t0))
for k in sorted(stats): print(k, stats[k])
print("unexpected:", len(bad))
for b in bad[:20]: print(b)
