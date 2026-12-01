import socket, time, collections, sys
A = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"
def req(data, port=int(sys.argv[1]), timeout=15):
    s = socket.create_connection(("127.0.0.1", port)); s.settimeout(timeout)
    try: s.sendall(data)
    except Exception as e: pass
    out = b""
    try:
        while True:
            b = s.recv(65536)
            if not b: break
            out += b
            if b"\r\n\r\n" in out and (b"content-length" in out.lower() or b"0\r\n\r\n" in out): 
                head, _, body = out.partition(b"\r\n\r\n")
                hl = head.lower()
                if b"content-length:" in hl and len(body) >= int(hl.split(b"content-length:")[1].split(b"\r\n")[0]): break
    except Exception as e:
        pass
    s.close()
    return out
print("through a Go reverse proxy:")
for size in (5, 100_000, 300_000, 1_000_000, 5_000_000):
    c = collections.Counter()
    for i in range(20):
        out = req(b"POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: a\r\nContent-Type: image/png\r\nContent-Length: %d\r\nConnection: close\r\n\r\n" % size + b"z" * size)
        c[out.split(b"\r\n")[0].decode() if out else "no reply"] += 1
    print("  POST with a %d-byte body, 20 times:" % size, dict(c))
c = collections.Counter()
for i in range(20):
    out = req(b"POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n" + b"10000\r\n" + b"z" * 65536 + b"\r\n" + b"0\r\n\r\n")
    c[out.split(b"\r\n")[0].decode() if out else "no reply"] += 1
print("  POST chunked 64k, 20 times:", dict(c))
for t in ["/xrpc/com.atproto.sync.getLatestCommit?did=" + A, "/xrpc/com.atproto.sync.getRepo?did=" + A]:
    out = req(("GET %s HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n" % t).encode())
    head = out.partition(b"\r\n\r\n")[0]
    print("  GET", t.split("?")[0], "->", head.split(b"\r\n")[0].decode(), "|", len(out), "bytes |", [h.decode() for h in head.split(b"\r\n")[1:] if h.lower().startswith((b"content-length", b"transfer-encoding"))])
out = req(("HEAD /xrpc/com.atproto.sync.getRepo?did=%s HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n" % A).encode())
print("  HEAD getRepo ->", out[:300])
out = req(b"HEAD /" + b"a" * 20 + b" HTTP/1.1\r\nHost: a\r\nConnection: close\r\n" + b"".join(b"X-%d: y\r\n" % i for i in range(70)) + b"\r\n")
print("  HEAD with 70 headers ->", out[:400])
