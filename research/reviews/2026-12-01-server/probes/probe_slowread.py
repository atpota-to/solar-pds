"""A reader that takes an export at about 1.3 kB/s: is it ever given up on?"""
import socket, time
B = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096); s.connect(("127.0.0.1", 25830))
s.sendall(f"GET /xrpc/com.atproto.sync.getRepo?did={B} HTTP/1.1\r\nHost: a\r\n\r\n".encode())
t0 = time.time(); got = 0
s.settimeout(5)
while time.time() - t0 < 240:
    try:
        b = s.recv(1300)
    except Exception as e:
        print("ended with %r after %.0fs and %d bytes" % (e, time.time() - t0, got)); break
    if not b:
        print("server closed after %.0fs and %d bytes" % (time.time() - t0, got)); break
    got += len(b)
    time.sleep(1.0)
else:
    rate = got / (time.time() - t0)
    print("still being served after %.0fs: %d bytes taken, %.0f B/s; at this rate the 32 MB export holds its place for %.1f hours" % (time.time() - t0, got, rate, 32067199 / rate / 3600))
