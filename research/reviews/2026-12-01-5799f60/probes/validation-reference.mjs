// Runs the reference PDS's own record preparation (@atproto/pds 0.6.1:
// createRecord's input schema in parse mode, then prepareWrite's $type rule,
// validateRecord, and the legacy blob refusal) over a corpus made by
// validation-corpus.mjs, and prints id<TAB>outcome lines.
//
//   node validation-reference.mjs <worktree> corpus.jsonl > reference.txt
import fs from 'node:fs'
import path from 'node:path'

const root = process.argv[2]
const nm = path.join(root, 'tests/oracles/reference-pds/node_modules/@atproto')
const { validateRecord } = await import(path.join(nm, 'pds/dist/repo/prepare.js'))
const { jsonToLex } = await import(path.join(nm, 'lex-json/dist/index.js'))
const { enumBlobRefs, isLegacyBlobRef } = await import(path.join(nm, 'lex-data/dist/index.js'))
const { isValidRecordKey } = await import(path.join(nm, 'syntax/dist/index.js'))
const { com } = await import(path.join(nm, 'pds/dist/lexicons/index.js'))
const input = com.atproto.repo.createRecord.main.input.schema

for (const line of fs.readFileSync(process.argv[3], 'utf8').split('\n')) {
  if (!line) continue
  const c = JSON.parse(line)
  console.log(`${c.id}\t${outcome(c)}`)
}

function outcome(c) {
  let body
  try {
    const parsed = JSON.parse(c.raw)
    body = input.parse(jsonToLex({ repo: 'did:plc:ewvi7nxzyoun6zhxrhs64oiz', collection: c.collection, rkey: c.rkey, record: parsed, ...(c.validate === undefined ? {} : { validate: c.validate }) }))
  } catch (e) {
    return 'badrequest'
  }
  const record = body.record.$type === undefined ? { ...body.record, $type: c.collection } : body.record.$type === c.collection ? body.record : null
  if (!record) return 'badtype'
  if (!isValidRecordKey(c.rkey)) return 'badrkey'
  let status
  try {
    status = validateRecord(record, c.rkey, { validate: c.validate })
  } catch (e) {
    return 'invalid'
  }
  try {
    for (const blob of enumBlobRefs(record, { strict: false, allowLegacy: true })) {
      if (isLegacyBlobRef(blob)) return 'legacy'
    }
  } catch (e) {
    return 'blobs threw'
  }
  return status ?? 'none'
}
