#!/bin/sh
# Has npm fetch the packages of the oracles named, folders of tests/oracles,
# unless what is there is what their lock files say. The scripts beside this
# that need such packages run it first.
#
#   tools/oracle-packages.sh <oracle>...
#
# That a folder is there says nothing of what is in it: a checkout that was
# there before a pin was moved would go on comparing with the old version
# and say nothing of it. So each package in the lock file is looked up.
# One that is only for another system may be missing.
#
# npm is told to ask for no audit: that would send the registry the list of
# what is here, and look the folder's own name up there.
#
# Needs Node.
set -eu
cd "$(dirname "$0")/../tests/oracles"
for oracle in "$@"; do
  node - "$oracle" <<'JS' || (cd "$oracle" && npm ci --no-audit --no-fund)
const fs = require('node:fs')
const folder = process.argv[2]
const { packages } = JSON.parse(fs.readFileSync(`${folder}/package-lock.json`, 'utf8'))
if (!fs.existsSync(`${folder}/node_modules`)) process.exit(1)
for (const [place, { version, optional }] of Object.entries(packages)) {
  if (!place) continue
  const said = `${folder}/${place}/package.json`
  const there = fs.existsSync(said) ? JSON.parse(fs.readFileSync(said, 'utf8')).version : undefined
  if (there === version || (optional && !there)) continue
  console.error(`${folder}: ${place} is ${there ?? 'not there'} and should be ${version}: fetching what the lock file says`)
  process.exit(1)
}
JS
done
