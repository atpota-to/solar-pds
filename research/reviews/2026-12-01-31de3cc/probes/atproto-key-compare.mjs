// The #atproto key the reference (@atproto/identity 0.5.28) takes from each
// DID document in the JSON array given as the first argument.
// Usage: NODE_PATH=<dir with @atproto/identity> node atproto-key-compare.mjs <docs.json>
import { createRequire } from 'node:module'
import { readFileSync } from 'node:fs'

const require = createRequire(process.env.NODE_PATH + '/')
const { getKey } = require('@atproto/identity')

const docs = JSON.parse(readFileSync(process.argv[2], 'utf8'))
for (const { name, doc } of docs) {
  let key
  try {
    key = getKey(doc) ?? 'no key'
  } catch (e) {
    key = 'error: ' + e.message
  }
  console.log(`${name}: reference: ${key}`)
}
