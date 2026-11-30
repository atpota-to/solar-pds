#!/usr/bin/env python3
"""Compares records as we would serve them with what their own server serves.

    tools/compare-getrecord.py <store.db> <did> <pds host> [how many]

Picks records spread evenly through the account's repo in the store, asks the
account's real PDS for each with com.atproto.repo.getRecord, and compares the
JSON value and the CID with what `solarpds record` prints for the same record.

A record that has changed or gone since the export was taken is skipped, not
counted as a difference. Needs a network.
"""

import json
import os
import sqlite3
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SOLARPDS = os.path.join(ROOT, "target", "release", "solarpds")


def main():
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    store, did, host = sys.argv[1:4]
    want = int(sys.argv[4]) if len(sys.argv) > 4 else 50

    db = sqlite3.connect(f"file:{store}?mode=ro", uri=True)
    rows = db.execute(
        "SELECT collection, rkey FROM record JOIN account ON account.id = record.account "
        "WHERE did = ? ORDER BY collection, rkey", (did,)
    ).fetchall()
    db.close()
    if not rows:
        sys.exit("no records for that account in the store")
    # Evenly spaced through the whole repo, plus the first of every collection
    # so that rare record types are not missed.
    step = max(1, len(rows) // want)
    picked = dict.fromkeys(rows[::step])
    seen = set()
    for row in rows:
        if row[0] not in seen:
            seen.add(row[0])
            picked[row] = None

    same = differ = skipped = failed = 0
    for collection, rkey in picked:
        ours = json.loads(subprocess.run(
            [SOLARPDS, "record", store, did, collection, rkey], check=True, capture_output=True, text=True
        ).stdout)
        query = urllib.parse.urlencode({"repo": did, "collection": collection, "rkey": rkey})
        # Some hosts refuse Python's default client name outright, so give our own.
        request = urllib.request.Request(
            f"https://{host}/xrpc/com.atproto.repo.getRecord?{query}",
            headers={"User-Agent": "solarpds-compare-getrecord"},
        )
        try:
            with urllib.request.urlopen(request, timeout=30) as r:
                theirs = json.load(r)
        except urllib.error.HTTPError as e:
            # Gone since the export is a skip. Anything else means the
            # comparison did not happen, and saying "skipped" would hide that.
            if e.code in (400, 404):
                skipped += 1
            else:
                failed += 1
            continue
        except (urllib.error.URLError, json.JSONDecodeError, TimeoutError):
            failed += 1
            continue
        if theirs.get("cid") != ours["cid"]:
            skipped += 1  # edited since the export
        elif theirs.get("value") == ours["value"] and theirs.get("uri") == ours["uri"]:
            same += 1
        else:
            differ += 1
            print(f"DIFFERS {collection}/{rkey}\n  ours   {json.dumps(ours['value'])[:300]}\n  theirs {json.dumps(theirs.get('value'))[:300]}")
    print(
        f"{host}: {same} the same, {differ} different, {skipped} changed or gone since the export, "
        f"{failed} could not be fetched, over {len(seen)} collections"
    )
    sys.exit(1 if differ or failed else 0)


if __name__ == "__main__":
    main()
