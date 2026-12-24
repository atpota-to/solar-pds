// Histories at random between two servers: four people, two on each, make
// spaces of every policy, write in them, let each other in and put each other
// out, ask for credentials, read with them, and keep a list of who wrote by
// what they are told. What happens goes by a number alone and never by what a
// server says, so that the same history can be played by any two servers and
// what is said in each can be held against the others.
//
//   node review33_between_random.mjs --a <A> --b <B> --out <folder>
//        [--seeds 1..11] [--steps 60] [--solarpds <program>]
//        [--server <program>] [--clock <library>]
//   node review33_between_random.mjs --hold <folder> --against <folder>
//
// A and B are each `reference` or `solar`. The first form plays them and
// writes down what was said, and the second says where two runs part. What is
// refused is held to its status and its name. With `LOUD=1` it prints each
// step and what the servers ask of each other. A history takes under two
// minutes, most of which is a wait of a minute for what is said again.
//
// This much is known to be otherwise with Solar PDS, all of it on purpose:
//
// - It tells a host once more, a minute later, that answered 403, and one that
//   is away for seven days, where the reference tries for one. So a host may know
//   a writer whom the reference has given up on (histories 4, 7 and 17).
// - It answers 503 to word for a space whose keeper is not active, which the
//   reference takes. A reference that has tried that for a day does not say it
//   again, and a writer in a space without a list is not known until they next
//   write (history 8).
// - Who listens is told of several updates together, two seconds after the first.
//   One that cannot hear by then misses what the reference told at once, and sees
//   from the next update that it did (history 14).
// - It tells a service that its registration has lapsed when the keeper's
//   account is active again as well, and not only at the next write (histories 8
//   and 12).
// - A keeper who takes herself off her own list stays among the writers
//   (history 18), and a space made again has an empty repo of hers and not none
//   (history 15).
// - A personal space that is deleted is `SpaceNotFound` for everybody else
//   (histories 10, 12, 18 and 23).
//
// Histories 5 to 24 of 60 steps and 25 to 35 of 80 part in these ways alone. A
// gap is counted from the first notice that comes, so that one before it which
// did not come is not seen here (history 33).
//
// Test use only.
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { isDeepStrictEqual, parseArgs } from 'node:util'
import { clock, play, sleep, startFront, world } from './scene.mjs'
import { Book } from './book.mjs'
import { NOTE, PERSONAL, ROOM, arrive, authorize, credentialFor, delegation, keyPair, macFor, managed, member, note, read, spaceOf, stray, writers } from './people.mjs'
import { KINDS, elsewhere } from './servers.mjs'
import { LEXICONS } from './lexicons.mjs'
import { plc, startDirectory } from '../reference-pds/pds.mjs'

const { values: given } = parseArgs({
  options: {
    ...Object.fromEntries(['a', 'b', 'solarpds', 'server', 'clock', 'out', 'hold', 'against'].map((name) => [name, { type: 'string' }])),
    seeds: { type: 'string', default: '1..11' },
    steps: { type: 'string', default: '60' },
  },
})

// ── Holding one run against another ──
if (given.hold) {
  let apart = 0
  for (const name of fs.readdirSync(given.against).sort()) {
    const [one, other] = [given.hold, given.against].map((folder) => path.join(folder, name))
    if (!fs.existsSync(one)) continue
    const [mine, theirs] = [one, other].map((file) => Object.fromEntries(Object.entries(JSON.parse(fs.readFileSync(file, 'utf8'))).map(([k, v]) => [k.replace(/^\d+ (?=in the end)/, ''), v])))
    for (const step of new Set([...Object.keys(theirs), ...Object.keys(mine)])) {
      if (isDeepStrictEqual(mine[step], theirs[step])) continue
      apart += 1
      console.log(`${name}: ${step}\n    ${JSON.stringify(mine[step])}\n    where ${JSON.stringify(theirs[step])}`)
    }
  }
  console.log(`${apart} apart`)
  process.exit(apart ? 1 : 0)
}

const S = 'com.atproto.space.'
const M = 'com.atproto.memberspace.'
const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'random-'))
process.on('exit', () => fs.rmSync(folder, { recursive: true, force: true }))
clock.keepIn(`${folder}/clock`)
// How many requests from one server to another are on their way.
let going = 0
let stirred = performance.now()
const { fetch } = world
world.fetch = async (...asked) => {
  going += 1
  try {
    const answer = await fetch(...asked)
    if (process.env.LOUD) {
      const [what, more] = asked
      const url = String(what.url ?? what)
      const said = answer.status >= 300 ? await answer.clone().text() : ''
      if (/xrpc/.test(url)) console.log(`      ${clock.now?.() ?? ''} ${more?.method ?? what.method ?? 'GET'} ${url.slice(0, 160)} ${answer.status} ${said.slice(0, 160)}`)
    }
    return answer
  } finally {
    going -= 1
    stirred = performance.now()
  }
}
globalThis.fetch = world.fetch
const quiet = async (ms = 150) => {
  stirred = performance.now()
  while (going > 0 || performance.now() - stirred < ms) await sleep(20)
}

const directory = await startFront(await startDirectory(), plc.formatDidDoc)
const standin = await world.listen()
await world.publishAll(LEXICONS, 'https://lexicons.test')
const shared = { folder, directory, standin, programs: { solarpds: given.solarpds, server: given.server, clock: given.clock } }
const a = await KINDS[given.a].start('a', shared)
const b = await KINDS[given.b].start('b', shared)
await Promise.all([a.settled, b.settled])
fs.mkdirSync(given.out, { recursive: true })

// Numbers at random, the same each time for the same seed.
const luck = (seed) => () => {
  seed = (seed + 0x6d2b79f5) | 0
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296
}
// A refusal by its status and its name.
const short = (answer) => (answer.status >= 300 ? { status: answer.status, error: answer.json?.error ?? null } : answer.json ?? { status: answer.status })

const history = (seed, steps) => async (page) => {
  const next = luck(seed * 7919)
  const below = (n) => Math.floor(next() * n)
  const any = (list) => list[below(list.length)]
  const often = (n, of) => below(of) < n
  const people = []
  for (const [part, server] of [['ann', a], ['ben', b], ['cat', a], ['dan', b]]) people.push(await arrive(page, server, part))
  const named = (person) => person?.name.replace(/\d+$/, '') ?? 'nobody'

  // The app that says who may do what, and one that keeps lists of who wrote.
  const says = new Map()
  let mood = 'well'
  const club = `club-${seed}.test`
  play(club, ({ query }) => {
    if (mood === 'ill') return [500, { error: 'Internal', message: 'no' }]
    const [mayRead, mayWrite] = says.get(`${query.space} ${query.repo}`) ?? [false, false]
    return [200, { read: mayRead, write: mayWrite }]
  })
  page.know(club, "the app's server")
  const app = await stray(page, 'the app', undefined, { services: { club: `https://${club}` } })
  const ear = `ear-${seed}.test`
  page.know(ear, 'the ear')
  const told = []
  let deaf = false
  play(ear, ({ nsid, json }) => {
    if (nsid === `${S}confirmRegistration`) return [200, { challenge: json.challenge }]
    if (deaf) return [500, { error: 'Internal', message: 'no' }]
    told.push(json)
    return [200]
  })

  const policy = () => {
    const kind = below(8)
    if (kind === 0) return ['personal', PERSONAL]
    if (kind < 3) return ['managed', managed(`${app.did}#club`)]
    return ['member', member({ publicRead: often(1, 3), publicWrite: often(1, 3) })]
  }
  const rooms = [0, 1, 2, 3].map((n) => ({ owner: people[n % people.length], skey: `room-${n}`, uri: spaceOf(people[n % people.length], `room-${n}`) }))
  const make = (room) => room.owner.app.post(`${S}createSpace`, { spaceType: ROOM, skey: room.skey, policy: policy()[1] })
  let n = 0
  const step = async (what, ask, look) => {
    if (process.env.LOUD) console.log(`${n + 1} ${what}`)
    // Those at the end have titles of their own, and not as many everywhere.
    n += 1
    await page.step(what.startsWith('in the end') ? what : `${String(n).padStart(3, '0')} ${what}`, ask, look)
    await quiet()
  }
  const refused = (what, ask, look) => step(what, async () => {
    const answer = await ask()
    return answer.status >= 300 || !look ? { seen: short(answer) } : { seen: await look(answer) }
  }, ({ seen }) => seen)
  for (const room of rooms) await refused(`${named(room.owner)} makes ${room.skey}`, () => make(room))

  const keys = ['one', 'two', 'three', 'four']
  const held = new Map()
  const writes = async () => {
    const [who, room, rkey] = [any(people), any(rooms), any(keys)]
    const mine = { space: room.uri, repo: who.did }
    const text = note(`${n} ${below(1000)}`)
    const kind = below(10)
    const what = `${named(who)} in ${room.skey}`
    if (kind < 5) return refused(`${what} puts ${rkey}`, () => who.app.post(`${S}putRecord`, { ...mine, collection: NOTE, rkey, record: text }))
    if (kind < 7) return refused(`${what} makes ${rkey}`, () => who.app.post(`${S}createRecord`, { ...mine, collection: NOTE, rkey, record: text }))
    if (kind < 8) return refused(`${what} takes out ${rkey}`, () => who.app.post(`${S}deleteRecord`, { ...mine, collection: NOTE, rkey }))
    if (kind < 9 || often(1, 2)) {
      const other = any(keys)
      const batch = [
        { $type: `${S}applyWrites#create`, collection: NOTE, rkey: `b${n}`, value: text },
        { $type: `${S}applyWrites#${any(['update', 'delete'])}`, collection: NOTE, rkey: other, ...{ value: text } },
      ]
      if (batch[1].$type.endsWith('delete')) delete batch[1].value
      return refused(`${what} makes one and ${batch[1].$type.split('#')[1]}s ${other}`, () => who.app.post(`${S}applyWrites`, { ...mine, writes: batch }))
    }
    return refused(`${what} clears all`, () => who.app.post(`${S}clearRecords`, mine))
  }
  const lets = async () => {
    const [who, room] = [any(people), any(rooms)]
    const by = often(9, 10) ? room.owner : any(people)
    const [mayRead, mayWrite] = [often(3, 4), often(3, 4)]
    says.set(`${room.uri} ${who.did}`, [mayRead, mayWrite])
    if (often(1, 3)) return refused(`${named(by)} takes ${named(who)} off ${room.skey}`, () => by.app.post(`${M}removeMembers`, { space: room.uri, dids: [who.did] }))
    return refused(`${named(by)} puts ${named(who)} on ${room.skey}, ${mayRead} ${mayWrite}`, () => by.app.post(`${M}putMembers`, { space: room.uri, members: [{ did: who.did, read: mayRead, write: mayWrite }] }))
  }
  const asks = async () => {
    const [who, room] = [often(1, 5) ? undefined : any(people), any(rooms)]
    const tells = often(1, 2)
    return refused(`${named(who)} asks for a credential for ${room.skey}${tells ? ' and to be told' : ''}`, async () => {
      const more = tells ? { notify: { endpoint: `https://${ear}/xrpc/${S}notifySpaceUpdate`, token: `${named(who)} ${room.skey}` } } : {}
      const credential = await credentialFor(room.owner.server, room.uri, who, more)
      if (credential.answer.status === 200) held.set(`${named(who)} ${room.skey}`, credential)
      return credential.answer
    }, () => 'let in')
  }
  const reads = async () => {
    const has = [...held.keys()].sort()
    if (!has.length) return asks()
    const which = any(has)
    const room = rooms.find(({ skey }) => skey === which.split(' ')[1])
    const [of, rkey] = [any(people), any(keys)]
    const kind = below(5)
    const credential = held.get(which)
    const at = of.server
    const what = `with the credential of ${which}`
    const same = (repo) => (repo === of.did ? 'theirs' : repo)
    if (kind === 0) return refused(`${what}: ${rkey} of ${named(of)}`, () => read(at, credential, of.did, 'getRecord', { repo: of.did, collection: NOTE, rkey }), ({ json }) => ({ cid: json.cid, value: json.value }))
    if (kind === 1) return refused(`${what}: all of ${named(of)}`, () => read(at, credential, of.did, 'listRecords', { repo: of.did }), ({ json }) => json.records.map(({ rkey, cid }) => [rkey, cid]))
    if (kind === 2) return refused(`${what}: what ${named(of)} did`, async () => read(at, credential, of.did, 'listRepoOps', { repo: of.did }, (await macFor(of.did, 'commit')).header), ({ json }) => json.ops?.map(({ rkey, cid, prev }) => [rkey, cid ?? null, prev ?? null]) ?? same(json.repo))
    return refused(`${what}: who wrote`, () => writers(room.owner.server, credential), ({ json }) => page.sorted(json.repos.map(({ $type, repo, data }) => ({ $type, repo, data: data ?? null })), ({ repo }) => repo))
  }
  const strikes = async () => {
    const [who, room] = [any(people), any(rooms)]
    return refused(`${named(room.owner)} takes ${named(who)} out of the writers of ${room.skey}`, () => room.owner.app.post(`${S}removeWriter`, { space: room.uri, repo: who.did }))
  }
  const changes = async () => {
    const room = any(rooms)
    const [kind, to] = policy()
    return refused(`${room.skey} is ${kind} ${JSON.stringify({ ...to, managingApp: undefined })}`, () => room.owner.app.post(`${S}updateSpace`, { space: room.uri, policy: to }))
  }
  const ends = async () => {
    const room = any(rooms)
    if (often(1, 2)) return refused(`${named(room.owner)} deletes ${room.skey}`, () => room.owner.app.post(`${S}deleteSpace`, { space: room.uri }))
    return refused(`${named(room.owner)} makes ${room.skey}`, () => make(room))
  }
  let ill = false
  // An account is turned off, or on again.
  const off = new Set()
  // The session it is done with there may have ended by now.
  const turn = async (who, does) => {
    if (who.whole) who.whole = await who.server.signIn(who, who.password, 'password')
    await who.server[does](who)
  }
  const sleeps = async () => {
    const who = any(people)
    ill = true
    const [word, does] = off.delete(who) ? ['on', 'activate'] : (off.add(who), ['off', 'deactivate'])
    await step(`${named(who)} is ${word}`, () => turn(who, does), () => 'done')
  }
  const waits = async () => {
    const seconds = any([30, 700, 4000, 90_000])
    await step(`${seconds} s go by`, async () => clock.moveOn(seconds), () => 'done')
  }
  // One of the servers is not there while somebody on the other writes.
  const away = async () => {
    ill = true
    const [who, room] = [any(people), any(rooms)]
    const other = who.server === a ? b : a
    await refused(`${named(who)} in ${room.skey} puts five while the other server is away`, () =>
      other.away(() => new Response('', { status: 503 }), async () => {
        const answer = await who.app.post(`${S}putRecord`, { space: room.uri, repo: who.did, collection: NOTE, rkey: 'five', record: note(`${n}`) })
        await quiet(300)
        return answer
      }))
  }
  for (let i = 0; i < steps; i++) {
    const kind = below(100)
    if (kind < 30) await writes()
    else if (kind < 33) await sleeps()
    else if (kind < 35) await waits()
    else if (kind < 37) {
      deaf = !deaf
      ill = true
      await step(deaf ? 'the ear is deaf' : 'the ear hears again', async () => 'done')
    } else if (kind < 38) await away()
    else if (kind < 54) await lets()
    else if (kind < 68) await asks()
    else if (kind < 83) await reads()
    else if (kind < 88) await strikes()
    else if (kind < 92) await changes()
    else if (kind < 97) await ends()
    else {
      mood = mood === 'well' ? 'ill' : 'well'
      ill = true
      await step(`the app is ${mood}`, async () => mood)
    }
  }
  // Everything is well, and whoever has something to say again has said it.
  mood = 'well'
  deaf = false
  for (const who of off) await step(`${named(who)} is on in the end`, () => turn(who, 'activate'), () => 'done')
  if (ill) {
    clock.moveOn(65)
    await sleep(62_000)
    clock.moveOn(65)
    await sleep(11_000)
  }
  await quiet(4000)
  for (const room of rooms) {
    const credential = await credentialFor(room.owner.server, room.uri, room.owner)
    await refused(`in the end: who wrote in ${room.skey}`, () => (credential.answer.status === 200 ? writers(room.owner.server, credential) : credential.answer), ({ json }) => page.sorted(json.repos.map(({ $type, repo, data }) => ({ $type, repo, data: data ?? null })), ({ repo }) => repo))
    for (const who of people) {
      await refused(`in the end: ${named(who)} in ${room.skey}`, () => who.app.get(`${S}getLatestCommit`, { space: room.uri, repo: who.did }), ({ json }) => json.commit.data)
      await refused(`in the end: ${named(who)} asks for ${room.skey}`, async () => authorize(room.owner.server, { space: room.uri, credentialKey: (await keyPair()).did(), delegationToken: await delegation(who, room.uri) }), () => 'let in')
    }
    // What somebody has who goes by what they were told alone.
    const tokens = [...new Set(told.filter(({ space }) => space === room.uri).map(({ token }) => token))].sort()
    for (const token of tokens) {
      await step(`in the end: what ${token} was told`, async () => {
        const list = new Map()
        let [head, gaps, last] = [undefined, 0, undefined]
        for (const { update } of told.filter((one) => one.token === token && one.space === room.uri)) {
          last = update.$type.split('#')[1]
          if (update.spaceRev && head && update.spaceRev <= head) continue
          if (update.repo) list.set(update.repo, update.data ?? null)
          if (update.prevSpaceRev && head && update.prevSpaceRev !== head) gaps += 1
          head = update.spaceRev ?? head
        }
        return { last, gaps, list: page.sorted([...list].map(([repo, data]) => ({ repo, data })), ({ repo }) => repo) }
      })
    }
  }
}

const [from, to] = given.seeds.split('..').map(Number)
const book = new Book()
for (let seed = from; seed < to; seed++) {
  elsewhere()
  const chapter = await book.chapter(`history ${seed}`, {}, history(seed, Number(given.steps)))
  console.log(`history ${seed}: ${Object.keys(chapter.steps).length} steps in ${chapter.took.toFixed(1)} s${chapter.left ? `, left early: ${chapter.left}` : ''}`)
  fs.writeFileSync(path.join(given.out, `${String(seed).padStart(4, '0')}.json`), `${JSON.stringify(chapter.steps, null, 1)}\n`)
}
await Promise.all([a, b].map((server) => server.stop()))
process.exit(0)
