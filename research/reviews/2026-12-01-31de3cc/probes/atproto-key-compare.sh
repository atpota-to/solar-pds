#!/bin/sh
# Which #atproto key the reference, indigo and Solar take from the same
# documents. Usage: atproto-key-compare.sh <node_modules with @atproto/identity>
#   <indigo probe binary, built from atproto-key-indigo/> <Solar checkout> <cargo target dir>
P=$(dirname "$0")
NM=$1
INDIGO=$2
SOLAR=$3
export CARGO_TARGET_DIR=$4
echo '$ node atproto-key-docs.mjs atproto-key-docs.json'
NODE_PATH=$NM node "$P/atproto-key-docs.mjs" "$P/atproto-key-docs.json"
echo
echo '$ node atproto-key-compare.mjs atproto-key-docs.json    # @atproto/identity 0.5.28, getKey'
NODE_PATH=$NM node "$P/atproto-key-compare.mjs" "$P/atproto-key-docs.json"
echo
echo '$ each doc | atproto-key-indigo    # indigo v0.0.0-20261130212241-c6fa5eee6ba5, ParseIdentity().PublicKey()'
python3 -I -c '
import json,sys,subprocess
for d in json.load(open(sys.argv[1])):
    r=subprocess.run([sys.argv[2]],input=json.dumps(d["doc"]),capture_output=True,text=True)
    print(d["name"]+": "+r.stdout.strip())
' "$P/atproto-key-docs.json" "$INDIGO"
echo
echo '$ cargo test -p solarpds-repo --test rev6_atproto_key_type    # Solar at 31de3cc'
RUST_BACKTRACE=0 cargo test --manifest-path "$SOLAR/Cargo.toml" -p solarpds-repo --test rev6_atproto_key_type 2>&1 \
  | grep -E "^test |left|right|result"
