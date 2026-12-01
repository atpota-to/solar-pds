#!/bin/sh
# Runs the two finding tests of this review in a worktree of Solar PDS:
#
#   sh run-findings.sh <worktree>
#
# Copies tests/cli-*.rs in as crates/cli/tests/review15_*.rs first.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
cd "$1"
for f in "$here"/tests/cli-*.rs; do
  name="$(basename "$f" .rs)"
  cp "$f" "crates/cli/tests/review15_${name#cli-}.rs"
done
cargo test --no-fail-fast -p solarpds --test review15_finish_advice --test review15_stale_listing
