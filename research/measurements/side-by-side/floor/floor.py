#!/usr/bin/env python3
"""What pdsload says of a plain server that does nothing (main.go here), to hold the others against.
Run it as: ../netns.sh python3 floor.py, with pdsload in ../bin and the server built as ./floor."""
import json, os, subprocess, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__))
V1 = os.path.isdir("/sys/fs/cgroup/cpuacct")
CG = "/sys/fs/cgroup/cpuacct/floor" if V1 else "/sys/fs/cgroup/floor"; os.makedirs(CG, exist_ok=True)
people = tempfile.NamedTemporaryFile("w", suffix=".json")
json.dump({"People": [{"Did": "did:plc:a", "Handle": "u", "Token": "t"}], "Keys": [], "Blob": "b"}, people); people.flush()


def used():
    w = open(CG + ("/cpuacct.usage" if V1 else "/cpu.stat")).read().split(); return int(w[0]) / 1e6 if V1 else int(w[1]) / 1e3


for what, size, load, times in (("100 B, c1", 100, ["-c", 1, "-d", "2s", "-warm", 100], 3), ("356 B, c8", 356, ["-c", 8, "-d", "2s", "-warm", 50], 2),
                                ("35 KB, c1", 35182, ["-c", 1, "-d", "1s", "-warm", 50], 2), ("1 MB, c1", 1000008, ["-c", 1, "-d", "2s"], 3),
                                ("6.2 MB, c1", 6237279, ["-c", 1, "-d", "2s"], 3)):
    server = subprocess.Popen(["taskset", "-c", "0-1", HERE + "/floor", "-body", str(size)]); time.sleep(.3)
    open(CG + "/cgroup.procs", "w").write(str(server.pid))
    try:
        for _ in range(times):
            before = used()
            r = subprocess.run(["taskset", "-c", "2-3", HERE + "/../bin/pdsload", "-in", people.name, "-pids", str(server.pid), "-op", "health", *map(str, load)], capture_output=True, text=True)
            d = json.loads(r.stdout); each = (used() - before) / (d["ok"] + d["warmed"])
            print(f"nothing, {what:12} /s {d['per_second']:8.1f}  p50 {d['p50_ms']:.3f}  p99 {d['p99_ms']:.3f}  cpu ms each {each:.3f}", flush=True)
    finally: server.terminate(); server.wait()
