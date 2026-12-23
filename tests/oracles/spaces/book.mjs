// What is written down of a run: every answer in a normal form, so that one
// run can be held against another. What differs each time, such as DIDs,
// revisions and tokens, has a name in its place; everything else stays,
// record hashes and digests of repos among it. Test use only.
import { readRepoStar, readSpaceMetaStar } from '@atproto/space'
import { lexToJson } from '@atproto/lex-json'
import { PATIENCE, clock, sleep } from './scene.mjs'

// No step takes longer than this. One that waits for another server's word
// waits less itself.
const STEP = 6 * PATIENCE

// Thrown to leave a chapter whose next steps have nothing to stand on.
class Stop extends Error {}

const b64 = (bytes) => Buffer.from(bytes).toString('base64').replace(/=+$/, '')

// The parts of a token that say what it is, with times counted from now.
export const token = (jwt) => {
  const [header, payload] = String(jwt).split('.', 2).map((part) => JSON.parse(Buffer.from(part, 'base64url')))
  const { iat, exp, jti, ...rest } = payload
  return {
    header,
    payload: { ...rest, ...(jti === undefined ? {} : { jti: typeof jti }) },
    begins: Math.abs(iat - clock.seconds()) <= 5 ? 'now' : iat - clock.seconds(),
    lasts: exp - iat,
  }
}

// An archive of a repo, taken apart by the reference's reader, which checks
// its records against its commit.
export const archive = async (bytes) => {
  const { commit, records } = await readRepoStar([bytes])
  const held = []
  for await (const { collection, rkey, cid } of records) held.push(`${collection}/${rkey} ${cid}`)
  return { commit: lexToJson(commit), records: held }
}

// An archive of what a space's host keeps.
export const meta = async (bytes) => {
  const { space, policy, policyState, writers } = await readSpaceMetaStar([bytes])
  return { space, policy, state: policyState, writers: writers.map((one) => lexToJson(one)) }
}

// Headers that say something about spaces or to a browser.
export const headers = (answer, ...names) =>
  Object.fromEntries(names.map((name) => [name, answer.headers[name] ?? null]))

// What is written of an answer when nobody says what to look at.
const plain = (answer) => {
  const { status, json, text, bytes } = answer
  const type = answer.headers['content-type']?.split(';')[0]
  if (status >= 300) {
    return json ? { status, ...json } : { status, type: type ?? null, text }
  }
  if (json) return { status, body: json }
  if (!bytes.length) return { status }
  return { status, type: type ?? null, bytes: bytes.length > 200 ? `${bytes.length} of them` : b64(bytes) }
}
const isAnswer = (value) => value && typeof value === 'object' && 'status' in value && 'headers' in value && 'bytes' in value

const thrown = (error) => {
  const said = { threw: error?.name ?? String(error) }
  for (const name of ['error', 'status', 'message']) if (error?.[name] !== undefined) said[name] = error[name]
  if (error?.cause?.message) said.cause = error.cause.message
  return said
}

class Page {
  constructor(title, book) {
    Object.assign(this, { title, book, steps: {}, names: new Map() })
  }

  // From here on, `value` is written as <label>.
  know(value, label) {
    if (value) this.names.set(String(value), `<${label}>`)
    return value
  }

  // Rows in the order of what is written for `key`, where a server gives them
  // in the order of DIDs, which are others each time.
  sorted(rows, key) {
    const by = (row) => JSON.stringify(this.write(key(row)))
    return rows.toSorted((x, y) => (by(x) < by(y) ? -1 : 1))
  }

  // One step: what `ask` gives, or what `look` takes of it, is written down
  // under `name`. What `ask` gave is given on, or nothing if it threw.
  async step(name, ask, look) {
    if (name in this.steps) throw new Error(`${this.title}: two steps are called "${name}"`)
    let value
    let seen
    const began = performance.now()
    let limit
    try {
      const late = new Promise((_, reject) => {
        limit = setTimeout(() => reject(new Error(`nothing came of it in ${STEP / 1000} seconds`)), STEP)
      })
      value = await Promise.race([ask(), late])
      seen = look && !(isAnswer(value) && value.status >= 300) ? await look(value) : value
    } catch (error) {
      seen = thrown(error)
      value = undefined
    } finally {
      clearTimeout(limit)
    }
    this.steps[name] = this.write(isAnswer(seen) ? plain(seen) : seen)
    this.failed = !!seen?.threw || seen?.status >= 300
    const took = (performance.now() - began) / 1000
    if (process.env.ORACLE_SLOW && took > Number(process.env.ORACLE_SLOW)) console.error(`${took.toFixed(1)} s: ${this.title}: ${name}`)
    return value
  }

  // The same for a step the rest of the chapter stands on: if it is refused
  // or fails, the chapter ends there.
  async must(name, ask, look) {
    const value = await this.step(name, ask, look)
    if (this.failed) throw new Stop()
    return value
  }

  write(value) {
    const seen = new Map()
    const number = (kind, one) => {
      if (!seen.has(kind)) seen.set(kind, new Map())
      const all = seen.get(kind)
      if (!all.has(one)) all.set(one, `<${kind} ${all.size + 1}>`)
      return all.get(one)
    }
    const named = [...this.names].sort(([a], [b]) => b.length - a.length)
    // A TID of these years begins with a 3 and one of these letters, which no
    // word here does.
    const text = (given) => {
      let line = given
      for (const [one, label] of named) {
        line = line.replaceAll(one, label).replaceAll(encodeURIComponent(one), label)
      }
      return line
        .replace(/\beyJ[\w-]+\.[\w-]+\.[\w-]+/g, '<token>')
        .replace(/did:key:z\w+/g, (one) => number('key', one))
        .replace(/did:plc:[a-z2-7]{24}/g, (one) => number('did', one))
        .replace(/http:\/\/127\.0\.0\.1:\d+/g, '<an address>')
        .replace(/(?<![\w-])3[k-z][234567a-z]{11}(?![\w-])/g, (one) => number('tid', one))
    }
    const walk = (one) => {
      if (typeof one === 'string') return text(one)
      if (one === undefined) return null
      if (one instanceof Uint8Array) return { bytes: b64(one) }
      if (Array.isArray(one)) return one.map(walk)
      if (one && typeof one === 'object') {
        return Object.fromEntries(
          Object.keys(one)
            .sort()
            .filter((key) => one[key] !== undefined)
            .map((key) => [text(key), walk(one[key])])
        )
      }
      return one
    }
    return walk(value)
  }
}

export class Book {
  // Each chapter by its title, and who played what in it.
  chapters = []

  async chapter(title, cast, tell) {
    const page = new Page(title, this)
    const chapter = { title, cast, steps: page.steps }
    this.chapters.push(chapter)
    const began = performance.now()
    try {
      await tell(page)
    } catch (error) {
      chapter.left = error instanceof Stop ? 'the step before did not do what the rest stands on' : (error.stack ?? String(error))
    }
    chapter.took = (performance.now() - began) / 1000
    return chapter
  }
}

// Waits until something is so, a quarter of a second at a time, and gives
// back what it was. If it never is, that is an error.
export const until = async (what, look, seconds = 12) => {
  const end = performance.now() + seconds * 1000
  for (;;) {
    const found = await look()
    if (found) return found
    if (performance.now() > end) throw new Error(`waited ${seconds} seconds for ${what}`)
    await sleep(100)
  }
}
