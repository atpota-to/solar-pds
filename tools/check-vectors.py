#!/usr/bin/env python3
"""Checks that every official test file is either used by a test or listed,
with a reason, in tests/vectors/deferred.toml.

A file counts as used if its path inside atproto-interop-tests appears as text
in a Rust file under crates/. That is a loose check, on purpose: it is here to
catch files that nobody has looked at, not to prove coverage.
"""

import os
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
VECTORS = os.path.join(ROOT, "tests", "vectors", "atproto-interop-tests")


def main():
    with open(os.path.join(ROOT, "tests", "vectors", "deferred.toml"), "rb") as f:
        listed = tomllib.load(f)
    deferred, other = listed["deferred"], listed["not-vectors"]

    sources = ""
    for folder, _, files in os.walk(os.path.join(ROOT, "crates")):
        for name in files:
            if name.endswith(".rs"):
                with open(os.path.join(folder, name), encoding="utf-8") as f:
                    sources += f.read()

    used, problems = 0, []
    present = set()
    for folder, _, files in os.walk(VECTORS):
        for name in files:
            rel = os.path.relpath(os.path.join(folder, name), VECTORS).replace(os.sep, "/")
            present.add(rel)
            if rel in other:
                continue
            in_tests = f'"{rel}"' in sources
            if in_tests and rel in deferred:
                problems.append(f"{rel}: used by a test but still listed as deferred")
            elif in_tests:
                used += 1
            elif rel not in deferred:
                problems.append(f"{rel}: not used by any test and not listed in deferred.toml")
    for rel in list(deferred) + list(other):
        if rel not in present:
            problems.append(f"{rel}: listed in deferred.toml but not in the vectors")

    print(f"official test files: {used} used, {len(deferred)} deferred")
    for p in problems:
        print(f"  {p}")
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
