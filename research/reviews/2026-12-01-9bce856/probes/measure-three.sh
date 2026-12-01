#!/bin/sh
# Runs measure-server-files.py three times on each of the static x86-64
# builds of 7669e03, 5799f60 and 9bce856, one after the other, and prints
# the memory figures.
#
#   sh measure-three.sh <dir holding 7669e03/ 5799f60/ 9bce856/ with solarpds and repocheck>
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
for round in 1 2 3; do
  for commit in 7669e03 5799f60 9bce856; do
    echo "== $commit round $round ($(wc -c < "$1/$commit/solarpds") bytes)"
    python3 -I "$here/measure-server-files.py" --binary "$1/$commit/solarpds" --idle 2 \
      | grep -E 'resident|own memory|program|shared'
  done
done
