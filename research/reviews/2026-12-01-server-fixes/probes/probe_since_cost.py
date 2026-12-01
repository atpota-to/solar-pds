"""What a getRepo costs with and without `since`, and what a bystander sees
meanwhile (finding 1 and the new index path).

usage: probe_since_cost.py PORT
"""
import socket, sys, time, threading, statistics

PORT = int(sys.argv[1])
C = "did:plc:cccccccccccccccccccccccc"


def fetch(target, keep=None):
    s = socket.create_connection(("127.0.0.1", PORT), timeout=30)
    s.sendall(f"GET {target} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n".encode())
    n = 0
    began = time.time()
    while True:
        b = s.recv(1 << 20)
        if not b:
            break
        n += len(b)
    s.close()
    return n, time.time() - began


def bystander(stop, lat):
    while not stop.is_set():
        t = time.time()
        fetch(f"/xrpc/com.atproto.sync.getLatestCommit?did={C}")
        lat.append((time.time() - t) * 1000)
        time.sleep(0.01)


for label, target in [
    ("whole export", f"/xrpc/com.atproto.sync.getRepo?did={C}"),
    ("since before every block (2222222222222)", f"/xrpc/com.atproto.sync.getRepo?did={C}&since=2222222222222"),
    ("since at the repo's revision", f"/xrpc/com.atproto.sync.getRepo?did={C}&since=3n74wodl22222"),
    ("since far in the future (bzzzzzzzzzzzz)", f"/xrpc/com.atproto.sync.getRepo?did={C}&since=bzzzzzzzzzzzz"),
]:
    times = []
    for _ in range(3):
        n, t = fetch(target)
        times.append(t)
    stop = threading.Event()
    lat = []
    th = threading.Thread(target=bystander, args=(stop, lat))
    th.start()
    for _ in range(3):
        fetch(target)
    stop.set()
    th.join()
    print("%-42s %9d bytes, best of 3 %.3fs; bystander getLatestCommit meanwhile: median %.1f ms, max %.1f ms (%d asks)"
          % (label, n, min(times), statistics.median(lat), max(lat), len(lat)), flush=True)
