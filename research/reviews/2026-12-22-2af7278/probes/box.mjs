// A box: the real server over a store of its own, with clocks that can be set
// through the shim, one account, and the reference's client for Node.
import { spawn, execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import readline from 'node:readline'
import { JoseKey } from '@atproto/jwk-jose'
import { NodeOAuthClient } from '@atproto/oauth-client-node'
import { World } from './world.mjs'
export const did = 'did:plc:oauthcheck22222222222222', handle = 'oauth.test', ORIGIN = 'https://pds.test'
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const warn = console.warn; console.warn = (m, ...a) => { if (!String(m).startsWith('No lock')) warn(m, ...a) }
const RealDate = Date
export const clock = { truth: 0, error: 0, mono: 0 }
globalThis.Date = class extends RealDate {
  constructor(...a) { if (a.length) super(...a); else super(RealDate.now() + clock.truth) }
  static now() { return RealDate.now() + clock.truth }
}
export async function box(bin, shim) {
  const cli = path.join(bin, 'solarpds')
  const work = fs.mkdtempSync(path.join(process.env.WORK, 'box-'))
  const store = path.join(work, 's.db'), offsets = path.join(work, 'offsets')
  fs.writeFileSync(offsets, Buffer.alloc(16))
  const clocks = () => { const b = Buffer.alloc(16); b.writeBigInt64LE(BigInt(Math.round((clock.truth + clock.error) * 1e6)), 0); b.writeBigInt64LE(BigInt(Math.round(clock.mono * 1e6)), 8); const fd = fs.openSync(offsets, 'r+'); fs.writeSync(fd, b, 0, 16, 0); fs.closeSync(fd) }
  const env = { ...process.env, LD_PRELOAD: shim, CLOCK_SHIM: offsets }
  const run = (...a) => execFileSync(cli, a, { encoding: 'utf8', env, stdio: ['ignore', 'pipe', 'pipe'] })
  const world = new World(); const standin = await world.listen()
  const appKey = await JoseKey.generate(['ES256'], 'k1')
  const scope = 'atproto repo:app.bsky.feed.post'
  const redirect = 'http://127.0.0.1:8080/callback'
  const publicMeta = { client_id: `http://localhost?${new URLSearchParams({ scope, redirect_uri: redirect })}`, redirect_uris: [redirect], scope, response_types: ['code'], grant_types: ['authorization_code', 'refresh_token'], application_type: 'native', token_endpoint_auth_method: 'none', dpop_bound_access_tokens: true }
  const keyedMeta = { client_id: 'https://app.example.com/client.json', redirect_uris: ['https://app.example.com/cb'], scope, response_types: ['code'], grant_types: ['authorization_code', 'refresh_token'], application_type: 'web', token_endpoint_auth_method: 'private_key_jwt', token_endpoint_auth_signing_alg: 'ES256', dpop_bound_access_tokens: true, jwks: { keys: [appKey.publicJwk] } }
  world.json(keyedMeta.client_id, keyedMeta)
  world.json(`https://plc.directory/${did}`, { '@context': ['https://www.w3.org/ns/did/v1'], id: did, alsoKnownAs: [`at://${handle}`], verificationMethod: [], service: [{ id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: ORIGIN }] })
  const key = /^signing key\s+(\S+)/m.exec(run('create-account', store, did))[1]
  fs.writeFileSync(path.join(work, 'doc.json'), JSON.stringify({ id: did, alsoKnownAs: [`at://${handle}`], verificationMethod: [{ id: `${did}#atproto`, type: 'Multikey', controller: did, publicKeyMultibase: key.slice(8) }], service: [{ id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: ORIGIN }] }))
  run('identity', store, path.join(work, 'doc.json'))
  const password = /^account password for \S+: (.*)$/m.exec(run('password', store, did))[1]
  const b = { work, store, run, world, password, publicMeta, keyedMeta, appKey, clocks, pass(ms) { clock.truth += ms; clock.mono += ms; clocks() } }
  b.up = async () => {
    b.child = spawn(path.join(bin, 'oauth-standin'), [store, 'pds.test', standin], { stdio: ['ignore', 'pipe', 'inherit'], env })
    const line = await new Promise((r, no) => { readline.createInterface({ input: b.child.stdout }).once('line', r); b.child.once('exit', () => no(new Error('the server did not start'))) })
    b.base = `http://${line.split(' ').pop()}`
  }
  b.kill = async () => { const gone = new Promise((r) => b.child.once('exit', r)); b.child.kill('SIGKILL'); await gone }
  b.end = async () => { await b.kill(); world.server.close(); fs.rmSync(work, { recursive: true, force: true }) }
  // Carries a request to where it belongs. `each` may do as it likes with it.
  b.fetch = (each = (send) => send()) => async (input, init) => {
    const request = new Request(input, init); const url = new URL(request.url)
    if (url.origin !== ORIGIN) { const f = world.at.get(url.href) ?? world.at.get(decodeURIComponent(url.href)); return f ? new Response(f.body, { status: 200, headers: { 'content-type': f.type } }) : new Response('no', { status: 404 }) }
    const body = request.method === 'POST' ? await request.text() : undefined
    return each(() => fetch(b.base + url.pathname + url.search, { method: request.method, headers: request.headers, body }), url, body)
  }
  b.client = (kept, { keyed = false, each, more } = {}) => {
    const map = (m) => (m.get.constructor.name === 'AsyncFunction' ? m : { get: async (k) => m.get(k), set: async (k, v) => void m.set(k, v), del: async (k) => void m.delete(k) })
    return new NodeOAuthClient({ clientMetadata: keyed ? keyedMeta : publicMeta, ...(keyed ? { keyset: [appKey] } : {}), handleResolver: { resolve: async (h) => (h === handle ? did : null) }, fetch: b.fetch(each), stateStore: map(new Map()), sessionStore: map(kept), ...more })
  }
  b.signIn = async (client) => {
    const url = new URL(await client.authorize(handle, { scope }))
    const html = await (await fetch(b.base + url.pathname + url.search)).text()
    const form = new URLSearchParams()
    for (const [tag] of html.matchAll(/<input\b[^>]*>/g)) { const name = /\bname="([^"]*)"/.exec(tag)?.[1]; if (name) form.set(name, (/\bvalue="([^"]*)"/.exec(tag)?.[1] ?? '').replaceAll('&amp;', '&').replaceAll('&quot;', '"')) }
    form.set('handle', handle); form.set('password', password); form.set('action', 'allow')
    const a = await fetch(`${b.base}/oauth/authorize`, { method: 'POST', redirect: 'manual', headers: { origin: ORIGIN, 'sec-fetch-site': 'same-origin' }, body: form })
    if (!a.headers.get('location')) throw new Error(`${a.status} ${await a.text()}`)
    return client.callback(new URL(a.headers.get('location')).searchParams)
  }
  // Uses an app as it uses itself, and says how that went.
  b.use = async (client, refresh = 'auto') => {
    try { const s = await client.restore(did, refresh); const r = await s.fetchHandler('/xrpc/com.atproto.server.getSession'); return `${r.status} ${(await r.json().catch(() => ({}))).error ?? ''}`.trim() } catch (e) { return `${e.constructor.name}: ${e.message}` }
  }
  return b
}
