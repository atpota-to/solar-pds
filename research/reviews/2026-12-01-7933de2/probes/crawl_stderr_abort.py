#!/usr/bin/env python3
"""`serve --crawl` reports each try on standard error with `eprintln!`
(crates/cli/src/main.rs, the "crawl" thread in `serve`). `eprintln!` panics
when the write fails, and the release profile has `panic = "abort"`, so a
standard error whose reader has gone (a log pipe that died, a journald
stream that was restarted) ends the whole server. The server's own `log()`
in crates/server/src/respond.rs exists to avoid exactly this.

Usage: crawl_stderr_abort.py <path to release solarpds> <scratch dir>
"""
import os
import socket
import subprocess
import sys
import time

binary, scratch = sys.argv[1], sys.argv[2]
os.makedirs(scratch, exist_ok=True)
store = os.path.join(scratch, "crawl.db")
for suffix in ("", "-wal", "-shm"):
    try:
        os.remove(store + suffix)
    except FileNotFoundError:
        pass
subprocess.run([binary, "create-account", store, "did:plc:crawlcheck22222222222222"],
               check=True, capture_output=True)


def serve(crawl, stderr_reader_gone):
    """Starts the server; returns it and the address it listens on."""
    args = [binary, "serve", store, "--hostname", "pds.test", "--listen", "127.0.0.1:0"]
    if crawl:
        # Nothing listens on port 9 here: the request fails at once.
        args += ["--crawl", "http://127.0.0.1:9"]
    r, w = os.pipe()
    proc = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=w)
    os.close(w)
    if stderr_reader_gone:
        os.close(r)  # whoever read the server's log has gone away
    line = proc.stdout.readline().decode()
    address = line.split()[-1]
    return proc, address, (None if stderr_reader_gone else r)


def health(address):
    host, port = address.rsplit(":", 1)
    try:
        with socket.create_connection((host, int(port)), timeout=2) as s:
            s.sendall(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n")
            return s.recv(100).split(b"\r\n")[0].decode()
    except OSError as e:
        return f"no answer ({e.__class__.__name__})"


for crawl, gone in [(False, True), (True, False), (True, True)]:
    proc, address, r = serve(crawl, gone)
    time.sleep(1.0)
    print(f"--crawl given: {crawl!s:5}  log reader gone: {gone!s:5}  "
          f"after 1 s: health -> {health(address)}; "
          f"process {'exited with ' + str(proc.poll()) if proc.poll() is not None else 'running'}")
    if proc.poll() is None:
        proc.kill()
    proc.wait()
    if r is not None:
        os.close(r)
