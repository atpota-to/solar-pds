#!/usr/bin/env python3
"""A raw WebSocket client for poking at Solar PDS's firehose. Used by the
other probes as a module: `import wsprobe` (run them with this directory on
sys.path)."""

import base64
import os
import socket
import struct
import time

PATH = "/xrpc/com.atproto.sync.subscribeRepos"


def handshake_bytes(host, cursor=None, extra=b""):
    key = base64.b64encode(os.urandom(16)).decode()
    target = PATH if cursor is None else f"{PATH}?cursor={cursor}"
    return (
        f"GET {target} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\n"
        f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\n"
        f"Sec-WebSocket-Version: 13\r\n\r\n"
    ).encode() + extra


def connect(addr, cursor=None, extra=b"", rcvbuf=None, timeout=5):
    host, port = addr.rsplit(":", 1)
    s = socket.socket()
    if rcvbuf:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, rcvbuf)
    s.settimeout(timeout)
    s.connect((host, int(port)))
    s.sendall(handshake_bytes(host, cursor, extra))
    return s


def read_head(s):
    buf = b""
    while b"\r\n\r\n" not in buf:
        chunk = s.recv(1)
        if not chunk:
            break
        buf += chunk
    return buf


def status(head):
    try:
        return int(head.split(b" ", 2)[1])
    except Exception:
        return None


def client_frame(opcode, payload=b"", fin=True, mask=True, rsv=0):
    first = (0x80 if fin else 0) | (rsv << 4) | opcode
    n = len(payload)
    if n < 126:
        head = bytes([first, (0x80 if mask else 0) | n])
    elif n < 65536:
        head = bytes([first, (0x80 if mask else 0) | 126]) + struct.pack(">H", n)
    else:
        head = bytes([first, (0x80 if mask else 0) | 127]) + struct.pack(">Q", n)
    if not mask:
        return head + payload
    key = os.urandom(4)
    return head + key + bytes(b ^ key[i % 4] for i, b in enumerate(payload))


def read_frame(s):
    """One server frame: (opcode, payload), or None at the end."""

    def exact(n):
        out = b""
        while len(out) < n:
            chunk = s.recv(n - len(out))
            if not chunk:
                return None
            out += chunk
        return out

    h = exact(2)
    if h is None:
        return None
    opcode = h[0] & 0x0F
    n = h[1] & 0x7F
    if h[1] & 0x80:
        raise ValueError("server frame is masked")
    if n == 126:
        n = struct.unpack(">H", exact(2))[0]
    elif n == 127:
        n = struct.unpack(">Q", exact(8))[0]
    payload = exact(n) if n else b""
    if payload is None:
        return None
    return opcode, payload


# A minimal CBOR reader: enough for frame headers and bodies.
def cbor(data, i=0):
    ib = data[i]
    major, info = ib >> 5, ib & 31
    i += 1
    if info < 24:
        val = info
    elif info == 24:
        val = data[i]
        i += 1
    elif info == 25:
        val = struct.unpack(">H", data[i : i + 2])[0]
        i += 2
    elif info == 26:
        val = struct.unpack(">I", data[i : i + 4])[0]
        i += 4
    elif info == 27:
        val = struct.unpack(">Q", data[i : i + 8])[0]
        i += 8
    else:
        raise ValueError("indefinite")
    if major == 0:
        return val, i
    if major == 1:
        return -1 - val, i
    if major == 2:
        return data[i : i + val], i + val
    if major == 3:
        return data[i : i + val].decode(), i + val
    if major == 4:
        out = []
        for _ in range(val):
            v, i = cbor(data, i)
            out.append(v)
        return out, i
    if major == 5:
        out = {}
        for _ in range(val):
            k, i = cbor(data, i)
            v, i = cbor(data, i)
            out[k] = v
        return out, i
    if major == 6:
        v, i = cbor(data, i)
        return ("tag", val, v), i
    if major == 7:
        return {20: False, 21: True, 22: None}.get(info, val), i
    raise ValueError(major)


def decode_frame(payload):
    header, i = cbor(payload)
    body, j = cbor(payload, i)
    return header, body, len(payload) - j


def summary(payload):
    header, body, rest = decode_frame(payload)
    t = header.get("t") if isinstance(header, dict) else None
    if header.get("op") == -1:
        return f"error {body}"
    if t == "#info":
        return f"info {body}"
    return f"{t} seq={body.get('seq')}"
