"""Does a client that has already sent its request get the 503, or a reset?"""
import socket, time, sys
PORT = 25831   # the server whose 64 slots the other probe is holding
res = {}
for i in range(200):
    s = socket.create_connection(("127.0.0.1", PORT))
    try:
        s.sendall(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\nUser-Agent: " + b"x" * 2000 + b"\r\n\r\n")
    except Exception as e:
        res["send:" + type(e).__name__] = res.get("send:" + type(e).__name__, 0) + 1
        continue
    time.sleep(0.002 * (i % 5))
    s.settimeout(5)
    try:
        out = s.recv(4096)
        k = out.split(b"\r\n")[0].decode() if out else "empty(eof)"
    except Exception as e:
        k = "recv:" + type(e).__name__
    res[k] = res.get(k, 0) + 1
    s.close()
print(res)
