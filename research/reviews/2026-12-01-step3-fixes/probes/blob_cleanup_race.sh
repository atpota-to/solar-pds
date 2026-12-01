#!/bin/sh
# Taking a blob in again while another process's open clears it: the row
# comes back and the file does not. strace holds the upload for 4 s just
# after its rename (where a slow disk or a busy Pi could pause), and another
# command opens the store in that window.
#   blob_cleanup_race.sh <solarpds binary>
set -u
bin="$1"
work="$(mktemp -d)"
cd "$work"
did=did:plc:blobrace2222222222222222
"$bin" create-account s.db "$did" > /dev/null
head -c 5000 /dev/urandom > x.png
"$bin" blobs s.db "$did" x.png
cid="$(ls "s.db.blobs/$did")"
echo "-- the image was taken in for a post that was never written; make it 1 h less 2 s old"
python3 -c "import sqlite3,time; c=sqlite3.connect('s.db'); c.execute('update blob set added=?', (int(time.time()*1e6) - 3600*10**6 + 2*10**6,)); c.commit()"
echo "-- A: the owner takes the same image in again (its own open keeps it: 2 s left)"
strace -f -o /dev/null -e trace=rename,renameat,renameat2 \
  -e inject=rename,renameat,renameat2:delay_exit=4000000 \
  "$bin" blobs s.db "$did" x.png > a.out 2>&1 &
a=$!
sleep 2.5
echo "-- B: any other command opens the store 2.5 s later (the hour is up)"
"$bin" accounts s.db
wait "$a"
echo "A said: $(cat a.out)"
echo "-- the blob table and the directory now:"
python3 -c "import sqlite3; c=sqlite3.connect('s.db'); print('rows:', c.execute('select count(*), max(added) from blob').fetchone())"
echo "files: $(ls "s.db.blobs/$did" | tr '\n' ' ')"
echo "-- the post that shows it is accepted"
printf '%s' "{\"\$type\":\"app.bsky.feed.post\",\"text\":\"look\",\"createdAt\":\"2026-12-01T00:00:00.000Z\",\"embed\":{\"\$type\":\"app.bsky.embed.images\",\"images\":[{\"alt\":\"\",\"image\":{\"\$type\":\"blob\",\"ref\":{\"\$link\":\"$cid\"},\"mimeType\":\"image/png\",\"size\":5000}}]}}" > post.json
"$bin" write s.db "$did" create app.bsky.feed.post 3kimage222222 post.json
echo "-- and the server cannot serve the image"
"$bin" serve s.db --hostname pds.test --listen 127.0.0.1:0 > out 2> err &
server=$!
sleep 0.5
address="$(head -1 out | awk '{print $3}')"
curl -s -o /dev/null -w "getBlob: HTTP %{http_code}\n" "http://$address/xrpc/com.atproto.sync.getBlob?did=$did&cid=$cid"
echo "server log: $(cat err)"
kill "$server"
cd /
rm -rf "$work"
