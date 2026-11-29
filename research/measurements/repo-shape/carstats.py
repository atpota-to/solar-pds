#!/usr/bin/env python3
"""Measure the shape of an atproto repo export (CAR v1).

Usage: python3 -I carstats.py path/to/repo.car

Standard library only. Decodes just enough DAG-CBOR to tell commits, MST nodes
and records apart, then walks the MST from the commit's root.
"""
import sys
import struct
import hashlib
from collections import Counter, defaultdict


class Cid:
    __slots__ = ("raw",)

    def __init__(self, raw):
        self.raw = raw

    def __hash__(self):
        return hash(self.raw)

    def __eq__(self, other):
        return isinstance(other, Cid) and self.raw == other.raw


def read_varint(buf, pos):
    shift = 0
    value = 0
    while True:
        b = buf[pos]
        pos += 1
        value |= (b & 0x7F) << shift
        if not b & 0x80:
            return value, pos
        shift += 7


def cbor(buf, pos):
    """Decode one DAG-CBOR item. Returns (value, new_pos)."""
    ib = buf[pos]
    pos += 1
    major = ib >> 5
    info = ib & 0x1F
    if major == 7:
        if info == 20:
            return False, pos
        if info == 21:
            return True, pos
        if info == 22:
            return None, pos
        if info == 27:
            return struct.unpack(">d", buf[pos:pos + 8])[0], pos + 8
        if info == 26:
            return struct.unpack(">f", buf[pos:pos + 4])[0], pos + 4
        if info == 25:
            return struct.unpack(">e", buf[pos:pos + 2])[0], pos + 2
        raise ValueError("unsupported simple value %d" % info)
    if info < 24:
        arg = info
    elif info == 24:
        arg = buf[pos]
        pos += 1
    elif info == 25:
        arg = struct.unpack(">H", buf[pos:pos + 2])[0]
        pos += 2
    elif info == 26:
        arg = struct.unpack(">I", buf[pos:pos + 4])[0]
        pos += 4
    elif info == 27:
        arg = struct.unpack(">Q", buf[pos:pos + 8])[0]
        pos += 8
    else:
        raise ValueError("indefinite lengths are not DAG-CBOR")
    if major == 0:
        return arg, pos
    if major == 1:
        return -1 - arg, pos
    if major == 2:
        return bytes(buf[pos:pos + arg]), pos + arg
    if major == 3:
        return bytes(buf[pos:pos + arg]).decode("utf-8", "replace"), pos + arg
    if major == 4:
        out = []
        for _ in range(arg):
            item, pos = cbor(buf, pos)
            out.append(item)
        return out, pos
    if major == 5:
        out = {}
        for _ in range(arg):
            key, pos = cbor(buf, pos)
            val, pos = cbor(buf, pos)
            out[key] = val
        return out, pos
    if major == 6:
        inner, pos = cbor(buf, pos)
        if arg == 42 and isinstance(inner, bytes):
            return Cid(inner[1:]), pos  # strip the 0x00 multibase prefix
        return inner, pos
    raise ValueError("bad major type")


def read_car(path):
    with open(path, "rb") as fh:
        buf = memoryview(fh.read())
    hlen, pos = read_varint(buf, 0)
    header, _ = cbor(buf, pos)
    pos += hlen
    blocks = {}
    while pos < len(buf):
        blen, pos = read_varint(buf, pos)
        end = pos + blen
        # CIDv1: version varint, codec varint, multihash (code, length, digest)
        p = pos
        _version, p = read_varint(buf, p)
        _codec, p = read_varint(buf, p)
        _hcode, p = read_varint(buf, p)
        hlen2, p = read_varint(buf, p)
        p += hlen2
        blocks[Cid(bytes(buf[pos:p]))] = bytes(buf[p:end])
        pos = end
    return header, blocks, len(buf)


def leading_zero_pairs(key):
    """MST layer of a key: count of leading zero bits in sha256(key), in 2-bit steps."""
    digest = hashlib.sha256(key).digest()
    zeros = 0
    for byte in digest:
        if byte == 0:
            zeros += 8
            continue
        zeros += 8 - byte.bit_length()
        break
    return zeros // 2


def pct(sorted_vals, q):
    if not sorted_vals:
        return 0
    idx = min(len(sorted_vals) - 1, int(q * len(sorted_vals)))
    return sorted_vals[idx]


def main(path):
    header, blocks, total_bytes = read_car(path)
    root_cid = header["roots"][0]
    commit, _ = cbor(blocks[root_cid], 0)
    print("file bytes            %d (%.2f MB)" % (total_bytes, total_bytes / 1e6))
    print("blocks                %d" % len(blocks))
    print("commit block bytes    %d  (rev %s, version %s)" % (
        len(blocks[root_cid]), commit.get("rev"), commit.get("version")))

    node_sizes = []
    node_entries = []
    nodes_by_depth = defaultdict(list)  # depth from root -> [bytes]
    records = {}  # key -> cid
    max_depth = 0
    missing = 0

    stack = [(commit["data"], 0)]
    while stack:
        cid, depth = stack.pop()
        raw = blocks.get(cid)
        if raw is None:
            missing += 1
            continue
        node, _ = cbor(raw, 0)
        node_sizes.append(len(raw))
        node_entries.append(len(node["e"]))
        nodes_by_depth[depth].append(len(raw))
        max_depth = max(max_depth, depth)
        if node.get("l") is not None:
            stack.append((node["l"], depth + 1))
        prev_key = b""
        for entry in node["e"]:
            key = prev_key[:entry["p"]] + entry["k"]
            prev_key = key
            records[key] = entry["v"]
            if entry.get("t") is not None:
                stack.append((entry["t"], depth + 1))

    rec_sizes = []
    by_coll_count = Counter()
    by_coll_bytes = Counter()
    key_bytes = 0
    for key, cid in records.items():
        raw = blocks.get(cid)
        size = len(raw) if raw is not None else 0
        if raw is None:
            missing += 1
        rec_sizes.append(size)
        coll = key.split(b"/", 1)[0].decode()
        by_coll_count[coll] += 1
        by_coll_bytes[coll] += size
        key_bytes += len(key)

    node_total = sum(node_sizes)
    rec_total = sum(rec_sizes)
    rec_sorted = sorted(rec_sizes)
    node_sorted = sorted(node_sizes)
    n = len(records)
    print("records               %d" % n)
    print("record bytes          %d (%.2f MB), mean %d, median %d, p99 %d, max %d" % (
        rec_total, rec_total / 1e6, rec_total // max(n, 1),
        pct(rec_sorted, 0.5), pct(rec_sorted, 0.99), rec_sorted[-1] if rec_sorted else 0))
    print("MST nodes             %d" % len(node_sizes))
    print("MST node bytes        %d (%.2f MB), mean %d, median %d, p99 %d, max %d" % (
        node_total, node_total / 1e6, node_total // max(len(node_sizes), 1),
        pct(node_sorted, 0.5), pct(node_sorted, 0.99), node_sorted[-1] if node_sorted else 0))
    print("MST share of payload  %.1f%%" % (100.0 * node_total / max(node_total + rec_total, 1)))
    print("entries per node      mean %.1f, max %d" % (
        sum(node_entries) / max(len(node_entries), 1), max(node_entries) if node_entries else 0))
    print("tree height           %d levels (root layer %d by key hash)" % (
        max_depth + 1, max((leading_zero_pairs(k) for k in records), default=0)))
    print("bytes per level       " + ", ".join(
        "L%d: %d nodes avg %d B" % (d, len(v), sum(v) // len(v))
        for d, v in sorted(nodes_by_depth.items())))
    path_bytes = sum(sum(v) // len(v) for v in nodes_by_depth.values())
    print("one write rewrites    ~%d nodes, ~%d bytes of MST plus the commit (average path)" % (
        max_depth + 1, path_bytes))
    print("flat key index        %d key bytes + %d CID bytes = %.2f MB if every key and CID sat in RAM" % (
        key_bytes, 36 * n, (key_bytes + 36 * n) / 1e6))
    print("blocks not reachable  %d, missing %d" % (
        len(blocks) - 1 - len(node_sizes) - len(set(records.values())), missing))
    print("by collection (count, bytes, mean):")
    for coll, count in by_coll_count.most_common(12):
        print("  %-36s %8d %10d %6d" % (coll, count, by_coll_bytes[coll], by_coll_bytes[coll] // count))


if __name__ == "__main__":
    main(sys.argv[1])
