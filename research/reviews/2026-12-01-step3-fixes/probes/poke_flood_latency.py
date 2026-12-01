#!/usr/bin/env python3
"""HTTP latency of a small request, alone and while a local process sends
datagrams to the store's poke socket as fast as it can, and the server's CPU
time meanwhile.

    poke_flood_latency.py <host:port> <did> <store path> <server pid>
"""
import os
import socket
import statistics
import sys
import threading
import time

addr, did, store, pid = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
host, port = addr.rsplit(":", 1)


def one_request():
    t = time.perf_counter()
    s = socket.create_connection((host, int(port)))
    s.sendall(
        f"GET /xrpc/com.atproto.sync.getLatestCommit?did={did} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".encode()
    )
    data = b""
    while True:
        d = s.recv(4096)
        if not d:
            break
        data += d
    s.close()
    assert data.startswith(b"HTTP/1.1 200"), data[:60]
    return time.perf_counter() - t


def measure(n=200):
    times = [one_request() for _ in range(n)]
    return statistics.median(times) * 1000, max(times) * 1000


def cpu():
    with open(f"/proc/{pid}/stat") as f:
        fields = f.read().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


print("alone: median %.2f ms, max %.2f ms" % measure())
stop = False
sent = 0


def flood():
    global sent
    s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
    s.setblocking(False)
    while not stop:
        try:
            s.sendto(b"\x01", store + ".poke")
            sent += 1
        except BlockingIOError:
            pass


t = threading.Thread(target=flood)
c0, w0 = cpu(), time.time()
t.start()
time.sleep(0.5)
median, worst = measure()
stop = True
t.join()
c1, w1 = cpu(), time.time()
print(
    "while datagrams flood the poke socket: median %.2f ms, max %.2f ms; %d datagrams sent "
    "in %.1f s; server CPU %.2f s" % (median, worst, sent, w1 - w0, c1 - c0)
)
