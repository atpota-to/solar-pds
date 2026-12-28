#!/bin/bash
# Runs a command in a network of its own that leads nowhere: only its own loopback, with
# names for the servers. Nothing under test can reach the internet, whatever it is told.
#   netns.sh CMD ARGS...
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); export HERE
exec unshare -n -m bash -c '
  mount --make-rprivate /
  python3 "$HERE/loup.py"
  h=$(mktemp); { echo "127.0.0.1 localhost plc.bench.test pds.bench.test"; for i in $(seq 0 20); do echo "127.0.0.1 user$i.pds.bench.test"; done; } > $h
  mount --bind $h /etc/hosts; rm $h
  # MEM_MB: what programs are told of the memory of the machine. V8 sizes its heap by it.
  [ -z "${MEM_MB:-}" ] || { m=$(mktemp); sed "s/^MemTotal:.*/MemTotal:       $((MEM_MB*1024)) kB/" /proc/meminfo > $m; mount --bind $m /proc/meminfo; rm $m; }
  unset HTTP_PROXY HTTPS_PROXY http_proxy https_proxy ALL_PROXY all_proxy NODE_EXTRA_CA_CERTS NODE_USE_ENV_PROXY
  exec "$@"' netns "$@"
