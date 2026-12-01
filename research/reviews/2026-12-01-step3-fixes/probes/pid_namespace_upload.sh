#!/bin/sh
# Finding 9 again, across PID namespaces: a blob being taken in by a process
# in another PID namespace (another container sharing the store's volume)
# is "left behind" to a process that cannot see its number in /proc, and
# opening the store removes its scratch file. Needs root for unshare.
#   pid_namespace_upload.sh <solarpds binary>
set -u
bin="$1"
work="$(mktemp -d)"
cd "$work"
did=did:plc:pidnspidnspidns222222222
"$bin" create-account s.db "$did" > /dev/null
mkfifo x.png
echo "pids in this namespace: $(ls /proc | grep -E '^[0-9]+$' | sort -n | head -12 | tr '\n' ' ')"
# In a new PID namespace: seven short processes, so the upload is pid 9.
unshare --pid --fork --mount-proc sh -c "
  for i in 1 2 3 4 5 6 7; do /bin/true; done
  '$bin' blobs s.db '$did' x.png > in.out 2>&1
" &
inner=$!
exec 3> x.png
head -c 200000 /dev/urandom >&3
sleep 0.5
echo "scratch file while the upload is half way: $(ls -a "s.db.blobs/$did" | grep incoming)"
echo "\$ solarpds accounts s.db   # from this namespace"
"$bin" accounts s.db
echo "scratch file now: $(ls -a "s.db.blobs/$did" | grep incoming || echo none)"
head -c 200000 /dev/urandom >&3
exec 3>&-
wait "$inner"
echo "the upload said: $(cat in.out)"
cd /
rm -rf "$work"
