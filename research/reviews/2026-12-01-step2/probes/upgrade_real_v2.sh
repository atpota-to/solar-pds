#!/bin/sh
# Upgrades a schema-2 store made by the binary from before the change
# (06ef67a), with 150,001 records of which about 1,900 refer to blobs, and checks
# what the upgrade found against a fresh import by the new binary. Then
# opens a second copy from two processes at once to see what the one that
# waits for the upgrade gets.
#
#   upgrade_real_v2.sh <new solarpds> <work dir with v2-copy.db and big.car>
set -u
new="$1"; work="$2"
rm -f "$work"/up.db* "$work"/fresh.db* "$work"/race.db*
cp "$work/v2-copy.db" "$work/up.db"
cp "$work/v2-copy.db" "$work/race.db"
echo "== upgrade, timed:"
t0=$(date +%s.%N); "$new" accounts "$work/up.db"; t1=$(date +%s.%N); echo "took $(echo "$t1 - $t0" | bc) s"
"$new" import "$work/fresh.db" "$work/big.car" --any-revision > /dev/null
echo "== record_blob after the upgrade vs after a fresh import (count, digest):"
for db in up fresh; do
  python3 -I -c "
import sqlite3, hashlib, sys
c = sqlite3.connect(sys.argv[1])
rows = c.execute('SELECT cid, collection, rkey, mime, size FROM record_blob ORDER BY 1,2,3').fetchall()
print(sys.argv[2], len(rows), hashlib.sha256(repr(rows).encode()).hexdigest()[:16],
      c.execute('pragma user_version').fetchone()[0])
" "$work/$db.db" "$db"
done
echo "== two processes open a schema-2 copy at once:"
"$new" accounts "$work/race.db" > "$work/race1.out" 2>&1 &
first=$!
sleep 0.2
t0=$(date +%s.%N); "$new" accounts "$work/race.db" 2>&1; echo "second opener exit $? after $(echo "$(date +%s.%N) - $t0" | bc) s"
wait $first
echo "first opener: $(cat "$work/race1.out")"
