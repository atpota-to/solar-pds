#!/bin/sh
# Makes random commits to a new account and has the reference's own firehose
# consumer read them from the server and verify each one: the message
# against the lexicon, and every operation against a proof signed with the
# account's key. Most of the commits are replayed from cursor 0; the last
# ones are made while the consumer is connected. Then Bluesky's relay code
# reads them all again and makes the check a relay makes of each commit.
#
#   tools/compare-firehose.sh [commits before] [commits while connected]
#
# Needs Node, Go and Python 3. Fetches the reference packages from npm and
# the relay code from the Go module proxy the first time. Each commit is one
# run of `solarpds write`, as the owner would make it.
set -eu
cd "${REPO:?set REPO to the repository}"
before="${1:-1000}"
during="${2:-100}"
oracle=tests/oracles/reference-ts
[ -d "$oracle/node_modules/@atproto/sync" ] || (cd "$oracle" && npm ci)
cargo build --release --locked -p solarpds
work="$(mktemp -d)"
server=
trap '[ -z "$server" ] || kill "$server" 2>/dev/null; rm -rf "$work"' EXIT

did=did:plc:firehosecheck22222222222
key="$(target/release/solarpds create-account "$work/store.db" "$did" | awk '/^signing key/{print $3}')"
python3 tools/random-commits.py target/release/solarpds "$work/store.db" "$did" "$before" 1 "$work"

# The probe's one change: a plain file where the socket would be, so the
# server cannot listen for other processes' writes.
: > "$work/store.db.poke"
mkfifo "$work/out"
target/release/solarpds serve "$work/store.db" --hostname pds.test --listen 127.0.0.1:0 > "$work/out" &
server=$!
read -r _ _ address < "$work/out"
node "$oracle/firehose-oracle.mjs" "ws://$address" "$did" "$key" "$((before + during + 1))" &
consumer=$!
# Give the consumer a moment to catch up before writing more.
sleep 2
python3 tools/random-commits.py target/release/solarpds "$work/store.db" "$did" "$during" 2 "$work"
wait "$consumer"
# Every event again, from the start: the commits, and the account's
# #identity and #account.
(cd tests/oracles/indigo-go && go build -o "$work/invertcheck" .)
"$work/invertcheck" ws "ws://$address" 0 "$((before + during + 3))" "$key"
