// A probe: how long it is until what somebody writes on one server is on the
// list that a space's host on the other gives out, which is what the site
// looks at every two seconds while its chat is open.
//
//   node review31_notifier_chat.mjs --a <host> --b <guest>
//        [--solarpds <program>] [--server <program>] [--clock <library>]
//
// Each of the two is `reference` or `solar`. It ends with 1 if a line was not
// there by the time the next was written. Test use only.
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { parseArgs } from 'node:util'
import { clock, play, sleep, startFront, world } from './scene.mjs'
import { Book } from './book.mjs'
import { ROOM, arrive, credentialFor, managed, member, note, spaceOf, stray, writers } from './people.mjs'
import { KINDS, elsewhere } from './servers.mjs'
import { LEXICONS } from './lexicons.mjs'
import { plc, startDirectory } from '../reference-pds/pds.mjs'

const { values: given } = parseArgs({
  options: Object.fromEntries(['a', 'b', 'solarpds', 'server', 'clock'].map((name) => [name, { type: 'string' }])),
})
const S = 'com.atproto.space.'
const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'chat-'))
process.on('exit', () => fs.rmSync(folder, { recursive: true, force: true }))
clock.keepIn(`${folder}/clock`)
const directory = await startFront(await startDirectory(), plc.formatDidDoc)
const standin = await world.listen()
await world.publishAll(LEXICONS, 'https://lexicons.test')
const shared = { folder, directory, standin, programs: { solarpds: given.solarpds, server: given.server, clock: given.clock } }
const host = await KINDS[given.a].start('a', shared)
const guest = await KINDS[given.b].start('b', shared)
await Promise.all([host.settled, guest.settled])
elsewhere()

// Writes a line every `every` seconds, `lines` of them, and says of each
// whether it was on the list by the time of the next. `before` is done with
// the number of the line before it is written.
const chat = async (space, reader, sam, { lines, every, before = async (n, write) => write() }) => {
  const late = []
  for (let n = 0; n < lines; n++) {
    const until = performance.now() + every * 1000
    const answer = await before(n, () => sam.app.post(`${S}createRecord`, { space, repo: sam.did, collection: 'test.solar.note', record: note(`line ${n}`) }))
    if (answer.status !== 200) throw new Error(`${answer.status}: ${answer.text}`)
    const { commit } = (await sam.app.get(`${S}getLatestCommit`, { space, repo: sam.did })).json
    let there = false
    while (!there && performance.now() < until) {
      const { json } = await writers(host, reader)
      there = json.repos.some(({ repo, repoRev }) => repo === sam.did && repoRev >= commit.rev)
      if (!there) await sleep(100)
    }
    if (!there) late.push(n)
    await sleep(Math.max(0, until - performance.now()))
  }
  return late
}

const book = new Book()
let wrong = 0
const say = (what, late, lines) => {
  wrong += late.length > 0
  console.log(`${what}: ${lines - late.length} of ${lines} lines were on the list in time${late.length ? `, and not ${late.join(', ')}` : ''}`)
}
const told = await book.chapter('a chat', {}, async (page) => {
  const ann = await arrive(page, host, 'ann')
  const sam = await arrive(page, guest, 'sam')
  play('club.test', () => [200, { read: true, write: true }])
  const app = await stray(page, 'the app', undefined, { services: { club: 'https://club.test' } })
  for (const [kind, policy] of [['members', member({ publicRead: true })], ['managed', managed(`${app.did}#club`)]]) {
    const space = spaceOf(ann, kind)
    const made = await ann.app.post(`${S}createSpace`, { spaceType: ROOM, skey: kind, policy })
    if (made.status !== 200) throw new Error(made.text)
    if (kind === 'members') await ann.app.post('com.atproto.memberspace.putMembers', { space, members: [{ did: sam.did, read: true, write: true }] })
    const reader = await credentialFor(host, space, ann)
    say(`in a space with ${kind === 'members' ? 'a list' : 'an app'}, a line every 2 s`, await chat(space, reader, sam, { lines: 45, every: 2 }), 45)
    if (kind === 'members') {
      // Line 1 meets one bad moment of the host's.
      const before = (n, write) => (n === 1 ? host.away(() => new Response('', { status: 502 }), async () => {
        const answer = await write()
        await sleep(1000)
        return answer
      }) : write())
      const late = await chat(space, reader, sam, { lines: 15, every: 5, before })
      say('one answer lost at line 1, a line every 5 s', late.filter((n) => n > 1), 15)
    }
  }
})
if (told.left) console.log(told.left)
await Promise.all([host, guest].map((server) => server.stop()))
process.exit(wrong || told.left ? 1 : 0)
