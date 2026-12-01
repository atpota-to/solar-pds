#!/bin/sh
# Runs ping_flood_latency.py (the earlier review's probe for finding 10) and
# poke_flood_latency.py against a fresh server with one account.
#   floods.sh <solarpds binary>
set -u
bin="$1"
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
did=did:plc:floodfloodflood222222222
"$bin" create-account "$work/s.db" "$did" > /dev/null
"$bin" serve "$work/s.db" --hostname pds.test --listen 127.0.0.1:0 > "$work/out" 2>&1 &
server=$!
sleep 0.5
address="$(head -1 "$work/out" | awk '{print $3}')"
echo "\$ ping_flood_latency.py $address $did 7"
python3 "$here/ping_flood_latency.py" "$address" "$did" 7
echo "\$ ping_flood_latency.py $address $did 0"
python3 "$here/ping_flood_latency.py" "$address" "$did" 0
echo "\$ poke_flood_latency.py $address $did <store> <server pid>"
python3 "$here/poke_flood_latency.py" "$address" "$did" "$work/s.db" "$server"
kill "$server"
rm -rf "$work"
