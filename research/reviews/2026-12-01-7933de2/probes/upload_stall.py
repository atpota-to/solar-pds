#!/usr/bin/env python3
"""How long other requests wait while an upload ends. The bytes of an
upload are taken in with the store free, but `finish_upload` runs with the
store held (`shared.app()` in `run_procedure`, crates/server/src/serve.rs),
and `finish_blob` (crates/store/src/blob.rs) does two slow things inside it:
`file.sync_all()` on the whole scratch file, and, when a file with the same
CID is already in place, `file_holds`, which reads and hashes all of it.

This uploads a 120 MiB blob twice while another connection asks
`_health` every 5 ms, and prints the slowest answers seen during each
upload and during a quiet second. The numbers depend on the disk: on this
machine's disk, and more on an SD card, sync_all is the larger part.

Usage: upload_stall.py <path to release solarpds> <scratch dir>
"""
import os
import socket
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pds_setup import read_reply, serve, setup, sign_in  # noqa: E402

binary, scratch = sys.argv[1], sys.argv[2]
store, password = setup(binary, scratch, "stall")
proc, address = serve(binary, store)
SIZE = 120 * 1024 * 1024
blob = os.urandom(1024 * 1024) * (SIZE // (1024 * 1024))

latencies = []
stop = threading.Event()


def poll():
    s = socket.create_connection(address, timeout=30)
    pending = b""
    while not stop.is_set():
        began = time.monotonic()
        s.sendall(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n")
        reply, pending = read_reply(s, pending)
        latencies.append((began, time.monotonic() - began))
        time.sleep(0.005)
    s.close()


def upload(access):
    s = socket.create_connection(address, timeout=120)
    s.sendall(b"POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: a\r\n"
              b"Authorization: Bearer " + access.encode() + b"\r\nContent-Type: video/mp4\r\n"
              b"Content-Length: %d\r\n\r\n" % SIZE)
    s.sendall(blob)
    sent = time.monotonic()
    reply, _ = read_reply(s)
    s.close()
    return reply[0], sent, time.monotonic()


def worst(since, until):
    seen = [lat for at, lat in latencies if since <= at <= until]
    return max(seen) if seen else float("nan"), len(seen)


try:
    access = sign_in(address, password)["accessJwt"]
    poller = threading.Thread(target=poll)
    poller.start()
    time.sleep(1)
    quiet_end = time.monotonic()
    w, n = worst(0, quiet_end)
    print(f"quiet second: slowest _health {w * 1000:.1f} ms over {n} asks")
    for label in ("first upload", "same bytes again"):
        status, sent, answered = upload(access)
        time.sleep(0.2)
        w, n = worst(sent - 0.05, answered)
        print(f"{label}: status {status}, last byte sent to answer {1000 * (answered - sent):.0f} ms; "
              f"slowest _health meanwhile {w * 1000:.1f} ms over {n} asks")
    stop.set()
    poller.join()
finally:
    proc.kill()
    proc.wait()
