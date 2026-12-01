"""Pipelining without reading, and what it costs the server."""
import socket, time, sys, threading
PORT = int(sys.argv[1])
A = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"; B = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
def pipeline(req, n, label, read=False, hold=40):
    s = socket.create_connection(("127.0.0.1", PORT))
    s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
    data = req * n
    s.settimeout(2)
    sent = 0; t0 = time.time(); err = None
    try:
        while sent < len(data):
            sent += s.send(data[sent:sent + 65536])
    except Exception as e:
        err = repr(e)
    t_sent = time.time() - t0
    # now just sit there without reading and see when the server gives up
    s.settimeout(hold)
    got = 0; end = None
    time.sleep(hold if not read else 0)
    try:
        while True:
            b = s.recv(1 << 20)
            if not b: end = "eof"; break
            got += len(b)
    except socket.timeout: end = "still open"
    except ConnectionResetError: end = "reset"
    print(f"{label}: sent {sent} of {len(data)} bytes ({n} requests) in {t_sent:.1f}s (send error: {err}); after {hold}s of not reading, read {got} bytes back, then {end}; total {time.time()-t0:.1f}s", flush=True)
ths = [
 threading.Thread(target=pipeline, args=(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n", 200000, "health x200k")),
 threading.Thread(target=pipeline, args=(f"GET /xrpc/com.atproto.repo.listRecords?repo={B}&collection=app.bsky.feed.post&limit=100 HTTP/1.1\r\nHost: a\r\n\r\n".encode(), 5000, "listRecords(1MiB) x5000")),
 threading.Thread(target=pipeline, args=(f"GET /xrpc/com.atproto.sync.getRepo?did={B} HTTP/1.1\r\nHost: a\r\n\r\n".encode(), 5000, "getRepo(32MB) x5000", False, 70)),
]
for t in ths: t.start()
for t in ths: t.join()
