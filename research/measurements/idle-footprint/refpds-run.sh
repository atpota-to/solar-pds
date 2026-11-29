#!/bin/bash
# Measure the reference TypeScript PDS (@atproto/pds, installed from src/pds/service with its pnpm lockfile)
# with the same harness. usage: refpds-run.sh NAME PORT
# No accounts are created; PDS_CRAWLERS is empty so it makes no outbound requests; the secrets below are
# throwaway values for a local, loopback-only test instance.
cd "$(dirname "$0")"
name=$1; port=$2
data=$PWD/results/$name-data
rm -rf "$data"; mkdir -p "$data/blocks"
export HEALTH_PATH=/xrpc/_health READY_TRIES=2400
exec ./measure.py "$name" "$port" \
  --env NODE_ENV=production \
  --env PDS_PORT=$port \
  --env PDS_HOSTNAME=pds.test.invalid \
  --env PDS_JWT_SECRET=$(python3 -c "import secrets;print(secrets.token_hex(16))") \
  --env PDS_ADMIN_PASSWORD=$(python3 -c "import secrets;print(secrets.token_hex(16))") \
  --env PDS_PLC_ROTATION_KEY_K256_PRIVATE_KEY_HEX=$(python3 -c "import secrets;print(secrets.token_hex(32))") \
  --env PDS_DATA_DIRECTORY=$data \
  --env PDS_BLOBSTORE_DISK_LOCATION=$data/blocks \
  --env PDS_BLOB_UPLOAD_LIMIT=5242880 \
  --env PDS_DID_PLC_URL=https://plc.directory \
  --env PDS_BSKY_APP_VIEW_URL=https://api.bsky.app \
  --env PDS_BSKY_APP_VIEW_DID=did:web:api.bsky.app \
  --env PDS_REPORT_SERVICE_URL=https://mod.bsky.app \
  --env PDS_REPORT_SERVICE_DID=did:plc:ar7c4by46qjdydhdevvrndac \
  --env PDS_CRAWLERS= \
  --env LOG_ENABLED=false \
  --env PDS_INVITE_REQUIRED=true \
  --env UV_USE_IO_URING=0 \
  -- node --enable-source-maps refpds/index.ts
