#!/usr/bin/env python3
"""Sends raw HTTP requests and prints status line, chosen headers and the
start of the body.

Usage: raw_http.py <host:port> <request file or ->   (requests separated by
a line `---`; `\\r\\n` line ends are added; `{CRLF}` is a literal CRLF)
"""
import socket
import sys


def send(addr, raw, show_headers=True):
    host, port = addr.rsplit(":", 1)
    s = socket.create_connection((host, int(port)), timeout=10)
    s.sendall(raw)
    data = b""
    try:
        while True:
            c = s.recv(65536)
            if not c:
                break
            data += c
    except socket.timeout:
        data += b"<<timeout: connection still open>>"
    s.close()
    return data


def main():
    addr = sys.argv[1]
    text = open(sys.argv[2]).read() if sys.argv[2] != "-" else sys.stdin.read()
    for block in text.split("\n---\n"):
        lines = [l for l in block.strip("\n").split("\n")]
        raw = ("\r\n".join(lines) + "\r\n\r\n").replace("{CRLF}", "\r\n").encode()
        data = send(addr, raw)
        head, _, body = data.partition(b"\r\n\r\n")
        print(">>>", lines[0], "|", " ".join(l for l in lines[1:] if l.lower().startswith("host")))
        for line in head.split(b"\r\n"):
            print("   ", line.decode(errors="replace"))
        print("    body:", body[:200])


main()
