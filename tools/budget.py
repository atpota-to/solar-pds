#!/usr/bin/env python3
"""Measures what the core costs and compares it with budgets.toml.

    tools/budget.py            measure, print a table, exit 1 if over budget
    tools/budget.py --json     the same measurements as JSON on stdout

Needs the pinned Rust toolchain with the extra targets listed in
rust-toolchain.toml, and Python 3.11 or later. Two of the measurements need
a tool each: the static builds need Zig to compile SQLite (see
tools/build-static.sh) and the heap figures need valgrind (see
tools/measure-heap.py). Sizes are read straight from the files, so no
binutils for other architectures.
"""

import json
import os
import struct
import subprocess
import sys
import tempfile
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REPO_RECORDS = 20000
BENCH_COMMITS = 500


def run(cmd, **kwargs):
    result = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, **kwargs)
    if result.returncode != 0:
        sys.stderr.write(result.stdout + result.stderr)
        sys.exit(f"budget.py: {' '.join(cmd)} failed")
    return result.stdout


def flash_bytes(path):
    """Bytes an ELF file puts in flash: every section that is loaded and has contents."""
    with open(path, "rb") as f:
        data = f.read()
    if data[:4] != b"\x7fELF" or data[4] != 1 or data[5] != 1:
        sys.exit(f"budget.py: {path} is not a 32-bit little-endian ELF file")
    shoff, = struct.unpack_from("<I", data, 0x20)
    shentsize, shnum = struct.unpack_from("<HH", data, 0x2E)
    total = 0
    for i in range(shnum):
        _name, kind, flags, _addr, _offset, size = struct.unpack_from("<IIIIII", data, shoff + i * shentsize)
        SHF_ALLOC, SHT_NOBITS = 0x2, 8
        if flags & SHF_ALLOC and kind != SHT_NOBITS:
            total += size
    return total


def footprint(features=()):
    target = "riscv32imc-unknown-none-elf"
    manifest = os.path.join(ROOT, "probes", "footprint", "Cargo.toml")
    cmd = ["cargo", "build", "--release", "--locked", "--target", target, "--manifest-path", manifest]
    if features:
        cmd += ["--features", ",".join(features)]
    run(cmd)
    return flash_bytes(os.path.join(ROOT, "probes", "footprint", "target", target, "release", "solarpds-footprint"))


def static_binary_bytes():
    """Size of the `solarpds` program built as one static file for 64-bit ARM."""
    run([os.path.join(ROOT, "tools", "build-static.sh"), "aarch64"])
    return os.path.getsize(os.path.join(ROOT, "target", "aarch64-unknown-linux-musl", "release", "solarpds"))


def server():
    """The running server, as the static x86-64 build: memory, wake-ups, growth."""
    run([os.path.join(ROOT, "tools", "build-static.sh"), "x86_64"])
    out = run([sys.executable, os.path.join(ROOT, "tools", "measure-server.py"),
               "--records", str(REPO_RECORDS), "--metrics"])
    found = {}
    for line in out.splitlines():
        if line.startswith("METRIC "):
            _, name, value = line.split()
            found[name] = int(value)
    return found


def small_memory():
    """Heap and stack with the store's cache at 64 KiB: what a microcontroller would have to hold."""
    out = run([sys.executable, os.path.join(ROOT, "tools", "measure-heap.py"),
               "--records", str(REPO_RECORDS), "--cache", "64", "--metrics"])
    found = {}
    for line in out.splitlines():
        if line.startswith("METRIC "):
            _, name, value = line.split()
            found[name] = int(value)
    return found


def repo_metrics():
    """Builds a made-up repo, puts it through every check, and reads the METRIC lines.

    Then imports it into a fresh store and exports it again, for the store's
    numbers.
    """
    run(["cargo", "build", "--release", "--locked", "-p", "solarpds-repocheck", "-p", "solarpds"])
    tool = os.path.join(ROOT, "target", "release", "repocheck")
    with tempfile.TemporaryDirectory() as tmp:
        car = os.path.join(tmp, "synthetic.car")
        made = run([tool, "--make", str(REPO_RECORDS), car])
        key = next(line.split()[1] for line in made.splitlines() if line.startswith("key "))
        out = run([tool, car, "--key", key, "--rebuild", "--bench", str(BENCH_COMMITS)])
        stored = run([sys.executable, os.path.join(ROOT, "tools", "measure-store.py"), car, key])
    if "result               ok" not in out:
        sys.stderr.write(out)
        sys.exit("budget.py: the made-up repo did not pass its own checks")
    if "same repo" not in stored:
        sys.stderr.write(stored)
        sys.exit("budget.py: the made-up repo did not come back out of the store unchanged")
    metrics = {}
    for line in out.splitlines():
        if line.startswith("METRIC "):
            _, name, value = line.split()
            metrics[name] = float(value)
    for line in stored.splitlines():
        if line.startswith("METRIC "):
            _, _file, name, value = line.split()
            metrics[f"store_{name}"] = float(value)
    return metrics


def crates_of(package):
    """Crates in a shipped build of a package, not counting our own."""
    out = run(
        ["cargo", "tree", "-p", package, "--edges", "normal", "--prefix", "none",
         "--target", "aarch64-unknown-linux-musl"]
    )
    names = {line.split()[0] for line in out.splitlines() if line.strip()}
    return len({n for n in names if not n.startswith("solarpds")})


def main():
    with open(os.path.join(ROOT, "budgets.toml"), "rb") as f:
        budgets = tomllib.load(f)
    m = repo_metrics()
    small = small_memory()
    serving = server()
    cases = ["new_post", "new_like", "random_edit", "random_delete"]

    def worst(suffix):
        return max(m[f"{case}_{suffix}"] for case in cases)

    measured = {
        ("dependencies", "core_crates"): crates_of("solarpds-repo"),
        ("dependencies", "store_crates"): crates_of("solarpds-store"),
        ("dependencies", "server_crates"): crates_of("solarpds"),
        ("footprint", "riscv32_flash_bytes"): footprint(),
        ("footprint", "riscv32_with_http_flash_bytes"): footprint(["http"]),
        ("footprint", "aarch64_static_bytes"): static_binary_bytes(),
        ("walk", "peak_heap_bytes"): m["walk_peak_heap_bytes"],
        ("walk", "allocations_per_node"): m["walk_allocations_per_node"],
        ("commit", "blocks_read_mean"): worst("blocks_read_mean"),
        ("commit", "bytes_written_mean"): worst("bytes_written_mean"),
        ("commit", "event_bytes_mean"): worst("event_bytes_mean"),
        ("commit", "allocations_mean"): worst("allocations_mean"),
        ("commit", "peak_heap_bytes_max"): worst("peak_heap_bytes_max"),
        ("store", "import_peak_kib"): m["store_import_rss_kib"],
        ("store", "export_peak_kib"): m["store_export_rss_kib"],
        ("store", "store_bytes_per_file_byte"): m["store_store_bytes_per_file_byte"],
        ("store", "import_written_per_file_byte"): m["store_import_written_per_file_byte"],
        ("server", "settled_kib"): serving["settled_kib"],
        ("server", "settled_anon_kib"): serving["settled_anon_kib"],
        ("server", "held_16_kib"): serving["held_16_kib"],
        ("server", "held_16_anon_kib"): serving["held_16_anon_kib"],
        ("server", "idle_switches"): serving["idle_switches"],
        ("server", "peak_kib"): serving["peak_kib"],
        ("server", "export_growth_kib"): serving["export_growth_kib"],
        ("small_memory", "read_bytes"): small["read_record_cache_64"],
        ("small_memory", "export_bytes"): small["export_cache_64"],
        ("small_memory", "import_bytes"): small["import_cache_64"],
        ("small_memory", "stack_bytes"): max(v for k, v in small.items() if k.endswith("_stack")),
    }

    if "--json" in sys.argv:
        json.dump({f"{s}.{k}": v for (s, k), v in measured.items()}, sys.stdout, indent=2)
        print()
        return

    over = 0
    seen = set()
    print(f"{'':30} {'measured':>12} {'budget':>12} {'used':>6}")
    for (section, key), value in measured.items():
        budget = budgets.get(section, {}).get(key)
        seen.add((section, key))
        if budget is None:
            print(f"{section + '.' + key:30} {value:>12,.2f} {'none':>12}   NO BUDGET")
            over += 1
            continue
        flag = "" if value <= budget else "   OVER"
        over += value > budget
        # A budget of nothing has no share to be used.
        used = f"{value / budget:>6.0%}" if budget else f"{'':>6}"
        print(f"{section + '.' + key:30} {value:>12,.2f} {budget:>12,.2f} {used}{flag}")
    # A budget nobody measures is a budget nobody keeps.
    for section, keys in budgets.items():
        for key in keys:
            if (section, key) not in seen:
                print(f"{section + '.' + key:30} {'':>12} {keys[key]:>12,.2f}   NOT MEASURED")
                over += 1
    sys.exit(1 if over else 0)


if __name__ == "__main__":
    main()
