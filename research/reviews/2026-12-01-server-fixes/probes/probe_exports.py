"""Four slow readers of getRepo hold every export place (max_exports = 4).

Each reads at RATE bytes/s, a little over the 64 KiB per 30 s the server
insists on, so none is ever let go. A fifth client asks for an export of a
different, tiny repo every few seconds.

usage: probe_exports.py PORT SECONDS [RATE]
"""
import socket, sys, time, threading

PORT = int(sys.argv[1])
HOLD = float(sys.argv[2])
RATE = float(sys.argv[3]) if len(sys.argv) > 3 else 3000
A = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"
B = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
T0 = time.time()


def log(*a):
    print("[%6.1fs]" % (time.time() - T0), *a, flush=True)


taken = [0, 0, 0, 0]
ended = [None, None, None, None]


def slow(i):
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
    s.connect(("127.0.0.1", PORT))
    s.sendall(f"GET /xrpc/com.atproto.sync.getRepo?did={B} HTTP/1.1\r\nHost: a\r\n\r\n".encode())
    s.settimeout(60)
    began = time.time()
    while time.time() - T0 < HOLD + 10:
        try:
            b = s.recv(1024)
        except Exception as e:
            ended[i] = "error %r" % e
            return
        if not b:
            ended[i] = "closed by the server"
            return
        taken[i] += len(b)
        # keep to RATE bytes/s on average
        due = began + taken[i] / RATE
        if due > time.time():
            time.sleep(due - time.time())
    s.close()


threads = [threading.Thread(target=slow, args=(i,), daemon=True) for i in range(4)]
for t in threads:
    t.start()
    time.sleep(0.2)
time.sleep(1)


def export_small():
    try:
        s = socket.create_connection(("127.0.0.1", PORT), timeout=10)
        s.sendall(f"GET /xrpc/com.atproto.sync.getRepo?did={A} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n".encode())
        out = b""
        while True:
            b = s.recv(65536)
            if not b:
                break
            out += b
        s.close()
        head = out.split(b"\r\n\r\n")[0]
        body = out[len(head) + 4:]
        status = head.split(b"\r\n")[0].decode()
        if b"503" in head.split(b"\r\n")[0]:
            return status + " " + body.decode(errors="replace")
        return status
    except Exception as e:
        return "ERR %r" % e


results = {}
while time.time() - T0 < HOLD:
    r = export_small()
    results[r] = results.get(r, 0) + 1
    time.sleep(5)
elapsed = time.time() - T0
log("a fifth client asking for the 34 kB export of another repo every 5 s got:")
for k, v in results.items():
    log("   %3d x %s" % (v, k))
log("the four slow readers: %s bytes taken, %s" % (taken, ["still being served" if e is None else e for e in ended]))
log("they took %.0f B/s between them" % (sum(taken) / elapsed))
