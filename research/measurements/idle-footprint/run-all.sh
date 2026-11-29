#!/bin/bash
# Runs measure.py for every variant, one at a time (so idle windows are not disturbed).
cd "$(dirname "$0")"
R=rust/target; M=$R/x86_64-unknown-linux-musl
p=18100
m() { p=$((p+1)); local name=$1; shift; ./measure.py "$name" $p "$@" 2>&1 | tee -a results/run-all.log; }
: > results/run-all.log
m rust-axum-mt-release-gnu        -- $R/release/axum-sqlite
m rust-axum-ct-release-gnu        --env TOKIO_FLAVOR=current_thread -- $R/release/axum-sqlite
m rust-axum-mt-small-musl         -- $M/small/axum-sqlite
m rust-axum-ct-small-musl         --env TOKIO_FLAVOR=current_thread -- $M/small/axum-sqlite
m rust-tinyhttp-release-gnu       -- $R/release/tinyhttp-sqlite
m rust-tinyhttp-small-musl        -- $M/small/tinyhttp-sqlite
m rust-std-release-gnu            -- $R/release/std-sqlite
m rust-std-small-musl             -- $M/small/std-sqlite
m go-modernc                      -- go/bin/go-modernc
m go-mattn-glibc-dyn              -- go/bin/go-mattn
m go-mattn-musl-static            -- go/bin/go-mattn-musl-static
m node22-node-sqlite              -- node node/server.mjs
m bun-bun-sqlite                  -- bun node/server-bun.ts
m c-musl-Os-static-lean           -- c/bin/c-musl-Os-static-lean
m c-gcc-O2-dyn-rusqliteflags      -- c/bin/c-gcc-O2-dyn-rusqliteflags
echo ALL DONE | tee -a results/run-all.log
