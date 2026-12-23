// The second half of the PDS's check of a client attestation: jose 5.10.0 jwtVerify against the client's JWKS, with the options of
// pds/src/client-attestation-verifier.ts:120-126, after parseSpaceToken as there. Replay and the fetches are left out.
import { createECDH } from 'node:crypto'
import { createLocalJWKSet, jwtVerify } from 'jose'
import { parseSpaceToken } from '@atproto/space'
import { AUTHORITY, NOW, SEEDS, b64u, keys, save, unhex, utf8, verdict } from './lib.mjs'
const CLIENT = 'https://app.example.com/client-metadata.json', AUD = AUTHORITY + '#atproto_pds'
const pubJwk = (sk, crv, name, extra) => { const e = createECDH(name); e.setPrivateKey(sk); const p = e.getPublicKey(); return { kty: 'EC', crv, x: b64u(p.subarray(1, 33)), y: b64u(p.subarray(33)), ...extra } }
const K1 = pubJwk(SEEDS.otherP256, 'P-256', 'prime256v1', { kid: 'key-1' }), K2 = pubJwk(SEEDS.holderP256, 'P-256', 'prime256v1', { kid: 'key-2' }), KK = pubJwk(SEEDS.userK256, 'secp256k1', 'secp256k1', { kid: 'key-k' })
const make = async ({ header, claims, key = keys.otherP256, high } = {}) => {
  const h = { alg: key.jwtAlg, typ: 'atproto-client-attestation+jwt', kid: 'key-1', ...header }, p = { iss: CLIENT, sub: CLIENT, aud: AUD, iat: NOW, exp: NOW + 60, jti: '00'.repeat(16), ...claims }
  const input = `${b64u(utf8(JSON.stringify(h)))}.${b64u(utf8(JSON.stringify(p)))}`
  let s = Buffer.from(await key.sign(utf8(input)))
  if (high) { const v = 0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551n - BigInt('0x' + s.subarray(32).toString('hex')); s = Buffer.concat([s.subarray(0, 32), Buffer.from(v.toString(16).padStart(64, '0'), 'hex')]) }
  return `${input}.${b64u(s)}`
}
const cases = []
async function c(name, token, { jwks = [K1], now = NOW } = {}) {
  Date.now = () => now * 1000
  const v = await verdict(async () => {
    parseSpaceToken('clientAttestation', token)
    await jwtVerify(token, createLocalJWKSet({ keys: jwks }), { issuer: CLIENT, subject: CLIENT, audience: AUD, typ: 'atproto-client-attestation+jwt', requiredClaims: ['jti', 'exp'], currentDate: new Date(now * 1000) })
  }); delete v.value
  cases.push({ name, token, jwks: { keys: jwks }, now, ...v })
}
await c('good', await make())
await c('no kid, one key', await make({ header: { kid: undefined } }))
await c('no kid, two keys that fit', await make({ header: { kid: undefined } }), { jwks: [K1, K2] })
await c('no kid, the other key is on another curve', await make({ header: { kid: undefined } }), { jwks: [K1, KK] })
await c('kid that is not in the set', await make({ header: { kid: 'x' } }))
await c('kid of the other key', await make({ header: { kid: 'key-2' } }), { jwks: [K1, K2] })
await c('two keys with the same kid', await make(), { jwks: [K1, { ...K2, kid: 'key-1' }] })
await c('empty set', await make(), { jwks: [] })
await c('key with use: enc', await make(), { jwks: [{ ...K1, use: 'enc' }] })
await c('key with use: sig', await make(), { jwks: [{ ...K1, use: 'sig' }] })
await c('key with key_ops without verify', await make(), { jwks: [{ ...K1, key_ops: ['sign'] }] })
await c('key with another alg', await make(), { jwks: [{ ...K1, alg: 'ES384' }] })
await c('ES256K', await make({ key: keys.userK256, header: { kid: 'key-k' } }), { jwks: [KK] })
await c('high S', await make({ high: true }))
await c('aud in an array of one', await make({ claims: { aud: [AUD] } }))
await c('aud in an array among others', await make({ claims: { aud: ['x', AUD] } }))
await c('aud for another', await make({ claims: { aud: 'did:plc:x#atproto_pds' } }))
await c('typ with application/ before it', await make({ header: { typ: 'application/atproto-client-attestation+jwt' } }))
await c('typ in upper case', await make({ header: { typ: 'ATPROTO-CLIENT-ATTESTATION+JWT' } }))
await c('one second before exp', await make(), { now: NOW + 59 })
await c('at exp', await make(), { now: NOW + 60 })
await c('3 s after exp', await make(), { now: NOW + 63 })
await c('nbf ahead', await make({ claims: { nbf: NOW + 1 } }))
await c('iat ahead', await make({ claims: { iat: NOW + 1000 } }))
await c('no iat', await make({ claims: { iat: undefined } }))
await c('iat is a string', await make({ claims: { iat: 'x' } }))
await c('lives ten years', await make({ claims: { exp: NOW + 315360000 } }))
await c('crit', await make({ header: { crit: ['x'], x: 1 } }))
await c('exp with a fraction', await make({ claims: { exp: NOW + 30.5 } }))
await c('signed by another key', await make({ key: { jwtAlg: 'ES256', sign: (b) => keys.holderP256.sign(b) } }))
await c('iss is not sub', await make({ claims: { iss: CLIENT + 'x' } }))
await c('jti is a number', await make({ claims: { jti: 1 } }))
save('client-attestation', 'parseSpaceToken and then jose 5.10.0, as the PDS checks a client attestation.', { client_id: CLIENT, audience: AUD, cases })
console.log(cases.map((k) => `${k.accepted ? 'ok ' : 'NO '} ${k.name} | ${k.error ?? ''} ${k.code ?? ''} ${k.message ?? ''}`).join('\n'))
