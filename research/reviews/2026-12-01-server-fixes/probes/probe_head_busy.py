"""The 503 the accepting thread sends when every place is busy, to HEAD.

usage: probe_head_busy.py PORT
"""
import socket, sys, time

PORT = int(sys.argv[1])
held = []
for _ in range(64):
    s = socket.create_connection(("127.0.0.1", PORT))
    s.sendall(b"G")
    held.append(s)
time.sleep(0.3)
s = socket.create_connection(("127.0.0.1", PORT))
s.settimeout(5)
time.sleep(0.2)  # let the refusal arrive before asking, so no reset spoils it
s.sendall(b"HEAD /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n")
out = b""
try:
    while True:
        b = s.recv(4096)
        if not b:
            break
        out += b
except Exception as e:
    pass
head, _, body = out.partition(b"\r\n\r\n")
print(head.decode())
print("body after the head: %d bytes: %r" % (len(body), body))
for c in held:
    c.close()
