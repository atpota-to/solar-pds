#!/bin/sh
# An update to the bytes already there, made with the command line, and the
# event checked by Bluesky's own verifier (indigo atproto/repo
# VerifyCommitMessage, via invert-go) and by the reference TS consumer.
#
#   same_value_update.sh <solarpds> <invertcheck> <dump-frames.py> <work dir> [oracle dir]
set -eu
bin=$1; check=$2; dump=$3; w=$4; oracle=${5:-}
rm -rf "$w"; mkdir -p "$w"
did=did:plc:ssssssssssssssssssssssss
key=$("$bin" create-account "$w/s.db" $did | awk '/^signing key/{print $3}')
printf '%s' '{"$type":"app.bsky.feed.post","text":"hello","createdAt":"2026-12-01T00:00:00.000Z"}' > "$w/post.json"
echo "\$ solarpds write s.db $did create app.bsky.feed.post 3kfirst222222 post.json"
"$bin" write "$w/s.db" $did create app.bsky.feed.post 3kfirst222222 "$w/post.json"
echo "\$ solarpds write s.db $did update app.bsky.feed.post 3kfirst222222 post.json   # same file"
"$bin" write "$w/s.db" $did update app.bsky.feed.post 3kfirst222222 "$w/post.json"
python3 "$dump" "$w/s.db" "$w/frames.bin" > /dev/null
echo "\$ invertcheck dump frames.bin $key"
"$check" dump "$w/frames.bin" "$key" || true
if [ -n "$oracle" ]; then
  "$bin" serve "$w/s.db" --hostname pds.test --listen 127.0.0.1:47019 > "$w/serve.log" &
  pid=$!
  sleep 0.5
  echo "\$ node firehose-oracle.mjs ... 3"
  FIREHOSE_ORACLE_TIMEOUT_MS=20000 node "$oracle/firehose-oracle.mjs" ws://127.0.0.1:47019 $did "$key" 3 && echo "oracle: exit 0" || echo "oracle: exit $?"
  kill $pid
fi
