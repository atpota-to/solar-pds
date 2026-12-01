#!/usr/bin/env python3
"""Random query strings for the new endpoints, looking for 5xx answers or a
connection that dies without one.

Usage: fuzz_params.py <host:port> <did> <cid> [count]
"""
import random
import socket
import sys

host, port = sys.argv[1].rsplit(":", 1)
did, cid = sys.argv[2], sys.argv[3]
count = int(sys.argv[4]) if len(sys.argv) > 4 else 3000
rng = random.Random(5)

values = [did, cid, "alice.pds.test", "ALICE.PDS.TEST", "", "%", "%zz", "%00", "%ff", "%c3%a9",
          "did:plc:" + "a" * 3000, "a" * 9000, "2222222222222", "zzzzzzzzzzzzz", "3ke6kgajywp22",
          "-1", "0", "1", "1000", "1001", "99999999999999999999", "1e3", " 1", "1 ", "+1",
          "bafkreiccldh766hwcnuxnf2wh6jgzepf2nlu2lvcllt63eww5p6chi4ity", cid.upper(), cid[:-1],
          "did:web:localhost%3A8080", "handle.invalid", "x.y", "did:plc:nobody", "true", "&", "=", "#"]
names = ["did", "cid", "repo", "since", "limit", "cursor", "x", "did", "cid"]
methods = ["com.atproto.sync.getBlob", "com.atproto.sync.listBlobs", "com.atproto.repo.describeRepo",
           "com.atproto.repo.getRecord", "com.atproto.repo.listRecords"]


def ask(raw):
    s = socket.create_connection((host, int(port)), timeout=10)
    s.sendall(raw)
    data = b""
    try:
        while True:
            c = s.recv(65536)
            if not c:
                break
            data += c
    except socket.timeout:
        pass
    s.close()
    return data


bad = 0
statuses = {}
for i in range(count):
    m = rng.choice(methods)
    params = "&".join(f"{rng.choice(names)}={rng.choice(values)}" for _ in range(rng.randrange(0, 5)))
    target = f"/xrpc/{m}?{params}"
    if rng.random() < 0.05:
        target = "/.well-known/atproto-did"
    host_header = rng.choice(["pds.test", "alice.pds.test", "ALICE.pds.test:1", "x" * 300 + ".test", "a..b", "[::1]", ""])
    raw = f"{rng.choice(['GET', 'HEAD'])} {target} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n\r\n".encode()
    reply = ask(raw)
    status = reply.split(b"\r\n", 1)[0]
    code = status.split(b" ")[1].decode() if status.startswith(b"HTTP/1.1 ") else "none"
    statuses[code] = statuses.get(code, 0) + 1
    if code == "none" or code.startswith("5"):
        bad += 1
        if bad < 20:
            print("BAD", code, raw[:300], reply[:300])
print(sorted(statuses.items()), "bad:", bad)
