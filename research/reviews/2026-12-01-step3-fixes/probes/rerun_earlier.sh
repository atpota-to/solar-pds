#!/bin/sh
# Re-runs the earlier review's live probes against a fresh server with the
# default limits: cap_lockout.py (eight silent clients, then a relay),
# idle_wakeups.py, and cursor_edges.py.
#   rerun_earlier.sh <solarpds binary> <earlier probes dir>
set -u
bin="$1"; old="$2"
work="$(mktemp -d)"
did=did:plc:rerunrerunrerun222222222
"$bin" create-account "$work/s.db" "$did" > /dev/null
printf '%s' '{"$type":"app.bsky.feed.post","text":"x","createdAt":"2026-12-01T00:00:00.000Z"}' > "$work/p.json"
for n in 1 2 3; do "$bin" write "$work/s.db" "$did" create app.bsky.feed.post "$work/p.json" > /dev/null; done
"$bin" serve "$work/s.db" --hostname pds.test --listen 127.0.0.1:0 > "$work/out" 2>&1 &
server=$!
sleep 0.5
address="$(head -1 "$work/out" | awk '{print $3}')"
echo "\$ cap_lockout.py $address 75"
python3 "$old/cap_lockout.py" "$address" 75
echo "\$ idle_wakeups.py $address <pid> 20 8"
python3 "$old/idle_wakeups.py" "$address" "$server" 20 8
echo "\$ cursor_edges.py $address 6"
python3 "$old/cursor_edges.py" "$address" 6
kill "$server"
rm -rf "$work"
