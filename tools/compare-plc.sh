#!/bin/sh
# Has the reference's did:plc library, `@did-plc/lib`, and Solar PDS's `plc`
# module judge the same operations, in both directions.
#
#   tools/compare-plc.sh
#
# The reference makes chains of operations, some tampered with, and says
# what each comes to; `solarpds plc check` must say the same: the same DID
# document, a tombstone, or a refusal. Then `solarpds plc genesis` makes a
# DID's first operation, and the reference must take it, and make the very
# same operation and DID from the same key.
#
# Then new accounts are made against the reference directory itself, one of
# them through something that loses an answer and shows the DID late, so that it
# takes `create-account` two runs.
#
# Then `plc change`, `recover`, `activate` and `announce` are run against it while others change
# the same DIDs with keys of every rank, up to 72 hours before and after that. What they do
# it has to take, and what they say of who can undo what has to be so.
#
# Last, the directory that the tests have in the place of that one
# (`tools/testkit/src/plc.rs`) and the reference are asked the same, some two
# thousand times, and must answer the same.
#
# Needs Node and Python 3. Fetches the reference packages from npm the first
# time.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
oracle=tests/oracles/reference-ts
tools/oracle-packages.sh reference-ts
cargo build --release --locked -p solarpds
bin="$built/solarpds"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

node "$oracle/plc-oracle.mjs" make "$work"
python3 -I - "$bin" "$work" <<'PY'
import json, subprocess, sys
bin, work = sys.argv[1], sys.argv[2]
cases = json.load(open(f"{work}/cases.json"))
failures = 0
for i, case in enumerate(cases):
    path = f"{work}/log-{i}.json"
    json.dump(case["log"], open(path, "w"))
    run = subprocess.run([bin, "plc", "check", case["did"], path], capture_output=True, text=True)
    if run.returncode == 0:
        ours = json.loads(run.stdout)
    elif "tombstoned" in run.stderr:
        ours = "tombstone"
    else:
        ours = "refused"
    want = case["expect"]
    if ours != want:
        failures += 1
        print(f"differs: {case['name']}: the reference says {json.dumps(want)[:200]}, ours {json.dumps(ours)[:200]} {run.stderr.strip()}")
print(f"solarpds plc check: {len(cases) - failures} of {len(cases)} cases as the reference has them")
sys.exit(1 if failures else 0)
PY

secret=0000000000000000000000000000000000000000000000000000000000000063
echo "$secret" > "$work/key"
"$bin" plc genesis "$work/key" --handle solar.test --pds https://pds.solar.test > "$work/genesis.json"
node "$oracle/plc-oracle.mjs" judge "$work/genesis.json" "$secret" solar.test https://pds.solar.test

# A new account's did:plc, sent to the reference directory itself, which
# checks it as plc.directory does: once with the store's rotation key alone,
# once with an owner's recovery key ahead of it.
mkfifo "$work/directory"
node "$oracle/plc-directory.mjs" > "$work/directory" &
directory_pid=$!
trap 'kill "$directory_pid" 2>/dev/null; rm -rf "$work"' EXIT
read -r _ _ directory < "$work/directory"
"$bin" create-account "$work/plain.db" --handle plain.pds.test --hostname pds.test \
  --plc "http://$directory" > "$work/plain.txt"
recovery="$("$bin" plc genesis "$work/key" --handle x.test --pds x.test | python3 -c "import json,sys; print(json.load(sys.stdin)['operation']['rotationKeys'][0])")"
"$bin" create-account "$work/recovered.db" --handle recovered.pds.test --hostname pds.test \
  --plc "http://$directory" --recovery-key "$recovery" > "$work/recovered.txt"
python3 -I - "$directory" "$work/plain.txt" "$work/recovered.txt" "$recovery" <<'PY'
import json, re, sys, urllib.request
directory, plain, recovered, recovery = sys.argv[1:5]
for path, first in [(plain, None), (recovered, recovery)]:
    text = open(path).read()
    did = re.search(r"did:plc:[a-z2-7]{24}", text).group(0)
    rotation = re.search(r"rotation key (did:key:\S+)", text).group(1)
    data = json.load(urllib.request.urlopen(f"http://{directory}/{did}/data"))
    want = ([first] if first else []) + [rotation]
    assert data["rotationKeys"] == want, (data["rotationKeys"], want)
    assert data["services"]["atproto_pds"]["endpoint"] == "https://pds.test"
print("the reference directory took both new accounts' first operations, as made here")
PY

# Once more, with something in between that passes the first operation on and
# loses the answer, and says six times that there is no such DID: five times to
# the first run, which gives up, and once to the second, which sends the same
# operation again for that reason. The directory refuses it, since it has it.
mkfifo "$work/front"
python3 -I - "$directory" > "$work/front" <<'PY' &
import http.server, sys, urllib.error, urllib.request
directory = sys.argv[1]
class Front(http.server.BaseHTTPRequestHandler):
    posts, missing = 0, 6
    def pass_on(self, body=None):
        asked = urllib.request.Request(f"http://{directory}{self.path}", data=body,
                                       headers={"content-type": "application/json"} if body else {})
        try:
            with urllib.request.urlopen(asked) as answer:
                return answer.status, answer.read()
        except urllib.error.HTTPError as refused:
            return refused.code, refused.read()
    def answer(self, status, body):
        self.send_response(status)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        if Front.missing > 0:
            Front.missing -= 1
            return self.answer(404, b'{"message":"DID not registered"}')
        self.answer(*self.pass_on())
    def do_POST(self):
        status, body = self.pass_on(self.rfile.read(int(self.headers["content-length"])))
        Front.posts += 1
        print(f"operation {Front.posts}: {status}", file=sys.stderr, flush=True)
        if Front.posts > 1:
            self.answer(status, body)
    def log_message(self, *_):
        pass
front = http.server.HTTPServer(("127.0.0.1", 0), Front)
print(f"listening on 127.0.0.1:{front.server_port}", flush=True)
front.serve_forever()
PY
front_pid=$!
trap 'kill "$directory_pid" "$front_pid" 2>/dev/null; rm -rf "$work"' EXIT
read -r _ _ front < "$work/front"
again() {
  "$bin" create-account "$work/twice.db" --handle twice.pds.test --hostname pds.test \
    --plc "http://$front"
}
if again > "$work/first.txt" 2>&1; then
  echo "the first run was to give up, and says:"
  cat "$work/first.txt"
  exit 1
fi
again > "$work/second.txt"
python3 -I - "$directory" "$work/first.txt" "$work/second.txt" <<'PY'
import json, re, sys, urllib.request
directory, first, second = sys.argv[1:4]
first, second = open(first).read(), open(second).read()
dids = set(re.findall(r"did:plc:[a-z2-7]{24}", first + second))
assert len(dids) == 1, (first, second)
did = dids.pop()
assert f"created {did}" in second, second
log = json.load(urllib.request.urlopen(f"http://{directory}/{did}/log"))
assert len(log) == 1, log
key = re.search(r"signing key (did:key:\S+)", second).group(1)
assert log[0]["verificationMethods"]["atproto"] == key, (log, key)
print("an account whose first run lost the directory's answer was finished by the second, with the same DID")
PY

# A dead machine, somebody with a copy of the store, keys above and below each other, and
# the 72 hours. The directory's times are moved, and nothing waits.
mkdir "$work/recover"
node --no-warnings "$oracle/plc-recover.mjs" "$bin" "$work/recover"

# The PLC directory of the tests, on random histories of forty DIDs and on every way
# that was thought of to put an operation together wrongly.
cargo run --release --locked -q -p solarpds-testkit --example plc-cases > "$work/asked.json"
node "$oracle/plc-replay.mjs" "$work/asked.json" > /dev/null
