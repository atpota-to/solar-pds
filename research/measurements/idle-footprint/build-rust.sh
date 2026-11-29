#!/bin/bash
# Builds every Rust variant. Run from bench/. Logs wall time per cargo invocation.
set -u
cd "$(dirname "$0")/rust"
log=../results/build-rust.log
: > $log
run() { local t0=$(date +%s.%N); "$@" >>$log 2>&1; local rc=$?; printf '%s rc=%s %.1fs\n' "$*" $rc "$(echo "$(date +%s.%N) - $t0" | bc)" | tee -a $log; }

# native glibc, dynamically linked
run cargo build --release
run cargo build --profile small

# x86_64 musl, fully static (C side compiled with musl-gcc from Ubuntu musl-tools 1.2.4)
export CC_x86_64_unknown_linux_musl=musl-gcc
run cargo build --release --target x86_64-unknown-linux-musl
run cargo build --profile small --target x86_64-unknown-linux-musl

# cross builds: glibc, dynamically linked, using Ubuntu's cross gcc 13 (size only, not run)
export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
export CC_armv7_unknown_linux_gnueabihf=arm-linux-gnueabihf-gcc CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER=arm-linux-gnueabihf-gcc
export CC_arm_unknown_linux_gnueabihf=arm-linux-gnueabihf-gcc CARGO_TARGET_ARM_UNKNOWN_LINUX_GNUEABIHF_LINKER=arm-linux-gnueabihf-gcc
export CFLAGS_arm_unknown_linux_gnueabihf="-march=armv6 -mfpu=vfp -mfloat-abi=hard -marm"
export CC_riscv64gc_unknown_linux_gnu=riscv64-linux-gnu-gcc CARGO_TARGET_RISCV64GC_UNKNOWN_LINUX_GNU_LINKER=riscv64-linux-gnu-gcc
for t in aarch64-unknown-linux-gnu armv7-unknown-linux-gnueabihf arm-unknown-linux-gnueabihf riscv64gc-unknown-linux-gnu; do
  run cargo build --release --target $t
  run cargo build --profile small --target $t
done
cd ..
ls -l rust/target/release/*-sqlite rust/target/small/*-sqlite rust/target/*/release/*-sqlite rust/target/*/small/*-sqlite 2>/dev/null | awk '{print $5, $9}' | tee results/rust-sizes.txt
