#!/usr/bin/env python3
"""show.py FILES : medians over the rounds, one table for each thing measured."""
import json, sys
from functools import reduce
from statistics import median
runs = {}
for f in sys.argv[1:]:
    for l in open(f):
        if l.startswith("{"): d = json.loads(l); runs.setdefault(d.get("as", d["name"]), []).append(d)
def m(v): v = [x for x in v if x is not None]; return median(v) if v else None
def f(x, p=0): return "-" if x is None else f"{x:.{p}f}"
def kb(x): return None if x is None else x / 1024
ops = []
for r in runs.values():
    for d in r:
        ops += [k for k in d["ops"] if k not in ops]
print("server          n fail| start cold/warm ms | MB fresh pss rss own  +helpers | after pss rss own  +helpers | idle: switches/s  cpu% | disk MB | lost (listed, signed, check) of each round")
for n, r in runs.items():
    g = lambda *k: m([reduce(lambda a, b: a.get(b) if isinstance(a, dict) else None, k, d) for d in r])
    lost = [tuple(None if d["posts"]["after"][w] is None else d["posts"]["before"][w] + d["posts"]["taken"] - d["posts"]["after"][w] for w in ("listed", "signed")) + (d["posts"]["after"]["check"],) for d in r if "posts" in d]
    s = g("idle", "seconds"); mem = lambda w: " ".join(f"{f(kb(g(w, k)), 1):>6}" for k in ("Pss", "VmRSS", "RssAnon")) + f"  {f(kb(g(w + '_helpers', 'Pss')), 1):>6}"
    print(f"{n:15}{len(r):2} {sum('failed' in d for d in r):3} | {f(g('start_cold_ms')):>5} {f(g('start_warm_ms')):>5} | {mem('fresh')} | {mem('after')} |", f"{f((g('idle', 'switches') + g('idle', 'helper_switches')) / s, 1):>7} {f(g('idle', 'cpu_ms') / s / 10, 3):>7}" if s else "      -       -", f"| {f(g('disk') / 1e6 if g('disk') else None, 1):>6} |", sorted(set(lost), key=str))
for k in ops:
    if k.startswith("warming"): continue
    print(f"== {k}\n   {'':15}  per s | p50 ms (least..most) | p99 | cpu ms each | disk KB each | KB answered | lag p50/p99")
    for n, r in runs.items():
        v = [d["ops"][k] for d in r if k in d["ops"]]; good = [x for x in v if "failed" not in x]
        if not v: continue
        if not good: print(f"   {n:15} FAILED {v[0]['failed'][:200]}"); continue
        q = lambda key: m([x.get(key) for x in good]); bad = {}
        for x in good:
            for s, c in x["statuses"].items():
                if s != "200": bad[s] = bad.get(s, 0) + c
        if len(good) < len(v): bad["runs failed"] = len(v) - len(good)
        p = [x["p50_ms"] for x in good]
        extra = [f"{f(q(a), b)} {w}" for a, b, w in (("hellos", 0, "new connections to the AppView"), ("beside_ok", 0, "written beside"), ("beside_p50_ms", 1, "ms each"), ("beside_refused", 0, "refused beside")) if q(a) is not None]
        print(f"   {n:15}{f(q('per_second')):>7} {f(q('p50_ms'), 2):>8} ({f(min(p), 2)}..{f(max(p), 2)}) {f(q('p99_ms'), 2):>8} {f(q('server_cpu_ms_each'), 3):>8} {f(kb(q('disk_each')), 1):>8} {f(kb(q('bytes_each')), 1):>8} {f(q('lag_p50_ms'), 1):>7}/{f(q('lag_p99_ms'), 1)}", *extra, bad or "", [e for x in good for e in x["errors"]][:2] or "")
