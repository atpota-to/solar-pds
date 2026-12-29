#!/usr/bin/env python3
"""One round of one server, from a fresh copy of its folder. Prints one line of JSON.
netns.sh python3 round.py NAME [--quick] [--server-cpus 0-1] [--idle 20] [--sync-ms 10] [--quiet LANE [--readers 4] [--ping 30] [--rest-only]]
With --sync-ms every forced write to the disk (fsync, fdatasync) takes that much longer (slowsync/slowsync.c), and only writes
are measured, and reads beside them.
With --quiet it is what a small server does all day: requests that come one by one, half a second apart, and then, after three
minutes (two with --rest-only), --idle seconds of rest. Several can be run at once: after the warm-up only one of each LANE is
asked anything at a time. The firehose has one reader then, or as many as --readers says, and with --ping each of them pings
the server that often, in seconds, as Bluesky's relay does every thirty. With --rest-only the single requests are left out."""
import fcntl, glob, json, os, shutil, subprocess, sys, tempfile, threading, time
from common import *

def opt(name, default): return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else default
name = sys.argv[1]; quick = "--quick" in sys.argv; idle = int(opt("--idle", "20")); cpus = opt("--server-cpus", "0-1"); LOAD = "2-3"
slow = float(opt("--sync-ms", "0")); quiet = opt("--quiet", "")
A = adapter(name); port = 2583; snap = os.path.join(HERE, "snap", name)
# A group for the server and all it starts, whose processor time the kernel adds up.
V1 = os.path.isdir("/sys/fs/cgroup/cpuacct")
CG = ("/sys/fs/cgroup/cpuacct/" if V1 else "/sys/fs/cgroup/") + ("quiet-" + name if quiet else "bench"); os.makedirs(CG, exist_ok=True)
BESIDE = CG + "/beside" if quiet else CG; os.makedirs(BESIDE, exist_ok=True)  # counted in the group above it too
USED = CG + ("/cpuacct.usage" if V1 else "/cpu.stat")
LEAST = {"getRecord": 200, "proof": 300, "firstPage": 20000, "getBlob": 1_000_000}
# An export that is much shorter than the one seed.py got is not whole.
LEAST["getRepo"] = os.path.getsize(snap + "/export.car") * 9 // 10
work = tempfile.mkdtemp(prefix=f"round-{name}-", dir=os.path.join(HERE, "work")); state = work + "/state"

def memory(pids):
    out = {}
    for pid in pids:
        for file, keys in (("status", ("VmRSS", "RssAnon", "VmHWM", "Threads")), ("smaps_rollup", ("Pss", "Private_Dirty"))):
            try:
                for line in open(f"/proc/{pid}/{file}"):
                    k, _, v = line.partition(":")
                    if k in keys: out[k] = out.get(k, 0) + int(v.split()[0])
            except OSError: pass
    return out
def switches(pids):
    out = {}
    for pid in pids:
        for f in glob.glob(f"/proc/{pid}/task/*/status"):
            try: out[f] = sum(int(l.split()[1]) for l in open(f) if "ctxt_switches" in l)
            except OSError: pass
    return out
def more(new, old):
    """Of threads that are there both times, or have come since."""
    return sum(n - old.get(f, 0) for f, n in new.items())
def used(file=USED):
    """Milliseconds of processor time so far."""
    w = open(file).read().split(); return int(w[0]) / 1e6 if V1 else int(w[1]) / 1e3
def sectors():
    """Bytes that the disk was given, by anybody: the machine has to be alone. write_bytes in /proc/PID/io
    counts whole folios of the page cache, up to 30 times what is written."""
    os.sync(); d = os.stat(HERE).st_dev; return int(open(f"/sys/dev/block/{os.major(d)}:{os.minor(d)}/stat").read().split()[6]) * 512

def steal():
    """Hundredths of a second that the machine under this one took from it, and all there were."""
    v = [int(x) for x in open("/proc/stat").readline().split()[1:]]; return v[7], sum(v[:8])
stolen = steal()
out = {"name": name, "version": A.VERSION, "at": time.time(), "ops": {}}
shutil.copytree(snap + "/state", state, symlinks=True); shutil.copy(snap + "/plc.jsonl", work)
os.sync()
try: open("/proc/sys/vm/drop_caches", "w").write("3\n"); out["dropped"] = True
except OSError: out["dropped"] = False
# The AppView that a timeline is asked of is pdsload itself. Each server is told so by its own setting for
# it: arguments, or variables. Cocoon (server/handle_proxy.go, origin) and rsky ("Invalid service url") take
# none but at https, so they have none here; of the others that are not named nobody has looked.
VIEW = "100.64.0.1:2590" if name == "millipds" else "127.0.0.1:2590"; VIEW_DID = "did:web:api.bsky.app"
SEEN = {"ours": ["--service", f"{VIEW_DID}#bsky_appview=http://{VIEW}"], "vlpds": ["--appview", f"http://{VIEW},{VIEW_DID}"],
        "reference": {"PDS_BSKY_APP_VIEW_URL": "http://" + VIEW, "PDS_BSKY_APP_VIEW_DID": VIEW_DID},
        "zds": {"ZDS_PROXY_SERVICE_URL": "http://" + VIEW}, "pdsjs": {}, "millipds": {}}  # millipds has it in its database, from its adapter
if name == "pdsjs":  # its settings are lines of the program that starts it
    t = open(state + "/serve.mjs").read(); u = t.replace("  plcUrl:", f'  appviewUrl: "http://{VIEW}", appviewDid: "{VIEW_DID}",\n  plcUrl:'); assert t != u; open(state + "/serve.mjs", "w").write(u)
slowing = False
plain = subprocess.Popen.__init__
def under(self, args, *rest, **more):
    # Every adapter starts its programs through taskset.
    if isinstance(args, list) and os.path.basename(args[0]) == "taskset":
        told = SEEN.get(name)
        if isinstance(told, list) and any(os.path.basename(a) in ("solarpds", "vlpds") for a in args[:4]): args = args + told
        if isinstance(told, dict) and more.get("env"): more["env"] = more["env"] | told
        if slowing: args = [os.path.join(BIN, "slowsync"), str(int(slow * 1000)), "/usr/bin/taskset"] + args[1:]
    plain(self, args, *rest, **more)
subprocess.Popen.__init__ = under
def slowly(on):
    global slowing; slowing = bool(on and slow)
plc = start_plc(work, LOAD); proc = None; slowly(True)
try:
    t = time.monotonic(); proc = A.start(state, port, PLC, cpus, work + "/server.log"); out["start_cold_ms"] = (time.monotonic() - t) * 1000
    time.sleep(1); stop_all(A, proc); slowly(True)
    t = time.monotonic(); proc = A.start(state, port, PLC, cpus, work + "/server.log"); out["start_warm_ms"] = (time.monotonic() - t) * 1000
    slowly(False); server = family([proc.pid])
    beside = lambda: [p for h in A.HELPERS for p in family([h.pid])] if getattr(A, "HELPERS", []) else []
    for p in server: open(CG + "/cgroup.procs", "w").write(str(p))
    for p in beside(): open(BESIDE + "/cgroup.procs", "w").write(str(p))
    time.sleep(4); out["fresh"] = memory(server); out["fresh_helpers"] = memory(beside()); out["processes"] = [len(server), len(beside())]
    d = json.load(open(snap + "/people.json"))
    t = time.monotonic()
    for p in d["People"]: p["Token"] = enter(A, port, p["Handle"])
    out["sign_in_ms"] = (time.monotonic() - t) * 1000 / len(d["People"])
    json.dump(d, open(work + "/people.json", "w"))
    def load(label, *args):
        args += ("-cpu", USED, "-least", LEAST["getRepo"] // 5 if "-gzip" in args else LEAST.get(args[1], 0)); disk = sectors()
        r = subprocess.run(["taskset", "-c", LOAD, os.path.join(BIN, "pdsload"), "-in", work + "/people.json", "-pids", ",".join(map(str, server + beside())), *map(str, args)], capture_output=True, text=True)
        out["ops"][label] = json.loads(r.stdout) if r.returncode == 0 and r.stdout else {"failed": (r.stderr or r.stdout)[-300:]}
        o = out["ops"][label]; disk = sectors() - disk
        if "ok" in o: o["disk_each"] = disk / max(o["ok"] + o["warmed"] + o.get("beside_ok", 0), 1)
        return o
    s = "1s" if quick else "3s"; many = len(d["People"]) > 1
    def posts():
        """How many records the first account has: in the listing of its posts, and in the tree of
        its export, which repocheck reads and holds against every hash."""
        n, cursor, walked = 0, None, []
        while True:
            page = ask(port, "GET", "com.atproto.repo.listRecords", params={"repo": d["People"][0]["Did"], "collection": "app.bsky.feed.post", "limit": 100} | ({"cursor": cursor} if cursor else {}))
            n += len(page["records"]); cursor = page.get("cursor")
            if not cursor or not page["records"] or cursor in walked: break
            walked.append(cursor)
        status, _, car = call(port, "GET", "com.atproto.sync.getRepo", params={"did": d["People"][0]["Did"]})
        open(work + "/export.car", "wb").write(car)
        r = subprocess.run([os.path.join(BIN, "repocheck"), work + "/export.car"], capture_output=True, text=True)
        found = [l.split()[1] for l in r.stdout.splitlines() if l.startswith("  records ")]
        return {"listed": n, "signed": int(found[0]) if found else None, "check": r.returncode, "why": r.stderr[-200:]}
    def together(seconds):
        """A hundred records a second are asked for, alone and while somebody else posts one after the other."""
        load("reads alone", "-op", "getRecord", "-c", 8, "-rate", 100, "-d", "4s", "-warm", 20)
        load("reads beside writes", "-op", "getRecord", "-c", 8, "-rate", 100, "-d", seconds, "-warm", 20, "-beside", -1, "-from", 30000)
    only = "--rest-only" in sys.argv; readers = int(opt("--readers", "1")); ping = float(opt("--ping", "0"))
    if quiet: load("warming", "-op", "getRecord", "-c", 2, "-d", "2s"); load("warming2", "-op", "firstPage", "-c", 2, "-d", "1s")
    if quiet and not only:
        with open(os.path.join(HERE, "work", "lane-" + quiet), "w") as lane:
            fcntl.flock(lane, fcntl.LOCK_EX)
            alone = ("-c", 1, "-pause", "500ms", "-most", "60s", "-warm", 3)
            for op, n in (("getRecord", 40), ("firstPage", 20), ("proof", 20), ("getSession", 20), ("getBlob", 20), ("uploadBlob", 8), ("createRecord", 30)):
                load(op, "-op", op, "-n", n, *alone, *(("-from", 70000) if op == "createRecord" else ()))
            if name in SEEN: load("timeline", "-op", "proxied", "-n", 20, *alone, "-appview", VIEW, "-hello", "60ms", "-think", "30ms")
    if quiet:
        # A reader of the firehose as a relay is one: it answers when it is asked whether it is still there, asks that itself if
        # it is told to, and comes back when it is dropped.
        dropped = []; pings = [0, 0]  # sent, answered
        def read(place):
            due = time.monotonic() + ping * (place + 1) / readers
            while True:
                try:
                    fire = Firehose(port)
                    while True:
                        if ping and time.monotonic() >= due: fire.s.sendall(bytes([0x89, 0x80, 0, 0, 0, 0])); pings[0] += 1; due += ping
                        fire.s.settimeout(max(due - time.monotonic(), 0.01) if ping else None)
                        try:
                            fire._need(2); op, n = fire.buf[0] & 15, fire.buf[1] & 127; at = 2 if n < 126 else 4 if n == 126 else 10
                            fire._need(at); n = n if n < 126 else int.from_bytes(fire.buf[2:at], "big"); fire._need(at + n)
                        except TimeoutError: continue
                        body, fire.buf = fire.buf[at:at + n], fire.buf[at + n:]
                        if op == 9: fire.s.sendall(bytes([0x8a, 0x80 | len(body), 0, 0, 0, 0]) + body)
                        if op == 10: pings[1] += 1
                        if op == 8: raise RuntimeError("closed")
                except Exception as e: dropped.append([time.time(), str(e)[:80]]); time.sleep(5)
        for place in range(readers): threading.Thread(target=read, args=(place,), daemon=True).start()
        time.sleep(120 if only else 180); of = USED.replace(CG, BESIDE); began = time.monotonic(); at, both, side = began, used(), used(of); sw, hw = switches(server), switches(beside())
        out["rest"] = []  # of every five seconds: how long they were, milliseconds of processor time of all and of what runs beside, switches of the server and beside it
        while at < began + idle:
            time.sleep(5); now, b, s2, w, x = time.monotonic(), used(), used(of), switches(server), switches(beside())
            out["rest"].append([round(now - at, 3), round(b - both, 4), round(s2 - side, 4), more(w, sw), more(x, hw)]); at, both, side, sw, hw = now, b, s2, w, x
        out["dropped_reader"] = dropped; out["after"] = memory(server); out["after_helpers"] = memory(beside())
        out |= {"readers": readers, "ping_every": ping, "pings": pings}
        print(json.dumps(out)); raise SystemExit
    if slow:
        load("createRecord c1", "-op", "createRecord", "-c", 1, "-n", 40, "-warm", 5, "-from", 0)
        if many: load("createRecord c8 people8", "-op", "createRecord", "-c", 8, "-spread", "-n", 160, "-warm", 5, "-from", 20000)
        together("6s")
        print(json.dumps(out | {"sync_ms": slow})); raise SystemExit
    load("warming", "-op", "getRecord", "-c", 4, "-d", s); load("warming2", "-op", "proof", "-c", 4, "-d", "1s"); load("warming3", "-op", "firstPage", "-c", 4, "-d", "1s")
    load("health c1", "-op", "health", "-c", 1, "-d", "2s", "-warm", 100)
    for op in ("getRecord", "firstPage", "proof"):
        for c in (1, 8): load(f"{op} c{c}", "-op", op, "-c", c, "-d", s, "-warm", 20)
    load("getSession c1", "-op", "getSession", "-c", 1, "-d", "2s", "-warm", 50)
    # An export as a relay gets it, after something was written; and the same one again, which zds has kept.
    fresh = []
    for i in range(5):
        load("a post", "-op", "createRecord", "-c", 1, "-n", 1, "-from", 40000 + i); fresh.append(load("getRepo after a post", "-op", "getRepo", "-c", 1, "-n", 1))
    fresh = [x for x in fresh if "p50_ms" in x and x["ok"]]
    if fresh: out["ops"]["getRepo after a post"] = sorted(fresh, key=lambda x: x["p50_ms"])[len(fresh) // 2]
    out["ops"].pop("a post")
    load("getRepo the same again", "-op", "getRepo", "-c", 1, "-d", s, "-warm", 1)
    load("getBlob c1", "-op", "getBlob", "-c", 1, "-d", "2s", "-warm", 5)
    out["read"] = memory(server); before = posts()
    load("uploadBlob c1", "-op", "uploadBlob", "-c", 1, "-n", 20, "-warm", 2)
    load("createRecord c1", "-op", "createRecord", "-c", 1, "-n", 60 if quick else 200, "-warm", 30, "-lag", "-from", 0)
    load("createRecord c8", "-op", "createRecord", "-c", 8, "-n", 80 if quick else 400, "-warm", 5, "-from", 10000)
    out["posts"] = {"before": before, "after": posts(), "taken": sum(out["ops"][k].get("ok", 0) + out["ops"][k].get("warmed", 0) for k in ("createRecord c1", "createRecord c8"))}
    if many: load("createRecord c8 people8", "-op", "createRecord", "-c", 8, "-spread", "-n", 160 if quick else 800, "-warm", 5, "-from", 20000)
    if many: load("createRecord c32 people8", "-op", "createRecord", "-c", 32, "-spread", "-n", 160 if quick else 800, "-warm", 2, "-from", 50000)
    time.sleep(5); out["after"] = memory(server); out["after_helpers"] = memory(beside())
    out["disk"] = int(os.popen(f"du -s --block-size=1 {state}").read().split()[0])
    fire = Firehose(port); time.sleep(3)
    helpers = beside(); a, h, b = switches(server), switches(helpers), used(); time.sleep(idle); b = used() - b
    out["idle"] = {"seconds": idle, "switches": more(switches(server), a), "helper_switches": more(switches(helpers), h), "cpu_ms": b}  # of both
    fire.close()
    load("createRecord now and then", "-op", "createRecord", "-c", 1, "-n", 12, "-warm", 2, "-pause", "700ms", "-lag", "-from", 60000)
    together("2s")  # not longer: one account may write 1,666 records in an hour at ours
    if name in SEEN:
        for c, n in ((1, 40), (8, 240)): load(f"timeline c{c}", "-op", "proxied", "-c", c, "-n", n, "-warm", 3, "-appview", VIEW, "-hello", "60ms", "-think", "30ms")
    load("getRepo c8 gzip", "-op", "getRepo", "-c", 8, "-d", s, "-gzip")
    t = time.monotonic(); stop_all(A, proc); out["stop_ms"] = (time.monotonic() - t) * 1000
finally:
    stop_all(A, proc)
    stop(plc); out["log_bytes"] = os.path.getsize(work + "/server.log") if os.path.exists(work + "/server.log") else 0
    shutil.rmtree(work, ignore_errors=True)
    if quiet:
        for g in (BESIDE, CG):
            try: os.rmdir(g)
            except OSError: pass
a, b = steal(); out["stolen"] = (a - stolen[0]) / max(b - stolen[1], 1); out["took_s"] = time.time() - out["at"]
print(json.dumps(out))
