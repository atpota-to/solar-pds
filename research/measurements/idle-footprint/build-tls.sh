#!/bin/bash
# Binary-size cost of an outbound HTTPS client (the PDS needs one even behind a tunnel).
# Builds only; the binaries are not run (the sandbox proxy re-terminates TLS with its own CA).
set -u
cd "$(dirname "$0")/tls"
out=../results/tls-sizes.txt
: > $out
log=../results/build-tls.log
: > $log
for prof in release small; do
  t0=$(date +%s.%N)
  if [ $prof = release ]; then cargo build --release >>$log 2>&1; else cargo build --profile small >>$log 2>&1; fi
  echo "cargo $prof rc=$? $(echo "$(date +%s.%N) - $t0" | bc)s" | tee -a $out
  for b in ureq-plain ureq-ring ureq-awslc; do
    [ -f target/$prof/$b ] && echo "$(stat -c %s target/$prof/$b) rust $b ($prof, glibc dynamic)" | tee -a $out
  done
done
export CC_x86_64_unknown_linux_musl=musl-gcc
cargo build --profile small --target x86_64-unknown-linux-musl -p ureq-plain -p ureq-ring >>$log 2>&1
for b in ureq-plain ureq-ring; do
  f=target/x86_64-unknown-linux-musl/small/$b
  [ -f $f ] && echo "$(stat -c %s $f) rust $b (small, musl static)" | tee -a $out
done
cd go-client
export GOTOOLCHAIN=local
CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' -o tlsclient . 2>>../$log && echo "$(stat -c %s tlsclient) go net/http https client (static, -s -w)" | tee -a ../$out
mkdir -p ../go-tcp
cat > ../go-tcp/main.go <<'EOF'
package main

import (
	"fmt"
	"net"
	"os"
)

func main() {
	c, err := net.Dial("tcp", os.Args[1])
	fmt.Println(c, err)
}
EOF
cd ../go-tcp && (go mod init tcponly >/dev/null 2>&1; CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' -o tcponly . 2>>../$log && echo "$(stat -c %s tcponly) go net.Dial only, no TLS/HTTP (static, -s -w)" | tee -a ../$out)
