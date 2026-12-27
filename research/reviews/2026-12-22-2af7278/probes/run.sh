#!/bin/sh
# Runs one of the programs beside this against the server built from this
# repository, on clocks that can be set. Nothing leaves the machine but what
# npm and cargo fetch the first time.
#
#   run.sh luck|many|more|held|late|lost <what its first lines say>
#
# Needs Node 22.13 or newer and a C compiler, on x86-64 Linux with glibc.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here/../../../.."
oracle="$PWD/tests/oracles/reference-oauth"
[ -d "$oracle/node_modules/@atproto/oauth-client-node" ] || (cd "$oracle" && npm ci)
cargo build --release --locked -p solarpds
cargo build --release --locked -p solarpds-server --example oauth-standin
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"
release="${CARGO_TARGET_DIR:-target}/release"
cp "$release/solarpds" "$release/examples/oauth-standin" "$work/bin"
cc -O2 -shared -fPIC -o "$work/shim.so" "$here/shim.c"
cp "$here"/*.mjs "$oracle/world.mjs" "$work"
ln -s "$oracle/node_modules" "$work/node_modules"
name="$1"
shift
WORK="$work" node "$work/$name.mjs" "$work/bin" "$work/shim.so" "$@"
