// A random run of ordinary bad luck with the reference's own client for Node
// against the real server: answers lost, requests lost, a proxy's 502, the
// same request sent twice, the server killed at any moment, clocks that are
// behind, ahead or stepped, two tabs over one session store, commands run
// beside the server. Nobody may be signed out by it.
// With "days" the clock is off by up to three days and not by an hour or so.
// With "thief" someone else has all that was ever sent and answered, and the
// app's signing key, but not the key its proofs are signed with.
//   run.sh luck <first seed> <seeds> [days | thief]
import assert from 'node:assert/strict'
import { spawn, execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import readline from 'node:readline'
import { JoseKey } from '@atproto/jwk-jose'
import { NodeOAuthClient } from '@atproto/oauth-client-node'
import { World } from './world.mjs'
import { App } from './raw.mjs'

const [, , bin, shim, firstSeed, seeds, how] = process.argv
const standinBin = path.join(bin, 'oauth-standin'), cli = path.join(bin, 'solarpds')
const days = how === 'days'
// How many hours before its end a session may be over by such a clock.
const margin = days ? 80 : 3
process.on('unhandledRejection', () => {})
const ORIGIN = 'https://pds.test'
const RealDate = Date
let truth = 0 // how far the true time is past this machine's, in ms
globalThis.Date = class extends RealDate {
  constructor(...a) { if (a.length) super(...a); else super(RealDate.now() + truth) }
  static now() { return RealDate.now() + truth }
}
const MIN = 60e3, HOUR = 60 * MIN, DAY = 24 * HOUR
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const did = 'did:plc:oauthcheck22222222222222', handle = 'oauth.test'
const world = new World()
const standin = await world.listen()
const appKey = await JoseKey.generate(['ES256'], 'k1')
const keyedMeta = {
  client_id: 'https://app.example.com/client.json', client_name: 'app', redirect_uris: ['https://app.example.com/cb'],
  scope: 'atproto repo:app.bsky.feed.post', response_types: ['code'], grant_types: ['authorization_code', 'refresh_token'],
  application_type: 'web', token_endpoint_auth_method: 'private_key_jwt', token_endpoint_auth_signing_alg: 'ES256',
  dpop_bound_access_tokens: true, jwks: { keys: [appKey.publicJwk] },
}
world.json(keyedMeta.client_id, keyedMeta)
const loopRedirect = 'http://127.0.0.1:8080/callback'
const publicMeta = {
  client_id: `http://localhost?${new URLSearchParams({ scope: 'atproto repo:app.bsky.feed.post', redirect_uri: loopRedirect })}`,
  redirect_uris: [loopRedirect], scope: 'atproto repo:app.bsky.feed.post', response_types: ['code'],
  grant_types: ['authorization_code', 'refresh_token'], application_type: 'native', token_endpoint_auth_method: 'none', dpop_bound_access_tokens: true,
}
world.json(`https://plc.directory/${did}`, {
  '@context': ['https://www.w3.org/ns/did/v1'], id: did, alsoKnownAs: [`at://${handle}`], verificationMethod: [],
  service: [{ id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: ORIGIN }],
})
const run = (...args) => execFileSync(cli, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] })

const totals = {}
const count = (what) => (totals[what] = (totals[what] ?? 0) + 1)

async function one(seed) {
  let s = BigInt(seed) * 0x9e3779b97f4a7c15n % (1n << 64n) | 1n
  const roll = (n) => { s ^= (s << 13n) & ((1n << 64n) - 1n); s ^= s >> 7n; s ^= (s << 17n) & ((1n << 64n) - 1n); return Number((s >> 11n) % BigInt(n)) }
  const chance = (p) => roll(1000) < p * 1000
  const work = fs.mkdtempSync(path.join(process.env.WORK ?? os.tmpdir(), 'luck-'))
  let store = path.join(work, 's.db')
  const offsets = path.join(work, 'offsets')
  truth = 0
  let error = 0, mono = 0 // the server's clock is truth + error
  fs.writeFileSync(offsets, Buffer.alloc(16))
  const clocks = () => {
    const b = Buffer.alloc(16)
    b.writeBigInt64LE(BigInt(Math.round((truth + error) * 1e6)), 0)
    b.writeBigInt64LE(BigInt(Math.round(mono * 1e6)), 8)
    const fd = fs.openSync(offsets, 'r+'); fs.writeSync(fd, b, 0, 16, 0); fs.closeSync(fd)
  }
  const pass = (ms) => { truth += ms; mono += ms; clocks() }
  const account = run('create-account', store, did)
  const key = /^signing key\s+(\S+)/m.exec(account)[1]
  fs.writeFileSync(path.join(work, 'doc.json'), JSON.stringify({ id: did, alsoKnownAs: [`at://${handle}`],
    verificationMethod: [{ id: `${did}#atproto`, type: 'Multikey', controller: did, publicKeyMultibase: key.slice('did:key:'.length) }],
    service: [{ id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: ORIGIN }] }))
  run('identity', store, path.join(work, 'doc.json'))
  const password = /^account password for \S+: (.*)$/m.exec(run('password', store, did))[1]
  let child, base
  const errors = fs.openSync(path.join(process.env.WORK, 'stderr'), 'a')
  const up = async () => {
    child = spawn(standinBin, [store, 'pds.test', standin], { stdio: ['ignore', 'pipe', errors], env: { ...process.env, LD_PRELOAD: shim, CLOCK_SHIM: offsets } })
    const line = await new Promise((r, no) => { readline.createInterface({ input: child.stdout }).once('line', r); child.once('exit', () => no(new Error('the server did not start'))) })
    base = `http://${line.split(' ').pop()}`
  }
  const kill = async () => { const gone = new Promise((r) => child.once('exit', r)); child.kill('SIGKILL'); await gone }
  // Two requests may each end in the server's death at the same moment.
  let turning = Promise.resolve()
  const again = () => (turning = turning.then(async () => { await kill(); await up() }))
  await up()
  const done = []
  let unlucky = 0
  const carried = async (input, init) => {
    const request = new Request(input, init)
    const url = new URL(request.url)
    if (url.origin !== ORIGIN) {
      const found = world.at.get(url.href) ?? world.at.get(decodeURIComponent(url.href))
      return found ? new Response(found.body, { status: 200, headers: { 'content-type': found.type } }) : new Response('no', { status: 404 })
    }
    const body = request.method === 'POST' ? await request.text() : undefined
    const taken = { path: url.pathname + url.search, method: request.method, headers: request.headers, body, there: false, at: truth }
    if (!url.pathname.startsWith('/.well-known')) loot.push(taken)
    const send = async () => { const a = await fetch(base + url.pathname + url.search, { method: request.method, headers: request.headers, body }); if (a.status === 200) taken.there = true; return a }
    if (url.pathname.startsWith('/.well-known') || !chance(unlucky)) return send()
    if (how === 'cut' && url.pathname === '/oauth/token' && body.includes('refresh_token')) {
      const a = await send(); const b = new Uint8Array(await a.arrayBuffer())
      done.push(`cut after the head ${url.pathname} ${a.status}: ${b.length} bytes of body, ${[...a.headers].map(([k, v]) => k.length + v.length + 4).reduce((x, y) => x + y, 17)} of head`)
      // A real connection that ends in the middle, so that the failure is the platform's own.
      const net = await import('node:net')
      const s = net.createServer((c) => { c.once('data', () => { c.write(`HTTP/1.1 ${a.status} x\r\ncontent-type: application/json\r\ncontent-length: ${b.length}\r\n\r\n`); c.write(b.subarray(0, 100)); setTimeout(() => c.resetAndDestroy(), 30) }) })
      await new Promise((r) => s.listen(0, '127.0.0.1', r))
      const cut = await fetch(`http://127.0.0.1:${s.address().port}/`); s.close(); return cut
    }
    const what = roll(8)
    const note = (w) => { done.push(`${w} ${url.pathname}`); count(w) }
    switch (what) {
      case 0: note('request lost'); throw new TypeError('fetch failed')
      case 1: case 2: await send(); note('answer lost'); throw new TypeError('fetch failed')
      case 3: await send(); note('502 after'); return new Response('bad gateway', { status: 502, headers: { 'content-type': 'text/html' } })
      case 4: note('sent twice'); await (await send()).arrayBuffer(); return send()
      case 5: { note('killed after'); const a = await send(); await a.arrayBuffer(); await again(); throw new TypeError('fetch failed') }
      case 6: { note('killed during'); const a = send().then((a) => a.arrayBuffer()).catch(() => {}); await sleep(roll(12)); await again(); await a; throw new TypeError('fetch failed') }
      default: { note('killed after, answered'); const a = await send(); const b = await a.arrayBuffer(); await again(); return new Response(b, { status: a.status, headers: a.headers }) }
    }
  }
  const kept = new Map(), states = new Map()
  // The thief has everything that was ever sent, every answer, every code,
  // and the app's signing key; not the key its proofs are signed with.
  const loot = []
  const thief = new App()
  const steal = async () => {
    const all = [...kept.values()].map((v) => v.tokenSet)
    for (const x of all) if (!tokens.some((y) => y.refresh_token === x.refresh_token && y.access_token === x.access_token)) tokens.push(x)
    const token = () => tokens[Math.max(0, tokens.length - 1 - roll(3))]
    const meta = keyed ? keyedMeta : publicMeta
    thief.id = meta.client_id
    const assertion = async () => keyed ? { client_assertion_type: 'urn:ietf:params:oauth:client-assertion-type:jwt-bearer', client_assertion: await appKey.createJwt({ alg: 'ES256', kid: 'k1' }, { iss: thief.id, sub: thief.id, aud: ORIGIN, jti: `${Math.random()}`, iat: Math.floor(Date.now() / 1000), exp: Math.floor(Date.now() / 1000) + 60 }) } : {}
    const what = roll(9)
    let r, may = false
    const names = ['the same request again', 'the same request again', 'a refresh with a key of its own', 'the token with a proof of its own', 'the token with a proof that was seen', 'the code after ten minutes', 'a revocation by another key', 'the refresh token as another app', 'a proof that was seen with the refresh token']
    if (what < 2) {
      const one = loot[Math.max(0, loot.length - 1 - roll(what ? 3 : loot.length))]
      if (!one || one.path.startsWith('/oauth/authorize')) return
      may = !one.there || !one.path.startsWith('/xrpc')
      const a = await fetch(base + one.path, { method: one.method, headers: one.headers, body: one.body })
      if (a.status === 200) one.there = true
      r = { status: a.status, body: await a.json().catch(() => ({})) }
      if (r.body.refresh_token) tokens.push(r.body)
    } else if (what === 2) r = await thief.ask(base, 'POST', '/oauth/token', { fields: { grant_type: 'refresh_token', refresh_token: token().refresh_token, ...(await assertion()) } })
    else if (what === 3) r = await thief.ask(base, 'GET', '/xrpc/com.atproto.server.getSession', { access: token().access_token })
    else if (what === 4) {
      const one = loot.filter((l) => l.headers.get('dpop')).at(-1 - roll(3)); if (!one) return
      const a = await fetch(`${base}/xrpc/com.atproto.server.getSession`, { headers: { authorization: `DPoP ${token().access_token}`, dpop: one.headers.get('dpop') } })
      // A proof for this very method that never got here can be used once.
      may = one.path.endsWith('getSession') && !one.there
      if (a.status === 200) one.there = true
      r = { status: a.status, body: {} }
    } else if (what === 5) {
      if (truth - codeAt < 11 * MIN) return
      r = await thief.ask(base, 'POST', '/oauth/token', { fields: { grant_type: 'authorization_code', code, redirect_uri: meta.redirect_uris[0], code_verifier: 'x'.repeat(43), ...(await assertion()) } })
    } else if (what === 6) { await thief.ask(base, 'POST', '/oauth/revoke', { fields: { token: token().refresh_token } }); r = { status: 0 } }
    else if (what === 7) { const id = thief.id; thief.id = 'http://localhost'; r = await thief.ask(base, 'POST', '/oauth/token', { fields: { grant_type: 'refresh_token', refresh_token: token().refresh_token } }); thief.id = id }
    else {
      const one = loot.filter((l) => l.path === '/oauth/token' && l.there).at(-1 - roll(3)); if (!one) return
      const a = await fetch(`${base}/oauth/token`, { method: 'POST', headers: { dpop: one.headers.get('dpop'), 'content-type': 'application/x-www-form-urlencoded' }, body: new URLSearchParams({ client_id: thief.id, grant_type: 'refresh_token', refresh_token: token().refresh_token, ...(await assertion()) }) })
      r = { status: a.status, body: await a.json().catch(() => ({})) }; may = true
    }
    done.push(`thief: ${names[what]}: ${r.status} ${r.body?.error ?? ''}`)
    count(`thief: ${names[what]}: ${r.status} ${r.body?.error ?? ''}`)
    if (r.status === 200 && !may) return `the thief got in by ${names[what]}`
  }
  const tokens = []
  let code, codeAt
  const map = (m) => ({ get: async (k) => m.get(k), set: async (k, v) => void m.set(k, v), del: async (k) => void m.delete(k) })
  const keyed = seed % 2 === 0
  const deleted = []
  const make = (sessions) => {
    const c = new NodeOAuthClient({ clientMetadata: keyed ? keyedMeta : publicMeta, ...(keyed ? { keyset: [appKey] } : {}), handleResolver: { resolve: async (h) => (h === handle ? did : null) },
      fetch: carried, stateStore: map(states), sessionStore: map(sessions), ...(locks ? { requestLock: lock } : {}) })
    c.addEventListener?.('deleted', (e) => deleted.push(String(e.detail?.cause?.message ?? e.cause)))
    return c
  }
  const locks = chance(0.5)
  const held = new Map()
  const lock = async (name, fn) => { const before = held.get(name) ?? Promise.resolve(); let free; held.set(name, new Promise((r) => (free = r))); await before; try { return await fn() } finally { free() } }
  const tabs = [make(kept), make(kept)]
  const signIn = async () => {
    const url = new URL(await tabs[0].authorize(handle, { scope: keyedMeta.scope }))
    const html = await (await fetch(base + url.pathname + url.search)).text()
    const form = new URLSearchParams()
    for (const [tag] of html.matchAll(/<input\b[^>]*>/g)) {
      const name = /\bname="([^"]*)"/.exec(tag)?.[1]
      if (name) form.set(name, (/\bvalue="([^"]*)"/.exec(tag)?.[1] ?? '').replaceAll('&amp;', '&').replaceAll('&quot;', '"'))
    }
    form.set('handle', handle); form.set('password', password); form.set('action', 'allow')
    const a = await fetch(`${base}/oauth/authorize`, { method: 'POST', redirect: 'manual', headers: { origin: ORIGIN, 'sec-fetch-site': 'same-origin' }, body: form })
    assert.ok(a.headers.get('location'), `${a.status} ${await a.text()}`)
    code = new URL(a.headers.get('location')).searchParams.get('code'); codeAt = truth
    await tabs[0].callback(new URL(a.headers.get('location')).searchParams)
  }
  await signIn()
  const born = truth
  let lastUse = truth
  let copy
  unlucky = [0.05, 0.2, 0.5][roll(3)]
  const life = keyed ? 730 * DAY : 14 * DAY
  const written = []
  const use = async (client, write, quiet) => {
    try {
      const session = await client.restore(did, 'auto')
      const r = write
        ? await session.fetchHandler('/xrpc/com.atproto.repo.createRecord', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ repo: did, collection: 'app.bsky.feed.post', record: { $type: 'app.bsky.feed.post', text: `n${seed}-${done.length}`, createdAt: new Date().toISOString() } }) })
        : await session.fetchHandler('/xrpc/com.atproto.server.getSession')
      const body = await r.json().catch(() => ({}))
      if (r.status === 200) { if (!quiet) lastUse = truth; if (write && !quiet) written.push(body.uri) }
      count(`answer ${r.status} ${body.error ?? ''}`)
      return `${r.status} ${body.error ?? ''}`
    } catch (e) { count(`threw ${e.constructor.name} ${String(e.message).slice(0, 60)}`); return `threw ${e.message}` }
  }
  let bad
  const theirs = new Map()
  let holder, gotAt, outAt
  const over = []
  const second = async () => {
    if (!holder) { if (roll(8)) return; for (const [k, v] of kept) theirs.set(k, structuredClone({ tokenSet: v.tokenSet, authMethod: v.authMethod })) ; for (const [k, v] of kept) theirs.get(k).dpopJwk = v.dpopJwk, theirs.get(k).dpopKey = v.dpopKey; holder = make(theirs); gotAt = truth; done.push('a copy is stolen'); return }
    if (!theirs.has(did)) return
    const luck = unlucky; unlucky = 0
    const r = roll(3) ? await use(holder, roll(2) === 0, true) : await holder.restore(did, true).then(() => '200 forced', (e) => `threw ${e.message}`)
    unlucky = luck
    done.push(`thief ${r}`); count(`thief ${r.slice(0, 40)}`)
    if (outAt !== undefined && r.startsWith('200')) return 'the thief is in after the session was over'
    if (!theirs.has(did) && outAt === undefined) { over.push('noticed'); done.push('the thief was told it is over') }
  }
  for (let i = 0; i < 40 && !bad; i++) {
    if (how === 'thief') for (let j = roll(3); j > 0 && !bad; j--) { const got = await steal(); if (got) bad = `seed ${seed}: ${got}\n  ${done.join('\n  ')}` }
    if (how === 'copy') { const got = await second(); if (got) bad = `seed ${seed}: ${got}\n  ${done.join('\n  ')}` }
    if (bad) break
    switch (roll(12)) {
      case 0: case 1: done.push(`use ${await use(tabs[roll(2)], false)}`); break
      case 2: done.push(`write ${await use(tabs[roll(2)], true)}`); break
      case 3: { const r = await Promise.all([use(tabs[0], false), use(tabs[1], true), use(tabs[roll(2)], false)]); done.push(`at once ${r}`); break }
      case 4: try { await tabs[roll(2)].restore(did, true); done.push('forced') } catch (e) { done.push(`forced threw ${e.message}`) } break
      case 5: { const m = roll(50) * MIN; pass(m); done.push(`${m / MIN} min`); break }
      case 6: { const m = roll(keyed ? 100 : 30) * HOUR; pass(m); done.push(`${m / HOUR} h`); break }
      case 7: await kill(); await up(); done.push('restart'); break
      case 8: { // the power is off for a while, and the clock starts where it stopped
        await kill(); const m = roll(30) * HOUR; truth += m; error -= m; clocks(); await up(); done.push(`off ${m / HOUR} h`)
        for (let j = roll(3); j > 0; j--) done.push(`use ${await use(tabs[roll(2)], roll(2) === 0)}`)
        error = 0; clocks(); done.push('clock right'); break }
      case 9: { const m = days ? (roll(144) - 72) * HOUR : (roll(120) - 40) * MIN; error = m; clocks(); done.push(`clock off by ${m / MIN} min`)
        for (let j = roll(3); j > 0; j--) done.push(`use ${await use(tabs[roll(2)], roll(2) === 0)}`)
        error = 0; clocks(); done.push('clock right'); break }
      case 10: { const r = await Promise.all([use(tabs[0], false), new Promise((r) => { try { run('sessions', store, did, 'list'); run('power', store) } catch (e) { done.push(String(e.stderr ?? e).slice(0, 200)) } r('cli') }), use(tabs[1], true)]); done.push(`beside the command line ${r}`); break }
      default: if (!copy) { await kill(); fs.copyFileSync(store, store + '.copy'); if (fs.existsSync(store + '-wal')) fs.copyFileSync(store + '-wal', store + '.copy-wal'); await up(); copy = truth; done.push('copy') }
        else if (truth - copy < 8 * DAY) { await kill(); for (const x of ['', '-wal', '-shm']) fs.rmSync(store + x, { force: true }); fs.copyFileSync(store + '.copy', store); if (fs.existsSync(store + '.copy-wal')) fs.copyFileSync(store + '.copy-wal', store + '-wal'); await up(); done.push(`put back a copy ${(truth - copy) / HOUR} h old`); written.length = 0; copy = undefined }
    }
    if (!kept.has(did) && holder && outAt === undefined) {
      // Told that it is over. The thief must be out with it, at once, and
      // whoever signs in again must be left in peace.
      outAt = truth; count(`noticed after ${Math.ceil((truth - gotAt) / HOUR / 6) * 6} h`); done.push('the app was signed out')
      const luck = unlucky; unlucky = 0
      for (const t of [...theirs.values()]) {
        const c = make(new Map([[did, t]])); const r = await use(c, false, true); done.push(`thief ${r}`)
        if (r.startsWith('200')) bad = `seed ${seed}: the thief is still in\n  ${done.join('\n  ')}`
      }
      if (truth - born < life - margin * HOUR) await signIn()
      unlucky = luck; copy = undefined; fs.rmSync(store + '.copy', { force: true }); fs.rmSync(store + '.copy-wal', { force: true })
      deleted.length = 0
      if (bad) break
      if (kept.has(did)) continue
    }
    if (!kept.has(did)) {
      const over = truth - born > life - margin * HOUR || (keyed && truth - lastUse > (days ? 80 : 85) * DAY)
      if (over) { count('ended in its time'); break }
      bad = `seed ${seed} keyed ${keyed} locks ${locks}: signed out after ${(truth - born) / HOUR} h: ${deleted}\n  ${done.join('\n  ')}`
    }
  }
  if (!bad && !(holder && outAt === undefined) && kept.has(did) && truth - born < life - margin * HOUR) {
    unlucky = 0
    const r = await use(tabs[0], true)
    if (!r.startsWith('200')) bad = `seed ${seed}: at the end ${r}\n  ${done.join('\n  ')}`
    for (const uri of written) {
      const a = await fetch(`${base}/xrpc/com.atproto.repo.getRecord?repo=${did}&collection=app.bsky.feed.post&rkey=${uri.split('/').pop()}`)
      if (a.status !== 200) bad = `seed ${seed}: ${uri} was answered 200 and is gone\n  ${done.join('\n  ')}`
      count('writes looked for')
    }
  }
  await kill()
  fs.rmSync(work, { recursive: true, force: true })
  return bad
}
let wrong = 0
for (let seed = +firstSeed; seed < +firstSeed + +seeds; seed++) {
  const bad = await one(seed)
  if (bad) { wrong++; if (wrong < 4) console.log(bad) }
}
console.log(totals)
console.log(`${seeds} runs, ${wrong} wrong`)
process.exit(wrong ? 1 : 0)
