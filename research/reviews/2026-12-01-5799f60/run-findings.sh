#!/bin/sh
# Runs the review12 finding tests in the worktree given and prints their
# output, without backtraces.
cd "$1" || exit 1
echo "== at $(git log --oneline -1 | cut -c1-7), x86_64, debug build"
for t in "solarpds-server review12_descriptions_unchecked" \
         "solarpds-lexicon review12_nested_type" \
         "solarpds review12_move_out_directory_refuses" \
         "solarpds review12_move_in_older_repo"; do
  set -- $t
  echo
  echo "\$ cargo test -p $1 --test $2"
  cargo test -q -p "$1" --test "$2" 2>&1 \
    | grep -v '^ *[0-9]*: \|^             at \|^stack backtrace\|^note: Some details\|^$\|^error: test failed'
done
