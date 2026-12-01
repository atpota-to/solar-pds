"""Uploads 60 x 64 KiB, one piece every 25 ms, with an expired token, as
http.client does it (whole body, then the answer), with and without 65 idle
connections opened 300 ms in. Prints what the client ends with."""
import http.client
import socket
import sys
import threading
import time

addr, token, crowd = sys.argv[1], sys.argv[2], sys.argv[3] == "crowd"
host, port = addr.rsplit(":", 1)
port = int(port)

held = []


def flood():
    time.sleep(0.3)
    for _ in range(65):
        try:
            held.append(socket.create_connection((host, port)))
        except OSError:
            pass


def body():
    piece = b"\x55" * (64 * 1024)
    for _ in range(60):
        time.sleep(0.025)
        yield piece


if crowd:
    threading.Thread(target=flood, daemon=True).start()
conn = http.client.HTTPConnection(host, port, timeout=10)
began = time.monotonic()
try:
    conn.request(
        "POST",
        "/xrpc/com.atproto.repo.uploadBlob",
        body=body(),
        headers={
            "Authorization": "Bearer " + token,
            "Content-Type": "image/jpeg",
            "Content-Length": str(60 * 64 * 1024),
        },
    )
    resp = conn.getresponse()
    print(f"python crowd={crowd}: {resp.status} {resp.read()!r} after {time.monotonic() - began:.3f}s")
except Exception as e:  # noqa: BLE001
    print(f"python crowd={crowd}: error after {time.monotonic() - began:.3f}s: {e!r}")
