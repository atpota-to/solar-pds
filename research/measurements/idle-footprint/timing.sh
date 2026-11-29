#!/bin/bash
# Compile-time measurements on this 4-core x86_64 VM. Cold = empty target dir / empty Go build cache
# (crate sources and Go modules already downloaded). Warm = touch the main source file and rebuild.
set -u
cd "$(dirname "$0")"
out=results/compile-times.txt
: > $out
t() { local label=$1; shift; local t0=$(date +%s.%N); "$@" >/dev/null 2>&1; local rc=$?; printf '%-58s %6.1fs rc=%s\n' "$label" "$(echo "$(date +%s.%N) - $t0" | bc)" $rc | tee -a $out; }

export CARGO_TARGET_DIR=$PWD/rust/timing-target
rm -rf "$CARGO_TARGET_DIR"
for c in std-sqlite tinyhttp-sqlite axum-sqlite; do
  rm -rf "$CARGO_TARGET_DIR"
  (cd rust && t "rust $c cold dev (debug)"            cargo build -p $c)
  touch rust/$c/src/main.rs
  (cd rust && t "rust $c warm dev (touch main.rs)"    cargo build -p $c)
  (cd rust && t "rust $c cold release"                cargo build --release -p $c)
  touch rust/$c/src/main.rs
  (cd rust && t "rust $c warm release (touch main.rs)" cargo build --release -p $c)
  (cd rust && t "rust $c cold small (z+lto+cgu1)"     cargo build --profile small -p $c)
  touch rust/$c/src/main.rs
  (cd rust && t "rust $c warm small (touch main.rs)"  cargo build --profile small -p $c)
done
rm -rf "$CARGO_TARGET_DIR"
unset CARGO_TARGET_DIR

export GOTOOLCHAIN=local GOFLAGS=-mod=mod
export GOCACHE=$PWD/go/timing-cache
rm -rf "$GOCACHE"
(cd go && CGO_ENABLED=0 t "go modernc cold (empty GOCACHE, incl. std)" go build -trimpath -ldflags='-s -w' -o /dev/null .)
touch go/main.go
(cd go && CGO_ENABLED=0 t "go modernc warm (touch main.go)"            go build -trimpath -ldflags='-s -w' -o /dev/null .)
rm -rf "$GOCACHE"
(cd go && CGO_ENABLED=1 t "go mattn cold (empty GOCACHE, cgo sqlite)"  go build -trimpath -tags mattn -ldflags='-s -w' -o /dev/null .)
touch go/main.go
(cd go && CGO_ENABLED=1 t "go mattn warm (touch main.go)"              go build -trimpath -tags mattn -ldflags='-s -w' -o /dev/null .)
rm -rf "$GOCACHE"
unset GOCACHE

SQ=$(ls -d ~/.cargo/registry/src/*/libsqlite3-sys-0.40.0/sqlite3)
t "c sqlite3.c -> sqlite3.o (musl-gcc -Os, lean flags)" musl-gcc -Os -c -DSQLITE_THREADSAFE=0 -DSQLITE_DEFAULT_MEMSTATUS=0 -DSQLITE_OMIT_LOAD_EXTENSION -I"$SQ" "$SQ/sqlite3.c" -o c/bin/sqlite3.o
t "c server.c + link against cached sqlite3.o"          musl-gcc -Os -static -I"$SQ" c/server.c c/bin/sqlite3.o -o c/bin/c-timing -lm
rm -f c/bin/sqlite3.o c/bin/c-timing
echo done | tee -a $out
