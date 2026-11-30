#!/bin/sh
# Builds the `solarpds` and `repocheck` programs for ARM Linux as single
# static files, the form they are copied onto a board in.
#
#   tools/build-static.sh [--run] [aarch64|armv7 ...]
#
# The files land in target/<target>/release/. With --run each build is also
# put through a round trip under emulation: make a repo, import it, export
# it, check the export. That is the only test the static builds get that the
# others do not, and it matters because they use a different C library (musl)
# from the one the test suite runs against.
#
# SQLite is C, so this needs a C compiler that can target ARM with musl. Zig
# is used for that, through cargo-zigbuild, because it carries musl for every
# target in one install:
#   pip install cargo-zigbuild==0.24.1 ziglang==0.17.1
# and the Rust targets:
#   rustup target add aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf
# --run also needs qemu-user.
set -eu
cd "$(dirname "$0")/.."
run=no
if [ "${1:-}" = "--run" ]; then run=yes; shift; fi
[ $# -gt 0 ] || set -- aarch64 armv7

for arch in "$@"; do
  case "$arch" in
    aarch64) target=aarch64-unknown-linux-musl; qemu=qemu-aarch64 ;;
    armv7) target=armv7-unknown-linux-musleabihf; qemu=qemu-arm ;;
    *) echo "unknown architecture: $arch" >&2; exit 2 ;;
  esac
  cargo zigbuild --release --locked --target "$target" -p solarpds -p solarpds-repocheck
  dir="target/$target/release"
  for program in solarpds repocheck; do
    echo "$target $program $(wc -c < "$dir/$program") bytes"
  done
  [ "$run" = yes ] || continue

  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  key="$("$qemu" "$dir/repocheck" --make 2000 "$tmp/in.car" | awk '/^key /{print $2}')"
  did="$("$qemu" "$dir/repocheck" "$tmp/in.car" --key "$key" | awk '/^  did /{print $2}')"
  "$qemu" "$dir/solarpds" import "$tmp/store.db" "$tmp/in.car" --did "$did" --key "$key"
  "$qemu" "$dir/solarpds" export "$tmp/store.db" "$did" "$tmp/out.car"
  "$qemu" "$dir/repocheck" "$tmp/out.car" --key "$key" > "$tmp/checked.txt"
  grep -q '^result  *ok$' "$tmp/checked.txt" || { cat "$tmp/checked.txt"; echo "$target: the export did not pass" >&2; exit 1; }
  # The same blocks in the same order as an export always writes them, so
  # exporting twice gives the same file.
  "$qemu" "$dir/solarpds" export "$tmp/store.db" "$did" "$tmp/again.car"
  cmp "$tmp/out.car" "$tmp/again.car"
  echo "$target round trip ok"
  rm -rf "$tmp"
  trap - EXIT
done
