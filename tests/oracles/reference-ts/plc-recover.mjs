// Has `solarpds plc change`, `recover` and `activate` change DIDs at the reference PLC
// directory, `@did-plc/server`, where somebody else changes them as well, with keys of every
// rank and at different times. Which key can undo what, and for how long, is for the
// reference to say: what the commands do it has to take, and what they say can be done to
// their operation, or cannot, is tried.
//
//   node plc-recover.mjs <the solarpds program> <an empty folder>
//
// What each command said is printed if `SHOW` is set. Test use only.

import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { copyFileSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join } from 'node:path'

const require = createRequire(import.meta.url)
const { cidForCbor } = require('@atproto/common')
const { Secp256k1Keypair } = require('@atproto/crypto')
const { addSignature, tombstoneOp } = require('@did-plc/lib')
const { Database, PlcServer } = require('@did-plc/server')

const [program, folder] = process.argv.slice(2)
const HOUR = 3600 * 1000

// As in plc-replay.mjs: the directory's real database shows its check only the operations
// that stand.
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
const server = PlcServer.create({ db, port: 0 })
// It writes down every request there.
process.stdout.write = () => true
const say = (text) => process.stderr.write(`${text}\n`)
const listening = await server.start()
const plc = `http://127.0.0.1:${listening.address().port}`

/** Runs a command, with this typed where it asks. */
const run = (args, answer = '') =>
  new Promise((done) => {
    const all = args[0] === 'export' || args[1] === 'key' ? args : [...args, '--plc', plc]
    const child = execFile(program, all, { cwd: folder }, (error, out, err) => {
      const said = out + err
      if (process.env.SHOW) say(`$ solarpds ${all.join(' ')}\n${said.split('usage:')[0]}`)
      done({ ok: !error, said })
    })
    // A run that has nothing to ask may be over before this is written. What it said and how it
    // ended is looked at all the same.
    child.stdin.on('error', () => {})
    child.stdin.end(answer)
  })
const done = async (args, answer) => {
  const ran = await run(args, answer)
  assert(ran.ok, `solarpds ${args.join(' ')}: ${ran.said}`)
  return ran.said
}
const stopped = async (args, words, answer) => {
  const ran = await run(args, answer)
  assert(!ran.ok && ran.said.includes(words), `no ${words}: ${ran.said}`)
  return ran.said
}

/** What stands of a DID, with its last operation. */
const standing = (did) => db.contents[did].filter((one) => !one.nullified)
const last = (did) => standing(did).at(-1).operation
/** Lets time go by, for all that was sent so far. */
const later = (did, hours) => {
  for (const one of db.contents[did]) one.createdAt = new Date(one.createdAt - hours * HOUR)
}
/** Sends an operation, and gives what the directory says. */
const send = async (did, op) => {
  const answer = await fetch(`${plc}/${did}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(op),
  })
  return answer.ok ? 'taken' : (await answer.json()).message
}
/** Changes a DID after an operation, with a key. */
const change = async (did, key, wanted, after = last(did)) => {
  const { sig, ...before } = after
  const prev = (await cidForCbor(after)).toString()
  return send(did, await addSignature({ ...before, ...wanted, prev }, key))
}
const taken = async (...given) => assert.equal(await change(...given), 'taken')
/** Why the directory refuses an operation that is put together well: it follows one that does
 *  not stand any more, its key is none that may sign there, or it comes too late. */
const [GONE, KEY, LATE] = ['Operations not correctly ordered', 'Invalid signature on op', '72 hr']
const refused = async (why, ...given) => {
  const said = await change(...given)
  assert(said.includes(why), `not ${why}: ${said}`)
}
const at = (host) => ({
  services: { atproto_pds: { type: 'AtprotoPersonalDataServer', endpoint: `https://${host}` } },
})
const host = (did) => last(did).services?.atproto_pds.endpoint.replace('https://', '')

let made = 0
/** A key of somebody's own, and its file if the program is to read it. */
const key = async () => {
  const pair = await Secp256k1Keypair.create({ exportable: true })
  const file = `${(made += 1)}.key`
  writeFileSync(join(folder, file), `${Buffer.from(await pair.export()).toString('hex')}\n`)
  return Object.assign(pair, { file })
}
/** An account at home.test in a store of its own, with these keys above the store's, and a
 *  file with its repo. */
const account = async (...keys) => {
  const name = `account${(made += 1)}`
  const store = `${name}.db`
  const said = await done([
    'create-account', store, '--handle', `${name}.example.com`, '--hostname', 'home.test',
    ...keys.flatMap((one) => ['--recovery-key', one.did()]),
  ])
  const did = /did:plc:[a-z2-7]{24}/.exec(said)[0]
  await done(['export', store, did, `${name}.car`])
  // Somebody who has a copy of the store signs with its key.
  const theirs = join(folder, `${name}-copied.db`)
  copyFileSync(join(folder, store), theirs)
  return { did, store, repo: `${name}.car`, copied: theirs }
}
/** The key of a store that somebody has a copy of, taken out of it. */
const keyOf = async (store) => {
  const { DatabaseSync } = await import('node:sqlite')
  const open = new DatabaseSync(store, { readOnly: true })
  const row = open.prepare("SELECT value FROM secret WHERE name = 'plc-rotation'").get()
  open.close()
  return Secp256k1Keypair.import(Buffer.from(row.value))
}
const thief = await key()
/** What a thief makes of a DID. */
const stolen = {
  ...at('thief.test'),
  rotationKeys: [thief.did()],
  verificationMethods: { atproto: thief.did() },
}

// ── The machine has died ─────────────────────────────────────────────────

{
  const owner = await key()
  const { did, repo } = await account(owner)
  const recover = [
    'recover', 'new.db', did, '--hostname', 'new.test', '--key', owner.file, '--repo', repo,
  ]
  // The new machine has no store yet: another account makes it.
  await done(['create-account', 'new.db', '--handle', 'n.test', '--hostname', 'new.test'])
  const before = last(did)
  await done(recover)
  assert.equal(host(did), 'new.test')
  assert.equal(last(did).rotationKeys[0], owner.did())
  assert.equal(last(did).rotationKeys.length, 2)
  assert.deepEqual(last(did).alsoKnownAs, before.alsoKnownAs)
  say('a dead machine: the account is at the new one by its owner\'s key')
}

// ── Somebody has a copy of the store ─────────────────────────────────────

{
  const owner = await key()
  const { did, store, copied } = await account(owner)
  const theirs = await keyOf(copied)
  // The owner's own change, long ago, is not to go with what the thief did.
  await done(['plc', 'change', store, did, '--handle', 'renamed.example.com'])
  later(did, 100)
  await taken(did, theirs, stolen)
  later(did, 10)
  await done(['plc', 'look', store, did])
  await stopped(['activate', store, did], 'solarpds recover account')
  const back = ['recover', store, did, '--hostname', 'home.test']
  await stopped(back, 'none of this store')
  const mine = [...back, '--key', owner.file]
  const undone = last(did)
  const said = await done(mine)
  assert.match(said, /SOMEBODY HAS A COPY/)
  assert.equal(host(did), 'home.test')
  assert.deepEqual(last(did).alsoKnownAs, ['at://renamed.example.com'])
  assert(!last(did).rotationKeys.includes(theirs.did()))
  // Neither of the thief's keys can do anything now, from wherever they start.
  const good = standing(did).at(-2).operation
  await refused(KEY, did, theirs, stolen, good)
  await refused(KEY, did, theirs, stolen)
  await refused(GONE, did, thief, stolen, undone)
  await refused(KEY, did, thief, stolen)
  say('a store that somebody has a copy of: undone after ten hours, and nothing of it is left')
}

// ── After 72 hours, and just before ──────────────────────────────────────

for (const [hours, inTime] of [[71, true], [73, false]]) {
  const owner = await key()
  const { did, store, copied } = await account(owner)
  await taken(did, await keyOf(copied), stolen)
  later(did, hours)
  const mine = ['recover', store, did, '--hostname', 'home.test', '--key', owner.file]
  if (inTime) {
    await done(mine)
    assert.equal(host(did), 'home.test')
  } else {
    await stopped(mine, 'longer ago than 72 hours')
    assert.equal(host(did), 'thief.test')
    await refused(LATE, did, owner, at('home.test'), standing(did).at(-2).operation)
  }
  say(`${hours} hours: ${inTime ? 'undone' : 'the command says that it is too late, and so it is'}`)
}

// ── Keys above and below ─────────────────────────────────────────────────

{
  // The thief has the higher of the owner's two keys, and leaves the lower one in.
  const [high, low] = [await key(), await key()]
  const { did, store } = await account(high, low)
  const theirs = [thief.did(), high.did(), low.did()]
  await taken(did, high, { ...at('thief.test'), rotationKeys: theirs })
  const mine = ['recover', store, did, '--hostname', 'home.test', '--key', low.file]
  // It would throw out keys that may be the owner's.
  await stopped(mine, 'nothing was changed', 'no\n')
  const said = await done(mine, 'yes\n')
  assert.match(said, /The key that signs this is not the highest/)
  assert(said.includes(thief.did()) && said.includes(high.did()))
  assert.equal(host(did), 'home.test')
  // Whoever has one of those can undo it, as was said.
  const followed = standing(did).at(-2).operation
  await taken(did, high, { ...at('thief.test'), rotationKeys: [high.did()] }, followed)
  await stopped(mine, 'taken out by a key that ranks above it')
  // The highest gets it back, and the lower ones can do nothing about that.
  const top = ['recover', store, did, '--hostname', 'home.test', '--key', high.file]
  await done(top, 'yes\n')
  assert.equal(host(did), 'home.test')
  await refused(KEY, did, low, at('thief.test'), followed)
  say('a thief with a higher key can undo what a lower one signs, and is said to')
}

{
  // The thief has the same key as the owner. Neither can undo the other, and the last wins.
  const owner = await key()
  const { did, store } = await account(owner)
  await taken(did, owner, stolen)
  const mine = ['recover', store, did, '--hostname', 'home.test', '--key', owner.file]
  await stopped(mine, 'can do nothing for it any more')
  await refused(KEY, did, owner, at('home.test'), standing(did).at(-2).operation)
  say('a thief with the very same key cannot be undone, and the command says so')
}

{
  // A thief may leave the key that the account is signed with, so as not to be seen.
  const owner = await key()
  const { did, store, copied } = await account(owner)
  await taken(did, await keyOf(copied), { rotationKeys: [thief.did()] })
  await stopped(['activate', store, did], 'solarpds recover account')
  const mine = ['recover', store, did, '--hostname', 'home.test', '--key', owner.file]
  await stopped(mine, 'nothing was changed', '')
  const said = await done(mine, 'yes\n')
  assert.match(said, /These came:\n {2}did:key:\S+\nThese went:/)
  assert.equal(last(did).rotationKeys[0], owner.did())
  assert(!last(did).rotationKeys.includes(thief.did()))
  await refused(KEY, did, thief, stolen)
  say('a thief who changed nothing but the rotation keys is found, asked about and shut out')
}

{
  // It is ended by somebody with the store's key.
  const owner = await key()
  const { did, store, copied } = await account(owner)
  const end = await tombstoneOp(await cidForCbor(last(did)), await keyOf(copied))
  assert.equal(await send(did, end), 'taken')
  later(did, 5)
  await done(['recover', store, did, '--hostname', 'home.test', '--key', owner.file])
  assert.equal(host(did), 'home.test')
  say('a DID that somebody has ended is there again')
}

// ── Changes ──────────────────────────────────────────────────────────────

{
  // New keys, once somebody may have a copy and has done nothing yet.
  const { did, store, copied } = await account()
  const theirs = await keyOf(copied)
  const made = await done(['plc', 'key', 'own.key'])
  const own = /did:key:\S+/.exec(made)[0]
  const fresh = ['plc', 'change', store, did, '--new-keys', '--recovery-key', own]
  await stopped(['plc', 'change', store, did, '--new-keys'], 'lost for good')
  await done(fresh)
  assert.equal(standing(did).length, 1)
  const old = last(did)
  await done([...fresh, '--send'])
  assert.equal(last(did).rotationKeys[0], own)
  assert(!last(did).rotationKeys.includes(theirs.did()))
  assert.notEqual(last(did).verificationMethods.atproto, old.verificationMethods.atproto)
  // The one before was signed with the only key that there was, so nobody can go behind it.
  await refused(KEY, did, theirs, stolen)
  await refused(KEY, did, theirs, stolen, old)
  // The owner's own key does what was promised of it, on a machine that knows nothing.
  await done(['export', store, did, 'last.car'])
  await done(['recover', 'new.db', did, '--hostname', 'new.test', '--key', 'own.key',
    '--repo', 'last.car'])
  assert.equal(host(did), 'new.test')
  await stopped(['activate', store, did], 'names https://new.test as its server')
  await stopped(['announce', store, did], 'names https://new.test as its server')
  say('new keys shut out whoever has the old ones, and the owner\'s key brings the account elsewhere')
}

{
  // Keys come, change places and go, and each time the directory agrees who is above whom.
  const [first, second] = [await key(), await key()]
  const { did, store } = await account(first)
  const [, ours] = last(did).rotationKeys
  await done(['plc', 'change', store, did, '--recovery-key', second.did()])
  assert.deepEqual(last(did).rotationKeys, [first.did(), second.did(), ours])
  const signed = last(did)
  await done(['plc', 'change', store, did, '--drop-key', first.did(), '--key', first.file])
  assert.deepEqual(last(did).rotationKeys, [second.did(), ours])
  // What the store's key signed just before could have been undone by the one that went. The
  // change is in its place, and the key gets behind nothing any more.
  await refused(GONE, did, second, at('thief.test'), signed)
  for (const one of standing(did)) await refused(KEY, did, first, stolen, one.operation)
  await done(['spaces', 'on', store, did])
  await done(['plc', 'change', store, did, '--handle', 'other.example.com'])
  await done(['plc', 'change', store, did, '--handle', 'other.example.com'])
  assert.deepEqual(last(did).alsoKnownAs, ['at://other.example.com'])
  const now = last(did)
  assert.match(await done(['announce', store, did]), /its handle, which is other\.example\.com by its DID/)
  assert.deepEqual(last(did), now)
  say('keys come and go, a handle changes, and the directory has it all')
}

say('the reference directory agrees with what `plc change` and `recover` did and said')
process.exit(0)
