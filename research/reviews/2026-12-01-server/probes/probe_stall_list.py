"""Ask for a 1.1 MB listing, read none of it, and see how long the place is kept."""
import socket, time
B = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096); s.connect(("127.0.0.1", 25830))
s.sendall(f"GET /xrpc/com.atproto.repo.listRecords?repo={B}&collection=app.bsky.feed.post&limit=100 HTTP/1.1\r\nHost: a\r\n\r\n".encode())
t0 = time.time()
# Without reading, the only way to see the server let go is that sending fails.
while time.time() - t0 < 700:
    time.sleep(1)
    try:
        s.send(b"\r\n", socket.MSG_DONTWAIT)
    except BlockingIOError:
        continue
    except Exception as e:
        print("the server let go after %.0fs (%r): one 127-byte request, nothing read" % (time.time() - t0, e), flush=True); break
else:
    print("still held after 700s", flush=True)
