#!/usr/bin/env python3
"""Fills a server with the same records as every other, through its public API, and keeps the
folder: snap/NAME. Run it as: netns.sh python3 seed.py NAME [records]"""
import hashlib, json, os, shutil, sys, time
from common import *

ALPHABET = "234567abcdefghijklmnopqrstuvwxyz"
def tid(micros, clock=7):
    n = (micros << 10) | clock
    return "".join(ALPHABET[(n >> (5 * i)) & 31] for i in range(12, -1, -1))
def cid(n):
    raw = b"\x01\x71\x12\x20" + hashlib.sha256(str(n).encode()).digest()
    return "b" + base64.b32encode(raw).decode().lower().rstrip("=")
def did(n):
    return "did:plc:" + base64.b32encode(hashlib.sha256(b"did%d" % n).digest()).decode().lower()[:24]
def record(n):
    """Seven posts in ten, a quarter likes, the rest follows: (collection, key, value)."""
    t = 1_780_000_000 + n * 37
    at = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(t)); k = tid(t * 1_000_000)
    if n % 20 < 14: return "app.bsky.feed.post", k, post(n)
    if n % 20 < 19: return "app.bsky.feed.like", k, {"$type": "app.bsky.feed.like", "subject": {"uri": f"at://{did(n % 400)}/app.bsky.feed.post/{tid((t - 9000) * 1_000_000)}", "cid": cid(n)}, "createdAt": at}
    return "app.bsky.graph.follow", k, {"$type": "app.bsky.graph.follow", "subject": did(n), "createdAt": at}

def main():
    name, records = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 20000
    A = adapter(name); port = 2583
    folder = os.path.join(HERE, "snap", name); shutil.rmtree(folder, ignore_errors=True); os.makedirs(folder + "/state")
    state, log = folder + "/state", folder + "/server.log"
    plc = start_plc(folder); proc = None; restarts = 0
    try:
        people = A.prepare(state, port, PLC, [f"user{i}.pds.bench.test" for i in range(1 if A.MAX_ACCOUNTS == 1 else 9)], PASSWORD)
        proc = A.start(state, port, PLC, None, log)
        for p in people: p["token"] = enter(A, port, p["handle"])
        def write(p, some):
            nonlocal proc, restarts
            body = {"repo": p["did"], "writes": [{"$type": "com.atproto.repo.applyWrites#create", "collection": c, "rkey": k, "value": v} for c, k, v in some]}
            for _ in range(4):
                status, _, out = call(port, "POST", "com.atproto.repo.applyWrites", body=body, token=p["token"])
                if status == 200: return
                if status == 429 or (name == "pegasus" and status == 500):  # its points for the hour are used up, and it counts them in memory
                    stop_all(A, proc); proc = A.start(state, port, PLC, None, log); restarts += 1
                elif status in (400, 401) and b"oken" in out: p["token"] = enter(A, port, p["handle"])
                else: break
            raise SystemExit(f"applyWrites: {status} {out[:400]!r}")
        keys, began = [], time.monotonic(); spent = 0
        for at in range(0, records, 200):
            some = [record(n) for n in range(at, min(at + 200, records))]
            t = time.monotonic(); write(people[0], some); spent += time.monotonic() - t; keys += [(c, k) for c, k, _ in some]
        first = time.monotonic() - began
        for i, p in enumerate(people[1:], 1):
            for at in range(0, 1000, 200): write(p, [record(1_000_000 * i + n) for n in range(at, at + 200)])
        blob = b"\x89PNG\r\n\x1a\n" + bytes((i * 7919 + (i >> 8) * 31) & 255 for i in range(1_000_000))
        b = ask(port, "POST", "com.atproto.repo.uploadBlob", raw=blob, ctype="image/png", token=people[0]["token"])["blob"]
        r = post(records); r["embed"] = {"$type": "app.bsky.embed.images", "images": [{"alt": "", "image": b}]}
        ask(port, "POST", "com.atproto.repo.createRecord", body={"repo": people[0]["did"], "collection": "app.bsky.feed.post", "record": r}, token=people[0]["token"])
        # The same is there as at every other.
        status, _, car = call(port, "GET", "com.atproto.sync.getRepo", params={"did": people[0]["did"]}); assert status == 200, status
        listed, cursor = 0, None
        while True:
            q = {"repo": people[0]["did"], "collection": "app.bsky.feed.post", "limit": 100} | ({"cursor": cursor} if cursor else {})
            page = ask(port, "GET", "com.atproto.repo.listRecords", params=q); listed += len(page["records"]); cursor = page.get("cursor")
            if not cursor or not page["records"]: break
    finally:
        stop_all(A, proc)
        stop(plc)
    size = sum(os.path.getsize(os.path.join(d, f)) for d, _, fs in os.walk(state) for f in fs)
    info = {"name": name, "version": A.VERSION, "records": records, "accounts": len(people), "seed_seconds": first, "in_writes": spent, "restarts": restarts,
            "export_bytes": len(car), "listed_posts": listed, "state_bytes": size, "state_disk_bytes": int(os.popen(f"du -s --block-size=1 {state}").read().split()[0])}
    json.dump({"People": [{"Did": p["did"], "Handle": p["handle"]} for p in people], "Keys": [{"C": c, "R": k} for c, k in keys], "Blob": b["ref"]["$link"]}, open(folder + "/people.json", "w"))
    json.dump(info, open(folder + "/info.json", "w"), indent=1); open(folder + "/export.car", "wb").write(car); print(json.dumps(info))
main()
