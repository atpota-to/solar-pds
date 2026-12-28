#!/usr/bin/env python3
"""An account's export taken at a home connection's speed, about 10 Mbit/s: once with nobody
posting, and twice with one post by the same account when 2 MB have come. Is what comes whole?
With "busy" after the name, twice with fifty posts a second all the while, or as many as it takes.
netns.sh python3 slow_export.py NAME [busy]"""
import http.client, json, os, shutil, socket, subprocess, sys, tempfile, threading, time
from common import *
name = sys.argv[1]; busy = sys.argv[2:] == ["busy"]
A = adapter(name); port = 2583; snap = os.path.join(HERE, "snap", name)
work = tempfile.mkdtemp(prefix=f"export-{name}-", dir=os.path.join(HERE, "work"))
shutil.copytree(snap + "/state", work + "/state", symlinks=True); shutil.copy(snap + "/plc.jsonl", work)
plc = start_plc(work); proc = None


def write(did, token, n):
    return call(port, "POST", "com.atproto.repo.createRecord", token=token, body={"repo": did, "collection": "app.bsky.feed.post", "record": post(n)})[0]


def writer(did, token, n, over, answers):
    while not over.is_set():
        began = time.monotonic(); n += 1; status = str(write(did, token, n)); answers[status] = answers.get(status, 0) + 1
        over.wait(max(0, began + 0.02 - time.monotonic()))


def export(did, token, posts):
    over, answers = threading.Event(), {}
    if busy: w = threading.Thread(target=writer, args=(did, token, posts, over, answers)); w.start(); posts = 0
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=60); c.connect()
    c.sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 65536)
    c.request("GET", "/xrpc/com.atproto.sync.getRepo?did=" + did, headers={"Host": HOST})
    r = c.getresponse(); got = b""; end = "to the end"; wrote = None
    try:
        while piece := r.read(62500):
            got += piece; time.sleep(0.05)
            if posts and wrote is None and len(got) > 2_000_000:
                wrote = write(did, token, posts)
    except (http.client.HTTPException, OSError) as e: end = "broken off, " + type(e).__name__
    c.close(); over.set()
    if busy: w.join(); wrote = answers
    with open(work + "/export.car", "wb") as f: f.write(got)
    good = subprocess.run([os.path.join(BIN, "repocheck"), work + "/export.car"], capture_output=True).returncode == 0
    return {"post": wrote, "status": r.status, "bytes": len(got), "came": end, "whole": good}


try:
    proc = A.start(work + "/state", port, PLC, None, work + "/server.log")
    who = json.load(open(snap + "/people.json"))["People"][0]; token = enter(A, port, who["Handle"])
    for posts in (70000, 80000) if busy else (0, 70001, 70002): print(json.dumps({"name": name} | export(who["Did"], token, posts)), flush=True)
finally:
    stop_all(A, proc); stop(plc); shutil.rmtree(work, ignore_errors=True)
