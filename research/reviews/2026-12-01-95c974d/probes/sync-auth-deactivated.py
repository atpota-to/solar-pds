#!/usr/bin/env python3
"""The review of 9bce856's sync-auth.py, run at 95c974d, then again with both
accounts deactivated by their owners. Sends the same read-only calls, with the same Authorization headers, to the
reference PDS (@atproto/pds 0.6.1, started with tests/oracles/reference-pds/run.mjs
and its local PLC directory) and to a Solar PDS, and prints how each answered.

    python3 -I sync-auth.py <worktree> <solarpds binary>

Nothing leaves this machine.
"""

import json
import os
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

worktree, solarpds = sys.argv[1], sys.argv[2]
work = tempfile.mkdtemp(prefix="sync-auth-", dir=os.environ.get("WORK"))


def call(base, method, nsid, query="", body=None, headers=None):
    url = f"{base}/xrpc/{nsid}" + (f"?{query}" if query else "")
    data = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(url, data=data, method=method)
    if data is not None:
        request.add_header("content-type", "application/json")
    for name, value in (headers or {}).items():
        request.add_header(name, value)
    try:
        with urllib.request.urlopen(request, timeout=30) as answer:
            raw = answer.read()
            try:
                return answer.status, json.loads(raw or b"null")
            except ValueError:
                return answer.status, {"bytes": len(raw)}
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            return e.code, json.loads(raw)
        except ValueError:
            return e.code, {"raw": raw[:100].decode(errors="replace")}


runner = subprocess.Popen(
    ["node", os.path.join(worktree, "tests/oracles/reference-pds/run.mjs"), os.path.join(work, "reference")],
    stdout=subprocess.PIPE, text=True,
)
server = None
try:
    _, plc, _, reference = runner.stdout.readline().split()
    did = "did:plc:syncauthcheck2222222222"
    store = os.path.join(work, "store.db")
    subprocess.run([solarpds, "create-account", store, did], check=True, capture_output=True)
    made = subprocess.run([solarpds, "app-password", store, did, "create", "probe"],
                          check=True, capture_output=True, text=True).stdout
    password = next(l.split(": ", 1)[1] for l in made.splitlines() if l.startswith("app password"))
    server = subprocess.Popen([solarpds, "serve", store, "--hostname", "pds.test", "--listen", "127.0.0.1:0"],
                              stdout=subprocess.PIPE, text=True)
    solar = "http://" + server.stdout.readline().split()[-1]

    ref_made = call(reference, "POST", "com.atproto.server.createAccount",
                    body={"handle": "probe.test", "email": "probe@example.com", "password": "probe-pass"})[1]
    sol_session = call(solar, "POST", "com.atproto.server.createSession",
                       body={"identifier": did, "password": password})[1]
    accounts = {
        "reference": (reference, ref_made["did"], ref_made["accessJwt"], ref_made["refreshJwt"]),
        "solar": (solar, did, sol_session["accessJwt"], sol_session["refreshJwt"]),
    }
    # A record in each, for getRecord.
    rkeys = {}
    for name, (base, d, access, _) in accounts.items():
        status, out = call(base, "POST", "com.atproto.repo.createRecord", body={
            "repo": d, "collection": "app.bsky.feed.post",
            "record": {"text": "hi", "createdAt": "2026-12-01T00:00:00.000Z"}},
            headers={"authorization": f"Bearer {access}"})
        rkeys[name] = out["uri"].rsplit("/", 1)[1]

    other = {"reference": "solar", "solar": "reference"}
    server_did = {name: call(base, "GET", "com.atproto.server.describeServer")[1]["did"]
                  for name, (base, _, _, _) in accounts.items()}

    def service_token(n, nsid):
        base, _, access, _ = accounts[n]
        status, out = call(base, "GET", "com.atproto.server.getServiceAuth",
                           f"aud={server_did[n]}&lxm={nsid}", headers={"authorization": f"Bearer {access}"})
        token = out.get("token", f"none:{status}:{out}")
        if nsid.endswith("getLatestCommit"):
            print(f"service token from {n} for {nsid}: {token[:24]}...")
        return token
    headers = {
        "none": lambda n: {},
        "own access token": lambda n: {"authorization": f"Bearer {accounts[n][2]}"},
        "garbage bearer": lambda n: {"authorization": "Bearer not.a.token"},
        "own refresh token": lambda n: {"authorization": f"Bearer {accounts[n][3]}"},
        "other server's access token": lambda n: {"authorization": f"Bearer {accounts[other[n]][2]}"},
        "basic": lambda n: {"authorization": "Basic dXNlcjpwYXNz"},
        "dpop": lambda n: {"authorization": "DPoP not.a.token", "dpop": "not.a.proof"},
        "unknown scheme": lambda n: {"authorization": "Token abc"},
        "service token for this server and method": "service",
    }
    calls = [
        ("com.atproto.sync.getLatestCommit", lambda n, d: f"did={d}"),
        ("com.atproto.sync.getRepoStatus", lambda n, d: f"did={d}"),
        ("com.atproto.sync.listRepos", lambda n, d: ""),
        ("com.atproto.sync.getRepo", lambda n, d: f"did={d}"),
        ("com.atproto.sync.listBlobs", lambda n, d: f"did={d}"),
        ("com.atproto.sync.getRecord", lambda n, d: f"did={d}&collection=app.bsky.feed.post&rkey={rkeys[n]}"),
        ("com.atproto.sync.getBlob", lambda n, d: f"did={d}&cid=bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"),
        ("com.atproto.repo.describeRepo", lambda n, d: f"repo={d}"),
        ("com.atproto.repo.getRecord", lambda n, d: f"repo={d}&collection=app.bsky.feed.post&rkey={rkeys[n]}"),
        ("com.atproto.repo.listRecords", lambda n, d: f"repo={d}&collection=app.bsky.feed.post"),
    ]
    calls += [
        ("com.atproto.identity.resolveHandle", lambda n, d: "handle=nobody.invalid"),
        ("com.atproto.server.describeServer", lambda n, d: ""),
    ]

    def compare(phase):
      differ = 0
      for nsid, query in calls:
        for label, header in headers.items():
            got = {}
            for name, (base, d, _, _) in accounts.items():
                given = ({"authorization": f"Bearer {service_token(name, nsid)}"}
                         if header == "service" else header(name))
                status, body = call(base, "GET", nsid, query(name, d), headers=given)
                got[name] = (status, body.get("error") if isinstance(body, dict) else None)
            same = got["reference"] == got["solar"]
            # 200 and 4xx kinds agreeing is what matters; the error names too.
            mark = "same" if same else "DIFF"
            differ += not same
            print(f"{phase:11} {mark:4} {nsid:34} {label:28} reference {got['reference']}  solar {got['solar']}")
      print(f"{phase}: {differ} differ")

    compare("active")
    # The reference's own account deactivates itself; Solar's session is an
    # app password's, which may not, so the owner's command does it.
    base, d, access, _ = accounts["reference"]
    status, out = call(base, "POST", "com.atproto.server.deactivateAccount", body={},
                       headers={"authorization": f"Bearer {access}"})
    print(f"reference deactivateAccount: {status} {out}")
    done = subprocess.run([solarpds, "deactivate", store, did], capture_output=True, text=True)
    print(f"solar deactivate: {done.returncode} {done.stdout.strip()} {done.stderr.strip()}")
    compare("deactivated")
finally:
    if server:
        server.kill()
    runner.kill()
