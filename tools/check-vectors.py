#!/usr/bin/env python3
"""Checks that every test file is either used by a test or listed, with a
reason, in tests/vectors/deferred.toml. It looks at the official ones in
atproto-interop-tests, and at the ones made from the reference in spaces.

A file counts as used if its path inside its folder appears as text in a Rust
file under crates/. That is a loose check, on purpose: it is here to catch
files that nobody has looked at, not to prove coverage.
"""

import os
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
VECTORS = os.path.join(ROOT, "tests", "vectors")


def files_in(folder):
    """The files in a folder and those below it, as paths inside it. Packages
    that npm put there are not ours to look at."""
    for here, folders, files in os.walk(folder):
        if "node_modules" in folders:
            folders.remove("node_modules")
        for name in files:
            yield os.path.relpath(os.path.join(here, name), folder).replace(os.sep, "/")


def rust():
    """All the Rust there is under crates/."""
    sources = ""
    for name in files_in(os.path.join(ROOT, "crates")):
        if name.endswith(".rs"):
            with open(os.path.join(ROOT, "crates", name), encoding="utf-8") as f:
                sources += f.read()
    return sources


def official(sources, listed):
    """How many of the official files are used and deferred, and what is wrong."""
    deferred, other = listed["deferred"], listed["not-vectors"]
    used, problems = 0, []
    present = set(files_in(os.path.join(VECTORS, "atproto-interop-tests")))
    for rel in sorted(present):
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
    return used, len(deferred), problems


def spaces(sources):
    """How many of the files about spaces are used, and which are not. The
    scripts that made them, and what npm needs to run those, are not vectors."""
    used, problems = 0, []
    for rel in sorted(files_in(os.path.join(VECTORS, "spaces"))):
        if not rel.endswith(".json") or rel.startswith("package"):
            continue
        if f'"{rel}"' in sources or f'/{rel}"' in sources:
            used += 1
        else:
            problems.append(f"spaces/{rel}: not used by any test")
    return used, problems


def main():
    with open(os.path.join(VECTORS, "deferred.toml"), "rb") as f:
        listed = tomllib.load(f)
    sources = rust()
    used, deferred, problems = official(sources, listed)
    print(f"official test files: {used} used, {deferred} deferred")
    used, more = spaces(sources)
    print(f"test files about spaces: {used} used")
    problems += more
    for p in problems:
        print(f"  {p}")
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
