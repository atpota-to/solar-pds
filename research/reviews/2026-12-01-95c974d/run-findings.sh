#!/bin/sh
# Runs the three finding tests of the review of 95c974d in a worktree that
# has them as crates/<crate dir>/tests/review14_<name>.rs.
#
#   sh run-findings.sh <worktree>
set -u
cd "$1"
for t in "solarpds review14_proxy_503" "solarpds review14_listed_memory" \
         "solarpds-server review14_tls_handshake"; do
    set -- $t
    echo "## cargo test --no-fail-fast -p $1 --test $2 -- --nocapture --test-threads=1"
    cargo test --no-fail-fast -p "$1" --test "$2" -- --nocapture --test-threads=1 2>&1 |
        grep -v '^   [0-9]*: \|^             at \|^   Compiling\|^    Finished\|^     Running'
    echo
done
