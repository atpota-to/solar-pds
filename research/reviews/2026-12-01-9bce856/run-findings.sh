#!/bin/sh
# Runs the four finding tests of the review of 9bce856 in a worktree, with
# the files of tests/ here copied in as crates/<crate dir>/tests/review13_<name>.rs.
#
#   sh run-findings.sh <worktree>
cd "$1"
for spec in "solarpds review13_move_out_unsure" \
            "solarpds-server review13_sync_status_token" \
            "solarpds review13_fresh_cursors" \
            "solarpds review13_did_escapes"; do
  set -- $spec
  echo "== cargo test -p $1 --test $2"
  cargo test --no-fail-fast -p "$1" --test "$2" 2>&1 \
    | grep -vE '^ +[0-9]+: |^ +at |^note: Some details|^stack backtrace|Compiling|Finished|Running|^$'
done
