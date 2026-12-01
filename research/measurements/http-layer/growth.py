#!/usr/bin/env python3
"""Asks a running server for whole-repo exports, round after round, and
reports its anonymous memory after each.

    growth.py <pid> <label> <rounds> <at once> [port] [did]

A server that gives back what it borrows shows the same figure every round.
The one built against the Zig toolchain's C library did not: see README.md.
"""
import http.client, threading, sys
pid, label, rounds, parallel = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
port = int(sys.argv[5]) if len(sys.argv) > 5 else 2586
did = sys.argv[6] if len(sys.argv) > 6 else "did:plc:ragtjsm2j2vknwkz3zp4oxrd"
def rss():
    for line in open(f"/proc/{pid}/status"):
        if line.startswith("RssAnon"): return int(line.split()[1])
def export():
    c=http.client.HTTPConnection("127.0.0.1",port); c.request("GET",f"/xrpc/com.atproto.sync.getRepo?did={did}"); r=c.getresponse()
    while r.read(1<<16): pass
out=[]
for _ in range(rounds):
    ts=[threading.Thread(target=export) for _ in range(parallel)]
    [t.start() for t in ts]; [t.join() for t in ts]; out.append(rss())
step=max(1,rounds//15); print(label, f"{parallel} at once, anonymous memory KiB after every {step} rounds:", out[::step], "last", out[-1])
