#!/usr/bin/env python3
"""Imports repo exports into a fresh store and exports them again, measuring
the peak memory of each step as the operating system saw it.

    tools/measure-store.py <export.car> [<multikey>] [<export.car> [<multikey>] ...]

A key is told from a file by its `z` prefix. For each export this reports the
highest resident memory of the import and of the export, how long each took,
how large the store came out, and whether the exported file passes repocheck
and holds the same commit as the original.

Peak memory here is the whole process: our code, SQLite and its page cache,
and the C library. The program reads it from the kernel as it exits. It is
the number that matters on a small board. It depends on the platform, so
compare like with like.
"""

import os
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SOLARPDS = os.path.join(ROOT, "target", "release", "solarpds")
REPOCHECK = os.path.join(ROOT, "target", "release", "repocheck")


def run(cmd):
    """Runs a command to the end. Returns its output, peak memory in KiB and seconds taken.

    The peak is what the program itself reads from the kernel as it exits.
    Asking the kernel from outside, through wait4, does not work here: that
    figure also counts this script's memory from before the program started.
    """
    start = time.monotonic()
    env = dict(os.environ, SOLARPDS_PEAK_MEMORY="1")
    done = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env)
    if done.returncode != 0:
        sys.exit(f"{' '.join(cmd)} failed:\n{done.stdout}")
    peak = field(done.stdout, "peak resident memory:")
    return done.stdout, int(peak.split()[0]) if peak else 0, time.monotonic() - start


def written(output):
    """Bytes the program sent to storage, as it reported them."""
    value = field(output, "bytes written to storage:")
    return int(value) if value else 0


def field(text, name):
    for line in text.splitlines():
        if line.startswith(name):
            return line[len(name):].strip()
    return ""


def measure(car, key):
    original, _, _ = run([REPOCHECK, car] + (["--key", key] if key else []))
    with tempfile.TemporaryDirectory() as tmp:
        db, out_car = os.path.join(tmp, "store.db"), os.path.join(tmp, "out.car")
        did = field(original, "  did")
        cmd = [SOLARPDS, "import", db, car, "--did", did] + (["--key", key] if key else [])
        imported, import_rss, import_s = run(cmd)
        db_bytes = sum(os.path.getsize(os.path.join(tmp, f)) for f in os.listdir(tmp) if f.startswith("store.db"))
        _, export_rss, export_s = run([SOLARPDS, "export", db, did, out_car])
        again, _, _ = run([REPOCHECK, out_car] + (["--key", key] if key else []))
        same = (
            field(again, "commit") == field(original, "commit")
            and field(again, "  records") == field(original, "  records")
            and "result               ok" in again
            and field(again, "unreferenced blocks") == "0"
        )
        return {
            "records": int(field(original, "  records")),
            "car_bytes": os.path.getsize(car),
            "import_rss_kib": import_rss,
            "import_written": written(imported),
            "import_s": import_s,
            "db_bytes": db_bytes,
            "export_rss_kib": export_rss,
            "export_s": export_s,
            "export_bytes": os.path.getsize(out_car),
            "round_trip_ok": same,
            "dropped": "dropped" in imported,
        }


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    jobs = []
    for arg in args:
        if arg.startswith("z") and not os.path.exists(arg) and jobs:
            jobs[-1][1] = arg
        else:
            jobs.append([arg, None])
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "-p", "solarpds", "-p", "solarpds-repocheck"],
        cwd=ROOT, check=True, capture_output=True,
    )
    print(
        f"{'export':20} {'records':>8} {'file':>9} | {'import peak':>11} {'time':>6} {'written':>10} {'store':>10} | "
        f"{'export peak':>11} {'time':>6} | round trip"
    )
    failed = False
    for car, key in jobs:
        m = measure(car, key)
        failed |= not m["round_trip_ok"]
        mib = lambda b: f"{b / 1048576:.1f} MiB"
        print(
            f"{os.path.basename(car):20} {m['records']:>8,} {mib(m['car_bytes']):>9} | "
            f"{mib(m['import_rss_kib'] * 1024):>11} {m['import_s']:>5.1f}s {mib(m['import_written']):>10} {mib(m['db_bytes']):>10} | "
            f"{mib(m['export_rss_kib'] * 1024):>11} {m['export_s']:>5.1f}s | "
            f"{'same repo' if m['round_trip_ok'] else 'DIFFERS'}"
            f"{', stray blocks dropped' if m['dropped'] else ''}"
        )
        print(f"METRIC {os.path.basename(car)} import_rss_kib {m['import_rss_kib']}")
        print(f"METRIC {os.path.basename(car)} export_rss_kib {m['export_rss_kib']}")
        print(f"METRIC {os.path.basename(car)} store_bytes_per_file_byte {m['db_bytes'] / m['car_bytes']:.3f}")
        print(f"METRIC {os.path.basename(car)} import_written_per_file_byte {m['import_written'] / m['car_bytes']:.3f}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
