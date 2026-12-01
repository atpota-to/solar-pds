import sys, collections
MARK = b"GET /MARKER HTTP/1.1\r\nHost: m\r\n\r\n"
corpus = [bytes.fromhex(l.strip())[:-len(MARK)] for l in open("corpus.hex")]
def load(p): return [l.rstrip("\n").split("\t") for l in open(p)]
ours, h11r, node, nodel, go = load("ours.tsv"), load("h11.tsv"), load("node.tsv"), load("node_lenient.tsv"), load("go.tsv")
assert len(ours) == len(corpus) == len(h11r) == len(node) == len(go)

def ours_class(o):
    # what the server does: 'reject', 'close' (answers then closes), or 'next' (would read the bytes after the head as another request)
    if o[0] != "ok": return "reject"
    body = o[5]
    nobody = body in ("none", "len:0")
    return "next" if (o[4] == "ka" and nobody) else "close"
def other_class(name, r):
    # 'reject', 'nobody' (reads what follows as a new request), 'body' (takes following bytes as body)
    if r[0] != "ok": return "reject"
    if name == "h11":
        return "nobody" if r[5] in ("none", "ContentLengthReader:0") else "body"
    if name in ("node", "nodel"):
        return "nobody" if r[5] == "none" else "body"
    if name == "go":
        return "nobody" if r[5] == "none" else "body"

stats = collections.Counter()
danger = collections.defaultdict(list)
lenient = collections.defaultdict(list)
for i, c in enumerate(corpus):
    oc = ours_class(ours[i])
    for name, res in (("h11", h11r), ("node", node), ("nodel", nodel), ("go", go)):
        xc = other_class(name, res[i])
        stats[(name, oc, xc)] += 1
        if oc == "next" and xc == "body":
            danger[name].append(i)
        if oc != "reject" and xc == "reject":
            lenient[name].append(i)
for k in sorted(stats): print(k, stats[k])
print()
for name in danger:
    print("DANGER vs", name, len(danger[name]))
    for i in danger[name][:40]:
        print("  ", i, repr(corpus[i]), "| ours:", ours[i], "| theirs:", {"h11": h11r, "node": node, "nodel": nodel, "go": go}[name][i])
print()
# accepted by us, rejected by all three strict parsers
allrej = sorted(set(lenient["h11"]) & set(lenient["node"]) & set(lenient["go"]))
print("accepted by ours, rejected by h11+node+go:", len(allrej))
for i in allrej[:60]:
    print("  ", i, repr(corpus[i]), ours[i])
import collections as C
for name in ("h11", "node", "go"):
    only = [i for i in lenient[name]]
    print("accepted by ours, rejected by", name, ":", len(only))
    shown = 0
    for i in only:
        if shown >= 45: break
        print("    ", i, repr(corpus[i]), ours[i][1:6], {"h11": h11r, "node": node, "go": go}[name][i][1:3]); shown += 1
