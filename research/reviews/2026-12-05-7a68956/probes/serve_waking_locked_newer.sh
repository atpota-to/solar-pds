#!/bin/sh
# Probe: what `serve --waking` does with a store another process holds the
# write lock on, and with a store from a newer version of the schema.
# Usage: serve_waking_locked_newer.sh <path to the solarpds binary> <empty dir>
set -u
BIN=$1
DIR=$2
cd "$DIR" || exit 1
"$BIN" create-account s.db did:plc:llllllllllllllllllllllll >/dev/null
"$BIN" power s.db

echo "--- write lock held for 8 s by another connection"
python3 -I -c "
import sqlite3, time
c = sqlite3.connect('s.db', isolation_level=None)
c.execute('BEGIN IMMEDIATE')
time.sleep(8)
c.execute('COMMIT')
" &
sleep 0.5
START=$(date +%s)
timeout 20 "$BIN" serve s.db --hostname pds.test --listen 127.0.0.1:0 --waking
echo "serve exited with $? after about $(( $(date +%s) - START )) s"
wait
"$BIN" power s.db

echo "--- a store from a newer version (user_version 11)"
python3 -I -c "
import sqlite3
c = sqlite3.connect('s.db', isolation_level=None)
c.execute('PRAGMA user_version = 11')
"
timeout 20 "$BIN" serve s.db --hostname pds.test --listen 127.0.0.1:0 --waking
echo "serve exited with $?"
python3 -I -c "
import sqlite3
c = sqlite3.connect('s.db', isolation_level=None)
print('power row after:', c.execute('SELECT state, since FROM power').fetchall())
"
