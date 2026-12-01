// The reference's did:plc library, `@did-plc/lib`, on the same operations as
// Solar PDS's `plc` module, in both directions.
//
//   node plc-oracle.mjs make <dir>
//     Makes chains of operations with the reference and writes them to
//     <dir>/cases.json, each with what the reference says the chain comes
//     to: the DID document, "tombstone", or "refused". Some chains are
//     tampered with, to be refused.
//
//   node plc-oracle.mjs judge <genesis.json> <secret hex> <handle> <pds>
//     Reads a genesis operation made by ours with that secp256k1 key as its
//     one rotation key and repo key, checks it with the reference, and
//     checks that the reference, given the same key and the same handle and
//     PDS, makes the very same operation and DID.
//
// Test use only.

import fs from 'node:fs'
import assert from 'node:assert/strict'
import * as plc from '@did-plc/lib'
import { P256Keypair, Secp256k1Keypair } from '@atproto/crypto'
import { cidForCbor } from '@atproto/common'

const hex = (n) => n.toString(16).padStart(64, '0')
const k256 = (n) => Secp256k1Keypair.import(hex(n))
const p256 = (n) => P256Keypair.import(hex(n))

const what = async (did, log) => {
  try {
    const data = await plc.validateOperationLog(did, log)
    return data === null ? 'tombstone' : plc.formatDidDoc(data)
  } catch {
    return 'refused'
  }
}

const make = async (dir) => {
  const recovery = await k256(11)
  const server = await k256(12)
  const repo = await k256(13)
  const later = await p256(14)
  const cases = []
  const add = async (name, did, log) => cases.push({ name, did, log, expect: await what(did, log) })

  // A DID made and changed as a PDS and its owner change one.
  const { op: genesis, did } = await plc.createOp({
    signingKey: repo.did(),
    rotationKeys: [recovery.did(), server.did()],
    handle: 'alice.test',
    pds: 'https://pds.test',
    signer: server,
  })
  const handle = await plc.updateHandleOp(genesis, server, 'alice2.test')
  const moved = await plc.updatePdsOp(handle, recovery, 'https://elsewhere.test')
  const rotated = await plc.updateRotationKeysOp(moved, recovery, [later.did(), recovery.did()])
  const rekeyed = await plc.updateAtprotoSigningKeyOp(rotated, later, later.did())
  const log = [genesis, handle, moved, rotated, rekeyed]
  await add('genesis alone', did, [genesis])
  await add('five operations, two curves', did, log)
  await add('tombstoned', did, [...log, await plc.tombstoneOp(await cidForCbor(rekeyed), recovery)])

  // What must be refused.
  const flipped = { ...handle, sig: handle.sig.slice(0, 10) + (handle.sig[10] === 'A' ? 'B' : 'A') + handle.sig.slice(11) }
  await add('a signature changed', did, [genesis, flipped])
  await add('signed by the repo key, not a rotation key', did, [genesis, await plc.updateHandleOp(genesis, repo, 'mallory.test')])
  await add('signed by a key rotated away', did, [...log.slice(0, 4), await plc.updateHandleOp(rotated, server, 'mallory.test')])
  await add('naming the wrong operation as prev', did, [genesis, handle, { ...(await plc.updatePdsOp(genesis, server, 'https://x.test')) }])
  await add('a field added after signing', did, [genesis, { ...handle, alsoKnownAs: ['at://mallory.test'] }])
  await add('the wrong DID', 'did:plc:aaaaaaaaaaaaaaaaaaaaaaaa', [genesis])
  const tomb = await plc.tombstoneOp(await cidForCbor(rekeyed), recovery)
  await add('something after a tombstone', did, [...log, tomb, await plc.updateHandleOp(rekeyed, recovery, 'z.test')])
  await add('a genesis with a prev', did, [{ ...genesis, prev: (await cidForCbor(genesis)).toString() }])

  // The legacy form some early DIDs began with, then a modern operation.
  const legacy = await plc.deprecatedSignCreate(
    {
      type: 'create',
      signingKey: repo.did(),
      recoveryKey: recovery.did(),
      handle: 'old.test',
      service: 'https://old.pds.test',
      prev: null,
    },
    repo,
  )
  const legacyDid = await plc.didForCreateOp(legacy)
  const afterLegacy = await plc.updateHandleOp(legacy, recovery, 'new.test')
  await add('a legacy create, then an update', legacyDid, [legacy, afterLegacy])
  await add('a legacy create after the first', did, [genesis, { ...legacy, prev: (await cidForCbor(genesis)).toString() }])

  fs.writeFileSync(`${dir}/cases.json`, JSON.stringify(cases, null, 1))
  const counts = {}
  for (const c of cases) {
    const kind = typeof c.expect === 'string' ? c.expect : 'document'
    counts[kind] = (counts[kind] ?? 0) + 1
  }
  console.log(`the reference made ${cases.length} cases: ${JSON.stringify(counts)}`)
}

const judge = async (file, secret, handle, pds) => {
  const ours = JSON.parse(fs.readFileSync(file, 'utf8'))
  const key = await Secp256k1Keypair.import(secret)
  const result = await what(ours.did, [ours.operation])
  assert.notEqual(result, 'refused', 'the reference refused our genesis operation')
  assert.equal(result.id, ours.did)
  const theirs = await plc.createOp({
    signingKey: key.did(),
    rotationKeys: [key.did()],
    handle,
    pds,
    signer: key,
  })
  assert.equal(theirs.did, ours.did, 'the same key and the same handle make another DID')
  assert.deepEqual(theirs.op, ours.operation, 'the same key and the same handle make another operation')
  console.log(`the reference took our genesis operation for ${ours.did}, and makes the same one byte for byte`)
}

const [, , mode, ...args] = process.argv
if (mode === 'make' && args.length === 1) {
  await make(args[0])
} else if (mode === 'judge' && args.length === 4) {
  await judge(...args)
} else {
  console.error('usage: node plc-oracle.mjs make <dir> | judge <genesis.json> <secret hex> <handle> <pds>')
  process.exit(2)
}
