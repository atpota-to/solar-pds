import socket, time, sys
PORT = 25830
B = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
req = f"GET /xrpc/com.atproto.repo.listRecords?repo={B}&collection=app.bsky.feed.post&limit=100 HTTP/1.1\r\nHost: a\r\n\r\n".encode()
conns = []
for i in range(60):
    s = socket.create_connection(("127.0.0.1", PORT)); s.settimeout(10)
    s.sendall(req)
    buf = b""
    while b"\r\n\r\n" not in buf: buf += s.recv(65536)
    head, _, rest = buf.partition(b"\r\n\r\n")
    n = int(head.lower().split(b"content-length:")[1].split(b"\r\n")[0])
    while len(rest) < n: rest += s.recv(1 << 20)
    conns.append(s)
print("60 connections have each read one %d-byte listRecords answer and now sit idle" % n, flush=True)
time.sleep(float(sys.argv[1]))
