#!/usr/bin/env python3
"""Request bodies on the wire, against the release binary: framing edge
cases, pipelining after a body, Expect: 100-continue. Each case sends raw
bytes on a fresh connection, then reads every answer until the server
closes or goes quiet for a second, and prints the status lines and whether
the connection was closed.

Usage: bodies.py <path to release solarpds> <scratch dir>
"""
import json
import os
import socket
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pds_setup import read_reply, serve, setup, sign_in  # noqa: E402

binary, scratch = sys.argv[1], sys.argv[2]
store, password = setup(binary, scratch, "bodies")
proc, address = serve(binary, store)


def run(raw, wait_first=None):
    """Sends `raw`, or with `wait_first`, sends raw[0], reads one answer
    (or one second of silence), then sends raw[1]."""
    answers = []
    s = socket.create_connection(address, timeout=1.5)
    pending = b""
    closed = False
    try:
        parts = raw if isinstance(raw, list) else [raw]
        for i, part in enumerate(parts):
            s.sendall(part)
            if i < len(parts) - 1:
                try:
                    reply, pending = read_reply(s, pending)
                    if reply:
                        answers.append(reply)
                except socket.timeout:
                    answers.append((None, {}, b"(nothing within 1.5 s)"))
        while True:
            try:
                reply, pending = read_reply(s, pending)
            except socket.timeout:
                break
            except ConnectionResetError:
                closed = True
                break
            if reply is None:
                closed = True
                break
            answers.append(reply)
    finally:
        s.close()
    out = []
    for status, headers, body in answers:
        text = body.decode(errors="replace")
        out.append(f"{status} {text[:70]}")
    return "; ".join(out) or "(no answer)", closed


access = sign_in(address, password)["accessJwt"]
sign = json.dumps({"identifier": "writer.test", "password": password}).encode()
L = len(sign)
H = b"POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: a\r\nContent-Type: application/json\r\n"
HEALTH = b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n"


def chunked(size_line, data=sign, after=b"\r\n0\r\n\r\n"):
    return H + b"Transfer-Encoding: chunked\r\n\r\n" + size_line + b"\r\n" + data + after


cases = [
    ("Content-Length and Transfer-Encoding together",
     H + b"Content-Length: %d\r\nTransfer-Encoding: chunked\r\n\r\n" % L + sign),
    ("two Content-Length headers",
     H + b"Content-Length: %d\r\nContent-Length: %d\r\n\r\n" % (L, L) + sign),
    ("Transfer-Encoding: gzip, chunked", H + b"Transfer-Encoding: gzip, chunked\r\n\r\n"),
    ("chunked on HTTP/1.0", H.replace(b"HTTP/1.1", b"HTTP/1.0") + b"Transfer-Encoding: chunked\r\n\r\n"),
    ("chunk with an extension, then a pipelined GET", chunked(b"%x;name=value" % L) + HEALTH),
    ("chunk size written +%x (a sign)" % L, chunked(b"+%x" % L) + HEALTH),
    ("chunk size with spaces around it", chunked(b"  %x  " % L) + HEALTH),
    ("chunk size with 15 leading digits", chunked(b"%015x" % L) + HEALTH),
    ("chunk size with 16 digits", chunked(b"%016x" % L)),
    ("chunk size huge (fffffffffffffff)", chunked(b"fffffffffffffff", sign + b" " * 70000, b"")),
    ("chunk size line ended by a bare LF", chunked(b"%x" % L).replace(b"\r\n" + b"%x" % L + b"\r\n", b"\r\n" + b"%x" % L + b"\n")),
    ("chunk data longer than its size", chunked(b"%x" % (L - 1))),
    ("chunk data without its CRLF", chunked(b"%x" % L, sign, b"0\r\n\r\n")),
    ("trailer fields, then a pipelined GET", chunked(b"%x" % L, sign, b"\r\n0\r\nX-T: 1\r\nY-T: 2\r\n\r\n") + HEALTH),
    ("Content-Length body, then a pipelined GET", H + b"Content-Length: %d\r\n\r\n" % L + sign + HEALTH),
    ("Content-Length one short (the GET's first byte is taken as body)",
     H + b"Content-Length: %d\r\n\r\n" % (L + 1) + sign + HEALTH),
    ("GET with a body, then a pipelined GET",
     b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\n\r\nhello" + HEALTH),
    ("write with a bad token and a body that is a request",
     b"POST /xrpc/com.atproto.repo.createRecord HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer x\r\n"
     b"Content-Length: %d\r\n\r\n" % len(HEALTH) + HEALTH),
    ("body larger than allowed (Content-Length 3000000)",
     b"POST /xrpc/com.atproto.repo.createRecord HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer "
     + access.encode() + b"\r\nContent-Length: 3000000\r\n\r\n"),
    ("Expect: 100-continue with Content-Length 0",
     H + b"Expect: 100-continue\r\nContent-Length: 0\r\n\r\n"),
    ("Expect: 100-continue and a bad token",
     b"POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer x\r\n"
     b"Expect: 100-continue\r\nContent-Length: 10\r\n\r\n"),
    ("Expect: 100-continue, body sent after the 100",
     [H + b"Expect: 100-continue\r\nContent-Length: %d\r\n\r\n" % L, sign + HEALTH]),
    ("Expect: 100-continue on HTTP/1.0",
     H.replace(b"HTTP/1.1", b"HTTP/1.0") + b"Expect: 100-continue\r\nContent-Length: %d\r\n\r\n" % L + sign),
]
try:
    for name, raw in cases:
        answers, closed = run(raw)
        print(f"{name}\n    -> {answers}{'  [closed]' if closed else ''}")
finally:
    proc.kill()
    proc.wait()
