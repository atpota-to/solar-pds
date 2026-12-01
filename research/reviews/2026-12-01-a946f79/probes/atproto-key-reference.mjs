// What the reference makes of the DID documents in
// tests/repo-review5_atproto_key_first_match.rs.
//
// Run: node atproto-key-reference.mjs <path to reference-ts/node_modules>
import { pathToFileURL } from 'node:url'
import { join } from 'node:path'

const modules = process.argv[2]
const identity = await import(
  pathToFileURL(join(modules, '@atproto/identity/dist/index.js')).href
)
const common = await import(
  pathToFileURL(join(modules, '@atproto/common-web/dist/index.js')).href
)

const DID = 'did:web:pds.example.com'
// The multikey the Rust test derives from the K256 secret [0x4d; 32].
const KEY = 'zQ3shnFTWh1gNCjm8evWZd6YBw4i9AMK8KWBG7NFwHi6ivDpW'

const docs = {
  'first #atproto has no key': [
    { id: '#atproto', type: 'Multikey', controller: DID },
    { id: `${DID}#atproto`, type: 'Multikey', controller: DID, publicKeyMultibase: KEY },
  ],
  'first #atproto key unreadable': [
    { id: '#atproto', type: 'Multikey', controller: DID, publicKeyMultibase: 'zNotAKey' },
    { id: `${DID}#atproto`, type: 'Multikey', controller: DID, publicKeyMultibase: KEY },
  ],
  'control: only the good one': [
    { id: `${DID}#atproto`, type: 'Multikey', controller: DID, publicKeyMultibase: KEY },
  ],
}

for (const [name, verificationMethod] of Object.entries(docs)) {
  const doc = { id: DID, verificationMethod }
  let key
  try {
    key = identity.getKey(doc)
  } catch (e) {
    key = `throws: ${e.message}`
  }
  console.log(`${name}:`)
  console.log(`  getSigningKey -> ${JSON.stringify(common.getSigningKey(doc))}`)
  console.log(`  getKey        -> ${key}`)
}
