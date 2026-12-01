// Writes DID documents on which the reference and indigo disagree, or on
// which Solar's `atproto_key` disagrees with both, to the file given.
// Usage: NODE_PATH=<dir with @atproto/crypto> node atproto-key-docs.mjs <out.json>
import { createRequire } from 'node:module'
import { writeFileSync } from 'node:fs'

const require = createRequire(process.env.NODE_PATH + '/')
const crypto = require('@atproto/crypto')

const did = 'did:web:pds.example.com'
// Fixed keys, so that runs compare.
const a = await crypto.Secp256k1Keypair.import(new Uint8Array(32).fill(0x0a))
const b = await crypto.Secp256k1Keypair.import(new Uint8Array(32).fill(0x0b))
const multi = (kp) => kp.did().slice('did:key:'.length)
// The legacy form: the compressed key itself in base58btc, no multicodec.
const legacy = (kp) => crypto.bytesToMultibase(kp.publicKeyBytes(), 'base58btc')

const method = (id, controller, type, key) => ({
  id,
  type,
  controller,
  publicKeyMultibase: key,
})
const docs = [
  {
    name: 'A under another controller first, then B',
    doc: {
      id: did,
      verificationMethod: [
        method('#atproto', 'did:web:someone.else', 'Multikey', multi(a)),
        method(`${did}#atproto`, did, 'Multikey', multi(b)),
      ],
    },
  },
  {
    name: 'A, typed as the legacy secp256k1 key',
    doc: {
      id: did,
      verificationMethod: [
        method('#atproto', did, 'EcdsaSecp256k1VerificationKey2019', legacy(a)),
      ],
    },
  },
  {
    name: 'A as a multikey, typed JsonWebKey2020',
    doc: {
      id: did,
      verificationMethod: [method('#atproto', did, 'JsonWebKey2020', multi(a))],
    },
  },
]
writeFileSync(process.argv[2], JSON.stringify(docs, null, 1))
console.log(`A is did:key:${multi(a)}\nB is did:key:${multi(b)}`)
