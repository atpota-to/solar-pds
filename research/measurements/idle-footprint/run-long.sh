#!/bin/bash
# Longer idle window (300 s) + 130 s strace, to catch periodic runtime work (Go forced GC every 2 min,
# sysmon every 60 s, V8/JSC housekeeping). These processes are idle, so they are run concurrently.
cd "$(dirname "$0")"
R=rust/target; M=$R/x86_64-unknown-linux-musl
export IDLE_SECS=300 STRACE_SECS=130
: > results/run-long.log
./measure.py long-rust-axum-mt-small-musl 18301 -- $M/small/axum-sqlite        >> results/run-long.log 2>&1 &
./measure.py long-go-modernc              18302 -- go/bin/go-modernc           >> results/run-long.log 2>&1 &
./measure.py long-node22-node-sqlite      18303 -- node node/server.mjs        >> results/run-long.log 2>&1 &
./measure.py long-bun-bun-sqlite          18304 -- bun node/server-bun.ts      >> results/run-long.log 2>&1 &
if [ -d refpds/node_modules/@atproto/pds ]; then
  ./refpds-run.sh long-refpds-node22 18305                                     >> results/run-long.log 2>&1 &
fi
wait
echo ALL DONE >> results/run-long.log
