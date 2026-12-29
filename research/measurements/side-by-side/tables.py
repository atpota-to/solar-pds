#!/usr/bin/env python3
"""Prints the tables of README.md from results/main, slow and small.jsonl: the median of the rounds
for every figure. The two about a server that is left alone come from results/quiet and relays.jsonl,
which have one line for each server and no second Solar PDS. Every row has to be there; show.py takes
any file.
python3 tables.py > results/tables.md"""
import json, os
from statistics import median
HERE = os.path.dirname(os.path.abspath(__file__))
TITLES = {
    "ours": "**Solar PDS**", "ours=again": "Solar PDS, once more", "reference": "reference 0.7.3",
    "zds": "zds 0.31.12", "cocoon": "Cocoon 0.17.1", "cocoon_full": "Cocoon, full sync", "vlpds": "vlpds 1.5.1",
    "tranquil": "Tranquil 0.10.0, Postgres", "tranquil_store": "Tranquil 0.10.0, own store", "rsky": "rsky 1.16.0",
    "crates": "atproto-crates 0.16.0-rc.2", "pegasus": "Pegasus 95bb2c2", "pdsjs": "pds.js 2.5.2", "rustproto": "rustproto 0.4.0",
    "millipds": "millipds faf0c36"}


def rounds(name):
    out = {}
    for line in open(f"{HERE}/results/{name}.jsonl"):
        d = json.loads(line)
        assert "failed" not in d, d
        out.setdefault(d.get("as", d["name"]), []).append(d)
    return out


main, slow, small = rounds("main"), rounds("slow"), rounds("small")
quiet, relays = rounds("quiet"), rounds("relays")  # one of each, and no second Solar PDS


def mid(runs, *keys):
    """The median over the rounds of what is found under these keys, or None."""
    found = []
    for d in runs:
        for k in keys: d = d.get(k) if isinstance(d, dict) else None
        if d is not None: found.append(d)
    return median(found) if found else None


def show(x, digits=None):
    if x is None: return "-"
    if digits is None: digits = 0 if x >= 100 else 1 if x >= 10 else 2
    return f"{x:,.{digits}f}"


def op(name, key, digits=None, unit=1):
    """A column: one figure of one load."""
    def cell(r):
        x = mid(r, "ops", name, key)
        return show(None if x is None else x / unit, digits)
    return cell


def memory(when):
    """The server's own, and after a plus sign that of what runs beside it. Kilobytes to megabytes."""
    def cell(r):
        beside = mid(r, when + "_helpers", "Pss")
        return show(mid(r, when, "Pss") / 1024) + (f" + {show(beside / 1024)}" if beside else "")
    return cell


def wakes(r):
    return show((mid(r, "idle", "switches") + mid(r, "idle", "helper_switches")) / 20, 1)


def refused(name):
    def cell(r):
        if name not in r[0]["ops"]: return "-"
        answers = [d["ops"][name]["statuses"] for d in r]
        return f"{sum(c for s in answers for k, c in s.items() if k != '200'):,} of {sum(sum(s.values()) for s in answers):,}"
    return cell


def unsigned(r):
    """Posts that were taken and are not in the signed tree afterwards, in each round."""
    return " / ".join(str(d["posts"]["before"]["signed"] + d["posts"]["taken"] - d["posts"]["after"]["signed"]) for d in r)


def turned_away(r):
    return "yes" if any(s in ("429", "503") for d in r for s in d["ops"]["getRepo c8 gzip"]["statuses"]) else "no"


def table(title, columns, series=main, rows=None, note=""):
    print(f"\n### {title}\n")
    print("| server | " + " | ".join(c for c, _ in columns) + " |\n| --- |" + " ---: |" * len(columns))
    for n in rows or TITLES:
        cells = [cell(series[n]) for _, cell in columns]
        if any(c != "-" for c in cells): print(f"| {TITLES[n]} | " + " | ".join(cells) + " |")
    if note: print("\n" + note)


table("At rest", [
    ("memory just started, MB", memory("fresh")),
    ("after the load, MB", memory("after")),
    ("wake-ups a second", wakes),
    ("processor, % of one", lambda r: show(mid(r, "idle", "cpu_ms") / 20 / 10, 3)),
    ("start, files not in memory, ms", lambda r: show(mid(r, "start_cold_ms"), 0)),
    ("start again, ms", lambda r: show(mid(r, "start_warm_ms"), 0)),
], note="""After the plus sign is what runs beside the server: MinIO, or PostgreSQL. The other
columns have it included: about 490 of vlpds's 1,316 wake-ups are MinIO's, and half
of Tranquil's 41 are PostgreSQL's. A wake-up is a context switch of any thread.""")


def rest(series, *columns, minutes=False):
    """The mean a second of some columns of the rest, or its lowest and highest minute."""
    def each(rows): return sum(r[c] for r in rows for c in columns) / sum(r[0] for r in rows)
    def cell(r):
        rows = series[r[0]["name"]][0]["rest"]
        if not minutes: return show(each(rows))
        found = [each(rows[i:i + 12]) for i in range(0, len(rows) - 11, 12)]
        return f"{show(min(found))} to {show(max(found))}"
    return cell


def alone(name):
    """What a request that came by itself cost, less what the server would have used in that time at rest."""
    def cell(r):
        one, rows = r[0]["ops"].get(name), r[0]["rest"]
        if not one or "ok" not in one: return "-"
        cost = one["server_cpu_ms_each"] - sum(x[1] for x in rows) / sum(x[0] for x in rows) / one["per_second"]
        return show(cost) if cost > 0 else "lost in the rest"
    return cell


ONCE = [n for n in TITLES if n != "ours=again"]
table("Left alone for longer", [
    ("processor, ms a second", rest(quiet, 1)), ("wake-ups a second", rest(quiet, 3, 4)),
    ("processor with four readers that ping, ms a second", rest(relays, 1)), ("its lowest and highest minute", rest(relays, 1, minutes=True)),
    ("wake-ups a second then", rest(relays, 3, 4))], quiet, ONCE, note="""Measured on 29 December, all fourteen at once on the same two processors, once each.
The first two columns are fifteen minutes with one silent reader of the firehose,
begun three minutes after the last request. The others are ten minutes with four
readers that each ping the server every thirty seconds, as Bluesky's relay does, two
minutes after a fresh start and three seconds of reading, so the pings are not the
only difference. MinIO and PostgreSQL are included. Ten milliseconds a second would be
one per cent of a processor. millipds did not answer the pings.""")

table("Processor time for a request that comes by itself, ms", [
    ("a record", alone("getRecord")), ("100 posts", alone("firstPage")), ("a record with its proof", alone("proof")),
    ("the session", alone("getSession")), ("1 MB picture", alone("getBlob")), ("upload of 1 MB", alone("uploadBlob")),
    ("a post", alone("createRecord")), ("a timeline", alone("timeline"))], quiet, ONCE, note="""From the first of the two runs of 29 December: one client, half a second between two
requests, and up to three servers busy at a time, but for the first half-minute, when
Solar PDS, zds and Cocoon were asked while the others were still starting. What the
server uses at rest in that time is taken out. At vlpds that is ten milliseconds for
each request, more than some of them cost, so its other figures here can be out by a
millisecond or two. Most requests cost more by themselves than among many, whose
figures are in the table of [processor time](#processor-time-for-a-request-ms). A
dash: not asked.""")

table("One client at a time, ms at the median", [
    ("a record", op("getRecord c1", "p50_ms")),
    ("100 posts", op("firstPage c1", "p50_ms")),
    ("a record with its proof", op("proof c1", "p50_ms")),
    ("1 MB picture", op("getBlob c1", "p50_ms")),
    ("upload of 1 MB", op("uploadBlob c1", "p50_ms")),
    ("whole account after a post", op("getRepo after a post", "p50_ms")),
    ("the same once more", op("getRepo the same again", "p50_ms")),
], note="""An upload is not the same promise everywhere. Solar PDS, Tranquil, atproto-crates,
millipds and Cocoon with full sync have the picture on the disk before they answer.
Cocoon by itself answers first, and zds forces it there when a post first names it.
The reference, rsky, Pegasus, pds.js and rustproto never force the file. How vlpds
and its MinIO do it was not looked at.""")

table("A new post", [
    ("one after another, ms", op("createRecord c1", "p50_ms")),
    ("p99", op("createRecord c1", "p99_ms")),
    ("disk, KB", op("createRecord c1", "disk_each", 0, 1024)),
    ("now and then, ms", op("createRecord now and then", "p50_ms")),
    ("event on the firehose, ms", op("createRecord now and then", "lag_p50_ms")),
    ("processor, ms", op("createRecord now and then", "server_cpu_ms_each")),
], note="""The last three columns are of posts 0.7 seconds apart, and their processor time has in
it whatever the server does in between; at vlpds that is most of it. The disk column
is all that the disk was given for each post, the file system's own notes included.""")

table("Many at once, answers a second", [
    ("a record, 8 clients", op("getRecord c8", "per_second", 0)),
    ("100 posts, 8", op("firstPage c8", "per_second", 0)),
    ("proof, 8", op("proof c8", "per_second", 0)),
    ("new posts, 8 people", op("createRecord c8 people8", "per_second", 0)),
    ("refused", refused("createRecord c8 people8")),
    ("new posts, 32 clients of 8 people", op("createRecord c32 people8", "per_second", 0)),
    ("refused", refused("createRecord c32 people8")),
])

table("Eight clients posting to one account", [
    ("new posts a second", op("createRecord c8", "per_second", 0)),
    ("refused", refused("createRecord c8")),
    ("taken, and missing from the signed copy, in each round", unsigned),
], note="""Each round has 400 such posts, 40 more to warm up, and 230 by one client before them.""")

table("Processor time for a request, ms", [
    ("a record", op("getRecord c8", "server_cpu_ms_each", 3)),
    ("100 posts", op("firstPage c8", "server_cpu_ms_each", 3)),
    ("proof", op("proof c8", "server_cpu_ms_each", 3)),
    ("new post", op("createRecord c1", "server_cpu_ms_each")),
    ("export after a post", op("getRepo after a post", "server_cpu_ms_each", 0)),
], note="""The three reads are from eight clients, the posts from one, one after another.""")

table("Reading while somebody posts, ms", [
    ("alone, median", op("reads alone", "p50_ms")),
    ("alone, p99", op("reads alone", "p99_ms")),
    ("beside, median", op("reads beside writes", "p50_ms")),
    ("beside, p99", op("reads beside writes", "p99_ms")),
    ("reads refused beside", refused("reads beside writes")),
], note="""A hundred records a second are asked for here and not one after another, so a request
may find the processor asleep. A writer keeps it awake, which is probably why
several servers read faster beside one.""")

table("Forced writes that take 5 ms longer", [
    ("a new post, ms", op("createRecord c1", "p50_ms")),
    ("p99", op("createRecord c1", "p99_ms")),
    ("new posts a second, 8 people", op("createRecord c8 people8", "per_second", 0)),
    ("refused", refused("createRecord c8 people8")),
    ("a record while somebody posts, median", op("reads beside writes", "p50_ms")),
    ("p99", op("reads beside writes", "p99_ms")),
], slow, note="""Cocoon (without full sync) and Pegasus answer before a post is forced to the disk, so
their times for one are mostly without a forced write. At vlpds many forced writes
escaped the delay, so its time for a post is too good. The writer beside the reads
gave up at Pegasus after 21 refusals in every round.""")

table("A timeline passed on to a stand-in AppView", [
    ("one client, ms", op("timeline c1", "p50_ms")),
    ("8 clients, ms", op("timeline c8", "p50_ms")),
    ("p99", op("timeline c8", "p99_ms")),
    ("processor, ms", op("timeline c8", "server_cpu_ms_each")),
    ("new connections", op("timeline c8", "hellos", 0)),
], rows=[n for n in TITLES if "timeline c1" in main[n][0]["ops"]], note="""A new connection costs 60 ms here and an answer 30. Both are made up, and there is no TLS.
The last four columns are of 240 requests by eight clients. Solar PDS keeps no more than
four connections, so when eight ask at once it opens some anew, and those are its p99.
Cocoon and rsky pass on to https addresses only and could not be tried. Tranquil,
atproto-crates, Pegasus and rustproto were not set up for it.""")

table("Eight exports at once, compression offered", [
    ("each, ms", op("getRepo c8 gzip", "p50_ms", 0)),
    ("exports a second", op("getRepo c8 gzip", "per_second", 1)),
    ("MB sent", op("getRepo c8 gzip", "bytes_each", 1, 1048576)),
    ("clients told to come back", turned_away),
], note="""Where it says yes the time is of the exports that were let in, at Solar PDS four at once,
so compare the exports a second. The rest were refused and asked again at once. zds,
rsky and vlpds take four at once too, but let the rest wait. Nothing is written
meanwhile, so zds sends the export that it has kept.""")

table("On a machine that says it has 1 GB, two rounds", [
    ("memory just started, MB", memory("fresh")),
    ("after the load, MB", memory("after")),
    ("a record, ms", op("getRecord c1", "p50_ms")),
    ("a new post, ms", op("createRecord c1", "p50_ms")),
], small, ["reference", "pdsjs"])
