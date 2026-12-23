// Shared by the scripts here: fixed keys, a fixed clock, and a writer that keeps the JSON readable.
import { writeFileSync } from 'node:fs'
import { P256Keypair, Secp256k1Keypair } from '@atproto/crypto'

export const NOW = 1798000000 // 2026-12-23T04:26:40Z
Date.now = () => NOW * 1000

export const hex = (b) => Buffer.from(b).toString('hex')
export const unhex = (s) => new Uint8Array(Buffer.from(s, 'hex'))
export const utf8 = (s) => new TextEncoder().encode(s)
export const b64 = (b) => Buffer.from(b).toString('base64')
export const b64u = (b) => Buffer.from(b).toString('base64url')

// Test keys: 32 times one byte. Never use them for anything else.
const seed = (n) => Uint8Array.from({ length: 32 }, () => n)
export const SEEDS = {
  authorityK256: seed(0x11),
  authorityP256: seed(0x12),
  userK256: seed(0x21),
  userP256: seed(0x22),
  holderP256: seed(0x31),
  otherP256: seed(0x32),
  kemP256: seed(0x41),
  ephemeralP256: seed(0x51),
}
export const keys = {}
for (const [name, bytes] of Object.entries(SEEDS)) {
  keys[name] = await (name.endsWith('K256') ? Secp256k1Keypair : P256Keypair).import(bytes, { exportable: true })
}
export const keyTable = Object.fromEntries(
  Object.entries(SEEDS).map(([n, b]) => [n, { private: hex(b), did: keys[n].did() }]),
)

export const AUTHORITY = 'did:plc:ewvi7nxzyoun6zhxrhs64oiz'
export const USER = 'did:plc:aaaabbbbccccddddeeeeffff'
export const SPACE = `at:space/${AUTHORITY}/com.example.group/3kbcq3p7ad400`
export const REV = '3mwcj3b6uak2f'

/** Runs fn and says what the reference made of it. */
export async function verdict(fn) {
  try {
    const value = await fn()
    return { accepted: true, value }
  } catch (err) {
    const out = { accepted: false, error: err.name === 'Error' ? 'Error' : err.constructor.name, message: err.message }
    if (err.code) out.code = err.code
    return out
  }
}

export function save(name, about, body) {
  const file = new URL(`./${name}.json`, import.meta.url)
  const doc = { about, made_by: `${name}.mjs`, reference: '@atproto/space 0.1.3, star 0.1.2, crypto 0.5.9, syntax 0.8.0, structured-headers 1.0.1', ...body }
  writeFileSync(file, JSON.stringify(doc, null, 1) + '\n')
  const cases = Object.values(body).filter(Array.isArray).flat()
  const judged = cases.filter((c) => c && typeof c.accepted === 'boolean')
  console.log(name, cases.length, 'cases,', judged.filter((c) => c.accepted).length, 'accepted,', judged.filter((c) => !c.accepted).length, 'refused')
}
