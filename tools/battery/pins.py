#!/usr/bin/env python3
"""Writes requirements.txt: the versions named here, each with the sha256 of every
wheel that this program may be installed from, as PyPI gives them.

Only Linux on aarch64 and x86-64 with glibc, only Python 3.11 to 3.14, and only
wheels, so that nothing is built and no setup.py is run on the box. Run by
whoever moves a version, not by whoever installs: python3 -I pins.py > requirements.txt

The versions are what `uv pip compile requirements.in --universal
--python-version 3.11 --exclude-newer <30 days ago>` works out. Nothing younger
than 30 days: a release that was tampered with is mostly found sooner than that.
"""

import json
import re
import urllib.request

PINS = """
SolixBLE 3.9.0
bleak 3.1.0
bleak-retry-connector 4.7.1
bluetooth-adapters 2.4.0
dbus-fast 5.2.0
aiooui 0.1.11
uart-devices 0.1.1
usb-devices 0.5.1
cryptography 50.0.2
cffi 2.1.1
pycparser 3.12
pycryptodome 3.24.1
typing-extensions 4.16.0 ; python_full_version < "3.12"
"""

WANTED = re.compile(
    r"-(py3-none-any|(cp311-cp311|cp312-cp312|cp313-cp313|cp314-cp314|cp3\d+-abi3)"
    r"-manylinux[^-]*_(aarch64|x86_64))\.whl$"
)
# A wheel for the stable interface of a Python newer than 3.11 is no use on 3.11,
# and the one for 3.11 fits all four.
STABLE = re.compile(r"-cp3(\d+)-abi3-")


def wheels(name, version):
    with urllib.request.urlopen(f"https://pypi.org/pypi/{name}/{version}/json") as r:
        files = json.load(r)["urls"]
    for f in files:
        stable = STABLE.search(f["filename"])
        if WANTED.search(f["filename"]) and not (stable and int(stable[1]) > 11):
            yield f["filename"], f["digests"]["sha256"]


print("# Made by pins.py, which says how. Install with --require-hashes.")
for line in PINS.strip().splitlines():
    pin, _, marker = line.partition(" ; ")
    name, version = pin.split()
    found = sorted(wheels(name, version))
    assert found, f"no wheel of {name} {version}"
    print(f"{name}=={version}" + (f" ; {marker}" if marker else "") + " \\")
    print(" \\\n".join(f"    --hash=sha256:{digest}" for _, digest in found))
