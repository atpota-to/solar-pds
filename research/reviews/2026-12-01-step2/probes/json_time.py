#!/usr/bin/env python3
"""Times from_json (through the json_probe binary) on 4 MB inputs of
shapes that could be slow: many keys, many escapes, long numbers, deep
nesting repeated, many surrogate pairs. Linear time is the expectation:
compare each to the plain-string baseline.

Usage: json_time.py <json_probe binary>
"""
import subprocess
import sys
import time

probe = sys.argv[1]
N = 4 * 1024 * 1024


def fill(item, sep=","):
    out, n = [], 0
    while n < N:
        out.append(item(len(out)))
        n += len(out[-1]) + 1
    return sep.join(out)


shapes = {
    "plain string": '"' + "a" * N + '"',
    "escapes": '"' + "\\n" * (N // 2) + '"',
    "surrogate pairs": '"' + "\\ud83d\\ude00" * (N // 12) + '"',
    "many keys": "{" + fill(lambda i: '"k%d":0' % i) + "}",
    "long number": "1" + "0" * 18 + "." + "0" * N,
    "many numbers": "[" + fill(lambda i: "1.0e-0") + "]",
    "nesting 32 repeated": "[" + fill(lambda i: "[" * 31 + "]" * 31) + "]",
    "$bytes": '{"$bytes":"' + "A" * (N - N % 4) + '"}',
    "many links": "[" + fill(lambda i: '{"$link":"bafkreiccldh766hwcnuxnf2wh6jgzepf2nlu2lvcllt63eww5p6chi4ity"}') + "]",
}
for name, text in shapes.items():
    data = text.encode().hex() + "\n"
    start = time.time()
    out = subprocess.run([probe], input=data.encode(), capture_output=True, check=True).stdout
    took = time.time() - start
    print(f"{name:22} {len(text):9} bytes  {took:6.2f} s  -> {out[:30]!r}")
