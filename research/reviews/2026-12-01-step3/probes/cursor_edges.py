#!/usr/bin/env python3
"""What each awkward cursor gets: the HTTP status of the handshake and the
first frames.

    cursor_edges.py <host:port> <newest seq>
"""
import socket
import sys

sys.path.insert(0, __import__("os").path.dirname(__file__))
import wsprobe

addr = sys.argv[1]
newest = int(sys.argv[2])

cases = [
    None,
    "0",
    "-1",
    "",
    "+5",
    "00000000000000000000001",
    "999999999999999999",
    "9999999999999999999",
    "9223372036854775807",
    str(newest - 1),
    str(newest),
    str(newest + 1),
]
for cursor in cases:
    s = wsprobe.connect(addr, cursor=cursor, timeout=1.5)
    head = wsprobe.read_head(s)
    line = head.split(b"\r\n")[0].decode()
    frames = []
    if wsprobe.status(head) == 101:
        try:
            for _ in range(3):
                f = wsprobe.read_frame(s)
                if f is None:
                    frames.append("<closed>")
                    break
                op, payload = f
                if op == 2:
                    frames.append(wsprobe.summary(payload))
                elif op == 8:
                    frames.append(f"close {payload[:2].hex()} {payload[2:]!r}")
                else:
                    frames.append(f"opcode {op}")
        except socket.timeout:
            frames.append("<nothing more within 1.5 s>")
    else:
        body = head.split(b"\r\n\r\n", 1)[1] if b"\r\n\r\n" in head else b""
        try:
            s.settimeout(0.5)
            body += s.recv(4096)
        except Exception:
            pass
        frames.append(body.decode(errors="replace")[:120])
    s.close()
    print(f"cursor={cursor!r}: {line}; {frames}")
