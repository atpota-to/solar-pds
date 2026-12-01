// Asks a running Solar PDS for a repo and for record proofs, and has the
// reference TypeScript implementation verify what comes back.
//
//   node server-oracle.mjs <base URL> <did> <did:key of the signing key> [proofs to sample]
//                          [handle] [held]
//
// Test use only. Checks, with the reference's own code:
//   - the CAR from sync.getRepo is a whole, valid, correctly signed repo
//   - for a sample of its records, the CAR from sync.getRecord proves the
//     record, and the record it carries is the one repo.getRecord and
//     repo.listRecords show as JSON
//   - for keys that are not in the repo, the CAR proves their absence
//   - with a handle: repo.describeRepo agrees with the repo and the handle,
//     a handle finds the repo, and /.well-known/atproto-did gives the DID
//   - sync.listBlobs lists exactly the blobs the reference finds in the
//     records; with `held`, sync.getBlob gives bytes that hash to each CID,
//     with the type the record gives, and without it, says each is not found

import { cborToLexRecord, readCar, verifyProofs, verifyRecords, verifyRepoCar } from '@atproto/repo'
import { lexToJson } from '@atproto/lex-json'
import { cidForRawBytes, isBlobRef, isCid } from '@atproto/lex-data'
import { request } from 'node:http'

const [, , base, did, didKey, sampleArg, handle, held] = process.argv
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

// The handle, if one was given to the account.
if (handle) {
  const described = await (await get(`/xrpc/com.atproto.repo.describeRepo?${q({ repo: did })}`)).json()
  const collections = [...new Set(repo.creates.map((c) => c.collection))].sort()
  if (
    described.did !== did ||
    described.handle !== handle ||
    described.handleIsCorrect !== true ||
    described.didDoc?.id !== did ||
    canonical(described.collections) !== canonical(collections)
  ) {
    throw new Error(`describeRepo says ${JSON.stringify(described)}`)
  }
  const byHandle = await (await get(`/xrpc/com.atproto.repo.describeRepo?${q({ repo: handle })}`)).json()
  if (canonical(byHandle) !== canonical(described)) throw new Error('a handle finds another answer')
  // The handle check is asked of the host the handle names, so the Host
  // header carries the handle.
  const url = new URL('/.well-known/atproto-did', base)
  const answer = await new Promise((resolve, reject) => {
    const req = request(url, { headers: { host: handle } }, (res) => {
      let body = ''
      res.on('data', (piece) => (body += piece))
      res.on('end', () => resolve({ status: res.statusCode, body }))
    })
    req.on('error', reject)
    req.end()
  })
  if (answer.status !== 200 || answer.body !== did) {
    throw new Error(`/.well-known/atproto-did said ${answer.status} ${answer.body}`)
  }
  console.log(`describeRepo: ${collections.length} collections, handle ${handle}; the handle check gives the DID`)
}

// Blobs: what the reference finds in the records, against what is listed.
const wanted = new Map()
const findBlobs = (value) => {
  if (isBlobRef(value)) {
    const cid = value.$type === 'blob' ? value.ref.toString() : value.cid
    wanted.set(cid, value.mimeType)
  } else if (Array.isArray(value)) {
    value.forEach(findBlobs)
  } else if (value && typeof value === 'object' && !(value instanceof Uint8Array) && !isCid(value)) {
    Object.values(value).forEach(findBlobs)
  }
}
// The records, read from the export by the reference's own CAR reader and
// decoder.
const { blocks } = await readCar(car)
for (const { cid } of repo.creates) findBlobs(cborToLexRecord(blocks.get(cid)))
const listedBlobs = []
let blobCursor
do {
  const page = await (
    await get(`/xrpc/com.atproto.sync.listBlobs?${q({ did, limit: 7, ...(blobCursor ? { cursor: blobCursor } : {}) })}`)
  ).json()
  listedBlobs.push(...page.cids)
  blobCursor = page.cursor
} while (blobCursor)
if (canonical([...listedBlobs].sort()) !== canonical([...wanted.keys()].sort())) {
  throw new Error(`listBlobs gave ${listedBlobs.length} blobs, the reference finds ${wanted.size}`)
}
for (const [cid, mimeType] of wanted) {
  const response = await fetch(`${base}/xrpc/com.atproto.sync.getBlob?${q({ did, cid })}`)
  if (held === 'held') {
    const body = new Uint8Array(await response.arrayBuffer())
    if (response.status !== 200) throw new Error(`getBlob ${cid}: ${response.status}`)
    if ((await cidForRawBytes(body)).toString() !== cid) throw new Error(`getBlob ${cid}: wrong bytes`)
    if (response.headers.get('content-type') !== mimeType) {
      throw new Error(`getBlob ${cid}: type ${response.headers.get('content-type')}, not ${mimeType}`)
    }
  } else {
    const body = await response.json()
    if (response.status !== 400 || body.error !== 'BlobNotFound') {
      throw new Error(`getBlob ${cid} should not be found: ${response.status}`)
    }
  }
}
console.log(
  `listBlobs: the ${wanted.size} blobs the reference finds; getBlob: ` +
    (held === 'held' ? 'each one hashes to its CID' : 'none held, each said so'),
)
