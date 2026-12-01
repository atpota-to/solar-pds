#!/bin/sh
# A chain shaped like Let's Encrypt's: an RSA-4096 root, an RSA-2048
# intermediate, a P-256 leaf for "localhost". Test use only.
set -e
cd "$(dirname "$0")"
mkdir -p certs
cd certs
openssl req -x509 -newkey rsa:4096 -nodes -keyout root.key -out root.pem -days 30 -subj "/CN=Probe Root" \
  -addext "basicConstraints=critical,CA:true" -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -keyout int.key -out int.csr -subj "/CN=Probe Int" 2>/dev/null
printf "basicConstraints=critical,CA:true,pathlen:0\nkeyUsage=critical,keyCertSign,cRLSign\n" > int.ext
openssl x509 -req -in int.csr -CA root.pem -CAkey root.key -CAcreateserial -out int.pem -days 30 -extfile int.ext -sha256 2>/dev/null
openssl ecparam -name prime256v1 -genkey -noout -out leaf.key
openssl req -new -key leaf.key -out leaf.csr -subj "/CN=localhost" 2>/dev/null
printf "basicConstraints=critical,CA:false\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost\n" > leaf.ext
openssl x509 -req -in leaf.csr -CA int.pem -CAkey int.key -CAcreateserial -out leaf.pem -days 30 -extfile leaf.ext -sha256 2>/dev/null
for f in root int leaf; do openssl x509 -in $f.pem -outform der -out $f.der; done
openssl pkcs8 -topk8 -nocrypt -in leaf.key -outform der -out leaf.pk8.der
ls
