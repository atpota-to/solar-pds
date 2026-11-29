#!/usr/bin/env python3
"""Measure one server variant.

usage: measure.py NAME PORT [--env K=V ...] -- CMD [ARGS...]

Protocol (all on loopback, x86_64 host):
  1. start CMD with PORT/DB env, wait until GET /health answers 200
  2. settle 3 s, sample /proc/PID/status              -> "startup"
  3. 1000 x GET /health, 8 client threads, one TCP connection per request
  4. settle 15 s, sample again                         -> "after1k"
  5. 60 s with no traffic: delta of voluntary+nonvoluntary context switches,
     timeslices and on-CPU ns summed over /proc/PID/task/*    -> "idle60"
  6. optional: strace -f -c for 20 s to list the syscalls made while idle
Writes one JSON line to results/NAME.json and prints a summary.
"""
import http.client, json, os, subprocess, sys, threading, time

IDLE_SECS = int(os.environ.get("IDLE_SECS", "60"))
STRACE_SECS = int(os.environ.get("STRACE_SECS", "20"))
HEALTH_PATH = os.environ.get("HEALTH_PATH", "/health")
SETTLE_SECS = int(os.environ.get("SETTLE_SECS", "15"))
HERE = os.path.dirname(os.path.abspath(__file__))


def status(pid):
    out = {}
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            k, _, v = line.partition(":")
            if k in ("VmRSS", "VmHWM", "RssAnon", "RssFile", "RssShmem", "VmSize", "VmData", "Threads"):
                out[k] = int(v.split()[0])
    try:
        with open(f"/proc/{pid}/smaps_rollup") as f:
            for line in f:
                k, _, v = line.partition(":")
                if k in ("Pss", "Private_Dirty", "Private_Clean"):
                    out[k] = int(v.split()[0])
    except OSError:
        pass
    return out


def sched(pid):
    """per-thread (vol, nonvol, timeslices, run_ns, comm)"""
    res = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            vol = nonvol = 0
            with open(f"/proc/{pid}/task/{tid}/status") as f:
                for line in f:
                    if line.startswith("voluntary_ctxt_switches"):
                        vol = int(line.split()[1])
                    elif line.startswith("nonvoluntary_ctxt_switches"):
                        nonvol = int(line.split()[1])
            with open(f"/proc/{pid}/task/{tid}/schedstat") as f:
                run_ns, _wait, slices = (int(x) for x in f.read().split())
            with open(f"/proc/{pid}/task/{tid}/comm") as f:
                comm = f.read().strip()
            res[tid] = (vol, nonvol, slices, run_ns, comm)
        except OSError:
            pass
    return res


def cpu_ticks(pid):
    with open(f"/proc/{pid}/stat") as f:
        parts = f.read().rsplit(")", 1)[1].split()
    return int(parts[11]) + int(parts[12])  # utime + stime, includes exited threads


def get(port, timeout=5):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    c.request("GET", HEALTH_PATH, headers={"Connection": "close"})
    r = c.getresponse()
    body = r.read()
    c.close()
    return r.status, body


def main():
    args = sys.argv[1:]
    name, port = args[0], int(args[1])
    rest = args[2:]
    env = dict(os.environ)
    while rest and rest[0] == "--env":
        k, _, v = rest[1].partition("=")
        env[k] = v
        rest = rest[2:]
    assert rest[0] == "--"
    cmd = rest[1:]
    db = os.path.join(HERE, "results", f"{name}.db")
    for suffix in ("", "-wal", "-shm"):
        try:
            os.unlink(db + suffix)
        except OSError:
            pass
    env.update(PORT=str(port), DB=db)
    t_start = time.time()
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        ready = None
        for _ in range(int(os.environ.get("READY_TRIES", "400"))):
            try:
                st, body = get(port, timeout=1)
                if st == 200:
                    ready = time.time() - t_start
                    break
            except OSError:
                time.sleep(0.025)
        if ready is None:
            raise SystemExit(f"{name}: server did not come up")
        pid = p.pid
        time.sleep(3)
        r = {"name": name, "cmd": cmd, "ready_s": round(ready, 3), "first_body": body.decode().strip()}
        r["startup"] = status(pid)

        errors = []
        def worker(n):
            for _ in range(n):
                try:
                    st, _b = get(port)
                    if st != 200:
                        errors.append(st)
                except Exception as e:  # noqa
                    errors.append(repr(e))
        t0 = time.time()
        ths = [threading.Thread(target=worker, args=(125,)) for _ in range(8)]
        [t.start() for t in ths]
        [t.join() for t in ths]
        r["load_s"] = round(time.time() - t0, 2)
        r["load_errors"] = len(errors)
        r["threads_right_after_load"] = status(pid)["Threads"]
        time.sleep(SETTLE_SECS)
        r["after1k"] = status(pid)

        a, ticks_a = sched(pid), cpu_ticks(pid)
        time.sleep(IDLE_SECS)
        b, ticks_b = sched(pid), cpu_ticks(pid)
        common = set(a) & set(b)
        per_thread = sorted(
            ((b[t][4], b[t][0] - a[t][0], b[t][1] - a[t][1], b[t][2] - a[t][2], b[t][3] - a[t][3]) for t in common),
            key=lambda x: -(x[1] + x[2]),
        )
        r["idle"] = {
            "secs": IDLE_SECS,
            "threads_start": len(a), "threads_end": len(b),
            "vol": sum(x[1] for x in per_thread),
            "nonvol": sum(x[2] for x in per_thread),
            "timeslices": sum(x[3] for x in per_thread),
            "run_us": round(sum(x[4] for x in per_thread) / 1000),
            "cpu_ticks": ticks_b - ticks_a,
            "top_threads": [list(x) for x in per_thread[:6] if x[1] + x[2] > 0],
        }
        r["end"] = status(pid)

        if STRACE_SECS:
            try:
                out = subprocess.run(
                    ["timeout", "-s", "INT", str(STRACE_SECS), "strace", "-f", "-c", "-qq", "-p", str(pid)],
                    capture_output=True, text=True, timeout=STRACE_SECS + 20,
                ).stderr
                calls = {}
                for line in out.splitlines():
                    f = line.split()
                    if len(f) >= 5 and f[0].replace(".", "").isdigit() and f[-1] != "total":
                        calls[f[-1]] = int(f[3])
                r["idle_syscalls"] = {"secs": STRACE_SECS, "calls": calls}
            except Exception as e:  # noqa
                r["idle_syscalls"] = {"error": repr(e)}
    finally:
        p.terminate()
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()
    with open(os.path.join(HERE, "results", f"{name}.json"), "w") as f:
        json.dump(r, f)
    s, k, i = r["startup"], r["after1k"], r["idle"]
    print(f"{name}: ready={r['ready_s']}s rss0={s['VmRSS']}kB rss1k={k['VmRSS']}kB hwm={k['VmHWM']}kB "
          f"anon1k={k.get('RssAnon')}kB thr={s['Threads']}/{k['Threads']} idle{IDLE_SECS}: vol={i['vol']} nonvol={i['nonvol']} "
          f"run={i['run_us']}us errs={r['load_errors']} syscalls={r.get('idle_syscalls')}", flush=True)


if __name__ == "__main__":
    main()
