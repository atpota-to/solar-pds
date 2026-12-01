"""Finding 9: through a Go reverse proxy, is the answer to a POST with a
large body ever lost (502 from the proxy instead of the server's 501)?

usage: probe_post_bodies.py PROXY_PORT TIMES
"""
import socket, sys, collections

PORT = int(sys.argv[1])
TIMES = int(sys.argv[2])


def post(size):
    data = (b"POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: a\r\nContent-Type: image/png\r\n"
            b"Content-Length: %d\r\nConnection: close\r\n\r\n" % size) + b"z" * size
    s = socket.create_connection(("127.0.0.1", PORT))
    s.settimeout(15)
    try:
        s.sendall(data)
    except Exception:
        pass
    out = b""
    try:
        while True:
            b = s.recv(65536)
            if not b:
                break
            out += b
    except Exception:
        pass
    s.close()
    return out.split(b"\r\n")[0].decode() if out else "no reply"


for size in (300_000, 1_000_000, 5_000_000):
    c = collections.Counter(post(size) for _ in range(TIMES))
    print("POST with a %d-byte body, %d times: %s" % (size, TIMES, dict(c)), flush=True)
