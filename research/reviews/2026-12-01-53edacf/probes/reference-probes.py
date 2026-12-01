"""Probes of 53edacf against the reference PDS (@atproto/pds 0.6.1) and the
reference PLC directory (@did-plc/server 0.0.1), run on this machine by
tests/oracles/reference-pds/run.mjs, as tools/compare-moving.sh runs them.

    python3 -I probes/reference-probes.py <worktree> <solarpds binary>

Needs `npm ci` done in <worktree>/tests/oracles/reference-pds (compare-moving.sh
does it). A small proxy on this machine stands between solarpds and the
reference where a probe needs to fail a request or act at a given moment.

A. A deactivated account on the reference: what a write, describeRepo,
   resolveHandle and getRepo (with and without the owner's token) answer.
D. move-in whose first run fails on the one blob (the proxy answers 502
   once): run again, then finished with the code. Are the blobs here?
C. move-out, with a post written here (solarpds write) when the repo
   reaches the reference. Does the reference have that post?
B. The account of C, moved out, written to on the reference, then moved
   back in with move-in. Does the second half finish?
"""
import json, os, sqlite3, subprocess, sys, tempfile, threading, urllib.error, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

worktree, solar = sys.argv[1:3]
work = tempfile.mkdtemp(prefix="review11-ref-")
runner = subprocess.Popen(["node", f"{worktree}/tests/oracles/reference-pds/run.mjs", f"{work}/reference"],
                          stdout=subprocess.PIPE, text=True)
_, plc, _, pds = runner.stdout.readline().split()
print(f"reference: plc {plc} pds {pds}")


def xrpc(method, nsid, body=None, token=None, kind="application/json", query="", base=None):
    data = body if isinstance(body, bytes) else (json.dumps(body).encode() if body is not None else None)
    request = urllib.request.Request(f"{base or pds}/xrpc/{nsid}{query}", data=data, method=method)
    if data is not None:
        request.add_header("content-type", kind)
    if token:
        request.add_header("authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request) as answer:
            text = answer.read()
            return answer.status, (json.loads(text) if text and text[:1] in b"{[" else text)
    except urllib.error.HTTPError as e:
        text = e.read()
        try:
            return e.code, json.loads(text)
        except ValueError:
            return e.code, text


def solarpds(*args):
    run = subprocess.run([solar, *args], capture_output=True, text=True)
    return run.returncode, (run.stdout + run.stderr).strip()


def code_for(did):
    return sqlite3.connect(f"{work}/reference/account.sqlite").execute(
        "SELECT token FROM email_token WHERE purpose = 'plc_operation' AND did = ?", (did,)).fetchone()[0]


def account(handle):
    status, made = xrpc("POST", "com.atproto.server.createAccount",
                        {"handle": handle, "email": f"{handle}@example.com", "password": "pass-" + handle})
    assert status == 200, made
    return made["did"], made["accessJwt"]


def post(did, token, text, embed=None):
    record = {"$type": "app.bsky.feed.post", "text": text, "createdAt": "2026-12-01T00:00:00.000Z"}
    if embed:
        record["embed"] = embed
    status, got = xrpc("POST", "com.atproto.repo.createRecord",
                       {"repo": did, "collection": "app.bsky.feed.post", "record": record}, token)
    assert status == 200, got


# A proxy in front of the reference; HOOKS[nsid](handler) may answer itself
# (return (status, body)) or act and return None to pass the request on.
HOOKS = {}


class Proxy(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.forward()

    def do_POST(self):
        self.forward()

    def forward(self):
        length = int(self.headers.get("content-length") or 0)
        body = self.rfile.read(length) if length else (b"" if self.command == "POST" else None)
        nsid = self.path.split("?")[0].removeprefix("/xrpc/")
        hook = HOOKS.get(nsid)
        answered = hook(self) if hook else None
        if answered is None:
            request = urllib.request.Request(pds + self.path, data=body, method=self.command)
            for name in ("authorization", "content-type"):
                if self.headers.get(name):
                    request.add_header(name, self.headers[name])
            try:
                with urllib.request.urlopen(request) as answer:
                    status, data, kind = answer.status, answer.read(), answer.headers.get("content-type", "")
            except urllib.error.HTTPError as e:
                status, data, kind = e.code, e.read(), e.headers.get("content-type", "")
        else:
            status, data = answered
            kind = "application/json"
        self.send_response(status)
        self.send_header("content-type", kind or "application/octet-stream")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


proxy = ThreadingHTTPServer(("127.0.0.1", 0), Proxy)
threading.Thread(target=proxy.serve_forever, daemon=True).start()
via = f"http://127.0.0.1:{proxy.server_address[1]}"

try:
    # A. A deactivated account on the reference.
    did, token = account("deact.test")
    post(did, token, "before")
    print("A. deactivateAccount:", xrpc("POST", "com.atproto.server.deactivateAccount", {}, token)[0])
    record = {"repo": did, "collection": "app.bsky.feed.post",
              "record": {"$type": "app.bsky.feed.post", "text": "x", "createdAt": "2026-12-01T00:00:00.000Z"}}
    print("A. createRecord:", xrpc("POST", "com.atproto.repo.createRecord", record, token))
    print("A. describeRepo:", xrpc("GET", "com.atproto.repo.describeRepo", query=f"?repo={did}"))
    print("A. resolveHandle:", xrpc("GET", "com.atproto.identity.resolveHandle", query="?handle=deact.test"))
    print("A. getRepo, no token:", xrpc("GET", "com.atproto.sync.getRepo", query=f"?did={did}")[0])
    print("A. getRepo, the owner's token:", xrpc("GET", "com.atproto.sync.getRepo", token=token, query=f"?did={did}")[0])
    print("A. getLatestCommit, the owner's token:",
          xrpc("GET", "com.atproto.sync.getLatestCommit", token=token, query=f"?did={did}"))

    # D. A first move-in run that fails on the one blob.
    did, token = account("blobs.test")
    image = bytes((i * 31 + 7) % 251 for i in range(70_000))
    blob = xrpc("POST", "com.atproto.repo.uploadBlob", image, token, kind="image/png")[1]["blob"]
    post(did, token, "with an image", {"$type": "app.bsky.embed.images", "images": [{"alt": "", "image": blob}]})
    failed = []

    def fail_once(handler):
        if not failed:
            failed.append(True)
            return 502, b'{"error":"UpstreamFailure","message":"try again"}'
        return None

    HOOKS["com.atproto.sync.getBlob"] = fail_once
    store = f"{work}/d.db"
    moving = ["--from", via, "--handle", "blobs.test", "--password", "pass-blobs.test",
              "--hostname", "pds.solar.test", "--plc", plc]
    print("D. move-in, first run:", solarpds("move-in", store, *moving))
    print("D. move-in, run again:", solarpds("move-in", store, *moving))
    print("D. move-in, finished:", solarpds("move-in", store, *moving, "--token", code_for(did)))
    del HOOKS["com.atproto.sync.getBlob"]
    here = sqlite3.connect(store)
    blobs = here.execute("SELECT count(*) FROM blob b JOIN account a ON a.id = b.account WHERE a.did = ?",
                         (did,)).fetchone()[0]
    refs = here.execute("SELECT count(DISTINCT cid) FROM record_blob r JOIN account a ON a.id = r.account "
                        "WHERE a.did = ?", (did,)).fetchone()[0]
    status = here.execute("SELECT status FROM account WHERE did = ?", (did,)).fetchone()[0]
    print(f"D. here: status {status!r}, {blobs} blobs of the {refs} the records name")
    print("D. the reference, getBlob now:",
          xrpc("GET", "com.atproto.sync.getBlob", query=f"?did={did}&cid={blob['ref']['$link']}")[0])
    print("D. the reference, getRepoStatus:", xrpc("GET", "com.atproto.sync.getRepoStatus", query=f"?did={did}")[1])

    # C. move-out with a post written here when the repo reaches the reference.
    did, token = account("mover.test")
    post(did, token, "first, on the reference")
    store = f"{work}/c.db"
    moving = ["--from", pds, "--handle", "mover.test", "--password", "pass-mover.test",
              "--hostname", "pds.solar.test", "--plc", plc]
    print("C. move-in:", solarpds("move-in", store, *moving)[0],
          solarpds("move-in", store, *moving, "--token", code_for(did))[0])
    for name, text in (("here.json", "written on solar"), ("during.json", "written during the move out")):
        with open(f"{work}/{name}", "w") as f:
            json.dump({"$type": "app.bsky.feed.post", "text": text, "createdAt": "2026-12-01T01:00:00.000Z"}, f)
    print("C. write here:", solarpds("write", store, did, "create", "app.bsky.feed.post", f"{work}/here.json")[0])

    def write_during(handler):
        print("C. write here while the repo arrives:",
              solarpds("write", store, did, "create", "app.bsky.feed.post", f"{work}/during.json"))
        return None

    HOOKS["com.atproto.repo.importRepo"] = write_during
    print("C. move-out:", solarpds("move-out", store, did, "--to", via, "--password", "pass-mover.test", "--plc", plc))
    del HOOKS["com.atproto.repo.importRepo"]
    texts = sorted(r["value"]["text"] for r in xrpc(
        "GET", "com.atproto.repo.listRecords", query=f"?repo={did}&collection=app.bsky.feed.post")[1]["records"])
    print("C. the reference holds:", texts)
    here = sqlite3.connect(store)
    print("C. here:", here.execute("SELECT status, rev FROM account WHERE did = ?", (did,)).fetchone(),
          "; the reference's rev:", xrpc("GET", "com.atproto.sync.getLatestCommit", query=f"?did={did}")[1]["rev"])
    print("C. here, posts:", [json.loads(json.dumps(r)) for r in subprocess.run(
        [solar, "accounts", store], capture_output=True, text=True).stdout.splitlines()])

    # B. Written to on the reference, then moved back in.
    status, session = xrpc("POST", "com.atproto.server.createSession",
                           {"identifier": "mover.test", "password": "pass-mover.test"})
    post(did, session["accessJwt"], "written on the reference after moving back there")
    print("B. move-in again, first half:", solarpds("move-in", store, *moving))
    print("B. move-in again, second half:", solarpds("move-in", store, *moving, "--token", code_for(did)))
finally:
    runner.kill()
    proxy.shutdown()
