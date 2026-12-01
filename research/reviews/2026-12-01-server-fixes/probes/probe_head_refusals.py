"""Finding 8: refusals made before routing, asked with HEAD.

usage: probe_head_refusals.py PORT
"""
import socket, sys, time

PORT = int(sys.argv[1])


def raw(data, wait=None):
    s = socket.create_connection(("127.0.0.1", PORT))
    s.settimeout(40)
    s.sendall(data)
    out = b""
    try:
        while True:
            b = s.recv(65536)
            if not b:
                break
            out += b
    except Exception as e:
        out += b" <" + type(e).__name__.encode() + b">"
    s.close()
    return out


for label, data in [
    ("HEAD /x#y (400)", b"HEAD /x#y HTTP/1.1\r\nHost: a\r\n\r\n"),
    ("HEAD with 70 headers (431)", b"HEAD / HTTP/1.1\r\nHost: a\r\n" + b"X: y\r\n" * 70 + b"\r\n"),
    ("HEAD after empty lines, bad target", b"\r\n\r\nHEAD /x#y HTTP/1.1\r\nHost: a\r\n\r\n"),
    ("GET /x#y, for comparison", b"GET /x#y HTTP/1.1\r\nHost: a\r\n\r\n"),
]:
    out = raw(data)
    head, _, body = out.partition(b"\r\n\r\n")
    print("%-36s -> %s | body %d bytes" % (label, head.split(b"\r\n")[0].decode(), len(body)), flush=True)

t = time.time()
out = raw(b"HEAD / HTTP/1.1\r\nHost: a\r\n")
head, _, body = out.partition(b"\r\n\r\n")
print("%-36s -> %s | body %d bytes, after %.1fs" % ("HEAD head never finished (408)", head.split(b"\r\n")[0].decode(), len(body), time.time() - t), flush=True)
