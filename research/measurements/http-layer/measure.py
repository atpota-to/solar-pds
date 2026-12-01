#!/usr/bin/env python3
"""Measures one variant of the server: memory, threads, wake-ups and speed.

    measure.py <name> <binary> <store> <did> [idle seconds]

The binary is started as `<binary> serve <store> --hostname pds.test
--listen 127.0.0.1:0` and must print `listening on <address>` first. The
store should hold a real repo of some size under <did>; the numbers in
results/ are from the largest one to hand, 220,262 records in 84 MB.

What is measured, all on this machine's loopback:

  startup      resident memory and threads once it is listening
  idle, empty  context switches over the idle period with no connections
  one by one   2,000 getRecord calls on one connection: time, memory after
  fresh        500 getRecord calls, a new connection for each
  held         32 connections that have each made a request and stay open:
               memory, threads, and context switches over the idle period
  exports      four whole-repo exports read at once: time, and the most
               memory the process ever had resident
  slow reader  an export read at about 1 MB a second for five seconds,
               then dropped: the most memory resident

Memory is VmRSS and VmHWM from /proc, in KiB: the whole process, including
SQLite's page cache (2 MiB unless SOLARPDS_CACHE_KIB says otherwise).
Context switches are voluntary plus involuntary, summed over the threads
that exist at both ends of the period. The client is Python, so the speeds
say more about the client than the server and are there for comparing
variants with each other, not with anything else.
"""

import http.client
import json
import os
import signal
import socket
import subprocess
import sys
import threading
import time


def status(pid):
    out = {}
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            key, _, value = line.partition(":")
            if key in ("VmRSS", "VmHWM", "Threads"):
                out[key] = int(value.split()[0])
    return out


def switches(pid):
    total = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{tid}/status") as f:
                count = 0
                for line in f:
                    if line.startswith(("voluntary_ctxt_switches", "nonvoluntary_ctxt_switches")):
                        count += int(line.split()[1])
                total[tid] = count
        except OSError:
            pass
    return total


def idle(pid, seconds):
    before = switches(pid)
    time.sleep(seconds)
    after = switches(pid)
    return sum(after[tid] - before[tid] for tid in before if tid in after)


def main():
    name, binary, store, did = sys.argv[1:5]
    idle_seconds = int(sys.argv[5]) if len(sys.argv) > 5 else 60
    server = subprocess.Popen(
        [binary, "serve", store, "--hostname", "pds.test", "--listen", "127.0.0.1:0"],
        stdout=subprocess.PIPE, text=True,
    )
    try:
        line = server.stdout.readline().strip()
        host, port = line.removeprefix("listening on ").rsplit(":", 1)
        port = int(port)
        result = {"name": name, "binary_bytes": os.path.getsize(binary)}
        time.sleep(1)
        result["startup"] = status(server.pid)
        result["idle_empty_switches"] = idle(server.pid, idle_seconds)
        result["idle_seconds"] = idle_seconds

        def connection():
            return http.client.HTTPConnection(host, port, timeout=120)

        def get(conn, path):
            conn.request("GET", path)
            response = conn.getresponse()
            body = response.read()
            assert response.status == 200, (response.status, body[:200])
            return body

        conn = connection()
        keys = []
        cursor = ""
        while len(keys) < 2000:
            page = json.loads(get(conn, f"/xrpc/com.atproto.repo.listRecords?repo={did}"
                                        f"&collection=app.bsky.feed.post&limit=100{cursor}"))
            keys += [record["uri"].rsplit("/", 1)[1] for record in page["records"]]
            if "cursor" not in page:
                break
            cursor = "&cursor=" + page["cursor"]
        paths = [f"/xrpc/com.atproto.repo.getRecord?repo={did}&collection=app.bsky.feed.post&rkey={k}"
                 for k in keys[:2000]]

        start = time.monotonic()
        for path in paths:
            get(conn, path)
        result["one_by_one_seconds"] = round(time.monotonic() - start, 3)
        result["one_by_one_requests"] = len(paths)
        conn.close()
        time.sleep(0.5)
        result["after_one_by_one"] = status(server.pid)

        start = time.monotonic()
        for path in paths[:500]:
            fresh = connection()
            get(fresh, path)
            fresh.close()
        result["fresh_seconds"] = round(time.monotonic() - start, 3)
        time.sleep(0.5)
        result["after_fresh"] = status(server.pid)

        held = [connection() for _ in range(32)]
        for i, c in enumerate(held):
            get(c, paths[i])
        time.sleep(0.5)
        result["held_32"] = status(server.pid)
        result["held_32_idle_switches"] = idle(server.pid, idle_seconds)
        for c in held:
            c.close()
        time.sleep(1)
        result["after_held"] = status(server.pid)

        sizes = []

        def export():
            c = connection()
            c.request("GET", f"/xrpc/com.atproto.sync.getRepo?did={did}")
            response = c.getresponse()
            total = 0
            while chunk := response.read(1 << 16):
                total += len(chunk)
            sizes.append(total)
            c.close()

        start = time.monotonic()
        threads = [threading.Thread(target=export) for _ in range(4)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        result["exports_4_seconds"] = round(time.monotonic() - start, 3)
        result["export_bytes"] = sizes[0]
        assert len(set(sizes)) == 1, sizes
        result["after_exports"] = status(server.pid)

        slow = socket.create_connection((host, port))
        slow.sendall(f"GET /xrpc/com.atproto.sync.getRepo?did={did} HTTP/1.1\r\nHost: a\r\n\r\n".encode())
        for _ in range(50):
            slow.recv(20_000)
            time.sleep(0.1)
        result["during_slow_reader"] = status(server.pid)
        slow.close()
        time.sleep(1)
        result["after_slow_reader"] = status(server.pid)
    finally:
        server.send_signal(signal.SIGKILL)
        server.wait()
    os.makedirs(os.path.join(os.path.dirname(os.path.abspath(__file__)), "results"), exist_ok=True)
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "results", f"{name}.json")
    with open(path, "w") as f:
        json.dump(result, f, indent=2)
        f.write("\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
