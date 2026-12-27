import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { parseSpaceToken, verifySpaceToken, createDelegationToken, createSpaceCredential, createClientAttestation, spaceHostAud } from '@atproto/space'
import { AUTHORITY, NOW, SPACE, USER, b64, b64u, hex, keys, save, utf8, verdict } from './lib.mjs'

const AUD = spaceHostAud(AUTHORITY), CLIENT = 'https://app.example.com/client-metadata.json'
const JTI = '000102030405060708090a0b0c0d0e0f', holder = keys.holderP256.did()
const TYPES = {
  delegation: { typ: 'atproto-space-delegation+jwt', key: keys.userK256, header: { kid: '#atproto' }, claims: { iss: USER, sub: SPACE, aud: AUD, iat: NOW, exp: NOW + 60, jti: JTI } },
  credential: { typ: 'atproto-space-credential+jwt', key: keys.authorityK256, header: { kid: '#atproto' }, claims: { iss: AUTHORITY, sub: SPACE, cnf: { kid: holder }, iat: NOW, exp: NOW + 600, jti: JTI } },
  clientAttestation: { typ: 'atproto-client-attestation+jwt', key: keys.otherP256, header: { kid: 'key-1' }, claims: { iss: CLIENT, sub: CLIENT, aud: AUD, iat: NOW, exp: NOW + 60, jti: JTI } },
}
const N = { ES256: 0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551n, ES256K: 0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141n }
async function make(type, { header, claims, key, raw, sig } = {}) {
  const t = TYPES[type], k = key ?? t.key
  const h = JSON.stringify(typeof header === 'function' ? header({ alg: k.jwtAlg, typ: t.typ, ...t.header }) : { alg: k.jwtAlg, typ: t.typ, ...t.header, ...header })
  const p = typeof claims === 'string' ? claims : JSON.stringify(typeof claims === 'function' ? claims(structuredClone(t.claims)) : { ...t.claims, ...claims })
  let input = `${b64u(utf8(h))}.${b64u(utf8(p))}`
  if (raw) input = raw(input, h, p)
  let s = Buffer.from(await k.sign(utf8(input)))
  if (sig) s = sig(s, k)
  return `${input}.${typeof s === 'string' ? s : b64u(s)}`
}
const highS = (s, k) => { const v = N[k.jwtAlg] - BigInt('0x' + s.subarray(32).toString('hex')); return Buffer.concat([s.subarray(0, 32), Buffer.from(v.toString(16).padStart(64, '0'), 'hex')]) }

// Round trip: what the reference writes is byte for byte what `make` writes, but for the random jti.
const round = []
for (const [type, mint] of [
  ['delegation', () => createDelegationToken({ iss: USER, sub: SPACE, aud: AUD, keypair: keys.userK256 })],
  ['credential', () => createSpaceCredential({ iss: AUTHORITY, sub: SPACE, keyId: holder, keypair: keys.authorityK256 })],
  ['clientAttestation', () => createClientAttestation({ clientId: CLIENT, aud: AUD, kid: 'key-1', keypair: keys.otherP256 })],
]) {
  const theirs = await mint(), jti = JSON.parse(Buffer.from(theirs.split('.')[1], 'base64url')).jti
  const ours = await make(type, { claims: { jti } })
  if (theirs !== ours || !/^[0-9a-f]{32}$/.test(jti)) throw new Error('not the same: ' + type)
  const token = await make(type)
  round.push({ type, token, header: Buffer.from(token.split('.')[0], 'base64url').toString(), payload: Buffer.from(token.split('.')[1], 'base64url').toString(), key: TYPES[type].key.did() })
}

const cases = []
/** did_keys: what the issuer's DID document gives, first cached, then fresh. */
async function c(type, name, token, { did_keys, now = NOW, aud, sub } = {}) {
  const k = did_keys ?? [TYPES[type].key.did()]
  Date.now = () => now * 1000
  const parse = await verdict(() => { parseSpaceToken(type, token) })
  const asked = []
  const v = await verdict(async () => { await verifySpaceToken(type, token, { aud, sub, getSigningKey: (iss, fresh) => { asked.push(fresh); return fresh ? k[1] ?? k[0] : k[0] } }) })
  delete v.value
  cases.push({ type, name, token, now, ...(aud && { want_aud: aud }), ...(sub && { want_sub: sub }), did_keys: k, parses: parse.accepted, key_lookups: asked.length, ...v })
}
for (const type of Object.keys(TYPES)) {
  const m = (o) => make(type, o), T = TYPES[type]
  await c(type, 'good', await m())
  await c(type, 'P-256 or K-256, the other', await m({ key: type === 'clientAttestation' ? keys.userK256 : keys.userP256 }), { did_keys: [(type === 'clientAttestation' ? keys.userK256 : keys.userP256).did()] })
  await c(type, 'claims and header in another order, extra ones', await m({ header: (h) => ({ x: 1, kid: h.kid, typ: h.typ, alg: h.alg }), claims: (p) => ({ x: [1], jti: p.jti, exp: p.exp, iat: p.iat, ...p }) }))
  await c(type, 'padded base64url', (await m({ raw: (i, h, p) => `${b64u(utf8(h)) + '='.repeat((4 - (b64u(utf8(h)).length % 4)) % 4)}.${b64u(utf8(p)) + '='.repeat((4 - (b64u(utf8(p)).length % 4)) % 4)}` })))
  await c(type, 'plain base64 alphabet in the signature', (await m({ sig: (s) => b64(s) })))
  await c(type, 'typ in upper case', await m({ header: { typ: T.typ.toUpperCase() } }))
  await c(type, 'typ with application/', await m({ header: { typ: 'application/' + T.typ } }))
  await c(type, 'typ JWT', await m({ header: { typ: 'JWT' } }))
  await c(type, 'no typ', await m({ header: { typ: undefined } }))
  await c(type, 'no kid', await m({ header: { kid: undefined } }))
  await c(type, 'kid without #', await m({ header: { kid: 'atproto' } }))
  await c(type, 'kid with the DID before it', await m({ header: { kid: T.claims.iss + '#atproto' } }))
  await c(type, 'alg none', await m({ header: { alg: 'none' } }))
  await c(type, 'no alg', await m({ header: { alg: undefined } }))
  await c(type, 'alg of the other curve', await m({ header: { alg: T.key.jwtAlg === 'ES256' ? 'ES256K' : 'ES256' } }))
  await c(type, 'crit in the header', await m({ header: { crit: ['x'], x: 1 } }))
  await c(type, 'high S', await m({ sig: highS }))
  await c(type, 'signature with a byte cut off', await m({ sig: (s) => s.subarray(0, 63) }))
  await c(type, 'empty signature', await m({ sig: () => '' }))
  await c(type, 'signature is one character', await m({ sig: () => 'a' }))
  await c(type, 'signed by another key', await m({ key: { jwtAlg: T.key.jwtAlg, sign: (b) => (T.key.jwtAlg === 'ES256' ? keys.holderP256 : type === 'credential' ? keys.userK256 : keys.authorityK256).sign(b) } }))
  await c(type, 'two parts', (await m()).split('.').slice(0, 2).join('.'))
  await c(type, 'four parts', (await m()) + '.')
  await c(type, 'header is not JSON', await m({ raw: (i, h, p) => `${b64u(utf8('x'))}.${b64u(utf8(p))}` }))
  await c(type, 'payload is not JSON', await m({ claims: '{' }))
  await c(type, 'payload is null', await m({ claims: 'null' }))
  await c(type, 'payload is an array', await m({ claims: '[]' }))
  await c(type, 'a claim twice, the last one counts', await m({ claims: JSON.stringify(T.claims).replace('"exp":', '"exp":1,"exp":') }))
  await c(type, 'no iss', await m({ claims: { iss: undefined } }))
  await c(type, 'empty sub', await m({ claims: { sub: '' } }))
  await c(type, 'sub is a number', await m({ claims: { sub: 5 } }))
  await c(type, 'no aud', await m({ claims: { aud: undefined } }))
  await c(type, 'an aud', await m({ claims: { aud: AUD } }))
  await c(type, 'aud is an array', await m({ claims: { aud: [AUD] } }), { aud: AUD })
  await c(type, 'aud for another, where one is asked for', await m({ claims: { aud: spaceHostAud(USER) } }), { aud: AUD })
  await c(type, 'aud without the service', await m({ claims: { aud: AUTHORITY } }), { aud: AUD })
  await c(type, 'no jti', await m({ claims: { jti: undefined } }))
  await c(type, 'empty jti', await m({ claims: { jti: '' } }))
  await c(type, 'jti is a number', await m({ claims: { jti: 7 } }))
  await c(type, 'jti of 10,000 characters', await m({ claims: { jti: 'x'.repeat(10000) } }))
  await c(type, 'no exp', await m({ claims: { exp: undefined } }))
  await c(type, 'exp is a string', await m({ claims: { exp: String(NOW + 60) } }))
  await c(type, 'exp with a fraction', await m({ claims: { exp: NOW + 30.5 } }))
  await c(type, 'no iat', await m({ claims: { iat: undefined } }))
  await c(type, 'iat 5 s ahead', await m({ claims: { iat: NOW + 5 } }))
  await c(type, 'iat 6 s ahead', await m({ claims: { iat: NOW + 6 } }))
  await c(type, 'nbf far ahead', await m({ claims: { nbf: NOW + 99999 } }))
  await c(type, 'one second before exp', await m(), { now: T.claims.exp - 1 })
  await c(type, 'at exp', await m(), { now: T.claims.exp })
  await c(type, '4 s after exp', await m(), { now: T.claims.exp + 4 })
  await c(type, '5 s after exp', await m(), { now: T.claims.exp + 5 })
  await c(type, 'lives 3600 s', await m({ claims: { exp: NOW + 3600 } }))
  await c(type, 'lives 3601 s', await m({ claims: { exp: NOW + 3601 } }))
  await c(type, 'lives ten years', await m({ claims: { exp: NOW + 315360000 } }))
  await c(type, 'exp is iat', await m({ claims: { exp: NOW } }))
  await c(type, 'no cnf', await m({ claims: { cnf: undefined } }))
  await c(type, 'cnf.kid is not a DID', await m({ claims: { cnf: { kid: 'x' } } }))
  await c(type, 'cnf.kid on K-256', await m({ claims: { cnf: { kid: keys.userK256.did() } } }))
  await c(type, 'cnf.jkt beside cnf.kid', await m({ claims: { cnf: { kid: holder, jkt: 'x' } } }))
  await c(type, 'iss is not sub', await m({ claims: { iss: AUTHORITY + 'x' } }))
  await c(type, 'another space, where one is asked for', await m({ claims: { sub: SPACE + 'x' } }), { sub: SPACE })
  await c(type, 'key turned, the same curve: the fresh one is asked for', await m(), { did_keys: [T.key.jwtAlg === 'ES256' ? keys.holderP256.did() : (type === 'credential' ? keys.userK256 : keys.authorityK256).did(), T.key.did()] })
  await c(type, 'key turned, from the other curve: refused before the fresh one is asked for', await m(), { did_keys: [(T.key.jwtAlg === 'ES256' ? keys.userK256 : keys.userP256).did(), T.key.did()] })
}
Date.now = () => NOW * 1000
for (const type of Object.keys(TYPES)) for (const other of Object.keys(TYPES)) if (type !== other) await c(other, `a ${type} token where a ${other} token is wanted`, await make(type), { did_keys: [TYPES[type].key.did()] })
save('tokens', `Space tokens at the fixed time ${NOW}. "parses" is parseSpaceToken; "accepted" is verifySpaceToken, which knows nothing of replay, of whether iss is the space's DID, or of a client's JWKS.`, { written: round, cases })
