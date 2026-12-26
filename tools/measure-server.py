#!/usr/bin/env python3
"""Measures the running server: memory, wake-ups, and whether memory stays put.

    tools/measure-server.py [--binary PATH] [--store PATH] [--records N] [--idle SECONDS]
                            [--crawl] [--metrics]

Starts `solarpds serve` on a store holding one made-up repo (20,000 records
unless told otherwise) and puts it through a fixed routine on this machine's
loopback:

  settled        200 requests on one connection, then resident memory
  held           16 connections that have each taken a page of 100 records
                 and a whole export, and stay open: resident memory, and
                 threads. A connection that kept what it needed for a large
                 answer while it waited for the next would show here.
  idle           with those 16 still open, and a firehose subscriber that
                 says nothing, the context switches of every thread over
                 the idle period. A switch is the process being run, which
                 is what a timer or a poll would cause. The target is none
                 at all.
  exports        25 rounds of two whole-repo exports at once. Reports the
                 most memory ever resident, and how much the anonymous
                 memory grew between the fifth round and the last. A server
                 that hands back what it borrows grows by nothing.

The binary measured is the static x86-64 build unless --binary says
otherwise, because the static builds are what run on a board and the C
library they carry has its own allocator. tools/build-static.sh x86_64 makes
it. The numbers are for x86-64; ARM will differ a little.

The server is started from a copy of the program that has just been dropped
from the kernel's memory, as after a boot. How many of a program's pages are
mapped depends on how its file came to be in memory, and one that the linker or
`cp` has just written gives totals some 500 KiB away from the same one read from
the disk. The copy is in the temporary folder. If that is a disk in memory
(TMPDIR says where it is), nothing can be dropped and the totals are higher.
Those of up to 5e56bf4 were measured without this, and are 350 to 450 KiB
higher than they would be with it. What the server allocated is the same.

The server here goes by a name in `.test`, and one that does looks at nobody's
identity. One with a real name does so as it starts and once a day. More of the
program's pages are in memory then, some 60 to 110 KiB where the directory was on
this machine and spoke plain HTTP. What the server allocated is the same, and it
wakes no oftener.

With --store the repo is added to a copy of that store, to see what a server
does that has more to look after, such as spaces and somebody to tell of them.

With --crawl the server is told to ask a relay to read it, which is a stand-in
here that says yes. Once it has, the thread that asked must not wake either
while nobody writes.

With --metrics it also prints `METRIC <name> <value>` lines for budget.py.
"""

import http.client
import http.server
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
STATIC = os.path.join(ROOT, "target", "x86_64-unknown-linux-musl", "release")


def option(name, default):
    if name in sys.argv:
        return sys.argv[sys.argv.index(name) + 1]
    return default


def run(cmd):
    done = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"measure-server.py: {' '.join(cmd)} failed:\n{done.stdout}{done.stderr}")
    return done.stdout


def status(pid):
    out = {}
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            key, _, value = line.partition(":")
            if key in ("VmRSS", "VmHWM", "RssAnon", "Threads"):
                out[key] = int(value.split()[0])
    return out


def dropped(program, folder):
    """A copy of a program in a folder, with none of it in the kernel's memory."""
    copy = shutil.copy(program, folder)
    with open(copy, "rb") as f:
        # What is not on the disk yet cannot be dropped.
        os.fsync(f.fileno())
        os.posix_fadvise(f.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)
    return copy


def switches(pid):
    """Voluntary and involuntary context switches so far, for each thread."""
    counts = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{tid}/status") as f:
                counts[tid] = sum(
                    int(line.split()[1]) for line in f
                    if line.startswith(("voluntary_ctxt_switches", "nonvoluntary_ctxt_switches"))
                )
        except OSError:
            pass
    return counts


class Relay(http.server.BaseHTTPRequestHandler):
    """A relay that says yes to whoever asks it."""

    asked = threading.Event()

    def do_POST(self):
        self.rfile.read(int(self.headers["content-length"]))
        self.send_response(200)
        self.send_header("content-length", "0")
        self.end_headers()
        self.asked.set()

    def log_message(self, *_said):
        pass


def main():
    records = option("--records", "20000")
    idle_seconds = int(option("--idle", "20"))
    solarpds = option("--binary", os.path.join(STATIC, "solarpds"))
    repocheck = os.path.join(os.path.dirname(solarpds), "repocheck")
    for program in (solarpds, repocheck):
        if not os.path.exists(program):
            sys.exit(f"measure-server.py: {program} is not built; see tools/build-static.sh")

    with tempfile.TemporaryDirectory() as tmp:
        car, store = os.path.join(tmp, "repo.car"), os.path.join(tmp, "store.db")
        made = run([repocheck, "--make", records, car])
        key = next(line.split()[1] for line in made.splitlines() if line.startswith("key "))
        checked = run([repocheck, car, "--key", key])
        did = next(line.split()[1] for line in checked.splitlines() if line.strip().startswith("did "))
        if given := option("--store", None):
            shutil.copy(given, store)
        run([solarpds, "import", store, car, "--did", did, "--key", key])
        car_bytes = os.path.getsize(car)

        crawl = []
        if "--crawl" in sys.argv:
            relay = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Relay)
            threading.Thread(target=relay.serve_forever, daemon=True).start()
            crawl = ["--crawl", f"http://127.0.0.1:{relay.server_port}"]
        server = subprocess.Popen(
            [dropped(solarpds, tmp), "serve", store, "--hostname", "pds.test", "--listen", "127.0.0.1:0", *crawl],
            stdout=subprocess.PIPE, text=True,
        )
        try:
            host, port = server.stdout.readline().strip().removeprefix("listening on ").rsplit(":", 1)
            pid = server.pid
            if crawl and not Relay.asked.wait(60):
                sys.exit("measure-server.py: the relay was not asked")

            def get(conn, path):
                conn.request("GET", path)
                response = conn.getresponse()
                body = response.read()
                if response.status != 200:
                    sys.exit(f"measure-server.py: {path}: {response.status} {body[:200]!r}")
                return body

            def connect():
                return http.client.HTTPConnection(host, int(port), timeout=120)

            listing = f"/xrpc/com.atproto.repo.listRecords?repo={did}&collection=app.bsky.feed.post&limit=100"
            conn = connect()
            for _ in range(200):
                get(conn, listing)
            conn.close()
            time.sleep(0.5)
            settled = status(pid)

            held = [connect() for _ in range(16)]
            for c in held:
                get(c, listing)
                get(c, f"/xrpc/com.atproto.sync.getRepo?did={did}")
            time.sleep(0.5)
            with_held = status(pid)
            # A firehose subscriber, which holds a thread waiting for events
            # and one waiting on its socket. Neither may wake while nothing
            # happens.
            subscriber = socket.create_connection((host, int(port)))
            subscriber.sendall(
                b"GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: a\r\n"
                b"Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n"
                b"Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
            )
            answer = subscriber.recv(4096)
            if not answer.startswith(b"HTTP/1.1 101"):
                sys.exit(f"measure-server.py: the firehose answered {answer[:100]!r}")
            time.sleep(0.5)
            before = switches(pid)
            time.sleep(idle_seconds)
            after = switches(pid)
            woken = sum(after[tid] - before[tid] for tid in before if tid in after)
            for c in held:
                c.close()
            subscriber.close()
            time.sleep(0.5)

            def export():
                c = connect()
                c.request("GET", f"/xrpc/com.atproto.sync.getRepo?did={did}")
                response = c.getresponse()
                total = 0
                while piece := response.read(1 << 16):
                    total += len(piece)
                c.close()
                if total != car_bytes:
                    sys.exit(f"measure-server.py: an export gave {total} bytes, not {car_bytes}")

            anonymous = []
            for _ in range(25):
                both = [threading.Thread(target=export) for _ in range(2)]
                for t in both:
                    t.start()
                for t in both:
                    t.join()
                anonymous.append(status(pid)["RssAnon"])
            time.sleep(0.5)
            end = status(pid)
        finally:
            server.send_signal(signal.SIGKILL)
            server.wait()

    growth = anonymous[-1] - anonymous[4]
    rows = [
        ("settled_kib", settled["VmRSS"], "resident after 200 requests, KiB"),
        ("settled_anon_kib", settled["RssAnon"], "of it the server's own memory, KiB"),
        ("held_16_kib", with_held["VmRSS"], "resident with 16 connections open, KiB"),
        ("held_16_anon_kib", with_held["RssAnon"], "of it the server's own memory, KiB"),
        ("held_16_threads", with_held["Threads"], "threads with 16 connections open"),
        ("idle_switches", woken, f"context switches in {idle_seconds} s idle, 16 connections and a subscriber"),
        ("peak_kib", end["VmHWM"], "most ever resident, after 50 exports, KiB"),
        ("export_growth_kib", growth, "anonymous memory, round 25 less round 5, KiB"),
        ("threads_after", end["Threads"], "threads once every connection has closed"),
    ]
    for _name, value, what in rows:
        print(f"{what:52} {value:>8,}")
    if "--metrics" in sys.argv:
        for name, value, _what in rows:
            print(f"METRIC {name} {value}")


if __name__ == "__main__":
    main()
