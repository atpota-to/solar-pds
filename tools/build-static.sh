#!/bin/sh
# Builds the `solarpds` and `repocheck` programs as single static files, the
# form they are copied onto a board in.
#
#   tools/build-static.sh [--run] [aarch64|armv7|x86_64 ...]
#
# The files land in target/<target>/release/. With --run each build is also
# put through a round trip: make a repo, import it, export it, check the
# export. The ARM builds do that under emulation. It is the only test the
# static builds get that the others do not, and it matters because they use
# a different C library (musl) from the one the test suite runs against.
#
# SQLite is C, so this needs a C compiler that can target musl on each
# processor. Zig is used for that, because it carries musl's headers for
# every target in one install:
#   pip install ziglang==0.17.1
# The linking is done by the linker that comes with Rust, against the copy
# of musl that comes with each Rust target:
#   rustup target add aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf x86_64-unknown-linux-musl
# Zig could link as well, and the first version of this script let it. The
# C library it links has an allocator of its own, and under that one the
# server's memory grew with every repo export it served, without limit.
# Musl's own allocator holds it flat. --run on ARM also needs qemu-user.
#
# The 64-bit files have no unwinding tables, the maps from each instruction to
# how its caller is found: the linker drops them (no-unwind.ld). A panic here
# ends the program at once and unwinds nothing, and a trace of who called whom
# has no names in it, because they are stripped. A panic still says where it
# happened and why. The tables of 32-bit ARM are of another kind and stay.
# Telling the compiler to make none is not the same: the standard library and
# musl come with theirs, and on 32-bit ARM a panic with RUST_BACKTRACE set then
# went round for ever at the first function that had none.
#
# A panic says where in the source it happened, so the files hold the paths of
# the source, some hundred of them. Those of other people's crates began with
# the home folder of whoever built the files, and where Rust's own source is
# installed the standard library's were there twice. The same commit then came
# out up to 5 KB larger on one machine than on another, which is how it was
# found: GitHub's file was over its budget and the one built here was not. So
# the compiler is told to leave the machine's own folders out, and what is built
# is the same file wherever it is built. Cargo takes these flags apart at the
# spaces, so where a folder's name has one in it the paths stay as they are.
#
# SOLARPDS_STATIC_ALSO is what else Cargo is to build the same way:
# tools/measure-spaces.sh has it make a program that is only for measuring.
set -eu
cd "$(dirname "$0")/.."
tools="$(pwd)/tools"
run=no
if [ "${1:-}" = "--run" ]; then run=yes; shift; fi
[ $# -gt 0 ] || set -- aarch64 armv7

crates="${CARGO_HOME:-$HOME/.cargo}/registry/src"
rust="$(rustc --print sysroot)/lib/rustlib/src/rust"
commit="$(rustc -vV | sed -n 's/^commit-hash: //p')"
case "$crates$rust" in
  *" "*) paths= ;;
  *) paths="--remap-path-prefix=$crates= --remap-path-prefix=$rust=/rustc/$commit" ;;
esac

for arch in "$@"; do
  case "$arch" in
    aarch64) target=aarch64-unknown-linux-musl; zig=aarch64-linux-musl; emulator=qemu-aarch64 ;;
    armv7) target=armv7-unknown-linux-musleabihf; zig=arm-linux-musleabihf; emulator=qemu-arm ;;
    x86_64) target=x86_64-unknown-linux-musl; zig=x86_64-linux-musl; emulator= ;;
    *) echo "unknown architecture: $arch" >&2; exit 2 ;;
  esac
  upper="$(echo "$target" | tr 'a-z-' 'A-Z_')"
  lower="$(echo "$target" | tr '-' '_')"
  rustflags="-C link-self-contained=yes"
  rustflags="$rustflags -C link-arg=--no-eh-frame-hdr -C link-arg=-Ttools/no-unwind.ld $paths"
  env SOLARPDS_ZIG_TARGET="$zig" \
      "CC_${lower}=$tools/zig-cc" \
      "AR_${lower}=$tools/zig-ar" \
      "CARGO_TARGET_${upper}_LINKER=rust-lld" \
      "CARGO_TARGET_${upper}_RUSTFLAGS=$rustflags" \
      cargo build --release --locked --target "$target" -p solarpds -p solarpds-repocheck \
      ${SOLARPDS_STATIC_ALSO:-}
  dir="target/$target/release"
  for program in solarpds repocheck; do
    echo "$target $program $(wc -c < "$dir/$program") bytes"
  done
  [ "$run" = yes ] || continue

  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  key="$($emulator "$dir/repocheck" --make 2000 "$tmp/in.car" | awk '/^key /{print $2}')"
  did="$($emulator "$dir/repocheck" "$tmp/in.car" --key "$key" | awk '/^  did /{print $2}')"
  $emulator "$dir/solarpds" import "$tmp/store.db" "$tmp/in.car" --did "$did" --key "$key"
  $emulator "$dir/solarpds" export "$tmp/store.db" "$did" "$tmp/out.car"
  $emulator "$dir/repocheck" "$tmp/out.car" --key "$key" > "$tmp/checked.txt"
  grep -q '^result  *ok$' "$tmp/checked.txt" || { cat "$tmp/checked.txt"; echo "$target: the export did not pass" >&2; exit 1; }
  # An export writes the same blocks in the same order every time, so
  # exporting twice gives the same file.
  $emulator "$dir/solarpds" export "$tmp/store.db" "$did" "$tmp/again.car"
  cmp "$tmp/out.car" "$tmp/again.car"
  echo "$target round trip ok"
  rm -rf "$tmp"
  trap - EXIT
done
