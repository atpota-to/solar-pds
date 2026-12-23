#!/bin/sh
# Serves a repo and has the reference TypeScript implementation fetch and
# verify it: the whole repo, record proofs, proofs of absence, the JSON of
# records beside the reference's own, the account's description and handle,
# and its blobs.
#
#   tools/compare-server.sh                       a made-up repo of 3,000 records
#   tools/compare-server.sh <repo.car> <multikey> a real export and its signing key
#
# Needs Node. Fetches the reference package from npm the first time.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
oracle=tests/oracles/reference-ts
[ -d "$oracle/node_modules" ] || (cd "$oracle" && npm ci)
cargo build --release --locked -p solarpds -p solarpds-repocheck
work="$(mktemp -d)"
server=
trap '[ -z "$server" ] || kill "$server" 2>/dev/null; rm -rf "$work"' EXIT

held=absent
if [ $# -ge 2 ]; then
  car="$1"; key="$2"
else
  car="$work/repo.car"
  mkdir "$work/blobs"
  key="$("$built/repocheck" --make 3000 "$car" --blobs "$work/blobs" | awk '/^key /{print $2}')"
fi
did="$("$built/repocheck" "$car" --key "$key" | awk '/^  did /{print $2}')"
"$built/solarpds" import "$work/store.db" "$car" --did "$did" --key "$key" --any-revision > /dev/null
if [ -d "$work/blobs" ]; then
  "$built/solarpds" blobs "$work/store.db" "$did" "$work"/blobs/* > /dev/null
  held=held
fi

# A DID document of the shape the PLC directory serves, with the key the
# repo is signed with and a made-up handle.
handle=synthetic.test
cat > "$work/doc.json" <<EOF
{"id":"$did","alsoKnownAs":["at://$handle"],
 "verificationMethod":[{"id":"$did#atproto","type":"Multikey","controller":"$did","publicKeyMultibase":"$key"}],
 "service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://pds.test"}]}
EOF
"$built/solarpds" identity "$work/store.db" "$work/doc.json" > /dev/null

mkfifo "$work/out"
"$built/solarpds" serve "$work/store.db" --hostname pds.test --listen 127.0.0.1:0 > "$work/out" &
server=$!
read -r _ _ address < "$work/out"
node "$oracle/server-oracle.mjs" "http://$address" "$did" "did:key:$key" "${3:-200}" "$handle" "$held"
