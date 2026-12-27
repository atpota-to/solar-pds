// Puts to the reference PLC directory, `@did-plc/server`, what the PLC directory of the
// tests was asked (`tools/testkit/src/plc.rs`), and holds that both say the same: the
// same status, the same kind of answer and the same words.
//
//   node plc-replay.mjs asked.json
//
// `asked.json` is what `tools/testkit/examples/plc-cases.rs` prints. The keys in a DID
// document are left out of it: this directory writes them as was usual before
// `Multikey`, and the other as is usual today. Test use only.

import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { isDeepStrictEqual } from 'node:util'

const require = createRequire(import.meta.url)
const { cidForCbor } = require('@atproto/common')
const { Database, PlcServer } = require('@did-plc/server')

// The clock is moved on as it was for the other one.
let ahead = 0
const Real = Date
globalThis.Date = class extends Real {
  constructor(...given) {
    if (given.length > 0) super(...given)
    else super(Real.now() + ahead)
  }
  static now() {
    return Real.now() + ahead
  }
}

// The database in memory gives undone operations to the check along with the others, and
// the directory's real one does not (`validateAndAddOp` in db/index.ts). So this one is
// shown only those that stand while it judges. It marks the operations themselves, which
// are the same in both lists.
const db = Database.mock()
const add = db.validateAndAddOp.bind(db)
db.validateAndAddOp = async (did, op) => {
  const all = db.contents[did] ?? []
  const standing = all.filter((one) => !one.nullified)
  const before = standing.length
  db.contents[did] = standing
  try {
    await add(did, op)
  } finally {
    db.contents[did] = all.concat(standing.slice(before))
  }
}

// It also gives the log of a DID from the first days in the form of today, which the real
// one does not (`opsForDid`).
db.opsForDid = async (did) => (await db.indexedOpsForDid(did)).map((one) => one.operation)

// It writes down each request on standard output, which is for what is said here.
const server = PlcServer.create({ db, port: 0 })
const listening = await server.start()
const url = `http://127.0.0.1:${listening.address().port}`

// How long it was is a matter of milliseconds, and so is when an operation came.
const LAPSED = /Time lapsed: (\d+)/
const same = (ours, theirs) => {
  if (typeof ours === 'string' && typeof theirs === 'string') {
    const [a, b] = [ours, theirs].map((text) => LAPSED.exec(text)?.[1])
    if (a !== undefined && b !== undefined && Math.abs(a - b) < 60_000) {
      return ours.replace(LAPSED, '') === theirs.replace(LAPSED, '')
    }
    return ours === theirs
  }
  if (Array.isArray(ours) && Array.isArray(theirs)) {
    return ours.length === theirs.length && ours.every((one, n) => same(one, theirs[n]))
  }
  if (ours?.createdAt && theirs?.createdAt) {
    const [a, b] = [ours, theirs].map((one) => new Real(one.createdAt))
    const written = [ours, theirs].every((one) => new Real(one.createdAt).toISOString() === one.createdAt)
    return written && Math.abs(a - b) < 60_000 &&
      isDeepStrictEqual({ ...ours, createdAt: '' }, { ...theirs, createdAt: '' })
  }
  if (typeof ours?.message === 'string' && typeof theirs?.message === 'string') {
    return same(ours.message, theirs.message) &&
      isDeepStrictEqual({ ...ours, message: '' }, { ...theirs, message: '' })
  }
  return isDeepStrictEqual(ours, theirs)
}
const read = (text) => {
  try {
    const { verificationMethod, '@context': context, ...rest } = JSON.parse(text)
    return context ? rest : JSON.parse(text)
  } catch {
    return text
  }
}

const asked = JSON.parse(readFileSync(process.argv[2], 'utf8'))
const statuses = {}
let [differ, requests] = [0, 0]
for (const one of asked) {
  if (one.begins) {
    const [did, operation, cid] = [one.begins, one.op, await cidForCbor(one.op)]
    const createdAt = new Date(Date.now() - 365 * 24 * 60 * 60 * 1000)
    db.contents[did] = [{ did, operation, cid, nullified: false, createdAt }]
    continue
  }
  requests += 1
  ahead = one.aheadMs
  const sent = one.method === 'POST'
  const answer = await fetch(url + one.path, {
    method: one.method,
    ...(sent ? { body: one.body, headers: { 'content-type': 'application/json' } } : {}),
  })
  const [kind, text] = [answer.headers.get('content-type'), await answer.text()]
  if (sent) statuses[answer.status] = (statuses[answer.status] ?? 0) + 1
  const alike = answer.status === one.status && kind === one.kind && same(read(one.answer), read(text))
  if (!alike) {
    differ += 1
    console.error(`${one.method} ${one.path} ${one.body.slice(0, 600)}`)
    console.error(`  the tests' directory: ${one.status} ${one.kind} ${one.answer.slice(0, 600)}`)
    console.error(`  the reference:        ${answer.status} ${kind} ${text.slice(0, 600)}`)
  }
}
const came = Object.entries(statuses).map(([status, n]) => `${n} with ${status}`)
console.error(`the tests' PLC directory said what the reference says ${requests - differ} of ${requests} times; operations were answered ${came.join(', ')}`)
process.exit(differ === 0 ? 0 : 1)
