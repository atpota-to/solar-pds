#!/bin/sh
# Builds both variants two ways: against this machine's glibc, and as static
# files against musl the way tools/build-static.sh builds the real thing.
#
#   ./build.sh
#
# The binaries land in <variant>/target/release/ and
# <variant>/target/<target>/release/ for x86_64 and aarch64 musl.
set -eu
cd "$(dirname "$0")"
tools="$(cd ../../../tools && pwd)"
for variant in threads tokio; do
  (cd "$variant" && cargo build --release --locked)
  for pair in x86_64-unknown-linux-musl:x86_64-linux-musl aarch64-unknown-linux-musl:aarch64-linux-musl; do
    target="${pair%%:*}"
    upper="$(echo "$target" | tr 'a-z-' 'A-Z_')"
    lower="$(echo "$target" | tr '-' '_')"
    (cd "$variant" && env SOLARPDS_ZIG_TARGET="${pair##*:}" \
        "CC_${lower}=$tools/zig-cc" "AR_${lower}=$tools/zig-ar" \
        "CARGO_TARGET_${upper}_LINKER=rust-lld" \
        "CARGO_TARGET_${upper}_RUSTFLAGS=-C link-self-contained=yes" \
        cargo build --release --locked --target "$target")
  done
  for binary in "$variant/target/release/solarpds-$variant-variant" \
                "$variant"/target/*-musl/release/"solarpds-$variant-variant"; do
    echo "$(wc -c < "$binary") $binary"
  done
done
