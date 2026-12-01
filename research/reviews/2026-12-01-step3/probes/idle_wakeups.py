#!/usr/bin/env python3
"""Counts the server's context switches, thread by thread, while subscribers
sit idle, and then while one of them pings.

    idle_wakeups.py <host:port> <server pid> [seconds] [subscribers]
"""
import os
import sys
import time

sys.path.insert(0, os.path.dirname(__file__))
import wsprobe

addr, pid = sys.argv[1], int(sys.argv[2])
seconds = float(sys.argv[3]) if len(sys.argv) > 3 else 20
count = int(sys.argv[4]) if len(sys.argv) > 4 else 8


def switches():
    total = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{tid}/status") as f:
                text = f.read()
        except FileNotFoundError:
            continue
        v = int(text.split("voluntary_ctxt_switches:")[1].split()[0])
        n = int(text.split("nonvoluntary_ctxt_switches:")[1].split()[0])
        total[tid] = v + n
    return total


def cpu():
    with open(f"/proc/{pid}/stat") as f:
        fields = f.read().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])  # utime + stime, in ticks


subs = []
for _ in range(count):
    s = wsprobe.connect(addr)
    assert wsprobe.status(wsprobe.read_head(s)) == 101
    subs.append(s)
time.sleep(1)
a = switches()
time.sleep(seconds)
b = switches()
moved = {t: b[t] - a.get(t, 0) for t in b if b[t] != a.get(t, 0)}
print(f"{count} idle subscribers, {len(b)} threads, {seconds:.0f} s: context switches by thread {moved}")

# One subscriber pings in a tight loop for a few seconds; every ping wakes
# every subscriber's sender, which takes the store and queries it.
ping = wsprobe.client_frame(0x9, b"")
c0, a = cpu(), switches()
t0 = time.time()
sent = 0
pending = b""
subs[0].setblocking(False)
while time.time() - t0 < 5:
    if not pending:
        pending = ping * 64
        sent += 64
    try:
        n = subs[0].send(pending)
        pending = pending[n:]
    except BlockingIOError:
        pass
    try:
        while subs[0].recv(65536):
            pass
    except BlockingIOError:
        pass
c1, b = cpu(), switches()
total = sum(b[t] - a.get(t, 0) for t in b)
print(
    f"one subscriber sent {sent} pings in 5 s: server used {(c1 - c0) / os.sysconf('SC_CLK_TCK'):.2f} s CPU, "
    f"{total} context switches"
)
for s in subs:
    s.close()
