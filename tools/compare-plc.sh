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
oracle=tests/oracles/reference-ts
[ -d "$oracle/node_modules/@did-plc/lib" ] || (cd "$oracle" && npm ci)
cargo build --release --locked -p solarpds
bin="$(pwd)/target/release/solarpds"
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
