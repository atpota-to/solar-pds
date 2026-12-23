#!/bin/sh
# Runs random tree operations through our tree and through the reference
# TypeScript implementation, and compares the root at every checkpoint.
#
#   tools/compare-reference.sh [operations] [seed ...]
#
# Needs Node. Fetches the reference package from npm the first time.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
operations="${1:-20000}"
[ $# -gt 0 ] && shift
[ $# -gt 0 ] || set -- 1 2 3

oracle=tests/oracles/reference-ts
[ -d "$oracle/node_modules" ] || (cd "$oracle" && npm ci)
cargo build --release --locked -p solarpds-repocheck
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

for seed in "$@"; do
  "$built/repocheck" --script "$seed" "$operations" "$work/ops.txt" "$work/ours.txt"
  node "$oracle/mst-oracle.mjs" "$work/ops.txt" > "$work/theirs.txt"
  if cmp -s "$work/ours.txt" "$work/theirs.txt"; then
    echo "seed $seed: all $(wc -l < "$work/ours.txt" | tr -d ' ') roots match the reference"
  else
    first="$(diff "$work/ours.txt" "$work/theirs.txt" | head -1)"
    echo "seed $seed: roots differ from the reference, first at line $first" >&2
    exit 1
  fi
done
