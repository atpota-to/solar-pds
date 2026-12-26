// Holds what was said in a run against what is written down in
// `expected/`, and against the list of what is different on purpose,
// `kept.mjs`. Test use only.
import fs from 'node:fs'
import { isDeepStrictEqual } from 'node:util'
import { KEPT, TO_THE_WORD } from './kept.mjs'

const FOLDER = new URL('./expected/', import.meta.url)
const fileOf = (title) => new URL(`${title.replaceAll(/[^a-z0-9]+/gi, '-').toLowerCase()}.json`, FOLDER)

const line = (value, most = 600) => {
  const text = JSON.stringify(value) ?? 'nothing'
  return text.length > most ? `${text.slice(0, most)}… (${text.length} characters)` : text
}

// Where two answers part. `words` is true of a refusal that is the same but
// for what it says to a person.
const partings = (expected, actual, at = '', within) => {
  if (isDeepStrictEqual(expected, actual)) return []
  const both = [expected, actual]
  if (both.every((one) => one && typeof one === 'object') && Array.isArray(expected) === Array.isArray(actual)) {
    const keys = new Set(both.flatMap((one) => Object.keys(one)))
    return [...keys].flatMap((key) => partings(expected[key], actual[key], at ? `${at}.${key}` : key, { key, both }))
  }
  const words =
    within?.key === 'message' &&
    both.every((one) => typeof one === 'string' && one) &&
    typeof within.both[0].error === 'string' &&
    within.both[0].error === within.both[1].error &&
    !TO_THE_WORD.includes(within.both[0].error)
  return [{ at: at || 'the answer', expected, actual, words }]
}
const told = ({ at, expected, actual }) => `${at}: ${line(actual, 300)} where ${line(expected, 300)} is expected`

// Two directions of one chapter with the reference in both places say the
// same, or the normal form lets through something that is not the same twice.
export const keep = (book) => {
  const all = new Map()
  let failed = 0
  for (const { title, steps, left } of book.chapters) {
    if (left) failed += 1
    const before = all.get(title)
    if (!before) {
      all.set(title, steps)
      continue
    }
    for (const parting of partings(before, steps)) {
      failed += 1
      console.log(`${title}: not the same both ways: ${told(parting)}`)
    }
  }
  if (failed) {
    console.log(`nothing is written down: ${failed} things to see to first`)
    return failed
  }
  fs.rmSync(FOLDER, { recursive: true, force: true })
  fs.mkdirSync(FOLDER)
  for (const [title, steps] of all) fs.writeFileSync(fileOf(title), `${JSON.stringify(steps, null, 1)}\n`)
  console.log(`written down: ${[...all.values()].reduce((sum, steps) => sum + Object.keys(steps).length, 0)} answers`)
  return 0
}

// An entry of the list is about this step, in this chapter, with Solar PDS
// where the entry says.
const applies = (entry, chapter, step) => {
  if (entry.chapter && entry.chapter !== chapter.title) return false
  if (!(entry.step instanceof RegExp ? entry.step.test(step) : entry.step === step)) return false
  const solar = Object.entries(chapter.cast).filter(([, { kind }]) => kind === 'solar').map(([role]) => role)
  if (entry.alone && solar.length !== 1) return false
  if (entry.where) return [entry.where].flat().every((role) => solar.includes(role))
  return solar.length > 0
}

// What an entry says of an answer: that it is this one. Words for people are
// held to it only when the entry gives some.
const says = ({ answer }, actual, expected) => {
  const wanted = typeof answer === 'function' ? answer(expected) : answer
  if (!wanted?.error || 'message' in wanted || !actual?.error) return partings(wanted, actual)
  const { message, ...rest } = actual
  return partings(wanted, rest)
}

export const compare = (book, { all, words }) => {
  const used = new Set()
  const worded = []
  let same = 0
  let known = 0
  const wrong = []
  const kinds = new Map()
  for (const chapter of book.chapters) {
    const file = fileOf(chapter.title)
    const expected = fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, 'utf8')) : {}
    const who = Object.entries(chapter.cast).map(([role, { name, kind }]) => `${role} ${name} is ${kind}`).join(', ')
    const fail = (step, partings, actual) => {
      const lines = partings.map((one) => `    ${typeof one === 'string' ? one : told(one)}`)
      wrong.push(`${chapter.title} (${who}): ${step}\n${lines.join('\n')}`)
      const kind = actual?.threw ? `${actual.threw}${actual.error ? ` ${actual.error}` : ''}` : actual?.status ? `${actual.status} ${actual.error ?? ''}`.trim() : 'something else'
      kinds.set(kind, (kinds.get(kind) ?? 0) + 1)
    }
    for (const [step, wanted] of Object.entries(expected)) {
      if (!(step in chapter.steps)) continue
      const actual = chapter.steps[step]
      const entry = KEPT.find((one) => applies(one, chapter, step))
      if (!entry) {
        const apart = partings(wanted, actual)
        if (!apart.length) same += 1
        else if (apart.every((one) => one.words)) worded.push(`${chapter.title} (${who}): ${step}\n${apart.map((one) => `    ${told(one)}`).join('\n')}`)
        else fail(step, apart, actual)
        continue
      }
      used.add(entry)
      const apart = says(entry, actual, wanted)
      if (isDeepStrictEqual(wanted, actual)) fail(step, ['listed as different on purpose, and is not'], actual)
      else if (apart.length) fail(step, ['listed as different on purpose, but not in this way', ...apart], actual)
      else known += 1
    }
    const extra = Object.keys(chapter.steps).filter((step) => !(step in expected))
    for (const step of extra) fail(step, ['nothing is written down for this step'], chapter.steps[step])
    const missed = Object.keys(expected).filter((step) => !(step in chapter.steps))
    if (missed.length) wrong.push(`${chapter.title} (${who}): ${missed.length} steps were not come to, from "${missed[0]}" on${chapter.left ? `\n    ${chapter.left}` : ''}`)
  }
  for (const one of wrong) console.log(`DIFFERENT  ${one}`)
  if (known) {
    console.log('different on purpose:')
    for (const entry of used) console.log(`  ${entry.chapter ?? 'everywhere'}: ${entry.step}: ${entry.why}`)
  }
  if (words) for (const one of worded) console.log(`IN OTHER WORDS  ${one}`)
  // Of a chapter that was left early nobody can tell.
  const whole = book.chapters.filter(({ left }) => !left)
  const unused = all ? KEPT.filter((entry) => !used.has(entry) && whole.some((chapter) => applies({ ...entry, step: /^/ }, chapter, ''))) : []
  for (const entry of unused) wrong.push(entry)
  for (const entry of unused) console.log(`NEVER ASKED  ${entry.chapter ?? 'everywhere'}: ${entry.step}: it is in the list of what is different on purpose, and no step is called so`)
  if (kinds.size) console.log(`what the wrong ones got: ${[...kinds].sort((x, y) => y[1] - x[1]).map(([kind, n]) => `${n} x ${kind}`).join(', ')}`)
  console.log(`${same} the same, ${worded.length} refused the same in other words, ${known} different on purpose, ${wrong.length} wrong`)
  return wrong.length
}
