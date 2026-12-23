#!/bin/sh
# Asks two servers everything there is to ask about spaces, each by itself
# and one about the other's, with the clients people use, and holds what they
# say against what the reference PDS says to itself.
#
#   tools/compare-spaces.sh [<A> [<B>]] [--only <words>] [--words]
#                           [--said <folder>] [--keep]
#
# A and B are each `reference` or `solar`. Without any, Solar PDS is asked in
# one place with the reference in the other, and then in both. --only runs the
# chapters with these words in their title, --words also lists the refusals
# that differ only in what they say to a person, --said writes all that was
# said into a folder, and --keep, with `reference reference`, writes it down
# as what is expected from then on. tests/oracles/spaces/README.md has the
# rest: what is asked, how to read a difference, and where one is listed that
# is meant to be.
#
# Every server has a name of its own that ends in .test, and nothing here
# asks anything of the internet: names, the PLC directory and the apps are
# played on this machine. So Solar PDS is not the program people run but one
# example built from the same parts (crates/server/examples/oauth-standin.rs),
# which differs only in where it asks.
#
# Needs Node and, for Solar PDS, a C compiler, for the small library that
# lets its clock be moved on. Fetches the reference packages from npm the
# first time.
set -eu
start="$PWD"
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
places=
while [ $# -gt 0 ]; do
  case "$1" in
    reference | solar) places="$places $1" && shift ;;
    *) break ;;
  esac
done
# What is left goes to run.mjs as it is, but for a folder, which is named
# from where this was started.
said=
for word in "$@"; do
  shift
  if [ "$said" = next ]; then
    case "$word" in /*) ;; *) word="$start/$word" ;; esac
    said=
  fi
  [ "$word" != --said ] || said=next
  set -- "$@" "$word"
done

oracle=tests/oracles/spaces
[ -d tests/oracles/reference-pds/node_modules/@atproto/pds ] || (cd tests/oracles/reference-pds && npm ci)
[ -d tests/oracles/reference-oauth/node_modules/@atproto/oauth-client-node ] || (cd tests/oracles/reference-oauth && npm ci)
[ -d "$oracle/node_modules/@atproto/lex-space" ] || (cd "$oracle" && npm ci)

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
if [ "$places" != ' reference reference' ]; then
  cargo build --release --locked -p solarpds
  cargo build --release --locked -p solarpds-server --example oauth-standin
  cc -shared -fPIC -O1 -o "$work/clock.so" "$oracle/clock.c"
fi

ask() {
  a="$1" b="$2"
  shift 2
  echo "A is $a, B is $b"
  node "$oracle/run.mjs" --a "$a" --b "$b" --clock "$work/clock.so" \
    --solarpds "$built/solarpds" --server "$built/examples/oauth-standin" "$@"
}
case "$places" in
  '')
    failed=0
    ask solar reference "$@" || failed=1
    ask solar solar "$@" || failed=1
    exit $failed
    ;;
  *' '*' '*' '*) echo 'There are two places, A and B.' >&2 && exit 2 ;;
  *' '*' '*) ask $places "$@" ;;
  *) echo 'Say what both A and B are, or neither.' >&2 && exit 2 ;;
esac
