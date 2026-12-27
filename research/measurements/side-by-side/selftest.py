#!/usr/bin/env python3
"""Does everything once that is to be measured. Run it as: netns.sh python3 selftest.py NAME"""
import os, shutil, sys, tempfile, time, json, traceback
from common import *
name = sys.argv[1]; A = adapter(name)
folder = tempfile.mkdtemp(prefix=f"selftest-{name}-", dir=os.path.join(HERE, "work")); bad = 0
state = os.path.join(folder, "state"); os.mkdir(state)
def step(what, f):
    global bad
    t = time.monotonic()
    try: r = f(); print(f"ok   {what} ({(time.monotonic()-t)*1000:.1f} ms) {r if isinstance(r,(str,int)) else ''}")
    except BaseException as e: bad += 1; print(f"FAIL {what}: {type(e).__name__} {str(e)[:400]}"); r = None
    return r
plc = start_plc(folder); proc = None; port = 2583
try:
    many = 1 if A.MAX_ACCOUNTS == 1 else 3
    people = A.prepare(state, port, PLC, [f"user{i}.pds.bench.test" for i in range(many)], PASSWORD)
    print("accounts", json.dumps(people)); assert len(people) == many
    proc = A.start(state, port, PLC, None, os.path.join(folder, "server.log"))
    print("pid", proc.pid, os.readlink(f"/proc/{proc.pid}/exe"))
    for p in people: p["token"] = step("sign in", lambda: enter(A, port, p["handle"]))
    did, token = people[0]["did"], people[0]["token"]
    W = lambda nsid, body: ask(port, "POST", nsid, body=body, token=token)
    fire = step("firehose opens", lambda: Firehose(port)); C = "app.bsky.feed.post"
    made = step("createRecord", lambda: W("com.atproto.repo.createRecord", {"repo": did, "collection": C, "record": post(1)}))
    rkey = made["uri"].split("/")[-1]
    step("firehose brings it", lambda: (fire.until(f"{C}/{rkey}".encode()), "came")[1])
    step("getRecord", lambda: ask(port, "GET", "com.atproto.repo.getRecord", params={"repo": did, "collection": C, "rkey": rkey})["value"]["text"])
    step("sync.getRecord", lambda: len(ask(port, "GET", "com.atproto.sync.getRecord", params={"did": did, "collection": C, "rkey": rkey})))
    step("applyWrites of 200", lambda: W("com.atproto.repo.applyWrites", {"repo": did, "writes": [{"$type": "com.atproto.repo.applyWrites#create", "collection": C, "rkey": f"3kbench{i:06d}".replace("0","a").replace("1","b").replace("8","c").replace("9","d")[:13], "value": post(i)} for i in range(2, 202)]}) and "taken")
    step("listRecords of 100", lambda: len(ask(port, "GET", "com.atproto.repo.listRecords", params={"repo": did, "collection": C, "limit": 100})["records"]))
    step("putRecord", lambda: W("com.atproto.repo.putRecord", {"repo": did, "collection": "app.bsky.actor.profile", "rkey": "self", "record": {"$type": "app.bsky.actor.profile", "displayName": "Bench"}}) and "taken")
    step("deleteRecord", lambda: W("com.atproto.repo.deleteRecord", {"repo": did, "collection": C, "rkey": rkey}) is not None and "taken")
    step("getRepo", lambda: len(ask(port, "GET", "com.atproto.sync.getRepo", params={"did": did})))
    step("getLatestCommit", lambda: ask(port, "GET", "com.atproto.sync.getLatestCommit", params={"did": did})["rev"])
    step("getSession", lambda: ask(port, "GET", "com.atproto.server.getSession", token=token)["did"])
    img = b"\x89PNG\r\n\x1a\n" + os.urandom(500_000)
    blob = step("uploadBlob of 500 KB", lambda: ask(port, "POST", "com.atproto.repo.uploadBlob", raw=img, ctype="image/png", token=token)["blob"])
    if isinstance(blob, dict):
        r = post(3); r["embed"] = {"$type": "app.bsky.embed.images", "images": [{"alt": "", "image": blob}]}
        step("a post with it", lambda: W("com.atproto.repo.createRecord", {"repo": did, "collection": C, "record": r}) and "taken")
        step("getBlob", lambda: "same" if ask(port, "GET", "com.atproto.sync.getBlob", params={"did": did, "cid": blob["ref"]["$link"]}) == img else 1/0)
    step("1,000 more creates are let in at once or a limit is named", lambda: next((f"refused after {i}" for i in range(1000) if call(port, "POST", "com.atproto.repo.createRecord", body={"repo": did, "collection": C, "record": post(i)}, token=token)[0] != 200), "all 1000"))
    fire and fire.close(); stop_all(A, proc)
    proc = A.start(state, port, PLC, "0-1", os.path.join(folder, "server.log"))
    step("after a restart the profile is there", lambda: ask(port, "GET", "com.atproto.repo.getRecord", params={"repo": did, "collection": "app.bsky.actor.profile", "rkey": "self"})["value"]["displayName"])
    step("pinned to processors", lambda: str(os.sched_getaffinity(proc.pid)) if os.sched_getaffinity(proc.pid) == {0, 1} else 1/0)
except BaseException: bad += 1; traceback.print_exc()
finally:
    stop_all(A, proc)
    stop(plc)
print("FAILED" if bad else "ALL GOOD", bad, "log:", folder)
sys.exit(1 if bad else 0)
