#!/usr/bin/env python3
"""Print a markdown table from results/*.json (order = run-all.sh order, extras appended)."""
import glob, json, os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
order = []
for name in ("run-all.sh", "run-extra.sh"):
    p = os.path.join(HERE, name)
    if os.path.exists(p):
        for line in open(p):
            f = line.split()
            if f and f[0] == "m":
                order.append(f[1])
rows = {}
for p in glob.glob(os.path.join(HERE, "results", "*.json")):
    r = json.load(open(p))
    rows[r["name"]] = r
names = [n for n in order if n in rows] + sorted(n for n in rows if n not in order)


def size_of(cmd):
    exe = cmd[0]
    if exe in ("node", "bun"):
        import shutil
        exe = os.path.realpath(shutil.which(exe))
    else:
        exe = os.path.join(HERE, exe)
    return os.path.getsize(exe)


print("| variant | binary (bytes) | RSS start kB | RSS after 1k kB | HWM kB | anon RSS after 1k kB | threads start/after | idle window s | vol ctx sw | nonvol ctx sw | on-CPU ms in window | syscalls completed in 20 s strace |")
print("|---|---|---|---|---|---|---|---|---|---|---|---|")
for n in names:
    r = rows[n]
    s, k, i = r["startup"], r["after1k"], r["idle"]
    sc = r.get("idle_syscalls", {})
    calls = sc.get("calls")
    if calls is None:
        sct = "n/a"
    elif not calls:
        sct = "0"
    else:
        top = sorted(calls.items(), key=lambda x: -x[1])[:4]
        sct = f"{sum(calls.values())} (" + ", ".join(f"{a} {b}" for a, b in top) + ")"
    print(f"| {n} | {size_of(r['cmd']):,} | {s['VmRSS']:,} | {k['VmRSS']:,} | {k['VmHWM']:,} | {k.get('RssAnon', 0):,} | "
          f"{s['Threads']}/{k['Threads']} | {i['secs']} | {i['vol']} | {i['nonvol']} | {i['run_us']/1000:.2f} | {sct} |")
