"""Writes the same records to the reference PDS (@atproto/pds 0.6.1, run on
this machine by tests/oracles/reference-pds/run.mjs) and to Solar PDS, and
prints each answer side by side: status, error name, validationStatus.

    python3 -I reference-records.py <worktree> <solarpds binary>

Needs `npm ci` in tests/oracles/reference-pds. Sends nothing anywhere but
to the two servers on this machine.
"""
import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

worktree, binary = sys.argv[1:3]
work = tempfile.mkdtemp()


def xrpc(base, nsid, body, token=None):
    request = urllib.request.Request(f"{base}/xrpc/{nsid}", data=json.dumps(body).encode(), method="POST")
    request.add_header("content-type", "application/json")
    if token:
        request.add_header("authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request) as answer:
            return answer.status, json.loads(answer.read() or b"null")
    except urllib.error.HTTPError as e:
        text = e.read()
        try:
            return e.code, json.loads(text)
        except ValueError:
            return e.code, {"raw": text[:200].decode(errors="replace")}


runner = subprocess.Popen(["node", f"{worktree}/tests/oracles/reference-pds/run.mjs", f"{work}/reference"],
                          stdout=subprocess.PIPE, text=True)
_, _, _, reference = runner.stdout.readline().split()
did = "did:plc:recordcheck2222222222222"
subprocess.run([binary, "create-account", f"{work}/s.db", did], check=True, capture_output=True)
made = subprocess.run([binary, "app-password", f"{work}/s.db", did, "create", "probe"], check=True,
                      capture_output=True, text=True).stdout
password = [l.split(": ", 1)[1] for l in made.splitlines() if l.startswith("app password")][0]
server = subprocess.Popen([binary, "serve", f"{work}/s.db", "--hostname", "pds.test", "--listen", "127.0.0.1:0"],
                          stdout=subprocess.PIPE, text=True)
solar = "http://" + server.stdout.readline().split()[2]
try:
    account = xrpc(reference, "com.atproto.server.createAccount",
                   {"handle": "probe.test", "email": "probe@example.com", "password": "probe-pass"})[1]
    servers = {
        "reference": (reference, account["did"], account["accessJwt"]),
        "solar": (solar, did, xrpc(solar, "com.atproto.server.createSession",
                                   {"identifier": did, "password": password})[1]["accessJwt"]),
    }
    NOW = "2026-12-01T00:00:00.000Z"
    CID = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm"
    RAW = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"
    URI = "at://did:plc:ewvi7nxzyoun6zhxrhs64oiz/app.bsky.feed.post/3kaaaaaaaaaa2"

    def post(**f):
        return {"$type": "app.bsky.feed.post", "text": "hi", "createdAt": NOW, **f}

    def like(subject):
        return {"$type": "app.bsky.feed.like", "subject": subject, "createdAt": NOW}

    def card(description):
        return post(embed={"$type": "app.bsky.embed.external",
                           "external": {"uri": "https://example.com", "title": "t", "description": description}})

    def labeler(description):
        return {"$type": "app.bsky.labeler.service", "createdAt": NOW, "policies": {
            "labelValues": ["x-one"],
            "labelValueDefinitions": [{"identifier": "x-one", "severity": "inform", "blurs": "none",
                                       "locales": [{"lang": "en", "name": "One", "description": description}]}]}}

    def generator(description):
        return {"$type": "app.bsky.feed.generator", "did": "did:web:feed.test", "displayName": "F",
                "description": description, "createdAt": NOW}

    cases = [
        ("profile description, 300 graphemes", "putRecord", "app.bsky.actor.profile", "self",
         {"$type": "app.bsky.actor.profile", "description": "x" * 300}),
        ("profile description, a number", "putRecord", "app.bsky.actor.profile", "self",
         {"$type": "app.bsky.actor.profile", "description": 5}),
        ("profile description, 256 graphemes (control)", "putRecord", "app.bsky.actor.profile", "self",
         {"$type": "app.bsky.actor.profile", "description": "x" * 256}),
        ("feed generator description, 301 graphemes", "createRecord", "app.bsky.feed.generator", None,
         generator("y" * 301)),
        ("feed generator description, 300 graphemes (control)", "createRecord", "app.bsky.feed.generator", None,
         generator("y" * 300)),
        ("link card description, an object", "createRecord", "app.bsky.feed.post", None, card({"a": 1})),
        ("link card description, text (control)", "createRecord", "app.bsky.feed.post", None, card("fine")),
        ("labeler label description, a number", "putRecord", "app.bsky.labeler.service", "self", labeler(5)),
        ("labeler label description, text (control)", "putRecord", "app.bsky.labeler.service", "self",
         labeler("fine")),
        ("like of a strongRef typed as a post", "createRecord", "app.bsky.feed.like", None,
         like({"$type": "app.bsky.feed.post", "uri": URI, "cid": CID})),
        ("like of a strongRef typed with #main", "createRecord", "app.bsky.feed.like", None,
         like({"$type": "com.atproto.repo.strongRef#main", "uri": URI, "cid": CID})),
        ("like of a strongRef typed as one (control)", "createRecord", "app.bsky.feed.like", None,
         like({"$type": "com.atproto.repo.strongRef", "uri": URI, "cid": CID})),
        ("reply typed as a like", "createRecord", "app.bsky.feed.post", None,
         post(reply={"$type": "app.bsky.feed.like", "root": {"uri": URI, "cid": CID},
                     "parent": {"uri": URI, "cid": CID}})),
        ("embed named images#main, no images", "createRecord", "app.bsky.feed.post", None,
         post(embed={"$type": "app.bsky.embed.images#main"})),
        ("embed named com.example.embed (control)", "createRecord", "app.bsky.feed.post", None,
         post(embed={"$type": "com.example.embed"})),
        ("embed with an empty $type", "createRecord", "app.bsky.feed.post", None, post(embed={"$type": ""})),
        ("a CIDv0 in a like's subject", "createRecord", "app.bsky.feed.like", None,
         like({"uri": URI, "cid": "QmbWqxBEKC3P8tqsKc98xmWNzrzDtRLMiMPL8wBuTGsMnR"})),
        ("a legacy blob shape in a field no lexicon names", "createRecord", "app.bsky.feed.post", None,
         post(extra={"cid": RAW, "mimeType": "image/png"})),
        ("a facet byteEnd of 2^53", "createRecord", "app.bsky.feed.post", None,
         post(facets=[{"index": {"byteStart": 0, "byteEnd": 2 ** 53},
                       "features": [{"$type": "app.bsky.richtext.facet#tag", "tag": "x"}]}])),
    ]
    for name, method, collection, rkey, record in cases:
        got = {}
        for server_name, (base, d, token) in servers.items():
            body = {"repo": d, "collection": collection, "record": record}
            if rkey:
                body["rkey"] = rkey
            status, answer = xrpc(base, f"com.atproto.repo.{method}", body, token)
            answer = answer or {}
            got[server_name] = (status, answer.get("error"), answer.get("validationStatus"))
        mark = "same" if got["reference"] == got["solar"] else "DIFFERENT"
        print(f"{mark:9} {name}: reference {got['reference']}, solar {got['solar']}")
finally:
    server.kill()
    runner.kill()
