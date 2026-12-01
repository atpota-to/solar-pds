#!/bin/sh
# Runs a test binary N times and counts failures, printing the assertion of
# each one.
#
#   flaky.sh <test binary> <runs> [args...]
bin=$1; runs=$2; shift 2
fails=0
i=0
out=$(mktemp)
while [ $i -lt "$runs" ]; do
  i=$((i + 1))
  if ! "$bin" "$@" > "$out" 2>&1; then
    fails=$((fails + 1))
    grep -E "panicked|left:|right:" "$out" | head -3
  fi
done
rm -f "$out"
echo "failures: $fails of $runs"
