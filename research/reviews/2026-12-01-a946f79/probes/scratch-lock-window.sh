#!/bin/sh
# Store::take_in creates its scratch file and only then locks it. Another
# process opening the store in between finds the file unlocked, takes it
# for one left behind, and removes it; the upload then fails at the
# rename. slow_flock.so widens the window to a second so that it can be
# hit on purpose.
#
# Usage: scratch-lock-window.sh <solarpds binary>
set -u
bin=$1
here=$(cd "$(dirname "$0")" && pwd)
cc -shared -fPIC -o "$here/slow_flock.so" "$here/slow_flock.c" -ldl
work=$(mktemp -d)
cd "$work"
did=did:plc:uuuuuuuuuuuuuuuuuuuuuuuu
"$bin" create-account s.db $did >/dev/null
head -c 300000 /dev/urandom > picture.png

echo "== upload alone, with the slow lock: succeeds"
LD_PRELOAD="$here/slow_flock.so" "$bin" blobs s.db $did picture.png --mime image/png
echo "exit $?"

head -c 300000 /dev/urandom > picture2.png
echo "== upload, and another command opening the store while the scratch file is not yet locked"
LD_PRELOAD="$here/slow_flock.so" "$bin" blobs s.db $did picture2.png --mime image/png &
upload=$!
sleep 0.3
ls -a s.db.blobs/$did | grep incoming || echo "(no scratch file yet)"
"$bin" accounts s.db >/dev/null
echo "after 'solarpds accounts':"
ls -a s.db.blobs/$did | grep incoming || echo "(scratch file removed)"
wait $upload
echo "upload exit $?"
rm -rf "$work"
