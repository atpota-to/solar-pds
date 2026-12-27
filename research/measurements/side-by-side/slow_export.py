#!/usr/bin/env python3
"""An account's export taken at a home connection's speed, about 10 Mbit/s: once with nobody
posting, and twice with one post by the same account when 2 MB have come. Is what comes whole?
netns.sh python3 slow_export.py NAME"""
import http.client, json, os, shutil, socket, subprocess, sys, tempfile, time
from common import *
name = sys.argv[1]
A = adapter(name); port = 2583; snap = os.path.join(HERE, "snap", name)
work = tempfile.mkdtemp(prefix=f"export-{name}-", dir=os.path.join(HERE, "work"))
shutil.copytree(snap + "/state", work + "/state", symlinks=True); shutil.copy(snap + "/plc.jsonl", work)
plc = start_plc(work); proc = None


def export(did, token, posts):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=60); c.connect()
    c.sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 65536)
    c.request("GET", "/xrpc/com.atproto.sync.getRepo?did=" + did, headers={"Host": HOST})
    r = c.getresponse(); got = b""; end = "to the end"; wrote = None
    try:
        while piece := r.read(62500):
            got += piece; time.sleep(0.05)
            if posts and wrote is None and len(got) > 2_000_000:
                wrote = call(port, "POST", "com.atproto.repo.createRecord", token=token, body={"repo": did, "collection": "app.bsky.feed.post", "record": post(posts)})[0]
    except (http.client.HTTPException, OSError) as e: end = "broken off, " + type(e).__name__
    c.close()
    with open(work + "/export.car", "wb") as f: f.write(got)
    good = subprocess.run([os.path.join(BIN, "repocheck"), work + "/export.car"], capture_output=True).returncode == 0
    return {"post": wrote, "status": r.status, "bytes": len(got), "came": end, "whole": good}


try:
    proc = A.start(work + "/state", port, PLC, None, work + "/server.log")
    who = json.load(open(snap + "/people.json"))["People"][0]; token = enter(A, port, who["Handle"])
    for posts in (0, 70001, 70002): print(json.dumps({"name": name} | export(who["Did"], token, posts)), flush=True)
finally:
    stop_all(A, proc); stop(plc); shutil.rmtree(work, ignore_errors=True)
