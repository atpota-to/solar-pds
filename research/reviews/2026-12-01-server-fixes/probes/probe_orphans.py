"""What the kernel keeps after the server gives up on a reader: the
socket's send queue, now owned by nobody (an orphan in FIN_WAIT1).

Opens N connections that ask for the large export and read a trickle
(RATE bytes/s each, so their windows never close), and prints
/proc/net/sockstat before and after the server's write limit.

usage: probe_orphans.py PORT N RATE SECONDS
"""
import socket, sys, time, threading

PORT, N, RATE, SECONDS = int(sys.argv[1]), int(sys.argv[2]), float(sys.argv[3]), float(sys.argv[4])
B = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"


def sockstat():
    for line in open("/proc/net/sockstat"):
        if line.startswith("TCP:"):
            f = line.split()
            d = dict(zip(f[1::2], f[2::2]))
            return "orphans %s, TCP memory %s pages (%.1f MB)" % (d["orphan"], d["mem"], int(d["mem"]) * 4096 / 1e6)


stop = threading.Event()


def trickle():
    s = socket.socket()
    s.connect(("127.0.0.1", PORT))
    s.sendall(f"GET /xrpc/com.atproto.sync.getRepo?did={B} HTTP/1.1\r\nHost: a\r\n\r\n".encode())
    s.settimeout(5)
    while not stop.is_set():
        try:
            s.recv(int(RATE))
        except Exception:
            pass
        time.sleep(1)
    s.close()


print("before:", sockstat(), flush=True)
ts = [threading.Thread(target=trickle) for _ in range(N)]
for t in ts:
    t.start()
t0 = time.time()
while time.time() - t0 < SECONDS:
    time.sleep(10)
    print("[%4.0fs]" % (time.time() - t0), sockstat(), flush=True)
stop.set()
for t in ts:
    t.join()
time.sleep(1)
print("after the clients close:", sockstat(), flush=True)
