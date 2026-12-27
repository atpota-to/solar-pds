#!/bin/sh
# Measures what spaces cost a server that uses them.
#
#   tools/measure-spaces.sh [--keep PATH]
#
# The server is the static x86-64 build, since that is the form it runs in on
# a board, in a process of its own, with a stand-in on this machine for every
# other server (crates/server/examples/oauth-standin.rs). What it is put
# through is in crates/server/tests/space_costs.rs:
#
# - Memory and wakes, with a space that 20 members elsewhere listen to: 200
#   writes in it while 16 connections are open, the same server at rest after
#   them, and then with word owed to a host that is down.
# - What each thing the store keeps for spaces takes on the disk.
# - A repo of 10,000 records in a space, read whole and brought back.
#
# It takes about four minutes, most of it waiting to see that nothing wakes.
# The times are this machine's, and vary with what else it is doing. The totals
# of memory depend as well on how the program's file came to be in the kernel's
# memory, as tools/measure-server.py says, and nothing is done about that here.
#
# With --keep the store of the first is left at PATH, for
# `tools/measure-server.py --store PATH`.
set -eu
cd "$(dirname "$0")/.."
if [ "${1:-}" = "--keep" ]; then
  SOLARPDS_KEEP_STORE="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
  export SOLARPDS_KEEP_STORE
fi
SOLARPDS_STATIC_ALSO="-p solarpds-server --bins --example oauth-standin" \
  tools/build-static.sh x86_64
SOLARPDS_STANDIN="$PWD/target/x86_64-unknown-linux-musl/release/examples/oauth-standin" \
  cargo test --locked -p solarpds-server --test space_costs -- \
  --ignored --nocapture --test-threads=1
