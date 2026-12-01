#!/bin/sh
# A server stopped with SIGSTOP (as Ctrl-Z does to one run in a terminal)
# makes `solarpds write` hang after its commit, from the twelfth write on.
#   stopped_server.sh <solarpds binary>
set -u
bin="$1"
work="$(mktemp -d)"
cd "$work"
did=did:plc:stoppedserver22222222222
"$bin" create-account s.db "$did" > /dev/null
printf '%s' '{"$type":"app.bsky.feed.post","text":"hi","createdAt":"2026-12-01T00:00:00.000Z"}' > post.json
"$bin" serve s.db --hostname pds.test --listen 127.0.0.1:0 > out 2>&1 &
server=$!
sleep 0.5
echo "server $server: $(head -1 out)"
kill -STOP "$server"
echo "server stopped (SIGSTOP)"
for n in $(seq 1 13); do
  timeout 10 "$bin" write s.db "$did" create app.bsky.feed.post post.json > w.out 2>&1
  status=$?
  if [ "$status" = 124 ]; then
    echo "write $n: still running after 10 s, killed by timeout (exit 124)"
  else
    echo "write $n: exit $status: $(cat w.out)"
  fi
done
echo "events in the store: $(python3 -c "import sqlite3; print(sqlite3.connect('s.db').execute('select count(*) from event').fetchone()[0])")  (3 for the account, so every write committed)"
kill -CONT "$server"; kill "$server"
rm -rf "$work"
