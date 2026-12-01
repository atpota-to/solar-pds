#!/bin/sh
# A post with a new image cannot be made, in either order: the blob is
# refused because no record refers to it, the record because the blob is
# not here.
#
#   new_blob.sh <solarpds> <work dir>
set -u
bin=$1; w=$2
rm -rf "$w"; mkdir -p "$w"; cd "$w"
did=did:plc:dddddddddddddddddddddddd
"$bin" create-account s.db $did > /dev/null
printf '\211PNG\r\n\032\nfake image bytes' > image.png
cid=$(python3 -c "
import hashlib, base64
d = hashlib.sha256(open('image.png','rb').read()).digest()
print('b' + base64.b32encode(bytes([1, 0x55, 0x12, 0x20]) + d).decode().lower().rstrip('='))")
size=$(wc -c < image.png)
printf '{"$type":"app.bsky.feed.post","text":"with a picture","createdAt":"2026-12-01T00:00:00.000Z","embed":{"$type":"app.bsky.embed.images","images":[{"alt":"","image":{"$type":"blob","ref":{"$link":"%s"},"mimeType":"image/png","size":%s}}]}}' "$cid" "$size" > post.json
echo "\$ solarpds blobs s.db $did image.png"
"$bin" blobs s.db $did image.png; echo "exit $?"
echo "\$ solarpds write s.db $did create app.bsky.feed.post post.json"
"$bin" write s.db $did create app.bsky.feed.post post.json; echo "exit $?"
echo "\$ solarpds blobs s.db $did image.png   # again, after the refused write"
"$bin" blobs s.db $did image.png; echo "exit $?"
