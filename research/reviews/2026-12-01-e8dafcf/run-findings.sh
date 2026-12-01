#!/bin/sh
# Copies the two finding tests into a worktree and runs them.
#
#   sh run-findings.sh <worktree>
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
tree="$1"
cp "$here/tests/cli-lost_blob.rs" "$tree/crates/cli/tests/review16_lost_blob.rs"
cp "$here/tests/cli-finish_after_write.rs" "$tree/crates/cli/tests/review16_finish_after_write.rs"
cd "$tree"
cargo test --no-fail-fast -p solarpds --test review16_lost_blob --test review16_finish_after_write
