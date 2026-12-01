#!/bin/sh
# What is at <store>.poke, who can send to it, and what happens with a path
# too long for a socket, a symlink there, and two servers on one store.
#   poke_socket_edges.sh <solarpds binary> <dir for the probes' python>
set -u
bin="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
here="$2"
did=did:plc:pokepokepokepoke22222222
listen() { # store, log -> address of a new server, pid in $server
  "$bin" serve "$1" --hostname pds.test --listen 127.0.0.1:0 > "$2" 2>&1 &
  server=$!
  sleep 0.5
}
addr() { head -1 "$1" | awk '{print $3}'; }
post() { "$bin" write "$1" "$did" create app.bsky.feed.post "$work/p.json" | sed 's/.*event/event/'; }

work="$(mktemp -d /tmp/poke-XXXXXX)"
chmod 755 "$work"
printf '%s' '{"$type":"app.bsky.feed.post","text":"x","createdAt":"2026-12-01T00:00:00.000Z"}' > "$work/p.json"

echo "== the socket's mode, under umask 022 and 002"
for mask in 022 002; do
  rm -f "$work/s.db"* ; "$bin" create-account "$work/s.db" "$did" > /dev/null
  (umask $mask; "$bin" serve "$work/s.db" --hostname pds.test --listen 127.0.0.1:0 > "$work/log" 2>&1 & echo $! > "$work/pid")
  sleep 0.5
  echo "umask $mask: $(stat -c '%A %U' "$work/s.db.poke") (store: $(stat -c '%A' "$work/s.db"))"
  echo "  another user (nobody) sends a byte: $(setpriv --reuid=nobody --regid=nogroup --clear-groups python3 -c "
import socket
s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
try:
    s.sendto(b'x', '$work/s.db.poke'); print('sent')
except OSError as e:
    print('refused:', e)
" 2>&1)"
  echo "  a user in the store's group sends a byte: $(setpriv --reuid=nobody --regid=root --clear-groups python3 -c "
import socket
s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
try:
    s.sendto(b'x', '$work/s.db.poke'); print('sent')
except OSError as e:
    print('refused:', e)
" 2>&1)"
  kill "$(cat "$work/pid")"
done

echo "== a symlink at <store>.poke"
rm -f "$work/s.db"*; "$bin" create-account "$work/s.db" "$did" > /dev/null
python3 -c "
import socket
s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM); s.bind('$work/other.sock'); s.settimeout(5)
print('  the socket the link names got', s.recv(16))
" &
other=$!
sleep 0.3
ln -s "$work/other.sock" "$work/s.db.poke"
listen "$work/s.db" "$work/log"
echo "server: $(sed -n 2p "$work/log")"
echo "write: $(post "$work/s.db")"
wait "$other"
kill "$server"; rm -f "$work/s.db.poke" "$work/other.sock"

echo "== two servers on one store"
listen "$work/s.db" "$work/logA"; a=$server
listen "$work/s.db" "$work/logB"; b=$server
python3 - "$(addr "$work/logA")" "$(addr "$work/logB")" "$bin" "$work/s.db" "$did" "$work/p.json" "$here" <<'PY'
import subprocess, sys, time
sys.path.insert(0, sys.argv[7])
import wsprobe
a, b, binary, store, did, record = sys.argv[1:7]
subs = {}
for name, addr in (("first server", a), ("second server", b)):
    s = wsprobe.connect(addr)
    assert wsprobe.status(wsprobe.read_head(s)) == 101
    s.settimeout(3)
    subs[name] = s
out = subprocess.run([binary, "write", store, did, "create", "app.bsky.feed.post", record],
                     capture_output=True, text=True).stdout.strip()
print("write:", out.split(": ", 1)[1])
for name, s in subs.items():
    t = time.time()
    try:
        data = s.recv(65536)
        print(f"{name}'s subscriber: got {len(data)} bytes after {time.time() - t:.2f} s")
    except TimeoutError:
        print(f"{name}'s subscriber: nothing in 3 s (its socket was taken by the other)")
PY
kill "$a" "$b"

echo "== a store path too long for a socket"
long="$work/$(printf 'd%.0s' $(seq 1 90))"
mkdir -p "$long"
"$bin" create-account "$long/s.db" "$did" > /dev/null
echo "path: $(printf '%s' "$long/s.db.poke" | wc -c) bytes"
listen "$long/s.db" "$work/log"
echo "server: $(sed -n 2p "$work/log")"
echo "write: $(post "$long/s.db")"
kill "$server"
rm -rf "$work"
