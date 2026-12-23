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
# Needs Node and Python 3. Fetches the reference packages from npm the first
# time.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
oracle=tests/oracles/reference-ts
[ -d "$oracle/node_modules/@did-plc/lib" ] || (cd "$oracle" && npm ci)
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
