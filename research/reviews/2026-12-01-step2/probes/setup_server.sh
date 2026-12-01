#!/bin/sh
# Builds a store from a repo made by crates/store/tests/review_make_car.rs
# (copied as store-review_make_car.rs in ../tests) and serves it.
#
#   setup_server.sh <worktree> <work dir> <port> <blob sizes, comma-separated>
#
# Prints the DID and the blob CIDs; leaves the server running, its PID in
# <work dir>/server.pid.
set -eu
tree="$1"; work="$2"; port="$3"; sizes="$4"
rm -rf "$work"; mkdir -p "$work"
(cd "$tree" && REVIEW_OUT="$work" REVIEW_SIZES="$sizes" cargo test -q -p solarpds-store \
  --test review_make_car -- --ignored --nocapture 2>/dev/null | grep -E '^(did|blob) ') > "$work/made.txt"
cat "$work/made.txt"
did="$(awk '/^did /{print $2}' "$work/made.txt")"
"$tree/target/release/solarpds" import "$work/store.db" "$work/repo.car" --any-revision
"$tree/target/release/solarpds" blobs "$work/store.db" "$did" "$work"/blobs/*
"$tree/target/release/solarpds" serve "$work/store.db" --hostname pds.test --listen "127.0.0.1:$port" > "$work/server.log" 2>&1 &
echo $! > "$work/server.pid"
sleep 1
cat "$work/server.log"
