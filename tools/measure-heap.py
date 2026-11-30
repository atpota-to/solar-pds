#!/usr/bin/env python3
"""Measures the heap and stack the store and the core need, exactly.

    tools/measure-heap.py [--records N] [--cache KIB[,KIB...]] [--metrics]

The other memory figures in this repo are what the kernel had resident for
the whole process. That is the right number for a board that runs Linux. It
is the wrong one for a microcontroller, where the program sits in flash and
what has to fit in RAM is the heap, the stack and the static data. This runs
each command under Valgrind's heap profiler and reports the moment at which
heap and stack together were largest: bytes asked for, the allocator's
bookkeeping, and the stack.

It makes a repo of N records (20,000 unless told otherwise), then imports it,
exports it, reads one record and lists the accounts, once for each cache
size. It also runs the full check of the export. That tool holds the whole
file in memory, so its heap is the size of the file and says nothing; the
line is there for its stack, which is the core checking a signature and
walking the tree with no storage under it. The core's own heap is counted
another way, by `repocheck --bench`, and is in budgets.toml.

With --metrics it also prints one `METRIC <name> <bytes>` line per
measurement, heap, bookkeeping and stack added together, for budget.py.

What this does not tell you: it runs the x86-64 build, where a pointer is
eight bytes. On a 32-bit processor the same structures are somewhat smaller.
SQLite's own static data and the program's are not counted, and neither is
anything a network stack would need.

Needs valgrind, and a release build of the tools, which it makes.
"""

import os
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SOLARPDS = os.path.join(ROOT, "target", "release", "solarpds")
REPOCHECK = os.path.join(ROOT, "target", "release", "repocheck")


def run(cmd, **kwargs):
    done = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, **kwargs)
    if done.returncode != 0:
        sys.exit(f"measure-heap.py: {' '.join(cmd)} failed:\n{done.stdout}{done.stderr}")
    return done.stdout


def peak(cmd, out, env=None):
    """Runs a command under the heap profiler. Returns (heap, bookkeeping, stack) at the peak."""
    run(
        ["valgrind", "-q", "--tool=massif", "--stacks=yes", "--max-snapshots=500",
         "--detailed-freq=1000000", f"--massif-out-file={out}"] + cmd,
        env=dict(os.environ, **(env or {})),
    )
    best = (0, 0, 0)
    heap = extra = 0
    with open(out) as f:
        for line in f:
            name, _, value = line.partition("=")
            if name == "mem_heap_B":
                heap = int(value)
            elif name == "mem_heap_extra_B":
                extra = int(value)
            elif name == "mem_stacks_B":
                if heap + extra + int(value) > sum(best):
                    best = (heap, extra, int(value))
    return best


def option(name, default):
    if name in sys.argv:
        return sys.argv[sys.argv.index(name) + 1]
    return default


def main():
    records = int(option("--records", "20000"))
    caches = [int(v) for v in option("--cache", "2048,256,64,16").split(",")]
    run(["cargo", "build", "--release", "--locked", "-p", "solarpds-repocheck", "-p", "solarpds"])
    print(f"{'what':28} {'cache KiB':>9} {'heap':>10} {'bookkeeping':>11} {'stack':>8} {'together':>10}")

    metrics = []

    def row(what, cache, numbers):
        heap, extra, stack = numbers
        print(f"{what:28} {cache:>9} {heap:>10,} {extra:>11,} {stack:>8,} {heap + extra + stack:>10,}")
        name = what.replace(" ", "_") + (f"_cache_{cache}" if cache != "" else "")
        metrics.append((name, heap + extra + stack))
        metrics.append((name + "_stack", stack))

    with tempfile.TemporaryDirectory() as tmp:
        car = os.path.join(tmp, "repo.car")
        made = run([REPOCHECK, "--make", str(records), car])
        key = next(line.split()[1] for line in made.splitlines() if line.startswith("key "))
        checked = run([REPOCHECK, car, "--key", key])
        did = next(line.split()[1] for line in checked.splitlines() if line.strip().startswith("did "))
        massif = os.path.join(tmp, "massif.out")
        row("check_file_in_memory", "", peak([REPOCHECK, car, "--key", key], massif))
        for cache in caches:
            env = {"SOLARPDS_CACHE_KIB": str(cache)}
            db = os.path.join(tmp, f"store-{cache}.db")
            out = os.path.join(tmp, f"out-{cache}.car")
            row("import", cache, peak([SOLARPDS, "import", db, car, "--did", did, "--key", key], massif, env))
            row("export", cache, peak([SOLARPDS, "export", db, did, out], massif, env))
            listed = run([SOLARPDS, "accounts", db])
            if did not in listed:
                sys.exit("measure-heap.py: the account is not in the store")
            row("list_accounts", cache, peak([SOLARPDS, "accounts", db], massif, env))
            row("read_record", cache,
                peak([SOLARPDS, "record", db, did, "app.bsky.actor.profile", "self"], massif, env))
            if os.path.getsize(car) != os.path.getsize(out):
                sys.exit("measure-heap.py: the export is not the size of the original")
    if "--metrics" in sys.argv:
        for name, value in metrics:
            print(f"METRIC {name} {value}")


if __name__ == "__main__":
    main()
