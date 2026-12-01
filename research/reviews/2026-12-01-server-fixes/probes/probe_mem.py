"""Resident memory of the server while 60 connections sit idle after each
read one large listRecords answer (finding 3).

usage: probe_mem.py PORT PID [N]
"""
import socket, sys, time

PORT = int(sys.argv[1])
PID = int(sys.argv[2])
N = int(sys.argv[3]) if len(sys.argv) > 3 else 60
B = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"


def status():
    fields = {}
    for line in open("/proc/%d/status" % PID):
        k, _, v = line.partition(":")
        fields[k] = v.strip()
    return "VmRSS %s  Threads %s" % (fields["VmRSS"], fields["Threads"])


req = f"GET /xrpc/com.atproto.repo.listRecords?repo={B}&collection=app.bsky.feed.post&limit=100 HTTP/1.1\r\nHost: a\r\n\r\n".encode()
print("start:", status(), flush=True)
conns = []
n = 0
for i in range(N):
    s = socket.create_connection(("127.0.0.1", PORT))
    s.settimeout(10)
    s.sendall(req)
    buf = b""
    while b"\r\n\r\n" not in buf:
        buf += s.recv(65536)
    head, _, rest = buf.partition(b"\r\n\r\n")
    n = int(head.lower().split(b"content-length:")[1].split(b"\r\n")[0])
    while len(rest) < n:
        rest += s.recv(1 << 20)
    conns.append(s)
time.sleep(1)
print("%d connections have each read one %d-byte listRecords answer and now sit idle:" % (N, n), status(), flush=True)
time.sleep(3)
print("3 s later:", status(), flush=True)
for s in conns:
    s.close()
time.sleep(1)
print("after they close:", status(), flush=True)
