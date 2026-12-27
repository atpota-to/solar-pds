#!/bin/sh
# Has Bluesky's own OAuth client libraries sign in to a new server: the one
# for Node, as an app under development and as apps with keys; the one for
# Go, which was written apart from it; and the one for browsers in Chromium,
# through the page a person sees, where a second app asks for spaces and then
# makes one, writes in it and reads it from its own page. Then asks the
# reference PDS and Solar PDS the same questions about OAuth, and compares the
# answers.
#
#   tools/compare-oauth.sh [<folder for pictures of the pages>]
#
# The rest of the internet (what apps say of themselves, a permission set
# and the way to it) is played on this machine by
# tests/oracles/reference-oauth/world.mjs, so the server is not the program
# people run but one example built from the same parts
# (crates/server/examples/oauth-standin.rs), which differs only in where it
# asks for those.
#
# Needs Node, Go, OpenSSL and Chromium. CHROMIUM may say where Chromium is; if
# it does not, the one Playwright installs is used
# (npx playwright-core install chromium). Without any, --no-browser leaves
# that part out. Fetches the reference packages from npm and the Go module
# proxy the first time.
set -eu
cd "$(dirname "$0")/.."
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
browser=yes
if [ "${1:-}" = --no-browser ]; then
  browser=
  shift
fi
pictures="${1:-}"
[ -z "$pictures" ] || { mkdir -p "$pictures" && pictures="$(cd "$pictures" && pwd)"; }
oracle=tests/oracles/reference-oauth
reference=tests/oracles/reference-pds
tools/oracle-packages.sh reference-oauth reference-pds spaces
cargo build --release --locked -p solarpds
cargo build --release --locked -p solarpds-server --example oauth-standin
bin="$built/solarpds"
standin="$built/examples/oauth-standin"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

did=did:plc:oauthcheck22222222222222
handle=oauth.test
"$bin" create-account "$work/store.db" "$did" > "$work/account"
key="$(awk '/^signing key/{print $3}' "$work/account")"
kem="$(awk '/^key for spaces/{print $4}' "$work/account")"
cat > "$work/doc.json" <<EOF
{"id":"$did","alsoKnownAs":["at://$handle"],
 "verificationMethod":[{"id":"$did#atproto","type":"Multikey","controller":"$did",
   "publicKeyMultibase":"${key#did:key:}"},
  {"id":"$did#atproto_kem","type":"Multikey","controller":"$did",
   "publicKeyMultibase":"${kem#did:key:}"}],
 "service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer",
   "serviceEndpoint":"https://pds.test"}]}
EOF
"$bin" identity "$work/store.db" "$work/doc.json" > /dev/null
password="$("$bin" password "$work/store.db" "$did" | awk -F': ' '/^account password/{print $2}')"

node "$oracle/oauth-oracle.mjs" "$standin" "$work/store.db" "$did" "$handle" "$password"
(cd tests/oracles/indigo-go && go build -o "$work/oauthcheck" ./oauthcheck)
"$work/oauthcheck" "$standin" "$work/store.db" "$did" "$handle" "$password"
mkdir "$work/reference"
node "$reference/oauth-oracle.mjs" "$standin" "$work/store.db" "$did" "$handle" "$password" "$work/reference"
[ -n "$browser" ] || exit 0

# A certificate for the three names the browser asks for, made now and
# thrown away. The browser is told of this one by its fingerprint.
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
  -days 2 -subj /CN=pds.test \
  -addext 'subjectAltName=DNS:pds.test,DNS:app.example.com,DNS:plc.directory' \
  -keyout "$work/key.pem" -out "$work/cert.pem" 2> /dev/null
node "$oracle/browser-oracle.mjs" "$standin" "$work/store.db" "$did" "$handle" "$password" "$work" "$pictures"
