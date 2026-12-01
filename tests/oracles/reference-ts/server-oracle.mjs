// Asks a running Solar PDS for a repo and for record proofs, and has the
// reference TypeScript implementation verify what comes back.
//
//   node server-oracle.mjs <base URL> <did> <did:key of the signing key> [proofs to sample]
//
// Test use only. Checks, with the reference's own code:
//   - the CAR from sync.getRepo is a whole, valid, correctly signed repo
//   - for a sample of its records, the CAR from sync.getRecord proves the
//     record, and the record it carries is the one repo.getRecord and
//     repo.listRecords show as JSON
//   - for keys that are not in the repo, the CAR proves their absence

import { verifyProofs, verifyRecords, verifyRepoCar } from '@atproto/repo'
import { lexToJson } from '@atproto/lex-json'

const [, , base, did, didKey, sampleArg] = process.argv
if (!base || !did || !didKey) {
  console.error('usage: node server-oracle.mjs <base URL> <did> <did:key> [proofs to sample]')
  process.exit(2)
}
const sample = Number(sampleArg ?? 200)

const get = async (path) => {
  const response = await fetch(base + path)
  if (response.status !== 200) {
    throw new Error(`${path}: ${response.status} ${await response.text()}`)
  }
  return response
}
const bytes = async (path) => new Uint8Array(await (await get(path)).arrayBuffer())
// Key order is not part of JSON's meaning, so it is taken out before comparing.
const canonical = (value) =>
  JSON.stringify(value, (_, v) =>
    v && typeof v === 'object' && !Array.isArray(v)
      ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))
      : v,
  )
const q = (params) => new URLSearchParams(params).toString()

const car = await bytes(`/xrpc/com.atproto.sync.getRepo?${q({ did })}`)
const repo = await verifyRepoCar(car, did, didKey)
console.log(`getRepo: ${car.length} bytes, ${repo.creates.length} records, verified by the reference`)

const latest = await (await get(`/xrpc/com.atproto.sync.getLatestCommit?${q({ did })}`)).json()
if (latest.cid !== repo.commit.cid.toString() || latest.rev !== repo.commit.rev) {
  throw new Error(`getLatestCommit says ${JSON.stringify(latest)}, the repo says otherwise`)
}

// Every record, through listings, against what the repo holds.
const listed = new Map()
for (const collection of new Set(repo.creates.map((c) => c.collection))) {
  let cursor
  do {
    const page = await (
      await get(
        `/xrpc/com.atproto.repo.listRecords?${q({ repo: did, collection, limit: 100, ...(cursor ? { cursor } : {}) })}`,
      )
    ).json()
    for (const record of page.records) listed.set(record.uri, record)
    cursor = page.cursor
  } while (cursor)
}
if (listed.size !== repo.creates.length) {
  throw new Error(`listRecords gave ${listed.size} records, the repo has ${repo.creates.length}`)
}
for (const { collection, rkey, cid } of repo.creates) {
  const record = listed.get(`at://${did}/${collection}/${rkey}`)
  if (!record || record.cid !== cid.toString()) {
    throw new Error(`listRecords is wrong about ${collection}/${rkey}`)
  }
}
console.log(`listRecords: all ${listed.size} records listed, with the CIDs the repo has`)

// A spread of records: proofs, and the JSON beside the reference's own.
const step = Math.max(1, Math.floor(repo.creates.length / sample))
let proved = 0
for (let i = 0; i < repo.creates.length; i += step) {
  const { collection, rkey, cid } = repo.creates[i]
  const proof = await bytes(`/xrpc/com.atproto.sync.getRecord?${q({ did, collection, rkey })}`)
  const claims = await verifyRecords(proof, did, didKey)
  const claim = claims.find((c) => c.collection === collection && c.rkey === rkey)
  if (!claim || claim.record === null) throw new Error(`no proof of ${collection}/${rkey}`)
  const { verified, unverified } = await verifyProofs(proof, [{ collection, rkey, cid }], did, didKey)
  if (verified.length !== 1 || unverified.length !== 0) {
    throw new Error(`the proof of ${collection}/${rkey} does not verify`)
  }
  const shown = await (
    await get(`/xrpc/com.atproto.repo.getRecord?${q({ repo: did, collection, rkey })}`)
  ).json()
  const expected = canonical(lexToJson(claim.record))
  if (shown.cid !== cid.toString() || canonical(shown.value) !== expected) {
    throw new Error(`getRecord shows ${collection}/${rkey} differently from the reference`)
  }
  if (canonical(listed.get(shown.uri).value) !== expected) {
    throw new Error(`listRecords shows ${collection}/${rkey} differently from the reference`)
  }
  proved += 1
}
console.log(`getRecord: ${proved} proofs verified by the reference, and the JSON matches its own`)

// Keys that are not there: the proof must show their absence.
const absent = [
  ['app.bsky.feed.post', '2222222222222'],
  ['app.bsky.feed.post', 'zzzzzzzzzzzzz'],
  ['a.b.c', 'self'],
  ['zz.zz.zz', 'self'],
  [repo.creates[0].collection, repo.creates[0].rkey + 'x'],
]
for (const [collection, rkey] of absent) {
  const proof = await bytes(`/xrpc/com.atproto.sync.getRecord?${q({ did, collection, rkey })}`)
  const { verified, unverified } = await verifyProofs(
    proof,
    [{ collection, rkey, cid: null }],
    did,
    didKey,
  )
  if (verified.length !== 1 || unverified.length !== 0) {
    throw new Error(`the proof that ${collection}/${rkey} is absent does not verify`)
  }
}
console.log(`getRecord: ${absent.length} proofs of absence verified by the reference`)
