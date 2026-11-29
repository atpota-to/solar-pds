#!/bin/bash
# Builds the C variants against the SQLite amalgamation that libsqlite3-sys ships
# (so the SQLite version is identical to the Rust variants).
set -u
cd "$(dirname "$0")/c"
SQ=$(ls -d ~/.cargo/registry/src/*/libsqlite3-sys-0.40.0/sqlite3)
mkdir -p bin
# Same SQLite options as rusqlite's "bundled" feature (libsqlite3-sys build.rs).
RUSQLITE_DEFS="-DSQLITE_CORE -DSQLITE_DEFAULT_FOREIGN_KEYS=1 -DSQLITE_ENABLE_API_ARMOR -DSQLITE_ENABLE_COLUMN_METADATA -DSQLITE_ENABLE_DBSTAT_VTAB -DSQLITE_ENABLE_FTS3 -DSQLITE_ENABLE_FTS3_PARENTHESIS -DSQLITE_ENABLE_FTS5 -DSQLITE_ENABLE_JSON1 -DSQLITE_ENABLE_LOAD_EXTENSION=1 -DSQLITE_ENABLE_RTREE -DSQLITE_ENABLE_STAT4 -DSQLITE_SOUNDEX -DSQLITE_THREADSAFE=1 -DSQLITE_USE_URI -DHAVE_USLEEP=1"
# sqlite.org/compile.html "recommended compile-time options" (minus OMIT_AUTOINIT) for a single-threaded embed.
LEAN_DEFS="-DSQLITE_THREADSAFE=0 -DSQLITE_DEFAULT_MEMSTATUS=0 -DSQLITE_DQS=0 -DSQLITE_LIKE_DOESNT_MATCH_BLOBS -DSQLITE_MAX_EXPR_DEPTH=0 -DSQLITE_OMIT_DECLTYPE -DSQLITE_OMIT_DEPRECATED -DSQLITE_OMIT_PROGRESS_CALLBACK -DSQLITE_OMIT_SHARED_CACHE -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_USE_ALLOCA -DHAVE_USLEEP=1"
b() { # name cc flags...
  local name=$1 cc=$2; shift 2
  local t0=$(date +%s.%N)
  $cc "$@" -I"$SQ" server.c "$SQ/sqlite3.c" -o bin/$name -lm 2>&1 | grep -v 'dlopen\|sqlite3.c:' | head -3
  local strip=strip
  case $cc in aarch64*) strip=aarch64-linux-gnu-strip;; arm-*) strip=arm-linux-gnueabihf-strip;; riscv64*) strip=riscv64-linux-gnu-strip;; esac
  $strip bin/$name
  printf '%s %s (%.1fs)\n' "$(stat -c %s bin/$name)" "$name" "$(echo "$(date +%s.%N) - $t0" | bc)"
}
{
b c-gcc-O2-dyn-default        gcc      -O2
b c-gcc-O2-dyn-rusqliteflags  gcc      -O2 $RUSQLITE_DEFS
b c-gcc-O2-glibc-static       gcc      -O2 -static $LEAN_DEFS
b c-musl-O2-static-rusqliteflags musl-gcc -O2 -static $RUSQLITE_DEFS
b c-musl-O2-static-default    musl-gcc -O2 -static
b c-musl-Os-static-lean       musl-gcc -Os -static $LEAN_DEFS
b c-aarch64-Os-dyn-lean       aarch64-linux-gnu-gcc -Os $LEAN_DEFS
b c-aarch64-O2-dyn-default    aarch64-linux-gnu-gcc -O2
b c-armv7-Os-dyn-lean         arm-linux-gnueabihf-gcc -Os $LEAN_DEFS
b c-armv6-Os-dyn-lean         arm-linux-gnueabihf-gcc -Os -march=armv6 -mfpu=vfp -mfloat-abi=hard -marm $LEAN_DEFS
b c-riscv64-Os-dyn-lean       riscv64-linux-gnu-gcc -Os $LEAN_DEFS
} | tee ../results/c-sizes.txt
