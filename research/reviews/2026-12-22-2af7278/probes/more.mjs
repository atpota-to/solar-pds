// As many.mjs, and with refreshes that cross, answers lost several times, a
// store put back from a copy, sessions dated a little more than thirty days
// ahead that come within thirty, a key taken out of its document, and a count
// of how often each app's document is read in a day. A code that is known to
// be left as new (docs/oauth.md) is told from one that is not by its row.
//   run.sh more <first seed> <seeds> [steps]
import { spawn, execFileSync } from 'node:child_process'
import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import readline from 'node:readline'
import { DatabaseSync } from 'node:sqlite'
import { App, ORIGIN, sha } from './raw.mjs'
import { World } from './world.mjs'
const [, , bin, shim, firstSeed, seeds, steps = '120'] = process.argv
const RealDate = Date
let truth = 0
globalThis.Date = class extends RealDate { constructor(...a) { if (a.length) super(...a); else super(RealDate.now() + truth) } static now() { return RealDate.now() + truth } }
const MIN = 60e3, HOUR = 60 * MIN, DAY = 24 * HOUR
const did = 'did:plc:oauthcheck22222222222222', handle = 'oauth.test'
const cli = path.join(bin, 'solarpds')
const world = new World(), standin = await world.listen()
const b64 = (x) => Buffer.from(x).toString('base64url')
const scope = 'atproto repo:app.bsky.feed.post'
class Keyed extends App {
  constructor(n) {
    super(); this.id = `https://app${n}.example.com/client.json`; this.redirect = `https://app${n}.example.com/cb`; this.keyed = true
    this.own = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' }); this.publish(this.own) }
  publish(own) {
    const { crv, kty, x, y } = own.publicKey.export({ format: 'jwk' })
    world.json(this.id, { client_id: this.id, redirect_uris: [this.redirect], scope, response_types: ['code'], grant_types: ['authorization_code', 'refresh_token'], application_type: 'web', token_endpoint_auth_method: 'private_key_jwt', token_endpoint_auth_signing_alg: 'ES256', dpop_bound_access_tokens: true, jwks: { keys: [{ crv, kty, x, y, kid: 'k1', use: 'sig' }] } })
  }
  assertion() {
    const now = Math.floor(Date.now() / 1000)
    const text = `${b64(JSON.stringify({ alg: 'ES256', kid: 'k1' }))}.${b64(JSON.stringify({ iss: this.id, sub: this.id, aud: ORIGIN, jti: crypto.randomUUID(), iat: now, exp: now + 60 }))}`
    return `${text}.${crypto.sign('sha256', Buffer.from(text), { key: this.own.privateKey, dsaEncoding: 'ieee-p1363' }).toString('base64url')}`
  }
  async ask(base, method, p, o = {}) {
    for (let again = false; ; again = true) {
      const fields = o.fields && { ...o.fields, client_assertion_type: 'urn:ietf:params:oauth:client-assertion-type:jwt-bearer', client_assertion: this.assertion() }
      const r = await super.ask(base, method, p, { ...o, ...(fields ? { fields } : {}) })
      if (r.status === 401 && /jti reused/.test(r.body.error_description ?? '') && !again) continue
      return r
    }
  }
}
const totals = {}; const count = (w) => (totals[w] = (totals[w] ?? 0) + 1)
let oldest = 0
const most = {}
async function one(seed) {
  let s = BigInt(seed) * 0x9e3779b97f4a7c15n % (1n << 64n) | 1n
  const roll = (n) => { s ^= (s << 13n) & ((1n << 64n) - 1n); s ^= s >> 7n; s ^= (s << 17n) & ((1n << 64n) - 1n); return Number((s >> 11n) % BigInt(n)) }
  const work = fs.mkdtempSync(path.join(process.env.WORK, 'many-')), store = path.join(work, 's.db'), offsets = path.join(work, 'offsets')
  truth = 0; let error = 0, mono = 0, upSince = 0, run_ = 0
  fs.writeFileSync(offsets, Buffer.alloc(16))
  const clocks = () => { const b = Buffer.alloc(16); b.writeBigInt64LE(BigInt(Math.round((truth + error) * 1e6)), 0); b.writeBigInt64LE(BigInt(Math.round(mono * 1e6)), 8); const fd = fs.openSync(offsets, 'r+'); fs.writeSync(fd, b, 0, 16, 0); fs.closeSync(fd) }
  const pass = (ms) => { truth += ms; mono += ms; clocks() }
  const env = { ...process.env, LD_PRELOAD: shim, CLOCK_SHIM: offsets }
  const run = (...a) => execFileSync(cli, a, { encoding: 'utf8', env, stdio: ['ignore', 'pipe', 'pipe'] })
  const key = /^signing key\s+(\S+)/m.exec(run('create-account', store, did))[1]
  fs.writeFileSync(path.join(work, 'doc.json'), JSON.stringify({ id: did, alsoKnownAs: [`at://${handle}`], verificationMethod: [{ id: `${did}#atproto`, type: 'Multikey', controller: did, publicKeyMultibase: key.slice(8) }], service: [{ id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: ORIGIN }] }))
  run('identity', store, path.join(work, 'doc.json'))
  const password = /^account password for \S+: (.*)$/m.exec(run('password', store, did))[1]
  fs.writeFileSync(path.join(work, 'p.json'), JSON.stringify({ $type: 'app.bsky.feed.post', text: 'x', createdAt: '2026-01-01T00:00:00Z' }))
  let child, base
  const up = async () => {
    child = spawn(path.join(bin, 'oauth-standin'), [store, 'pds.test', standin], { stdio: ['ignore', 'pipe', 'ignore'], env })
    const line = await new Promise((r, no) => { readline.createInterface({ input: child.stdout }).once('line', r); child.once('exit', () => no(new Error('the server did not start'))) })
    base = `http://${line.split(' ').pop()}`; upSince = mono; run_++
  }
  const kill = async () => { const gone = new Promise((r) => child.once('exit', r)); child.kill('SIGKILL'); await gone }
  await up()
  const story = [], bad = [], apps = [], ended = []
  const wrong = (kind, what) => { count(`WRONG ${kind}`); bad.push(`${kind}: ${what} (step ${story.length})`) }
  let n = 0, ahead = 0 // the furthest ahead the clock was when something was written that all go by
  const right = () => Math.abs(error) < 30e3
  const jkt = (a) => { const { crv, kty, x, y } = a.app.key.publicKey.export({ format: 'jwk' }); return sha(JSON.stringify({ crv, kty, x, y })) }
  const rowOf = (a) => { const db = new DatabaseSync(store, { readOnly: true }); try { return db.prepare("SELECT generation g, brought b, created c, refreshed r, key_checked k, expires e FROM oauth_session WHERE dpop_jkt = ?").get(jkt(a)) } finally { db.close() } }
  const newest = () => { const db = new DatabaseSync(store, { readOnly: true }); try { return Math.max(db.prepare("SELECT time t FROM event ORDER BY seq DESC LIMIT 1").get().t, db.prepare("SELECT max(rev) / 1024 r FROM account").get().r) / 1000 } finally { db.close() } }
  const readsOf = (a) => world.asked.filter((x) => x === a.app.id).length
  let copy
  // The most a session's own time can be past the true time.
  const slack = (a) => Math.max(ahead, a.ahead, error, 0) + a.behind + 3 * HOUR
  const give = (a, body) => { a.t = body; a.given = { truth, mono, run: run_ }; a.all.push({ access: body.access_token, truth, mono, run: run_, n: a.all.length }); a.last = truth; if (error > a.ahead) a.ahead = error }
  const call = (a, access) => a.app.ask(base, 'GET', '/xrpc/com.atproto.server.getSession', { access })
  const over = (a, r, where) => {
    if (a.outKey && /no longer in its document/.test(r.body.error_description)) { a.over = true; count(`a key taken out noticed within ${Math.ceil((a.gained + (a.given.run === run_ ? mono - a.given.mono : mono - upSince)) / HOUR)} h`); return }
    const lived = truth - a.born, life = a.app.keyed ? 730 * DAY : 14 * DAY
    a.over = true; a.overAt = error
    if (lived + slack(a) >= life || (a.app.keyed && truth - a.last + slack(a) >= 90 * DAY)) { count('over in its time'); return }
    wrong('out', `${a.name} at ${where} after ${(lived / DAY).toFixed(2)} days: ${r.body.error_description}; ahead ${(ahead / DAY).toFixed(2)} own ${(a.ahead / DAY).toFixed(2)} now ${(error / DAY).toFixed(2)} behind ${(a.behind / DAY).toFixed(2)}`)
  }
  const refresh = async (a, lost) => {
    const before = readsOf(a), cross = !lost && roll(5) === 0
    let r = await a.app.refresh(base, a.t.refresh_token)
    if (cross && r.status === 200) { // another page asked with the same one: at once, or within the minute
      const two = roll(2) ? await Promise.all([a.app.refresh(base, a.t.refresh_token), a.app.refresh(base, a.t.refresh_token)]) : (pass(roll(55) * 1000), [await a.app.refresh(base, a.t.refresh_token)])
      count('crossed'); for (const x of two) { if (x.status === 200) r = x; else if (x.body.error === 'invalid_grant') { over(a, x, 'a crossed refresh'); return x.status } else if (x.status !== 503 || right()) wrong('cross', `${a.name}: ${x.status} ${JSON.stringify(x.body)}`) } }
    if (r.status === 200 && lost && roll(2)) { count('answer lost again and again'); for (let i = 1 + roll(3); i && r.status === 200; i--) { pass([roll(4) * MIN, roll(30) * HOUR][roll(2)] + 1000 * roll(90)); r = await a.app.refresh(base, a.t.refresh_token) } lost = false; if (r.status === 200) { pass(roll(120) * 1000); r = await a.app.refresh(base, a.t.refresh_token) } }
    if (r.status === 200 && lost) { count('answer lost'); pass(roll(3) * MIN + 1000 * roll(90)); if (a.app.keyed && !right()) return; r = await a.app.refresh(base, a.t.refresh_token) }
    count(`refresh ${r.status} ${r.body.error ?? ''}`)
    if (a.app.keyed) { const day = Math.floor(truth / DAY); a.days ??= new Map(); const d = a.days.get(day) ?? [0, 0]; d[0] += readsOf(a) - before; d[1]++; a.days.set(day, d) }
    if (r.status === 200) {
      if (a.outKey) { a.gained += a.given.run === run_ ? mono - a.given.mono : mono - upSince; if (a.gained > 7 * HOUR) { wrong('key', `${a.name}: goes on ${(a.gained / HOUR).toFixed(1)} h after its key was taken out`); a.outKey = false } }
      give(a, r.body)
      const now = await call(a, a.t.access_token)
      if (now.status !== 200) wrong('dead', `${a.name}: a token just given: ${now.status} ${now.body.message}`)
    } else if (r.body.error === 'invalid_grant') over(a, r, 'refresh')
    else if (r.status === 503 && right()) wrong('stopped', `${a.name}: ${r.body.error_description}`)
    else if (r.status !== 503) wrong('odd', `${a.name}: refresh ${r.status} ${JSON.stringify(r.body)}`)
    return r.status
  }
  const listed = () => run('sessions', store, did, 'list').split('\n').filter((l) => l.includes('asked for')).length
  const use = async (a) => {
    if (truth - a.given.truth < 24 * MIN) { const r = await call(a, a.t.access_token); count(`use ${r.status} ${r.body.error ?? ''}`); if (r.status === 200) return '200' }
    return `refreshed ${await refresh(a, roll(5) === 0)}`
  }
  const signIn = async (step) => {
    if (n > 7) return 'enough'
    const keyed = roll(2) === 0 && right()
    const app = keyed ? new Keyed(n) : new App()
    const p = await app.push(base); if (p.status !== 201) return `push ${p.status} ${p.body.error_description}`
    const form = await app.page(base, p.body.request_uri)
    const a = { app, name: `${keyed ? 'keyed' : 'public'} ${n++}`, born: truth, ahead: Math.max(error, 0), behind: Math.max(-error, 0) > 400 * DAY ? truth - posted : Math.max(-error, 0), all: [] }
    const got = await app.allow(base, form, handle, password)
    if (!got.code) return `not allowed ${got.status} ${got.text.slice(0, 100)}`
    const before = error; if (step) { step(); if (keyed && !right()) { error = 0; clocks() } }
    const r = await app.exchange(base, got.code)
    count(`exchange ${step ? 'after a step ' : ''}${r.status} ${r.body.error ?? ''}`)
    if (r.status !== 200) {
      // From a clock that was behind to a later hour the code is old.
      if (error - before > 4 * MIN || (before < 0 && error > before)) { count('a code grown old at a step'); return 'code old' }
      wrong('code', `${a.name}: ${r.status} ${JSON.stringify(r.body)} error ${before / MIN} to ${error / MIN} min`); return 'no' }
    a.code = got.code; a.verifier = app.verifier; give(a, r.body); apps.push(a)
    const now = await call(a, a.t.access_token)
    if (now.status !== 200) wrong('dead', `${a.name}: the first token after a step from ${before / MIN} to ${error / MIN} min: ${now.status} ${now.body.message}`)
    return a.name
  }
  let posted = 0
  const post = () => { run('write', store, did, 'create', 'app.bsky.feed.post', path.join(work, 'p.json')); posted = truth; if (error > ahead) ahead = error }
  await signIn()
  const live = () => apps.filter((a) => !a.over && !a.gone)
  const some = () => { const l = live(); return l.length ? l[roll(l.length)] : undefined }
  const steps_ = [() => 0, () => -5e3, () => -(1 + roll(50)) * MIN, () => (1 + roll(50)) * MIN, () => -roll(72) * HOUR, () => roll(72) * HOUR, () => -(RealDate.now() + truth) + 1000 * roll(9000), () => 0]
  const pick = () => { const e = steps_[roll(steps_.length)](); error = e; clocks(); story.push(`clock ${(e / HOUR).toFixed(2)} h off`) }
  // Some lives have a post dated far ahead at the start.
  const far = roll(3) === 0
  if (far) { error = (20 + roll(300)) * DAY; clocks(); post(); error = 0; clocks(); story.push(`a post ${(ahead / DAY).toFixed(0)} d ahead`); for (const a of apps) a.over = true; await kill(); await up(); await signIn() }
  const hours = 2 + roll(22) // how long the box is up in a day
  const lazy = roll(2) === 0 // whether the clock is mostly right
  for (let i = 0; i < +steps && bad.length < 4; i++) {
    const what = roll(20)
    if (what < 4) { const a = some(); if (a) story.push(`${a.name} ${await use(a)}`) }
    else if (what === 4) { const m = roll(30) * MIN; pass(m); story.push(`${m / MIN} min`) }
    else if (what === 5) { const m = roll(20) * HOUR; pass(m); story.push(`${m / HOUR} h`) }
    else if (what === 6) { await kill(); await up(); story.push('restart') }
    else if (what === 7) { if (lazy && roll(3)) continue; pick() }
    else if (what === 8) { error = 0; clocks(); story.push('clock right') }
    else if (what === 9) { // a day or some, with a night in each
      const m = 1 + roll(4); error = 0; clocks()
      for (let d = 0; d < m && bad.length < 4; d++) { for (let h = 0; h < hours && bad.length < 4; h++) { for (const a of live()) if (roll(3)) await use(a); pass(HOUR) } await kill(); truth += (24 - hours) * HOUR; clocks(); await up() }
      story.push(`${m} days, up ${hours} h each`) }
    else if (what === 10) { if (error > 0 && error > 3 * DAY) continue; post(); story.push('post') }
    else if (what === 11) story.push(`sign in: ${await signIn(roll(2) ? pick : undefined)}`)
    else if (what === 12) { // someone signs in while the clock is months ahead, and nothing is posted
      if (far) continue
      const e = error; error = (31 + roll(400)) * DAY; clocks(); const k = apps.length; const r = await signIn(); error = e; clocks(); story.push(`sign in months ahead: ${r}`); if (apps.length > k) apps.at(-1).ahead = 500 * DAY }
    else if (what === 13) { const a = some(); if (a && roll(3) === 0) { const r = await a.app.revoke(base, roll(2) ? a.t.refresh_token : a.t.access_token); a.gone = r.status === 200; story.push(`${a.name} signs out ${r.status}`); if (a.gone) ended.push(a) } }
    else if (what === 14) { // someone finds a code from more than ten minutes ago, and brings it
      const a = some(); if (a && truth - a.born > 11 * MIN) {
        const x = new App(); x.id = a.app.id; x.redirect = a.app.redirect; x.verifier = 'x'.repeat(43)
        const had = listed(), row = rowOf(a) ?? { c: 0, r: 0 }, written = newest(), wall = Date.now() + error; const r = await x.exchange(base, a.code); count(`an old code ${r.status} ${r.body.error ?? ''}`); story.push(`an old code of ${a.name}`)
        if (listed() < had) { a.over = true; const got = (row.r - row.c) / 6e7, since = (mono - (a.given.run === run_ ? a.given.mono : upSince)) / MIN; if (wall < written && got + since <= 10.1) count('an old code signs out an app whose row is no later than it, the clock behind the newest post'); else if (wall >= written && row.c / 1000 > wall && got > 10.1) count(`an old code signs out an app whose row is later than it, the clock past the newest post and before the sign-in${a.ahead > 0 ? ' (signed in with the clock ahead)' : ''}`); else if (a.ahead > 0) count('an old code signs out an app signed in to under a clock ahead'); else wrong('code replay', `${a.name}: signed out by a code from ${((truth - a.born) / DAY).toFixed(2)} days ago, the clock ${(error / HOUR).toFixed(2)} h off; row made ${((row.c / 1000 - Date.now()) / DAY).toFixed(3)} refreshed ${((row.r / 1000 - Date.now()) / DAY).toFixed(3)} at ${row.g}, newest ${((written - Date.now()) / DAY).toFixed(3)}, wall ${((wall - Date.now()) / DAY).toFixed(3)} d from now, last given ${since.toFixed(1)} min ago, up ${((mono - upSince) / MIN).toFixed(1)} min`) } } }
    else if (what === 16) { // the store is copied, or the copy is put back
      await kill()
      const files = ['', '-wal', '-shm']
      if (!copy || roll(3) === 0) { copy = apps.map((a) => a.over || a.gone ? undefined : a); for (const a of apps) a.lastCopied = a.last; fs.mkdirSync(path.join(work, 'copy'), { recursive: true }); for (const f of files) { fs.rmSync(path.join(work, 'copy', 's.db' + f), { force: true }); if (fs.existsSync(store + f)) fs.copyFileSync(store + f, path.join(work, 'copy', 's.db' + f)) } story.push('a copy is made') }
      else { for (const f of files) { fs.rmSync(store + f, { force: true }); const c = path.join(work, 'copy', 's.db' + f); if (fs.existsSync(c)) fs.copyFileSync(c, store + f) } for (const [i, a] of apps.entries()) if (!copy[i]) { a.over = true; a.gone = false } else if (a.over || a.gone) { a.over = true; a.gone = false } else a.last = a.lastCopied; copy = apps.map((a) => a.over || a.gone ? undefined : a); count('a store put back'); story.push('the copy is put back') }
      await up() }
    else if (what === 17) { // a little more than thirty days ahead, and then it comes within thirty
      const e = error; error = (30 + roll(12)) * DAY + roll(24) * HOUR; const E = error; clocks()
      const k = live().filter((a) => a.app.keyed); let who
      if (k.length && roll(2)) { who = k[roll(k.length)]; await refresh(who, false); who.ahead = Math.max(who.ahead, E) }
      else { const l = apps.length; await signIn(); if (apps.length > l) { who = apps.at(-1); who.ahead = Math.max(who.ahead, E) } }
      error = 0; clocks(); if (e) error = 0; story.push(`${who?.name} dated ${(E / DAY).toFixed(1)} d ahead`); if (who) count('dated a little over thirty days ahead')
      const h = 1 + roll(12); for (let d = 0; d < 13 && who && !who.over && bad.length < 4; d++) { for (let i = 0; i < h && !who.over; i++) { await use(who); pass(HOUR) } if (roll(2)) { await kill(); truth += (24 - h) * HOUR; clocks(); await up() } else pass((24 - h) * HOUR) } }
    else if (what === 18) { const a = some(); if (a?.app.keyed && !a.outKey && roll(3) === 0) { a.app.publish(crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' })); a.outKey = true; a.gained = 0; story.push(`the key of ${a.name} is taken out`) } }
    // Old tokens, and what is over.
    for (const a of apps) {
      if (roll(3)) continue
      for (const x of a.all.slice(-6)) {
        const known = x.run === run_, age = known ? mono - x.mono : mono - upSince
        if (!a.gone && !a.over && age < 26 * MIN) continue
        const r = await call(a, x.access)
        if (r.status !== 200) { count('old token refused'); continue }
        if (a.gone) wrong('back', `${a.name}: a token of a session that is over`)
        else if (age < 26 * MIN) count(known ? 'a session over by a clock that has been put right since' : 'a token of a session over, just after a start')
        else if (x === a.all.at(-2)) { count('the one before the last, past its 25 minutes'); oldest = Math.max(oldest, (truth - x.truth) / MIN) }
        else wrong('old', `${a.name}: token ${x.n} of ${a.all.length - 1} taken ${(age / MIN).toFixed(1)} min after it was given${known ? '' : ' or the start'}`)
      }
      if (a.gone) { const r = await a.app.refresh(base, a.t.refresh_token); if (r.status === 200) wrong('back', `${a.name}: refreshed though it was ended`) }
    }
  }
  for (const a of apps) if (a.days) for (const [, [x, n]] of a.days) { const k = a.ahead > 0 ? 'dated ahead' : far ? 'a post far ahead' : 'plain'; const m = (most[k] ??= { days: 0, reads: 0, most: 0, refreshes: 0 }); m.days++; m.reads += x; m.refreshes += n; if (x > m.most) { m.most = x; m.of = n; m.seed = seed } }
  await kill(); fs.rmSync(work, { recursive: true, force: true }); world.asked.length = 0
  if (bad.length) return `seed ${seed}${far ? ' far' : ''} up ${hours} h a day: ${bad.join('\n   ')}\n   story: ${story.slice(-(+process.env.STORY || 14)).join(', ')}`
}
let wrongs = 0
for (let seed = +firstSeed; seed < +firstSeed + +seeds; seed++) { const bad = await one(seed); if (bad) { wrongs++; if (wrongs < 12) console.log(bad) } }
console.log(totals); console.log('documents read by an app in a day:', most); console.log(`${seeds} lives, ${wrongs} wrong; the oldest token before the last that was taken: ${oldest.toFixed(1)} min`)
process.exit(0)
