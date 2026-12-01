#!/usr/bin/env python3
"""Differential test of solarpds_drisl::from_json against a model built on
Python's strict json module plus the atproto data model rules.

Usage: json_diff.py <path to json_probe binary> [cases] [seed]

The probe binary is crates/drisl/examples/json_probe.rs built with
`cargo build --release -p solarpds-drisl --example json_probe`.

The model: the input must be strict UTF-8 and RFC 8259 JSON (Python's json
with NaN/Infinity refused, duplicate keys refused, lone surrogate escapes
refused), nesting at most 32, every number a whole number in i64 (written
any way), and {"$link"}/{"$bytes"} objects exactly as the data model says.
Only accept/refuse and the accepted value are compared, not error kinds.
"""
import base64
import json
import random
import subprocess
import sys
import re

sys.set_int_max_str_digits(0)

I64_MIN, I64_MAX = -(2**63), 2**63 - 1
B32 = "abcdefghijklmnopqrstuvwxyz234567"


class Refuse(Exception):
    pass


def cid_ok(s):
    if len(s) != 59 or s[0] != "b":
        return False
    acc = bits = 0
    out = bytearray()
    for c in s[1:]:
        v = B32.find(c)
        if v < 0:
            return False
        acc = (acc << 5) | v
        bits += 5
        if bits >= 8:
            bits -= 8
            out.append((acc >> bits) & 0xFF)
            acc &= (1 << bits) - 1
    if acc != 0:
        return False
    out = bytes(out[:36])
    return out[0] == 1 and out[1] in (0x55, 0x71) and out[2] == 0x12 and out[3] == 0x20


def b64_ok(s):
    body = s.rstrip("=")
    pad = len(s) - len(body)
    if pad > 2 or (pad and len(s) % 4) or len(body) % 4 == 1:
        return None
    if any(c not in "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/" for c in body):
        return None
    padded = body + "=" * (-len(body) % 4)
    raw = base64.b64decode(padded, validate=True)
    # Non-zero leftover bits are refused.
    if base64.b64encode(raw).decode().rstrip("=") != body:
        return None
    return raw


class Num:
    """A JSON number kept exactly: sign, digits, exponent (Python ints)."""
    def __init__(self, text):
        m = re.fullmatch(r"(-?)(\d+)(?:\.(\d+))?(?:[eE]([-+]?\d+))?", text)
        self.sign = m.group(1) == "-"
        frac = m.group(3) or ""
        self.digits = [int(c) for c in m.group(2) + frac]
        self.exp = int(m.group(4) or "0") - len(frac)


def whole(d):
    """The value of a number if it is a whole number in i64, else refuse."""
    sign, digits, exp = d.sign, d.digits, d.exp
    digits = list(digits)
    while len(digits) > 1 and digits[0] == 0:
        digits.pop(0)
    if all(x == 0 for x in digits):
        return 0
    if exp < 0:
        cut = -exp
        if cut >= len(digits) or any(x != 0 for x in digits[len(digits) - cut:]):
            raise Refuse("fraction")
        digits = digits[: len(digits) - cut]
        exp = 0
    if len(digits) + exp > 20:
        raise Refuse("big")
    v = int("".join(map(str, digits))) * 10**exp
    v = -v if sign else v
    if not I64_MIN <= v <= I64_MAX:
        raise Refuse("range")
    return v


def no_surrogates(s):
    if any(0xD800 <= ord(c) <= 0xDFFF for c in s):
        raise Refuse("surrogate")


def convert(v, depth):
    if isinstance(v, list):
        if depth + 1 > 32:
            raise Refuse("deep")
        return ["L", [convert(x, depth + 1) for x in v]]
    if isinstance(v, dict):
        if depth + 1 > 32:
            raise Refuse("deep")
        m = {}
        for k, x in v.items():
            no_surrogates(k)
            m[k] = convert(x, depth + 1)
        if "$link" in m:
            x = m["$link"]
            if len(m) == 1 and x[0] == "S" and cid_ok(x[1]):
                return ["K", x[1]]
            raise Refuse("link")
        if "$bytes" in m:
            x = m["$bytes"]
            if len(m) == 1 and x[0] == "S":
                raw = b64_ok(x[1])
                if raw is not None:
                    return ["B", base64.b64encode(raw).decode().rstrip("=")]
            raise Refuse("bytes")
        return ["M", m]
    if isinstance(v, str):
        no_surrogates(v)
        return ["S", v]
    if v is True or v is False or v is None:
        return ["P", v]
    if isinstance(v, int):
        if not I64_MIN <= v <= I64_MAX:
            raise Refuse("range")
        return ["I", v]
    if isinstance(v, Num):
        return ["I", whole(v)]
    raise AssertionError(type(v))


def pairs(items):
    d = {}
    for k, v in items:
        if k in d:
            raise Refuse("dup")
        d[k] = v
    return d


def bad_constant(name):
    raise Refuse("constant")


def model(raw):
    try:
        text = raw.decode("utf-8")
        v = json.loads(text, parse_float=Num, parse_int=int,
                       parse_constant=bad_constant, object_pairs_hook=pairs)
        return convert(v, 0)
    except (Refuse, ValueError, RecursionError, UnicodeDecodeError):
        return None


def solar_value(text):
    """Solar's canonical JSON parsed back into the model's form."""
    def conv(v):
        if isinstance(v, list):
            return ["L", [conv(x) for x in v]]
        if isinstance(v, dict):
            if set(v) == {"$link"}:
                return ["K", v["$link"]]
            if set(v) == {"$bytes"}:
                return ["B", v["$bytes"]]
            return ["M", {k: conv(x) for k, x in v.items()}]
        if isinstance(v, str):
            return ["S", v]
        if v is True or v is False or v is None:
            return ["P", v]
        return ["I", v]
    return conv(json.loads(text))


# ---- case generation ----

CID = "bafkreiccldh766hwcnuxnf2wh6jgzepf2nlu2lvcllt63eww5p6chi4ity"
TRICKY = [
    b"", b" ", b"0", b"-0", b"-", b"01", b"1.", b".5", b"1e", b"1e+", b"1E-0", b"1.0e+0",
    b"123.0", b"123.456", b"1.5e1", b"15e-1", b"1e18", b"1e19", b"9223372036854775807",
    b"9223372036854775808", b"-9223372036854775808", b"-9223372036854775809",
    b"9.223372036854775807e18", b"0.000000e999999999", b"100e-2", b"1000e-4",
    b"NaN", b"Infinity", b"-Infinity", b"true", b"tru", b"null ", b" [1] ", b"[1,]", b"[,1]",
    b"{\"a\":1,}", b"{\"a\" 1}", b"{a:1}", b"{\"a\":1,\"a\":2}", b"\"\\ud800\"",
    b"\"\\ud83d\\ude00\"", b"\"\\udc00\\ud800\"", b"\"\\ud800\\u0041\"", b"\"\\u0000\"",
    b"\"\x7f\"", b"\"\x1f\"", b"\"\\x41\"", b"\"\\U0041\"", b"\"\\u00e9\"", "\"\u2028\"".encode(),
    b"\xef\xbb\xbf{}", b"\"\xed\xa0\x80\"", b"\"\xc0\x80\"", b"\"\xf4\x90\x80\x80\"",
    b"{\"$link\":\"" + CID.encode() + b"\"}", b"{\"$link\":\"" + CID.upper().encode() + b"\"}",
    b"{\"$link\":\"" + CID.encode() + b"\",\"x\":1}", b"{\"$link\":1}", b"{\"$link\":\".\"}",
    b"{\"$bytes\":\"\"}", b"{\"$bytes\":\"AA\"}", b"{\"$bytes\":\"AA==\"}", b"{\"$bytes\":\"AB\"}",
    b"{\"$bytes\":\"AA=\"}", b"{\"$bytes\":\"A\"}", b"{\"$bytes\":\"AAAA====\"}", b"{\"$bytes\":\"-_\"}",
    b"{\"$bytes\":\"AA\",\"$link\":\"x\"}", b"{\"$bytes\":[1]}", b"{\"$type\":\"blob\"}",
    b"[" * 32 + b"]" * 32, b"[" * 33 + b"]" * 33, b"{\"a\":" * 32 + b"1" + b"}" * 32,
    b"{\"a\":" * 33 + b"1" + b"}" * 33, b"[\t\n\r 1\t\n\r ]", b"[\x0b1]", b"[\x0c1]", b"[\xc2\xa01]",
    b"\"\\/\"", b"\"\\'\"", b"[1 2]", b"{\"a\":1 \"b\":2}", b"[\"a\"\"b\"]", b"-01", b"-0.0e-0",
    b"0.0", b"1e-1", b"10e-1", b"0e0", b"-", b"--1", b"+1", b"0x10", b"1_000",
]


def rand_num(rng):
    sign = rng.choice(["", "", "-"])
    intp = rng.choice(["0", str(rng.randrange(1, 10**rng.randrange(1, 21)))])
    frac = ""
    if rng.random() < 0.4:
        frac = "." + "".join(rng.choice("0000000123456789") for _ in range(rng.randrange(1, 25)))
    exp = ""
    if rng.random() < 0.4:
        exp = rng.choice("eE") + rng.choice(["", "+", "-"]) + str(rng.choice([0, 1, 2, 5, 17, 18, 19, 20, 25, rng.randrange(0, 40)]))
    return sign + intp + frac + exp


def rand_str(rng):
    parts = []
    for _ in range(rng.randrange(0, 6)):
        r = rng.random()
        if r < 0.4:
            parts.append(rng.choice(["a", "b", "$type", "$link", "$bytes", "é", "😀", " ", "/"]))
        elif r < 0.7:
            parts.append(rng.choice(["\\n", "\\\"", "\\\\", "\\/", "\\b", "\\f", "\\r", "\\t"]))
        else:
            cp = rng.choice([0, 0x1f, 0x7f, 0xe9, 0x2028, 0xd800, 0xdbff, 0xdc00, 0xdfff, 0xfffe, 0xffff])
            parts.append("\\u%04x" % cp)
            if 0xd800 <= cp <= 0xdbff and rng.random() < 0.7:
                parts.append("\\u%04x" % rng.choice([0xdc00, 0xdfff, 0x41, 0xd800]))
    return '"' + "".join(parts) + '"'


def ws(rng):
    return "".join(rng.choice([" ", "\t", "\n", "\r"]) for _ in range(rng.choice([0, 0, 0, 1, 2])))


def rand_val(rng, depth):
    r = rng.random()
    if depth > 3 or r < 0.45:
        k = rng.random()
        if k < 0.35:
            return rand_num(rng)
        if k < 0.65:
            return rand_str(rng)
        if k < 0.75:
            return rng.choice(["true", "false", "null"])
        if k < 0.85:
            return '{"$link":"%s"}' % rng.choice([CID, CID[:-1] + "a", "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm"])
        return '{"$bytes":"%s"}' % rng.choice(["", "AA", "AB", "AAA", "AAE", "AA==", "nFERjvLLiw9qm45JrqH9QTzyC2Lu1Xb4ne6+sBrCzI0", "a-_b"])
    if r < 0.7:
        return "[" + ws(rng) + ("," + ws(rng)).join(rand_val(rng, depth + 1) for _ in range(rng.randrange(0, 4))) + ws(rng) + "]"
    keys = [rng.choice(['"a"', '"b"', '"$type"', '"$link"', '"$bytes"', '""', '"aa"']) for _ in range(rng.randrange(0, 4))]
    return "{" + ws(rng) + ("," + ws(rng)).join(k + ws(rng) + ":" + ws(rng) + rand_val(rng, depth + 1) for k in keys) + ws(rng) + "}"


def mutate(rng, b):
    b = bytearray(b)
    for _ in range(rng.randrange(1, 4)):
        op = rng.random()
        if not b:
            b.extend(rng.choice([b"{", b"[", b"1", b'"']))
            continue
        i = rng.randrange(len(b))
        if op < 0.3:
            del b[i]
        elif op < 0.6:
            b.insert(i, rng.choice(b'{}[]",:.eE-+0123456789\\u tnrfa\x00\x1f\x7f'))
        elif op < 0.8:
            b[i] = rng.choice(b'{}[]",:.eE-+0123456789\\u tnrfa')
        else:
            del b[i:]
    return bytes(b)


def main():
    probe = sys.argv[1]
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 200000
    rng = random.Random(int(sys.argv[3]) if len(sys.argv) > 3 else 1)
    cases = list(TRICKY)
    while len(cases) < n:
        v = rand_val(rng, 0).encode()
        cases.append(v)
        if rng.random() < 0.5:
            cases.append(mutate(rng, v))
    data = "".join(c.hex() + "\n" for c in cases)
    out = subprocess.run([probe], input=data.encode(), capture_output=True, check=True).stdout.decode().split("\n")[:-1]
    assert len(out) == len(cases), (len(out), len(cases))
    mismatches = 0
    for case, got in zip(cases, out):
        want = model(case)
        if got.startswith("O "):
            have = solar_value(got[2:])
        elif got.startswith("E "):
            have = None
        else:
            have = ("weird", got)
        if have != want:
            mismatches += 1
            if mismatches <= 40:
                print("MISMATCH input=%r\n  solar=%s\n  model=%s" % (case[:200], got[:200], json.dumps(want)[:200] if want else "refuse"))
    print("%d cases, %d mismatches" % (len(cases), mismatches))
    return 1 if mismatches else 0


if __name__ == "__main__":
    sys.exit(main())
