// HPKE export, spelt out again here with node:crypto alone, and compared with the reference at the end.
import { createECDH, createHmac } from 'node:crypto'
import { P256Keypair, parseDidKey, formatDidKey } from '@atproto/crypto'
import { decapsulate, isP256DidKey } from '@atproto/space'
import { SEEDS, keys, hex, unhex, utf8, save, verdict } from './lib.mjs'

const cat = (...p) => Buffer.concat(p.map((x) => (typeof x === 'string' ? utf8(x) : x)))
const u16 = (n) => Uint8Array.of(n >> 8, n & 255)
const hmac = (k, d) => createHmac('sha256', k).update(d).digest()
const KEM_ID = cat('KEM', u16(0x0010))
const SUITE_ID = cat('HPKE', u16(0x0010), u16(0x0001), u16(0xffff))
const E = new Uint8Array(0)
const lx = (id, salt, label, ikm) => hmac(salt, cat('HPKE-v1', id, label, ikm))
// L is 32 everywhere, so Expand is one HMAC with a trailing 0x01.
const le = (id, prk, label, info) => hmac(prk, cat(u16(32), 'HPKE-v1', id, label, info, Uint8Array.of(1)))

export function schedule(dh, enc, pkR) {
  const s = {}
  s.eae_prk = lx(KEM_ID, E, 'eae_prk', dh)
  s.kem_secret = le(KEM_ID, s.eae_prk, 'shared_secret', cat(enc, pkR))
  s.psk_id_hash = lx(SUITE_ID, E, 'psk_id_hash', E)
  s.info_hash = lx(SUITE_ID, E, 'info_hash', utf8('atproto-mac'))
  s.context = cat(Uint8Array.of(0), s.psk_id_hash, s.info_hash)
  s.secret = lx(SUITE_ID, s.kem_secret, 'secret', E)
  s.exporter_secret = le(SUITE_ID, s.secret, 'exp', s.context)
  s.shared_secret = le(SUITE_ID, s.exporter_secret, 'sec', E)
  return s
}
const pub = (sk) => { const e = createECDH('prime256v1'); e.setPrivateKey(sk); return e }

const good = []
async function add(name, skR, skEOrEnc) {
  const r = pub(skR), pkR = r.getPublicKey()
  let enc, skE
  if (skEOrEnc.length === 32) { skE = skEOrEnc; enc = pub(skE).getPublicKey() } else enc = skEOrEnc
  const dh = r.computeSecret(enc)
  const s = schedule(dh, enc, pkR)
  const keyShare = formatDidKey('ES256', enc)
  const kp = await P256Keypair.import(skR)
  const ref = decapsulate(kp, keyShare)
  if (hex(ref) !== hex(s.shared_secret)) throw new Error('disagree: ' + name)
  good.push({ name, skR: hex(skR), pkR_uncompressed: hex(pkR), pkR_did: kp.did(), skE: skE && hex(skE), enc_uncompressed: hex(enc), keyid: keyShare, dh: hex(dh),
    ...Object.fromEntries(Object.entries(s).map(([k, v]) => [k, hex(v)])) })
}
await add('fixed keys', SEEDS.kemP256, SEEDS.ephemeralP256)
await add("kem.test.ts:65-80, from another HPKE library", unhex('62c3868357a464f8461d03aa0182c7cebcde841036aea7230ddc7339f1088346'),
  unhex('04d804370b7e24b94749eb1dc8df6d4d4a5d75f9effad01739ebcad5c54a40d57aaa8b4190fc124dbde2e4f1e1d1b012a3bc4038157dc29b55533a932306d8d38d'))
if (good[1].shared_secret !== '2060e0558d1b34c10086bc137f849bb79ba59fcdc30544418e35c9cd301f0d0d') throw new Error('known answer')
// A dh whose x begins with a zero byte: it must stay 32 bytes.
for (let i = 1; ; i++) {
  const skE = new Uint8Array(32).fill(0x60); skE[30] = i >> 8; skE[31] = i & 255
  if (pub(SEEDS.kemP256).computeSecret(pub(skE).getPublicKey())[0] === 0) { await add('dh starts with a zero byte', SEEDS.kemP256, skE); break }
}
const constants = { KEM_ID: hex(KEM_ID), SUITE_ID: hex(SUITE_ID), psk_id_hash: good[0].psk_id_hash, info_hash: good[0].info_hash, context: good[0].context }

// did:key strings as key shares.
const B58 = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'
const b58 = (bytes) => { let n = BigInt('0x' + (hex(bytes) || '0')), s = ''; while (n > 0n) { s = B58[Number(n % 58n)] + s; n /= 58n } for (const b of bytes) { if (b) break; s = '1' + s } return s }
const did = (prefix, point) => 'did:key:z' + b58(cat(Uint8Array.from(prefix), point))
const point = pub(SEEDS.ephemeralP256).getPublicKey(null, 'compressed'), full = pub(SEEDS.ephemeralP256).getPublicKey()
const flipped = Uint8Array.from(point); flipped[0] ^= 1
const offCurve = Uint8Array.from(point); let k = 0; for (;;) { offCurve[32] = k; try { pub(SEEDS.kemP256).computeSecret(offCurve); k++ } catch { break } }
const ok = did([0x80, 0x24], point)
const shares = [
  ['P-256, compressed', ok], ['the other y', did([0x80, 0x24], flipped)],
  ['K-256', keys.userK256.did()], ['uncompressed point under the P-256 prefix', did([0x80, 0x24], full)],
  ['x is not on the curve', did([0x80, 0x24], offCurve)], ['x is above the field prime', did([0x80, 0x24], cat(Uint8Array.of(2), new Uint8Array(32).fill(255)))],
  ['tag 05', did([0x80, 0x24], cat(Uint8Array.of(5), point.subarray(1)))], ['32 bytes', did([0x80, 0x24], point.subarray(0, 32))], ['34 bytes', did([0x80, 0x24], cat(point, Uint8Array.of(0)))],
  ['ed25519 prefix', did([0xed, 0x01], point.subarray(1))], ['no prefix', did([], point)], ['prefix 1200 big-endian', did([0x12, 0x00], point)],
  ['multibase f (hex)', 'did:key:f' + hex(cat(Uint8Array.of(0x80, 0x24), point))], ['multibase m', 'did:key:m' + cat(Uint8Array.of(0x80, 0x24), point).toString('base64')],
  ['no multibase letter', 'did:key:' + ok.slice(9)], ['a 0 in the base58', ok.slice(0, -1) + '0'], ['with a fragment', ok + '#' + ok.slice(8)], ['bare multikey', ok.slice(8)],
  ['DID:KEY', ok.replace('did:key', 'DID:KEY')], ['space after', ok + ' '], ['did:plc', 'did:plc:ewvi7nxzyoun6zhxrhs64oiz'], ['did:key: alone', 'did:key:'], ['did:key:z alone', 'did:key:z'], ['empty', ''],
  ['leading 1 in the base58', ok.replace(':z', ':z1')], ['very long', 'did:key:z' + 'z'.repeat(200)],
]
const kp = await P256Keypair.import(SEEDS.kemP256)
const key_shares = []
for (const [name, keyid] of shares) {
  const v = await verdict(() => hex(decapsulate(kp, keyid)))
  key_shares.push({ name, keyid, is_p256_did_key: isP256DidKey(keyid), ...v, value: undefined, shared_secret: v.value })
}
save('kem', 'DHKEM(P-256, HKDF-SHA256) + HKDF-SHA256 + export-only, info "atproto-mac", exporter context empty, 32 bytes. Every step, in hex. Computed with node:crypto and checked against the reference.', { constants, good, key_shares })
