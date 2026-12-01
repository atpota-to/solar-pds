#!/bin/sh
# Copies ../tests/<crate>-<name>.rs into <checkout>/crates/<crate>/tests/rev6_<name>.rs
# and runs each as its own target, printing test outcomes and failure messages.
# Usage: run-tests.sh <checkout> <cargo target dir>
CHECKOUT=$1
export CARGO_TARGET_DIR=$2
export RUST_BACKTRACE=0
TESTS=$(dirname "$0")/../tests
echo "checkout at $(git -C "$CHECKOUT" rev-parse --short HEAD)"
for f in "$TESTS"/*.rs; do
  base=$(basename "$f" .rs)
  crate=${base%%-*}
  name=rev6_${base#*-}
  cp "$f" "$CHECKOUT/crates/$crate/tests/$name.rs"
  echo
  echo "== $base"
  cargo test --manifest-path "$CHECKOUT/Cargo.toml" -p "solarpds-$crate" --test "$name" 2>&1 \
    | grep -E "^test |^error(\[|:)|panicked|^(the|in |after|while|with|a commit|[0-9]+ subscribers|assertion|  left|  right)" \
    | grep -v "^error: test failed"
done
