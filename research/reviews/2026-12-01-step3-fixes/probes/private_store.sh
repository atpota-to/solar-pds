#!/bin/sh
# What create_private and check_private do with a store made before them, a
# symlinked store path, and a store others can read.
#   private_store.sh <solarpds binary>
set -u
bin="$1"
work="$(mktemp -d)"
cd "$work"
umask 022
printf '%s' '{"$type":"app.bsky.feed.post","text":"x","createdAt":"2026-12-01T00:00:00.000Z"}' > p.json
modes() { for f in "$@"; do [ -e "$f" ] && printf '%s %s  ' "$(stat -L -c %a "$f")" "$f"; done; echo; }

echo "== a store made by an earlier version (0644, key inside): nothing says so"
"$bin" create-account old.db did:plc:oldoldoldoldoldold222222 > /dev/null
chmod 644 old.db old.db-wal old.db-shm 2>/dev/null
modes old.db old.db-wal old.db-shm
"$bin" write old.db did:plc:oldoldoldoldoldold222222 create app.bsky.feed.post p.json | sed 's/^/write: /'
modes old.db old.db-wal old.db-shm

echo "== a store path that is a symlink to a file not yet there"
ln -s real.db link.db
"$bin" create-account link.db did:plc:linklinklinklink22222222 2>&1 | sed 's/^/create-account: /'
modes real.db real.db-wal real.db-shm
chmod 600 real.db
"$bin" create-account link.db did:plc:linklinklinklink22222222 2>&1 | sed 's/^/create-account again: /'
modes real.db real.db-wal real.db-shm

echo "== a store others can read, no key yet: refused, and the message"
"$bin" import open.db /dev/null > /dev/null 2>&1
chmod 644 open.db
"$bin" create-account open.db did:plc:openopenopenopen22222222 2>&1 | sed 's/^/create-account: /'
cd /
rm -rf "$work"
