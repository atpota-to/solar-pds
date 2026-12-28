#!/bin/sh
# Has the reference's own client library, which the Bluesky app is built
# on, sign in to a new server and do what the app does with it: post,
# upload and post an image, edit the profile, like, keep preferences, ask
# how old the owner is, list and revoke app passwords, read the timeline and
# direct messages through the server from a stand-in AppView and chat service,
# refresh and sign out.
# Everything that the reference PDS answers itself about accounts is asked for
# too, and none of it may reach the AppView.
#
#   tools/compare-client.sh
#
# Then Bluesky's relay code reads every event the writes made and checks
# each commit as a relay does.
#
# Needs Node, Go and Python 3. Fetches the reference packages from npm and
# the relay code from the Go module proxy the first time.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
oracle=tests/oracles/reference-ts
tools/oracle-packages.sh reference-ts reference-pds
cargo build --release --locked -p solarpds
bin="$built/solarpds"
work="$(mktemp -d)"
server=
standin=
trap '[ -z "$server" ] || kill "$server" 2>/dev/null; [ -z "$standin" ] || kill "$standin" 2>/dev/null; rm -rf "$work"' EXIT

did=did:plc:clientcheck2222222222222
handle=client.test
key="$("$bin" create-account "$work/store.db" "$did" | awk '/^signing key/{print $3}')"
cat > "$work/doc.json" <<EOF
{"id":"$did","alsoKnownAs":["at://$handle"],
 "verificationMethod":[{"id":"$did#atproto","type":"Multikey","controller":"$did",
   "publicKeyMultibase":"${key#did:key:}"}]}
EOF
"$bin" identity "$work/store.db" "$work/doc.json" > /dev/null
"$bin" birth-date "$work/store.db" "$did" 1990-05-17 > /dev/null
password="$("$bin" app-password "$work/store.db" "$did" create oracle | awk -F': ' '/^app password/{print $2}')"
owner="$("$bin" app-password "$work/store.db" "$did" create owner --privileged | awk -F': ' '/^privileged app password/{print $2}')"
spare="$("$bin" app-password "$work/store.db" "$did" create spare --privileged | awk -F': ' '/^privileged app password/{print $2}')"

# The stand-in AppView and chat service, which check the server's service
# tokens with the reference's verifier.
mkfifo "$work/standin"
node "$oracle/appview-standin.mjs" "$did" "$key" > "$work/standin" &
standin=$!
read -r _ _ standin_address < "$work/standin"

mkfifo "$work/out"
"$bin" serve "$work/store.db" --hostname pds.test --listen 127.0.0.1:0 \
  --service "did:web:api.bsky.app#bsky_appview=http://$standin_address" \
  --service "did:web:api.bsky.chat#bsky_chat=http://$standin_address" > "$work/out" &
server=$!
read -r _ _ address < "$work/out"
node "$oracle/client-oracle.mjs" "http://$address" "$handle" "$password" "$did" "$key" "$owner" "$spare"
# Every event those writes made, read back from the start by Bluesky's
# relay code, which checks each commit as a relay does before taking it.
events="$(python3 -c "import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute('select count(*) from event').fetchone()[0])" "$work/store.db")"
(cd tests/oracles/indigo-go && go build -o "$work/invertcheck" .)
"$work/invertcheck" ws "ws://$address" 0 "$events" "$key"
