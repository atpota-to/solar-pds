#!/bin/sh
# The firehose oracle (tests/oracles/reference-ts/firehose-oracle.mjs, as
# run by tools/compare-firehose.sh) passes a commit whose op names a CID the
# tree does not hold: @atproto/sync's verifyProofs puts the claim in
# `unverified`, and the consumer drops the op without calling onError.
# indigo's VerifyCommitMessage fails the same commit.
#
#   oracle_blind_spot.sh <solarpds> <invertcheck> <probes dir> <work dir> <oracle dir>
set -eu
bin=$1; check=$2; probes=$3; w=$4; oracle=$5
rm -rf "$w"; mkdir -p "$w"
did=did:plc:bbbbbbbbbbbbbbbbbbbbbbbb
key=$("$bin" create-account "$w/s.db" $did | awk '/^signing key/{print $3}')
for n in 1 2 3 4 5 6; do
  printf '{"$type":"app.bsky.feed.post","text":"post %s"}' $n > "$w/p.json"
  "$bin" write "$w/s.db" $did create app.bsky.feed.post "$w/p.json" > /dev/null
done
python3 "$probes/tamper_op.py" "$w/s.db" 6
python3 "$probes/dump-frames.py" "$w/s.db" "$w/f.bin" > /dev/null
echo "\$ invertcheck dump f.bin"
"$check" dump "$w/f.bin" "$key" || true
"$bin" serve "$w/s.db" --hostname pds.test --listen 127.0.0.1:47018 > "$w/serve.log" &
pid=$!
sleep 0.5
echo "\$ node firehose-oracle.mjs ws://... $did $key 7"
FIREHOSE_ORACLE_TIMEOUT_MS=20000 node "$oracle/firehose-oracle.mjs" ws://127.0.0.1:47018 $did "$key" 7 && echo "oracle: exit 0" || echo "oracle: exit $?"
kill $pid
