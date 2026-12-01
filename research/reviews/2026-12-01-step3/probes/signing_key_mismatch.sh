#!/bin/sh
# `signing-key` takes a key the stored DID document does not list; `write`
# signs with it and reports success; the commit fails the relay's signature
# check (invert-go checks it against the document's key); and `identity`
# then refuses the account's real document.
#
#   signing_key_mismatch.sh <solarpds> <invertcheck> <dump-frames.py> <work dir>
set -u
bin=$1; check=$2; dump=$3; w=$4
rm -rf "$w"; mkdir -p "$w"; cd "$w"
did=did:plc:mmmmmmmmmmmmmmmmmmmmmmmm
key=$("$bin" create-account s.db $did | awk '/^signing key/{print $3}')
mb=${key#did:key:}
printf '{"id":"%s","alsoKnownAs":["at://m.test"],"verificationMethod":[{"id":"%s#atproto","type":"Multikey","controller":"%s","publicKeyMultibase":"%s"}],"service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://pds.test"}]}' $did $did $did $mb > doc.json
echo "\$ solarpds identity s.db doc.json"; "$bin" identity s.db doc.json; echo "exit $?"
printf 'k256:%s' "$(python3 -c 'print("5a"*32)')" > other.key
echo "\$ solarpds signing-key s.db $did other.key"; "$bin" signing-key s.db $did other.key; echo "exit $?"
printf '{"$type":"app.bsky.feed.post","text":"signed by whom?"}' > post.json
echo "\$ solarpds write s.db $did create app.bsky.feed.post post.json"; "$bin" write s.db $did create app.bsky.feed.post post.json; echo "exit $?"
python3 "$dump" s.db f.bin > /dev/null
echo "\$ invertcheck dump f.bin <the document's key>"; "$check" dump f.bin "$key"
echo "\$ solarpds identity s.db doc.json   # the real document, again"; "$bin" identity s.db doc.json; echo "exit $?"
