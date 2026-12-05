#!/bin/sh
# Probe: a store whose newest revision is 30 days ahead of a correct clock,
# as one wake with a clock that was ahead leaves it. Which command opens
# writes? And does a write made anyway keep revisions going up?
# Usage: future_revision.sh <path to the solarpds binary> <empty dir>
set -u
BIN=$1
DIR=$2
DID=did:plc:ffffffffffffffffffffffff
cd "$DIR" || exit 1
"$BIN" create-account s.db $DID >/dev/null
python3 -I -c "
import sqlite3, time
c = sqlite3.connect('s.db', isolation_level=None)
ahead = int((time.time() + 30 * 86400) * 1_000_000) << 10
c.execute('UPDATE account SET rev = ?', (ahead,))
"
echo "--- wake"
"$BIN" wake s.db; echo "exit $?"
echo "--- power awake"
"$BIN" power s.db awake; echo "exit $?"
echo "--- power thrifty"
"$BIN" power s.db thrifty; echo "exit $?"
"$BIN" power s.db
echo "--- the command line writes anyway, and the revision is the newest plus a microsecond"
printf '{"$type":"app.bsky.feed.post","text":"hi","createdAt":"2026-12-01T00:00:00.000Z"}' > post.json
"$BIN" write s.db $DID create app.bsky.feed.post post.json; echo "exit $?"
