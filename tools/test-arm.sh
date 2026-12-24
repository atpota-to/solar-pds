#!/bin/sh
# Builds the whole workspace for ARM and runs the tests under emulation,
# several programs at once.
#
#   tools/test-arm.sh [aarch64|armv7 ...]
#
# aarch64 is the 64-bit ARM of the Raspberry Pi Zero 2 W and later. armv7 is
# 32-bit, which is what the same boards run with a 32-bit system, and is here
# mostly because a 32-bit word is where arithmetic on lengths goes wrong.
#
# Emulation says whether the code is right on these processors. It says
# nothing about how fast it is or what it draws.
#
# The tests that reviewers left, which are named review*, are not run: they take
# more than half of the time, and what they hold is what the rules are and not how
# a processor counts. SOLARPDS_TEST_WHOLE=1 runs them as well, and has another test
# that tries every byte do all of them. The few that move a program's clock from
# inside it do nothing here and pass, since an emulator's clock is not the
# program's.
#
# Needs qemu-user and the gcc cross-compilers:
#   apt-get install qemu-user gcc-aarch64-linux-gnu gcc-arm-linux-gnueabihf
# and the Rust targets:
#   rustup target add aarch64-unknown-linux-gnu armv7-unknown-linux-gnueabihf
set -eu
cd "$(dirname "$0")/.."
[ $# -gt 0 ] || set -- aarch64 armv7
[ -n "${SOLARPDS_TEST_WHOLE:-}" ] && part= || part=--without-reviews

for arch in "$@"; do
  case "$arch" in
    aarch64) target=aarch64-unknown-linux-gnu; gcc=aarch64-linux-gnu-gcc; run="qemu-aarch64 -L /usr/aarch64-linux-gnu" ;;
    armv7) target=armv7-unknown-linux-gnueabihf; gcc=arm-linux-gnueabihf-gcc; run="qemu-arm -L /usr/arm-linux-gnueabihf" ;;
    *) echo "unknown architecture: $arch" >&2; exit 2 ;;
  esac
  upper="$(echo "$target" | tr 'a-z-' 'A-Z_')"
  lower="$(echo "$target" | tr '-' '_')"
  echo "== $target"
  env "CARGO_TARGET_${upper}_LINKER=$gcc" \
      "CARGO_TARGET_${upper}_RUNNER=$run" \
      "CC_${lower}=$gcc" \
      "SOLARPDS_TEST_RUNNER=$run" \
      tools/run-tests.py $part --workspace --locked --target "$target"
done
