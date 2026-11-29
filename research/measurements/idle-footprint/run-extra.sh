#!/bin/bash
# Extra variants (same 60 s protocol as run-all.sh). These were run concurrently with each other and with
# run-long.sh to save time; all are idle except for the short load phase.
cd "$(dirname "$0")"
R=rust/target; M=$R/x86_64-unknown-linux-musl
p=18200
m() { p=$((p+1)); local name=$1; shift; ./measure.py "$name" $p "$@" >> results/run-extra.log 2>&1 & }
: > results/run-extra.log
m rust-std-redb-release-gnu       -- $R/release/std-redb
m rust-std-redb-small-musl        -- $M/small/std-redb
m rust-axum-mt1-small-musl        --env TOKIO_WORKERS=1 -- $M/small/axum-sqlite
m go-modernc-gomaxprocs1          --env GOMAXPROCS=1 -- go/bin/go-modernc
m go-modernc-gogc25-memlimit      --env GOGC=25 --env GOMEMLIMIT=16MiB -- go/bin/go-modernc
m node22-small-heap               -- node --max-semi-space-size=1 --max-old-space-size=32 node/server.mjs
./refpds-run.sh refpds-node22 18290 >> results/run-extra.log 2>&1 &
NODE_OPTIONS="--max-old-space-size=96 --max-semi-space-size=2" ./refpds-run.sh refpds-node22-heap96 18291 >> results/run-extra.log 2>&1 &
wait
echo ALL DONE >> results/run-extra.log
