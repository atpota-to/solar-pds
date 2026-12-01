#!/bin/sh
# Builds the static x86-64 solarpds and repocheck from a source tree, as
# tools/build-static.sh x86_64 does, into a target directory given, and
# copies the two programs to an output directory.
#
#   sh build-static-at.sh <source tree> <target dir> <out dir>
set -eu
src="$1"; target_dir="$2"; out="$3"
tools="$src/tools"
cd "$src"
env SOLARPDS_ZIG_TARGET=x86_64-linux-musl \
    "CC_x86_64_unknown_linux_musl=$tools/zig-cc" \
    "AR_x86_64_unknown_linux_musl=$tools/zig-ar" \
    "CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld" \
    "CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS=-C link-self-contained=yes" \
    CARGO_TARGET_DIR="$target_dir" \
    cargo build --release --locked --target x86_64-unknown-linux-musl -p solarpds -p solarpds-repocheck
mkdir -p "$out"
cp "$target_dir/x86_64-unknown-linux-musl/release/solarpds" "$target_dir/x86_64-unknown-linux-musl/release/repocheck" "$out/"
wc -c "$out/solarpds"
