// Makes proofs.json and assertions.json: tokens signed here, each with what
// the reference implementation answers to it. Nothing is written by hand but
// the tokens' contents.
//
//   node make-proofs.mjs <folder with node_modules>
//
// The folder needs @atproto/oauth-provider and jose. The keys are made anew
// at each run, for these files only, so a run gives other bytes and the same
// answers.
import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'

const modules = path.resolve(process.argv[2], 'node_modules')
const load = (file) => import(pathToFileURL(path.join(modules, file)))
const version = (name) =>
  JSON.parse(fs.readFileSync(path.join(modules, name, 'package.json'))).version

// The clock both files are judged at, half a second into a second.
const NOW_MS = 1798000000500
const now = Math.floor(NOW_MS / 1000)
const RealDate = Date
globalThis.Date = class extends RealDate {
  constructor(...a) {
    a.length ? super(...a) : super(NOW_MS)
  }
  static now() {
    return NOW_MS
  }
}

const provider = '@atproto/oauth-provider/dist/'
const { DpopManager } = await load(provider + 'dpop/dpop-manager.js')
const { Client } = await load(provider + 'client/client.js')
const { jwksPubSchema } = await load('@atproto/jwk/dist/jwks.js')
const jose = await load('jose/dist/node/esm/index.js')
const by = `@atproto/oauth-provider ${version('@atproto/oauth-provider')}, jose ${version('jose')}`

const coded = (x) =>
  Buffer.from(typeof x === 'string' || Buffer.isBuffer(x) ? x : JSON.stringify(x)).toString('base64url')
const hash = (x) => crypto.createHash('sha256').update(x).digest('base64url')
const makeKey = (curve = 'P-256') => {
  const pair = crypto.generateKeyPairSync('ec', { namedCurve: curve })
  const jwk = pair.publicKey.export({ format: 'jwk' })
  return { secret: pair.privateKey, jwk, hash: curve === 'P-384' ? 'sha384' : 'sha256' }
}
const sign = (key, text, form = 'ieee-p1363') =>
  crypto.sign(key.hash, Buffer.from(text), { key: key.secret, dsaEncoding: form })
const token = (key, header, claims) => {
  const text = coded(header) + '.' + coded(claims)
  return text + '.' + coded(sign(key, text))
}

// ---- Proofs ----

const secret = hash('a secret for these vectors').slice(0, 43)
const secretHex = Buffer.from(secret, 'base64url').toString('hex')
const manager = new DpopManager({ dpopSecret: secretHex, dpopRotationInterval: 60000 })
const nonceAt = (counter) => {
  const bytes = Buffer.alloc(8)
  bytes.writeBigUInt64BE(BigInt(counter))
  return crypto.createHmac('sha256', Buffer.from(secret, 'base64url')).update(bytes).digest('base64url')
}
const counter = Math.floor(NOW_MS / 60000)
const nonce = nonceAt(counter + 1)
if (nonce !== manager.nextNonce()) throw new Error('the nonce is not worked out as the reference does')

const key = makeKey()
// A key whose x begins with a zero byte, to write with the byte left out.
let short = makeKey()
while (Buffer.from(short.jwk.x, 'base64url')[0] !== 0) short = makeKey()

const PDS = 'https://pds.example'
const RESOURCE = PDS + '/xrpc/com.atproto.server.getSession'
const TOKEN = PDS + '/oauth/token'
const ACCESS = 'an.access.token'

const proofs = []
// `claims` and `header` are laid over those of a good proof; undefined takes
// a member out. `make` builds the token some other way.
async function proof(name, { access = ACCESS, url = access ? RESOURCE : TOKEN, method = 'POST', header = {}, claims = {}, by: signer = key, make } = {}) {
  const h = { typ: 'dpop+jwt', alg: 'ES256', jwk: signer.jwk, ...header }
  const c = { jti: 'one', htm: method, htu: url, iat: now, nonce, ath: access ? hash(access) : undefined, ...claims }
  const text = make ? make(h, c, signer) : token(signer, h, c)
  let answer
  try {
    const { jkt, jti } = await manager.checkProof(method, new URL(url), { dpop: text }, access ?? undefined)
    answer = { jkt, jti }
  } catch (e) {
    answer = { error: e.error, description: e.error_description }
  }
  proofs.push({ name, method, url, access_token: access, proof: text, answer })
}

await proof('good')
await proof('good at the token endpoint', { access: null })

// More than one thing wrong: which is said.
await proof('no nonce, signature of another key', { claims: { nonce: undefined }, header: { jwk: makeKey().jwk } })
await proof('no nonce, wrong typ', { claims: { nonce: undefined }, header: { typ: 'JWT' } })
await proof('no nonce, no iat', { claims: { nonce: undefined, iat: undefined } })
await proof('no nonce, iat an hour old', { claims: { nonce: undefined, iat: now - 3600 } })
await proof('no nonce, no jti', { claims: { nonce: undefined, jti: undefined } })
await proof('no nonce, wrong htm', { claims: { nonce: undefined, htm: 'GET' } })
await proof('no nonce, wrong htu', { claims: { nonce: undefined, htu: TOKEN } })
await proof('no nonce, wrong ath', { claims: { nonce: undefined, ath: hash('other') } })
await proof('stale nonce, no ath', { claims: { nonce: nonceAt(counter - 2), ath: undefined } })
await proof('stale nonce, ath at the token endpoint', { access: null, claims: { nonce: nonceAt(counter - 2), ath: hash(ACCESS) } })
await proof('stale nonce, wrong htu', { claims: { nonce: nonceAt(counter - 2), htu: TOKEN } })
await proof('wrong typ, no iat, wrong htm', { header: { typ: 'JWT' }, claims: { iat: undefined, htm: 'GET' } })
await proof('no jti, wrong htm', { claims: { jti: undefined, htm: 'GET' } })
await proof('wrong htm, wrong htu', { claims: { htm: 'GET', htu: TOKEN } })

// The nonce.
for (const step of [-2, -1, 0, 1, 2]) await proof(`nonce ${step} minutes from now`, { claims: { nonce: nonceAt(counter + step) } })
await proof('nonce empty', { claims: { nonce: '' } })
await proof('nonce null', { claims: { nonce: null } })
await proof('nonce a number', { claims: { nonce: 1 } })
await proof('nonce with padding', { claims: { nonce: nonce + '=' } })

// The form of the claims.
await proof('jti a number', { claims: { jti: 1 } })
await proof('a jti of 256 bytes', { claims: { jti: 'é'.repeat(128) } })
await proof('a jti of 257 bytes', { claims: { jti: 'x'.repeat(257) } })
await proof('htm in lower case', { claims: { htm: 'post' } })
await proof('ath null at the token endpoint', { access: null, claims: { ath: null } })
await proof('ath with padding', { claims: { ath: hash(ACCESS) + '=' } })
await proof('iat text', { claims: { iat: String(now) } })
await proof('iat null', { claims: { iat: null } })
await proof('iat with a fraction', { claims: { iat: now + 0.25 } })
await proof('iat with a fraction of zero', { make: (h, c, k) => { const t = coded(h) + '.' + coded(JSON.stringify(c).replace(`"iat":${now}`, `"iat":${now}.0`)); return t + '.' + coded(sign(k, t)) } })
await proof('exp long past', { claims: { exp: now - 181 } })
await proof('exp a little past', { claims: { exp: now - 179 } })
await proof('nbf far ahead', { claims: { nbf: now + 181 } })
await proof('a claim nobody knows', { claims: { iss: PDS, sub: { a: [1, true, null] } } })
await proof('a claim too big for 64 bits', { claims: { big: 1e30 } })
await proof('jti given twice', { make: (h, c, k) => { const t = coded(h) + '.' + coded(JSON.stringify(c).replace('{', '{"jti":"zero",')); return t + '.' + coded(sign(k, t)) } })
await proof('claims a list', { make: (h, c, k) => token(k, h, [c]) })
await proof('claims not JSON', { make: (h, c, k) => token(k, h, 'claims') })

// The htu.
for (const [name, htu] of Object.entries({
  'in capitals': 'HTTPS://PDS.EXAMPLE/xrpc/com.atproto.server.getSession',
  'with port 443': 'https://pds.example:443/xrpc/com.atproto.server.getSession',
  'with a query': RESOURCE + '?a=/b',
  'with a fragment': RESOURCE + '#a?b',
  'with an at sign in the query': RESOURCE + '?a@b',
  'path in capitals': 'https://pds.example/XRPC/com.atproto.server.getSession',
  'trailing slash': RESOURCE + '/',
  'another host': 'https://pds.example.evil.example/xrpc/com.atproto.server.getSession',
  'a host that ends the same': 'https://evilpds.example/xrpc/com.atproto.server.getSession',
  'another port': 'https://pds.example:8443/xrpc/com.atproto.server.getSession',
  'port 80': 'https://pds.example:80/xrpc/com.atproto.server.getSession',
  'http': 'http://pds.example/xrpc/com.atproto.server.getSession',
  'http on port 443': 'http://pds.example:443/xrpc/com.atproto.server.getSession',
  'another scheme': 'ftp://pds.example/xrpc/com.atproto.server.getSession',
  'our host as a name': 'https://pds.example@evil.example/xrpc/com.atproto.server.getSession',
  'a name before our host': 'https://evil.example@pds.example/xrpc/com.atproto.server.getSession',
  'a name and a password': 'https://a:b@pds.example/xrpc/com.atproto.server.getSession',
  'the host only': 'https://pds.example',
  'the path only': '/xrpc/com.atproto.server.getSession',
  'no scheme': 'pds.example/xrpc/com.atproto.server.getSession',
  'an encoded letter': 'https://pds.example/xrpc/com.atproto.server.%67etSession',
  'an encoded slash': 'https://pds.example/xrpc%2Fcom.atproto.server.getSession',
  'a dot after the host': 'https://pds.example./xrpc/com.atproto.server.getSession',
  'a number': 1,
  'empty': '',
  // What only a browser's way of reading a URL puts right.
  'a port left empty': 'https://pds.example:/xrpc/com.atproto.server.getSession',
  'an empty name': 'https://@pds.example/xrpc/com.atproto.server.getSession',
  'a dot segment': 'https://pds.example/a/../xrpc/com.atproto.server.getSession',
  'backslashes': 'https:\\\\pds.example\\xrpc\\com.atproto.server.getSession',
  'one slash': 'https:/pds.example/xrpc/com.atproto.server.getSession',
  'spaces round it': ' ' + RESOURCE + ' '
})) await proof('htu ' + name, { claims: { htu } })
await proof('htu of the root, no slash', { url: PDS + '/', claims: { htu: PDS } })
await proof('a query in the request', { url: RESOURCE + '?a=b', claims: { htu: RESOURCE } })

// The header.
await proof('typ in capitals', { header: { typ: 'DPoP+JWT' } })
await proof('typ in full', { header: { typ: 'application/DPOP+jwt' } })
await proof('typ missing', { header: { typ: undefined } })
await proof('alg in lower case', { header: { alg: 'es256' } })
await proof('alg missing', { header: { alg: undefined } })
await proof('kid, jku and x5c', { header: { kid: 'k', jku: 'https://evil.example/', x5c: ['MII'] } })
await proof('b64 false', { header: { b64: false } })
await proof('crit empty', { header: { crit: [] } })
await proof('crit null', { header: { crit: null } })
await proof('crit b64', { header: { crit: ['b64'], b64: true } })
await proof('jwk text', { header: { jwk: JSON.stringify(key.jwk) } })
await proof('jwk with alg, use and key_ops of something else', { header: { jwk: { ...key.jwk, alg: 'RS256', use: 'enc', key_ops: ['decrypt'] } } })
await proof('jwk with d null', { header: { jwk: { ...key.jwk, d: null } } })
await proof('jwk with no y', { header: { jwk: { ...key.jwk, y: undefined } } })
await proof('jwk with x padded', { header: { jwk: { ...key.jwk, x: key.jwk.x + '=' } } })
await proof('jwk whose x begins with zero', { by: short })
await proof('jwk whose x has its first zero left out', { by: short, header: { jwk: { ...short.jwk, x: coded(Buffer.from(short.jwk.x, 'base64url').subarray(1)) } } })
await proof('jwk with x and y the other way round', { header: { jwk: { ...key.jwk, x: key.jwk.y, y: key.jwk.x } } })
await proof('header a list', { make: (h, c, k) => token(k, [h], c) })

// The form of the token.
await proof('signature padded', { make: (h, c, k) => token(k, h, c) + '==' })
await proof('signature in DER', { make: (h, c, k) => { const t = coded(h) + '.' + coded(c); return t + '.' + coded(sign(k, t, 'der')) } })
await proof('signature cut short', { make: (h, c, k) => token(k, h, c).slice(0, -2) })
await proof('signature empty', { make: (h, c) => coded(h) + '.' + coded(c) + '.' })
await proof('two parts', { make: (h, c) => coded(h) + '.' + coded(c) })
await proof('four parts', { make: (h, c, k) => token(k, h, c) + '.' })
await proof('two proofs in one header', { make: (h, c, k) => token(k, h, c) + ', ' + token(k, h, c) })
await proof('header padded', { make: (h, c, k) => { let t = coded(h); t += '='.repeat((4 - (t.length % 4)) % 4) + '.' + coded(c); return t + '.' + coded(sign(k, t)) }, header: { kid: 'ab' } })
await proof('a jti of 9,000 characters', { claims: { jti: 'x'.repeat(9000) } })

fs.writeFileSync(
  new URL('proofs.json', import.meta.url),
  JSON.stringify({ judged_by: by, now_ms: NOW_MS, nonce_secret: secret, proofs }, null, 1) + '\n'
)

// ---- Client assertions ----

const CLIENT = 'https://app.example/client-metadata.json'
const TYPE = 'urn:ietf:params:oauth:client-assertion-type:jwt-bearer'
const one = makeKey(), two = makeKey(), k256 = makeKey('secp256k1'), p384 = makeKey('P-384')
const rsa = crypto.generateKeyPairSync('rsa', { modulusLength: 2048 }).publicKey.export({ format: 'jwk' })
const d = one.secret.export({ format: 'jwk' }).d
const sets = {
  plain: { keys: [{ ...one.jwk, kid: 'one', alg: 'ES256', use: 'sig' }, { ...two.jwk, kid: 'two' }] },
  mixed: {
    keys: [
      1, null, {}, 'key',
      { ...one.jwk },
      { ...one.jwk, kid: '' },
      { ...one.jwk, kid: 1 },
      { ...one.jwk, kid: 'private', d },
      { ...one.jwk, kid: 'for encryption', use: 'enc' },
      { ...one.jwk, kid: 'use null', use: null },
      { ...one.jwk, kid: 'another alg', alg: 'ES384' },
      { ...one.jwk, kid: 'ops sign', key_ops: ['sign'] },
      { ...one.jwk, kid: 'ops empty', key_ops: [] },
      { ...one.jwk, kid: 'ops text', key_ops: 'verify' },
      { ...one.jwk, kid: 'no y', y: undefined },
      { ...one.jwk, kid: 'ops verify', key_ops: ['verify'] },
      { ...one.jwk, kid: 'ops encrypt and verify', key_ops: ['encrypt', 'verify'] },
      { ...one.jwk, kid: 'ops sign and verify', key_ops: ['sign', 'verify'] },
      { ...rsa, kid: 'rsa' },
      { ...k256.jwk, kid: 'k256' },
      { ...p384.jwk, kid: 'p384' },
      { ...rsa, kid: 'shared' },
      { ...one.jwk, kid: 'shared', exp: 1 },
      { ...one.jwk, kid: 'twice' },
      { ...two.jwk, kid: 'twice' }
    ]
  },
  empty: { keys: [] }
}
const clients = Object.fromEntries(
  Object.entries(sets).map(([name, set]) => [
    name,
    new Client(CLIENT, { token_endpoint_auth_method: 'private_key_jwt' }, jwksPubSchema.parse(set), {})
  ])
)
const assertions = []
async function assertion(name, { set = 'plain', type = TYPE, by: signer = one, header = {}, claims = {}, make } = {}) {
  const h = { alg: 'ES256', kid: 'one', ...header }
  const c = { iss: CLIENT, sub: CLIENT, aud: PDS, jti: 'one', iat: now, exp: now + 60, ...claims }
  const text = make ? make(h, c, signer) : token(signer, h, c)
  let answer
  try {
    const { kid, jti } = await clients[set].authenticate(
      { client_assertion_type: type, client_assertion: text },
      { authorizationServerIdentifier: PDS }
    )
    // The reference keeps a SHA-512 thumbprint here; this is the usual one.
    answer = { kid, jti, jkt: await jose.calculateJwkThumbprint(signer.jwk, 'sha256') }
  } catch (e) {
    answer = { error: e.error, description: e.error_description }
  }
  assertions.push({ name, set, type, assertion: text, answer })
}

await assertion('good')
await assertion('good, by the second key', { by: two, header: { kid: 'two' } })
await assertion('no exp', { claims: { exp: undefined } })
await assertion('aud a list with the issuer in it', { claims: { aud: ['https://other.example', PDS] } })
await assertion('aud a list of others', { claims: { aud: ['https://other.example', 1] } })
await assertion('aud the token endpoint', { claims: { aud: TOKEN } })
await assertion('aud the issuer with a slash', { claims: { aud: PDS + '/' } })
await assertion('another type', { type: 'urn:ietf:params:oauth:client-assertion-type:saml2-bearer' })
await assertion('no kid', { header: { kid: undefined } })
await assertion('kid empty', { header: { kid: '' } })
await assertion('kid of no key', { header: { kid: 'three' } })
await assertion('kid of the other key', { header: { kid: 'two' } })
await assertion('no keys', { set: 'empty' })
await assertion('alg none', { header: { alg: 'none' }, make: (h, c) => coded(h) + '.' + coded(c) + '.' })
await assertion('alg HS256 with the key as the secret', { header: { alg: 'HS256' }, make: (h, c) => { const t = coded(h) + '.' + coded(c); return t + '.' + crypto.createHmac('sha256', JSON.stringify(one.jwk)).update(t).digest('base64url') } })
await assertion('crit', { header: { crit: ['exp'] } })
await assertion('a typ of any kind', { header: { typ: 'anything' } })
await assertion('two parts', { make: (h, c) => coded(h) + '.' + coded(c) })
for (const claim of ['iss', 'sub', 'aud', 'jti', 'iat']) await assertion(`no ${claim}`, { claims: { [claim]: undefined } })
for (const claim of ['iss', 'sub']) await assertion(`${claim} another client`, { claims: { [claim]: 'https://other.example/client-metadata.json' } })
await assertion('jti a number', { claims: { jti: 1 } })
await assertion('jti empty', { claims: { jti: '' } })
await assertion('iat 60 seconds old', { claims: { iat: now - 60, exp: undefined } })
await assertion('iat 61 seconds old', { claims: { iat: now - 61, exp: undefined } })
await assertion('iat 1 second ahead', { claims: { iat: now + 1 } })
await assertion('iat 30 seconds ahead', { claims: { iat: now + 30 } })
await assertion('iat 31 seconds ahead', { claims: { iat: now + 31 } })
await assertion('iat text', { claims: { iat: String(now) } })
await assertion('exp now', { claims: { exp: now } })
await assertion('exp in a second', { claims: { exp: now + 1 } })
await assertion('exp text', { claims: { exp: 'never' } })
await assertion('exp in three years', { claims: { exp: now + 3 * 365 * 86400 } })
await assertion('nbf now', { claims: { nbf: now } })
await assertion('nbf 30 seconds ahead', { claims: { nbf: now + 30 } })
await assertion('nbf 31 seconds ahead', { claims: { nbf: now + 31 } })
for (const kid of new Set(sets.mixed.keys.map((k) => k?.kid).filter((kid) => kid && kid !== 1))) {
  const signer = { k256, p384 }[kid] ?? one
  await assertion(`mixed set, key "${kid}"`, { set: 'mixed', by: signer, header: { kid, alg: { k256: 'ES256K', p384: 'ES384' }[kid] ?? 'ES256' } })
}

fs.writeFileSync(
  new URL('assertions.json', import.meta.url),
  JSON.stringify({ judged_by: by, now, client_id: CLIENT, issuer: PDS, key_sets: sets, assertions }, null, 1) + '\n'
)
