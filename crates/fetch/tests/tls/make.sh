#!/bin/sh
# Makes the authority and the server's certificate described in README.md.
set -eu
cd "$(dirname "$0")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

openssl ecparam -name prime256v1 -genkey -noout -out "$work/authority.key"
openssl req -x509 -new -key "$work/authority.key" -sha256 -days 36500 \
  -subj "/CN=solarpds-fetch tests" \
  -addext "basicConstraints=critical,CA:TRUE" \
  -addext "keyUsage=critical,keyCertSign" \
  -outform DER -out authority.der
openssl x509 -inform DER -in authority.der -out "$work/authority.pem"

openssl ecparam -name prime256v1 -genkey -noout -out "$work/server.key"
openssl req -new -key "$work/server.key" -subj "/CN=*.example.com" \
  -out "$work/server.csr"
printf '%s\n' \
  "basicConstraints=critical,CA:FALSE" \
  "keyUsage=critical,digitalSignature" \
  "extendedKeyUsage=serverAuth" \
  "subjectAltName=DNS:*.example.com" > "$work/server.ext"
openssl x509 -req -in "$work/server.csr" -CA "$work/authority.pem" \
  -CAkey "$work/authority.key" -CAserial "$work/serial" -CAcreateserial \
  -sha256 -days 36500 -extfile "$work/server.ext" -outform DER -out server.der
openssl pkcs8 -topk8 -nocrypt -in "$work/server.key" -outform DER -out server.key.der
