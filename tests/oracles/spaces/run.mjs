// Asks two servers everything there is to ask about spaces and holds what
// they say against what is written down. See README.md here, and
// `tools/compare-spaces.sh`, which builds what is needed and starts this.
//
//   node run.mjs --a reference|solar --b reference|solar [--only <words>]
//                [--keep] [--said <folder>] [--words]
//                [--solarpds <program>] [--server <program>] [--clock <library>]
//
// --keep writes down what is said as what is expected, and is only for a run
// with the reference in both places. --said writes all that was said, right
// or wrong, into a folder, and --words lists the refusals that differ only in
// what they say to a person. Test use only.
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { parseArgs } from 'node:util'
import { clock, startFront, world } from './scene.mjs'
import { Book } from './book.mjs'
import { compare, keep } from './compare.mjs'
import { CHAPTERS } from './chapters/index.mjs'
import { KINDS, elsewhere } from './servers.mjs'
import { LEXICONS } from './lexicons.mjs'
import { plc, startDirectory } from '../reference-pds/pds.mjs'

const { values: given } = parseArgs({
  options: {
    a: { type: 'string', default: 'reference' },
    b: { type: 'string', default: 'reference' },
    only: { type: 'string' },
    keep: { type: 'boolean', default: false },
    said: { type: 'string' },
    words: { type: 'boolean', default: false },
    solarpds: { type: 'string' },
    server: { type: 'string' },
    clock: { type: 'string' },
  },
})
const kinds = { a: given.a, b: given.b }
for (const kind of Object.values(kinds)) if (!KINDS[kind]) throw new Error(`no such server: ${kind}`)
if (given.keep && (given.only || kinds.a !== 'reference' || kinds.b !== 'reference')) {
  throw new Error('what is expected is what the reference says in both places, all of it')
}
// A run of no chapters would find nothing wrong, and a run of them all is not
// what whoever left the words out has asked for.
if (given.only !== undefined && !(given.only && CHAPTERS.some(({ title }) => title.includes(given.only)))) {
  console.error(`No chapter has ${JSON.stringify(given.only)} in its title. These are the titles:`)
  for (const { title } of CHAPTERS) console.error(`  ${title}`)
  process.exit(2)
}

const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'spaces-'))
process.on('exit', () => fs.rmSync(folder, { recursive: true, force: true }))
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => process.exit(1))
clock.keepIn(`${folder}/clock`)
const directory = await startFront(await startDirectory(), plc.formatDidDoc)
const standin = await world.listen()
await world.publishAll(LEXICONS, 'https://lexicons.test')
const programs = { solarpds: given.solarpds, server: given.server, clock: given.clock }
const servers = {}
for (const [name, kind] of Object.entries(kinds)) servers[name] = await KINDS[kind].start(name, { folder, directory, standin, programs })
await Promise.all(Object.values(servers).map((server) => server.settled))

if (given.said) fs.mkdirSync(given.said, { recursive: true })
const book = new Book()
for (const { title, roles, tell, not } of CHAPTERS) {
  if (given.only && !title.includes(given.only)) continue
  // One server is asked by itself, two in both ways round.
  const casts = roles.length === 1 ? [['a'], ['b']] : [['a', 'b'], ['b', 'a']]
  for (const cast of casts) {
    const played = Object.fromEntries(roles.map((role, i) => [role, servers[cast[i]]]))
    const why = not?.(played)
    if (why) {
      console.log(`${title}: not told, since ${why}`)
      continue
    }
    elsewhere()
    const chapter = await book.chapter(title, Object.fromEntries(roles.map((role, i) => [role, { name: cast[i], kind: kinds[cast[i]] }])), tell(played))
    const who = roles.map((role, i) => `${roles.length > 1 ? `${role} ` : ''}${cast[i]}, ${kinds[cast[i]]}`).join('; ')
    console.log(`${title} (${who}): ${Object.keys(chapter.steps).length} steps in ${chapter.took.toFixed(1)} s`)
    // Told at once, since the end may be long in coming.
    if (chapter.left) console.log(`  left early: ${chapter.left}`)
    if (given.said) {
      const name = `${title.replaceAll(/[^a-z0-9]+/gi, '-').toLowerCase()}.${cast.join('-')}.json`
      fs.writeFileSync(path.join(given.said, name), `${JSON.stringify(chapter.steps, null, 1)}\n`)
    }
  }
}
const failed = given.keep ? keep(book) : compare(book, { all: !given.only, words: given.words })
await Promise.all(Object.values(servers).map((server) => server.stop()))
process.exit(failed ? 1 : 0)
