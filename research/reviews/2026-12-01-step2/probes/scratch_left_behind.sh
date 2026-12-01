#!/bin/sh
# A `solarpds blobs` that is killed (or loses power) while it reads a blob
# leaves its `.incoming-<pid>-<n>` scratch file in the account's blob
# directory, and nothing ever removes it: not a later `blobs`, not opening
# the store. Import has `clear_stale` for its own scratch files; blobs have
# no equivalent. Each such file can be up to MAX_BLOB_LEN (128 MiB).
#
#   scratch_left_behind.sh <solarpds binary> <store> <did>
set -u
bin="$1"; store="$2"; did="$3"
work="$(mktemp -d)"
mkfifo "$work/pipe"
# 5 MB arrive, then the writer stalls with the pipe open.
( head -c 5000000 /dev/urandom; sleep 20 ) > "$work/pipe" &
writer=$!
"$bin" blobs "$store" "$did" "$work/pipe" &
reader=$!
sleep 2
echo "== while it reads:"
ls -la "$store.blobs/$did/" | grep incoming
kill -9 "$reader"
kill "$writer" 2>/dev/null
sleep 1
echo "== after the process was killed:"
ls -la "$store.blobs/$did/" | grep incoming
echo "== after opening the store again and taking in another blob:"
"$bin" accounts "$store"
"$bin" blobs "$store" "$did" /dev/null 2>&1 | tail -1
ls -la "$store.blobs/$did/" | grep incoming
rm -rf "$work"
