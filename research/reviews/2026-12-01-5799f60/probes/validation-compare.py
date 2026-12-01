"""Compares the outcomes of validation-reference.mjs and the Rust probe
review12_probe_validate over the same corpus, grouping the differences.

    python3 -I validation-compare.py corpus.jsonl reference.txt solar.txt
"""
import collections
import json
import sys

corpus = {}
for line in open(sys.argv[1]):
    c = json.loads(line)
    corpus[c["id"]] = c
ref = dict(l.rstrip("\n").split("\t") for l in open(sys.argv[2]))
sol = dict(l.rstrip("\n").split("\t") for l in open(sys.argv[3]))
# Refusals before the lexicon check count as one outcome: refused.
REFUSED = {"badrequest", "badjson", "baddata", "badtype", "legacy", "invalid", "badrkey"}


def same(a, b):
    return a == b or {a, b} <= REFUSED


groups = collections.defaultdict(list)
for i, c in corpus.items():
    r, s = ref[str(i)], sol[str(i)]
    if not same(r, s):
        groups[(r, s, c["note"].split(":")[-1].strip()[:60])].append(c)
total = 0
for (r, s, note), cs in sorted(groups.items(), key=lambda kv: -len(kv[1])):
    total += len(cs)
    ex = cs[0]
    print(f"{len(cs):4} reference={r:10} solar={s:8} {note} | e.g. {ex['collection']} {ex['note'][:90]} rkey={ex['rkey'][:15]}")
print(f"{total} of {len(corpus)} cases differ")
