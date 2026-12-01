#!/usr/bin/env python3
"""Eight anonymous clients that complete the handshake and then say nothing
hold every firehose place; a relay arriving afterwards is refused, and is
still refused minutes later. Nothing ever takes the places back.

    cap_lockout.py <host:port> [seconds to wait]
"""
import sys
import time

sys.path.insert(0, __import__("os").path.dirname(__file__))
import wsprobe

addr = sys.argv[1]
wait = float(sys.argv[2]) if len(sys.argv) > 2 else 150

idle = []
for n in range(8):
    s = wsprobe.connect(addr)
    head = wsprobe.read_head(s)
    print(f"idle client {n}: {wsprobe.status(head)}")
    idle.append(s)

def relay_try():
    s = wsprobe.connect(addr, cursor=0)
    head = wsprobe.read_head(s)
    s.close()
    return wsprobe.status(head), head.split(b"\r\n\r\n")[0].split(b"\r\n")[0]

print("relay, at once:", relay_try())
t0 = time.time()
while time.time() - t0 < wait:
    time.sleep(min(30, wait - (time.time() - t0)))
    print(f"relay, after {time.time() - t0:.0f} s:", relay_try())
for s in idle:
    # The idle clients are still connected: nothing closed them.
    s.setblocking(False)
    try:
        alive = s.recv(1) != b""
    except BlockingIOError:
        alive = True
    except OSError:
        alive = False
    print("idle client still connected:", alive)
    break
