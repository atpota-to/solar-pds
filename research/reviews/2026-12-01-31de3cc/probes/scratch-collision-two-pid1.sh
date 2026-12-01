#!/bin/sh
# Two `solarpds blobs` commands that are each process 1 (as two `docker run`
# containers would be) take blobs into the same account at the same time.
# Both name their first scratch file `.incoming-1-0`. Needs root for
# `unshare --pid`. Usage: scratch-collision-two-pid1.sh <solarpds binary> <work dir>
set -u
B=$1
D=$2
DID=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa
rm -rf "$D"; mkdir -p "$D"; chmod 700 "$D"
"$B" create-account "$D/s.db" "$DID" || exit 1
head -c 100000000 /dev/urandom > "$D/big.mp4"
head -c 1000 /dev/urandom > "$D/small.png"
echo "first (pid 1 in its namespace) takes in 100 MB; the second, 30 ms later, 1 kB"
unshare --pid --fork sh -c 'echo "  first sees itself as pid $$"; exec "$0" blobs "$1" "$2" "$3" --mime video/mp4' \
  "$B" "$D/s.db" "$DID" "$D/big.mp4" &
sleep 0.03
unshare --pid --fork sh -c 'echo "  second sees itself as pid $$"; exec "$0" blobs "$1" "$2" "$3" --mime image/png' \
  "$B" "$D/s.db" "$DID" "$D/small.png"
wait
echo "files in the account's blob directory:"
ls -l "$D/s.db.blobs/$DID"
echo "sha256 of what was given, and of each file kept:"
sha256sum "$D/big.mp4" "$D/small.png" "$D/s.db.blobs/$DID"/*
echo "leading zero bytes in each kept file:"
for f in "$D/s.db.blobs/$DID"/*; do
  python3 -I -c 'import sys; b=open(sys.argv[1],"rb").read(); print("  %s: %d of %d" % (sys.argv[1].rsplit("/",1)[1], len(b)-len(b.lstrip(b"\0")), len(b)))' "$f"
done
