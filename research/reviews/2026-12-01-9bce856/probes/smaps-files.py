#!/usr/bin/env python3
"""Which files the running server's file-backed resident pages belong to.
Serves a made-up 2,000-record repo with a static build, makes 200 requests,
and sums Rss over /proc/<pid>/smaps by mapping name.

    python3 -I smaps-files.py <dir holding solarpds and repocheck>
"""
import collections
import http.client
import os
import subprocess
import sys
import tempfile

bins = sys.argv[1]
solarpds, repocheck = os.path.join(bins, "solarpds"), os.path.join(bins, "repocheck")
with tempfile.TemporaryDirectory() as tmp:
    car, store = os.path.join(tmp, "repo.car"), os.path.join(tmp, "store.db")
    made = subprocess.run([repocheck, "--make", "2000", car], capture_output=True, text=True, check=True).stdout
    key = next(l.split()[1] for l in made.splitlines() if l.startswith("key "))
    checked = subprocess.run([repocheck, car, "--key", key], capture_output=True, text=True, check=True).stdout
    did = next(l.split()[1] for l in checked.splitlines() if l.strip().startswith("did "))
    subprocess.run([solarpds, "import", store, car, "--did", did, "--key", key], check=True, capture_output=True)
    server = subprocess.Popen([solarpds, "serve", store, "--hostname", "pds.test", "--listen", "127.0.0.1:0"],
                              stdout=subprocess.PIPE, text=True)
    try:
        host, port = server.stdout.readline().strip().removeprefix("listening on ").rsplit(":", 1)
        conn = http.client.HTTPConnection(host, int(port))
        for _ in range(200):
            conn.request("GET", f"/xrpc/com.atproto.repo.listRecords?repo={did}&collection=app.bsky.feed.post&limit=100")
            conn.getresponse().read()
        conn.close()
        rss = collections.Counter()
        name = None
        with open(f"/proc/{server.pid}/smaps") as f:
            for line in f:
                parts = line.split()
                if "-" in parts[0] and len(parts) >= 5 and ":" not in parts[0]:
                    name = parts[5] if len(parts) > 5 else "[anonymous]"
                elif parts[0] == "Rss:":
                    rss[name] += int(parts[1])
        for name, kib in rss.most_common():
            print(f"{kib:8} KiB  {name}")
    finally:
        server.kill()
