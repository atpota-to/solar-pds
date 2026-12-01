#!/bin/sh
# The indigo checker's `ws` mode passes when the stream ends before the
# number of frames it was asked for: here it is asked for 100, the store has
# 8, and the server goes away after 2 s. A stream the server cuts short, or
# ends with an error frame, passes the same way.
#   indigo_short_read.sh <solarpds binary> <invertcheck binary>
set -u
bin="$1"; check="$2"
work="$(mktemp -d)"
did=did:plc:shortreadshortread222222
key="$("$bin" create-account "$work/s.db" "$did" | awk '/^signing key/{print $3}')"
printf '%s' '{"$type":"app.bsky.feed.post","text":"x","createdAt":"2026-12-01T00:00:00.000Z"}' > "$work/p.json"
for n in 1 2 3 4 5; do "$bin" write "$work/s.db" "$did" create app.bsky.feed.post "$work/p.json" > /dev/null; done
"$bin" serve "$work/s.db" --hostname pds.test --listen 127.0.0.1:0 > "$work/out" 2>&1 &
server=$!
sleep 0.5
address="$(head -1 "$work/out" | awk '{print $3}')"
echo "\$ invertcheck ws ws://$address 0 100 <key>   # the server is stopped after 2 s"
"$check" ws "ws://$address" 0 100 "$key" &
checker=$!
sleep 2
kill "$server"
wait "$checker"
echo "invertcheck exit $?"
"$bin" serve "$work/s.db" --hostname pds.test --listen 127.0.0.1:0 > "$work/out2" 2>&1 &
server=$!
sleep 0.5
address="$(head -1 "$work/out2" | awk '{print $3}')"
echo "\$ invertcheck ws ws://$address 999 100 <key>   # a cursor in the future: an error frame"
"$check" ws "ws://$address" 999 100 "$key"
echo "invertcheck exit $?"
kill "$server"
rm -rf "$work"
