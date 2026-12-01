#!/usr/bin/env python3
"""What the server does with each kind of client frame: the reply, if any,
and whether the connection stays.

    client_frames.py <host:port>
"""
import os
import socket
import struct
import sys

sys.path.insert(0, os.path.dirname(__file__))
import wsprobe

addr = sys.argv[1]
F = wsprobe.client_frame
cases = {
    "ping in the handshake's packet": (F(0x9, b"early"), True),
    "ping split over 1-byte writes": ([bytes([b]) for b in F(0x9, b"slow")], False),
    "fragmented text with a ping between": (
        F(0x1, b"he", fin=False) + F(0x9, b"mid") + F(0x0, b"llo", fin=True) + F(0x9, b"end"),
        False,
    ),
    "binary 4096 bytes then ping": (F(0x2, b"x" * 4096) + F(0x9, b"after"), False),
    "binary 4097 bytes": (F(0x2, b"x" * 4097), False),
    "ping 126 bytes": (F(0x9, b"p" * 126), False),
    "unmasked ping": (F(0x9, b"bare", mask=False), False),
    "fragmented ping": (F(0x9, b"frag", fin=False), False),
    "reserved bit": (F(0x9, b"rsv", rsv=4), False),
    "opcode 3": (F(0x3, b""), False),
    "length 2^63": (bytes([0x82, 0xFF]) + struct.pack(">Q", 1 << 63) + b"mask", False),
    "close with reason": (F(0x8, b"\x03\xe8bye"), False),
    "pong unasked": (F(0xA, b"pong") + F(0x9, b"still?"), False),
}
for name, (data, in_handshake) in cases.items():
    s = wsprobe.connect(addr, extra=data if in_handshake else b"", timeout=1.5)
    assert wsprobe.status(wsprobe.read_head(s)) == 101
    if not in_handshake:
        if isinstance(data, list):
            for piece in data:
                s.sendall(piece)
        else:
            s.sendall(data)
    replies = []
    try:
        while True:
            f = wsprobe.read_frame(s)
            if f is None:
                replies.append("<closed>")
                break
            op, payload = f
            if op == 8:
                replies.append(f"close {int.from_bytes(payload[:2], 'big') if payload else ''}")
            else:
                replies.append(f"op {op:#x} {payload[:12]!r}")
    except socket.timeout:
        replies.append("<open, quiet>")
    except ConnectionResetError:
        replies.append("<reset>")
    s.close()
    print(f"{name}: {replies}")
