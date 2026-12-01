#!/usr/bin/env python3
"""move-in from the reference PDS (@atproto/pds 0.6.1 and @did-plc/server,
started with tests/oracles/reference-pds/run.mjs), with a proxy of our own
in front of its PLC directory that can answer an operation with a 504.

    WORK=<dir> python3 -I reference-move-in.py <worktree> <solarpds> [<old solarpds>] [scenario...]

<solarpds> is the binary under review (2fd00ba); <old solarpds>, if given,
one built from 3101bb4 (e8dafcf's parent), run where a scenario compares.
Scenarios: taken, gap, deactivated, untaken, odd, workaround, lost, many.
Default: all. MANY=<n> sets the images for many; OLD_FIRST=1 runs 3101bb4 first there.

Nothing leaves this machine.
"""

import hashlib
import base64
import http.server
import json
import os
import shutil
import socketserver
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

worktree, solarpds = sys.argv[1], sys.argv[2]
rest = sys.argv[3:]
old_solarpds = None
if rest and os.path.sep in rest[0]:
    old_solarpds, rest = rest[0], rest[1:]
scenarios = rest or ["taken", "gap", "deactivated", "untaken", "odd", "workaround", "lost", "many"]
work = tempfile.mkdtemp(prefix="move-in-", dir=os.environ.get("WORK"))


def xrpc(base, method, nsid, body=None, token=None, kind="application/json", query=""):
    data = body if isinstance(body, bytes) else (json.dumps(body).encode() if body is not None else None)
    request = urllib.request.Request(f"{base}/xrpc/{nsid}{query}", data=data, method=method)
    if data is not None:
        request.add_header("content-type", kind)
    if token:
        request.add_header("authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request, timeout=120) as answer:
            text = answer.read()
    except urllib.error.HTTPError as e:
        return {"status": e.code, "body": e.read()[:300].decode(errors="replace")}
    return json.loads(text) if text else None


def run(binary, *args):
    """Runs a command; returns its exit code, output, seconds and peak RSS in
    KiB, the last VmHWM read from /proc while it ran (every 20 ms; the
    rusage a parent gets counts the parent's own pages from before exec)."""
    start = time.monotonic()
    p = subprocess.Popen([binary, *args], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    peak = [0]

    def watch():
        while p.poll() is None:
            try:
                with open(f"/proc/{p.pid}/status") as f:
                    for line in f:
                        if line.startswith("VmHWM:"):
                            peak[0] = max(peak[0], int(line.split()[1]))
            except OSError:
                pass
            time.sleep(0.02)

    watcher = threading.Thread(target=watch)
    watcher.start()
    out = p.stdout.read()
    p.wait()
    watcher.join()
    return p.returncode, out, time.monotonic() - start, peak[0]


def show(what, result):
    code, out, secs, rss = result
    print(f"  {what}: exit {code}, {secs:.2f} s, peak RSS {rss} KiB\n    "
          + out.strip().replace("\n", "\n    "))


def raw_cid(data):
    digest = b"\x01\x55\x12\x20" + hashlib.sha256(data).digest()
    return "b" + base64.b32encode(digest).decode().lower().rstrip("=")


# The PLC proxy: passes everything to the directory; how it answers an
# operation is set by MODE.
MODE = {"post": "pass"}


class Proxy(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def forward(self, body=None):
        request = urllib.request.Request(PLC + self.path, data=body, method=self.command)
        if body is not None:
            request.add_header("content-type", self.headers.get("content-type", "application/json"))
        try:
            with urllib.request.urlopen(request, timeout=30) as answer:
                return answer.status, answer.read()
        except urllib.error.HTTPError as e:
            return e.code, e.read()

    def answer(self, status, body):
        self.send_response(status)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.answer(*self.forward())

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", "0")))
        mode = MODE["post"]
        if mode == "pass":
            self.answer(*self.forward(body))
        elif mode == "taken-504":
            self.forward(body)
            self.answer(504, b"<h1>504 Gateway Time-out</h1>")
        elif mode == "dropped-504":
            self.answer(504, b"<h1>504 Gateway Time-out</h1>")


runner = subprocess.Popen(
    ["node", os.path.join(worktree, "tests/oracles/reference-pds/run.mjs"), os.path.join(work, "reference")],
    stdout=subprocess.PIPE, text=True,
)
try:
    _, PLC, _, PDS = runner.stdout.readline().split()
    proxy = socketserver.ThreadingTCPServer(("127.0.0.1", 0), Proxy)
    threading.Thread(target=proxy.serve_forever, daemon=True).start()
    proxy_url = f"http://127.0.0.1:{proxy.server_address[1]}"

    def account(name, images=1):
        made = xrpc(PDS, "POST", "com.atproto.server.createAccount",
                    {"handle": f"{name}.test", "email": f"{name}@example.com", "password": "pass-word"})
        did, token = made["did"], made["accessJwt"]
        refs = []
        for i in range(images):
            data = f"image {i} of {name}".encode() + bytes(range(256)) * 4
            refs.append(xrpc(PDS, "POST", "com.atproto.repo.uploadBlob", data, token, kind="image/png")["blob"])
        for start in range(0, len(refs), 100):
            xrpc(PDS, "POST", "com.atproto.repo.createRecord", {
                "repo": did, "collection": "test.solar.many",
                "record": {"$type": "test.solar.many", "blobs": refs[start:start + 100],
                           "createdAt": "2026-12-01T00:00:00.000Z"}}, token)
        post(did, token, "first")
        return did, token, refs

    def post(did, token, text):
        return xrpc(PDS, "POST", "com.atproto.repo.createRecord", {
            "repo": did, "collection": "app.bsky.feed.post",
            "record": {"$type": "app.bsky.feed.post", "text": text,
                       "createdAt": "2026-12-01T00:00:00.000Z"}}, token)

    def code(did):
        row = sqlite3.connect(os.path.join(work, "reference/account.sqlite")).execute(
            "SELECT token FROM email_token WHERE purpose = 'plc_operation' AND did = ?", (did,)).fetchone()
        return row and row[0]

    def moving(name):
        return ["--from", PDS, "--handle", f"{name}.test", "--password", "pass-word",
                "--hostname", "pds.solar.test", "--plc", proxy_url]

    def named(did):
        data = json.load(urllib.request.urlopen(f"{PLC}/{did}/data"))
        return data["services"]["atproto_pds"]["endpoint"]

    def status_there(did):
        got = xrpc(PDS, "GET", "com.atproto.sync.getRepoStatus", query=f"?did={did}")
        return got.get("active"), got.get("status")

    def status_here(store, did):
        row = sqlite3.connect(store).execute("SELECT status FROM account WHERE did = ?", (did,)).fetchone()
        return row and (row[0] or "active")

    def unknown_answer(name, mode):
        """Both halves, the second sent through the proxy in `mode`."""
        did, token, _ = account(name)
        store = os.path.join(work, f"{name}.db")
        show("move-in (copy)", run(solarpds, "move-in", store, *moving(name)))
        MODE["post"] = mode
        the_code = code(did)
        show("move-in (finish), the directory answering 504",
             run(solarpds, "move-in", store, *moving(name), "--token", the_code))
        MODE["post"] = "pass"
        print(f"  the directory names {named(did)}; here: {status_here(store, did)}; "
              f"there: {status_there(did)}")
        return did, store, the_code

    if "taken" in scenarios:
        print("taken: the directory keeps the operation and answers 504; the same command run again")
        did, store, the_code = unknown_answer("taken", "taken-504")
        show("the same command again", run(solarpds, "move-in", store, *moving("taken"), "--token", the_code))
        print(f"  the directory names {named(did)}; here: {status_here(store, did)}; "
              f"there: {status_there(did)}")
        show("and once more", run(solarpds, "move-in", store, *moving("taken"), "--token", the_code))

    if "gap" in scenarios:
        print("gap: as taken, with a post at the reference before the run again")
        did, store, the_code = unknown_answer("gap", "taken-504")
        session = xrpc(PDS, "POST", "com.atproto.server.createSession",
                       {"identifier": "gap.test", "password": "pass-word"})
        print("  post at the reference:", post(did, session["accessJwt"], "written in the gap"))
        show("the same command again", run(solarpds, "move-in", store, *moving("gap"), "--token", the_code))
        show("move-in without --token", run(solarpds, "move-in", store, *moving("gap")))
        show("activate", run(solarpds, "activate", store, did))
        print(f"  the directory names {named(did)}; here: {status_here(store, did)}; "
              f"there: {status_there(did)}")

    if "deactivated" in scenarios:
        print("deactivated: as taken, the account deactivated at the reference by hand before the run again")
        did, store, the_code = unknown_answer("deact", "taken-504")
        session = xrpc(PDS, "POST", "com.atproto.server.createSession",
                       {"identifier": "deact.test", "password": "pass-word"})
        print("  deactivateAccount at the reference:",
              xrpc(PDS, "POST", "com.atproto.server.deactivateAccount", {}, session["accessJwt"]))
        print(f"  there: {status_there(did)}")
        show("the same command again", run(solarpds, "move-in", store, *moving("deact"), "--token", the_code))
        print(f"  the directory names {named(did)}; here: {status_here(store, did)}; "
              f"there: {status_there(did)}")

    if "untaken" in scenarios:
        print("untaken: the directory drops the operation and answers 504")
        did, store, the_code = unknown_answer("untaken", "dropped-504")
        show("the same command again", run(solarpds, "move-in", store, *moving("untaken"), "--token", the_code))
        show("move-in without --token, for a new code", run(solarpds, "move-in", store, *moving("untaken")))
        show("move-in with the new code",
             run(solarpds, "move-in", store, *moving("untaken"), "--token", code(did)))
        print(f"  the directory names {named(did)}; here: {status_here(store, did)}; "
              f"there: {status_there(did)}")

    if "odd" in scenarios:
        print("odd: a record whose old-form blob reference has an empty MIME type, which the "
              "reference does not count as a blob and this program does")
        did, token, _ = account("odd")
        never = raw_cid(b"never uploaded anywhere")
        print("  record:", xrpc(PDS, "POST", "com.atproto.repo.createRecord", {
            "repo": did, "collection": "test.solar.odd",
            "record": {"$type": "test.solar.odd", "pic": {"cid": never, "mimeType": ""},
                       "createdAt": "2026-12-01T00:00:00.000Z"}}, token))
        q = f"?did={did}&limit=500"
        print("  the reference lists:", xrpc(PDS, "GET", "com.atproto.sync.listBlobs", query=q))
        print("  its getBlob for", never, ":",
              xrpc(PDS, "GET", "com.atproto.sync.getBlob", query=f"?did={did}&cid={never}"))
        store = os.path.join(work, "odd.db")
        show("2fd00ba: move-in (copy)", run(solarpds, "move-in", store, *moving("odd")))
        show("2fd00ba: move-in (copy) again", run(solarpds, "move-in", store, *moving("odd")))
        if old_solarpds:
            old_store = os.path.join(work, "odd-old.db")
            show("3101bb4: move-in (copy)", run(old_solarpds, "move-in", old_store, *moving("odd")))
            the_code = code(did)
            show("3101bb4: move-in (finish)",
                 run(old_solarpds, "move-in", old_store, *moving("odd"), "--token", the_code))
            show("3101bb4: move-in (finish) --leave-missing-blobs",
                 run(old_solarpds, "move-in", old_store, *moving("odd"), "--token", the_code,
                     "--leave-missing-blobs"))
            print(f"  the directory names {named(did)}; here: {status_here(old_store, did)}; "
                  f"there: {status_there(did)}")

    if "workaround" in scenarios:
        print("workaround: as odd at 2fd00ba, the code asked for by hand, the second half with "
              "--leave-missing-blobs")
        did, token, _ = account("around", images=3)
        # A CID that comes first in order of CID: its hash begins with 0.
        n = 0
        while hashlib.sha256(f"never {n}".encode()).digest()[0] != 0:
            n += 1
        never = raw_cid(f"never {n}".encode())
        xrpc(PDS, "POST", "com.atproto.repo.createRecord", {
            "repo": did, "collection": "test.solar.odd",
            "record": {"$type": "test.solar.odd", "pic": {"cid": never, "mimeType": ""},
                       "createdAt": "2026-12-01T00:00:00.000Z"}}, token)
        store = os.path.join(work, "around.db")
        show("2fd00ba: move-in (copy)", run(solarpds, "move-in", store, *moving("around")))
        session = xrpc(PDS, "POST", "com.atproto.server.createSession",
                       {"identifier": "around.test", "password": "pass-word"})
        print("  requestPlcOperationSignature by hand:",
              xrpc(PDS, "POST", "com.atproto.identity.requestPlcOperationSignature", None,
                   session["accessJwt"]))
        show("2fd00ba: move-in (finish) --leave-missing-blobs",
             run(solarpds, "move-in", store, *moving("around"), "--token", code(did),
                 "--leave-missing-blobs"))
        print(f"  the directory names {named(did)}; here: {status_here(store, did)}; "
              f"there: {status_there(did)}")
        here = sqlite3.connect(store).execute(
            "SELECT count(*) FROM blob b JOIN account a ON a.id = b.account WHERE a.did = ?",
            (did,)).fetchone()[0]
        print(f"  of the 3 images the reference holds, here: {here}")

    if "lost" in scenarios:
        print("lost: the reference has lost the file of one of two images")
        did, token, refs = account("lost", images=2)
        gone = sorted(r["ref"]["$link"] for r in refs)[0]
        os.remove(os.path.join(work, "reference", "blobs", did, gone))
        print("  its getBlob for", gone, ":",
              xrpc(PDS, "GET", "com.atproto.sync.getBlob", query=f"?did={did}&cid={gone}"))
        store = os.path.join(work, "lost.db")
        show("2fd00ba: move-in (copy)", run(solarpds, "move-in", store, *moving("lost")))
        show("2fd00ba: move-in (copy) again", run(solarpds, "move-in", store, *moving("lost")))
        if old_solarpds:
            old_store = os.path.join(work, "lost-old.db")
            show("3101bb4: move-in (copy)", run(old_solarpds, "move-in", old_store, *moving("lost")))

    if "many" in scenarios:
        n = int(os.environ.get("MANY", "3000"))
        print(f"many: {n} images in records of 100")
        did, token, refs = account("many", images=n)
        store = os.path.join(work, "many.db")
        old_store = os.path.join(work, "many-old.db")
        if old_solarpds and os.environ.get("OLD_FIRST"):
            show("3101bb4: move-in (copy)", run(old_solarpds, "move-in", old_store, *moving("many")))
        show("2fd00ba: move-in (copy)", run(solarpds, "move-in", store, *moving("many")))
        if old_solarpds and not os.environ.get("OLD_FIRST"):
            show("3101bb4: move-in (copy)", run(old_solarpds, "move-in", old_store, *moving("many")))
        show("2fd00ba: move-in (finish)",
             run(solarpds, "move-in", store, *moving("many"), "--token", code(did)))
        here = sqlite3.connect(store).execute(
            "SELECT count(*) FROM blob b JOIN account a ON a.id = b.account WHERE a.did = ?",
            (did,)).fetchone()[0]
        print(f"  blobs here: {here}; the directory names {named(did)}; here: {status_here(store, did)}")
finally:
    runner.kill()
    shutil.rmtree(work, ignore_errors=True)
