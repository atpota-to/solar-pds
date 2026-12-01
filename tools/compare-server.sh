#!/bin/sh
# Serves a repo and has the reference TypeScript implementation fetch and
# verify it: the whole repo, record proofs, proofs of absence, and the JSON
# of records beside the reference's own.
#
#   tools/compare-server.sh                       a made-up repo of 3,000 records
#   tools/compare-server.sh <repo.car> <multikey> a real export and its signing key
#
# Needs Node. Fetches the reference package from npm the first time.
set -eu
cd "$(dirname "$0")/.."
oracle=tests/oracles/reference-ts
[ -d "$oracle/node_modules" ] || (cd "$oracle" && npm ci)
cargo build --release --locked -p solarpds -p solarpds-repocheck
work="$(mktemp -d)"
server=
trap '[ -z "$server" ] || kill "$server" 2>/dev/null; rm -rf "$work"' EXIT

if [ $# -ge 2 ]; then
  car="$1"; key="$2"
else
  car="$work/repo.car"
  key="$(target/release/repocheck --make 3000 "$car" | awk '/^key /{print $2}')"
fi
did="$(target/release/repocheck "$car" --key "$key" | awk '/^  did /{print $2}')"
target/release/solarpds import "$work/store.db" "$car" --did "$did" --key "$key" --any-revision > /dev/null

mkfifo "$work/out"
target/release/solarpds serve "$work/store.db" --hostname pds.test --listen 127.0.0.1:0 > "$work/out" &
server=$!
read -r _ _ address < "$work/out"
node "$oracle/server-oracle.mjs" "http://$address" "$did" "did:key:$key" "${3:-200}"
