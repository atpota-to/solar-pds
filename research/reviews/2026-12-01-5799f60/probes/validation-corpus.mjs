// Makes a corpus of records for every record type Solar PDS has a lexicon
// for: a valid record of each, then each field changed in ways a validator
// may take differently (removed, null, another type, at and past each
// bound, odd formats, union and typed-object $types, blob refs). Writes one
// JSON object a line: id, collection, rkey, raw (the record's JSON text).
//
//   node validation-corpus.mjs <worktree> > corpus.jsonl
import fs from 'node:fs'
import path from 'node:path'

const root = process.argv[2]
const docs = {}
for (const line of fs.readFileSync(path.join(root, 'crates/lexicon/src/lexicons.txt'), 'utf8').split('\n')) {
  if (!line || line.startsWith('#')) continue
  const [id, json] = line.split('\t')
  docs[id] = JSON.parse(json)
}

const DID = 'did:plc:ewvi7nxzyoun6zhxrhs64oiz'
const CBOR_CID = 'bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm'
const RAW_CID = 'bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy'
const FORMAT_GOOD = {
  datetime: '2026-12-01T00:00:00.000Z',
  uri: 'https://example.com/a',
  'at-uri': `at://${DID}/app.bsky.feed.post/3kaaaaaaaaaa2`,
  did: DID,
  handle: 'alice.test',
  'at-identifier': DID,
  nsid: 'com.example.thing',
  cid: CBOR_CID,
  language: 'en',
  tid: '3kaaaaaaaaaa2',
  'record-key': 'self',
}
const FORMAT_ODD = {
  datetime: ['2026-12-01T00:00:00Z', '2026-12-01T00:00:00+00:00', '2026-12-01T00:00:00-00:00', '2026-12-01t00:00:00z',
    '2026-12-01 00:00:00Z', '2026-12-01T00:00Z', '2026-02-31T00:00:00Z', '2026-02-30T00:00:00Z', '0000-01-01T00:00:00Z',
    '0000-01-01T00:00:00+01:00', '9999-12-31T23:59:59Z', '9999-12-31T23:59:59-01:00', '2026-12-01T24:00:00Z',
    '2026-12-01T00:00:60Z', '2026-12-01T00:00:00.Z', '2026-12-01T00:00:00.1234567890123Z', '+002026-12-01T00:00:00Z',
    '2026-12-01T00:00:00+0000', '1985-04-12T23:20:50.123456Z', '2026-12-01T00:00:00+23:59', '2026-12-01T00:00:00+24:00',
    '2026-13-01T00:00:00Z', '2026-00-01T00:00:00Z', '2026-12-00T00:00:00Z', '2026-12-01T00:00:00', '2026-12-01',
    '2026-12-01T00:00:00.000+05:30', '2026-12-01T00:00:00,5Z', '2026-12-01T00:00:00.5+00:60', '1970-01-01T00:00:00Z',
    '0001-01-01T00:00:00Z', '2026-12-01T00:00:00.000000000000000000000000000000000000000000000000000000000000Z',
    '2026-12-01T00:00:00Z ', ' 2026-12-01T00:00:00Z', '2026-04-31T12:00:00Z', '2024-02-29T00:00:00Z', '2023-02-29T00:00:00Z'],
  uri: ['https://example.com', 'http://', 'https:', 'a:b', 'mailto:x@y', 'https://exa mple.com', '1http://x',
    'dns:example.com', 'https:///x', '//x', 'x', 'https://example.com/\u00e9', 'HTTPS://EXAMPLE.COM', 'a+b-c.d:x',
    'at://did:plc:x', 'https://example.com/\t', 'h:/x', 'https:\u00a0x', '-a:b', 'urn:isbn:123', 'https://' + 'a'.repeat(9000)],
  'at-uri': ['at://alice.test', `at://${DID}`, `at://${DID}/app.bsky.feed.post`, `at://${DID}/app.bsky.feed.post/3k/extra`,
    `at://${DID}/app.bsky.feed.post/3k#/frag`, `at://${DID}?query`, `at://${DID}/`, 'at://ALICE.TEST',
    `at://${DID}/app.bsky.feed.post/.`, `at://${DID}/app.bsky.feed.post/..`, `at://${DID}/NotNsid/3k`,
    `at://${DID}/app.bsky.feed.post/3k#frag`, `at://${DID}/app.bsky.feed.post/3k/`, `at://${DID}//3k`,
    'at://did:web:example.com%3A8080/app.bsky.feed.post/3k', 'at://alice', `at://${DID}/app.bsky.feed.post/a:b`,
    `at://${DID}/app.bsky.feed.post/a~b`, `AT://${DID}`, `at://${DID}/app.bsky.feed.post/3k?x=1`, 'at://',
    `at://${DID}#/x`, `at://${DID}/app.bsky.feed.post/${'a'.repeat(600)}`, 'at://xn--ls8h.test/app.bsky.feed.post/3k'],
  did: ['did:web:example.com', 'did:PLC:abc', 'did:plc:', 'did:plc:x:', 'did:plc:abc%20', 'did:plc:abc%2', 'did:a:b',
    'did:example:' + 'a'.repeat(2050), 'DID:plc:abc', 'did:plc:abc#x', 'did:web:localhost%3A8080', 'did:plc:ab_c-d.e'],
  handle: ['ALICE.TEST', 'alice', 'a.b.c', '-a.test', 'a-.test', 'xn--ls8h.test', 'alice.test.', '1.2.3.4', 'a.onion',
    'alice.local', 'a_b.test', 'a'.repeat(64) + '.test', 'x.' + 'a'.repeat(250), 'alice.invalid', 'a.1a'],
  nsid: ['com.example.Thing', 'com.example', 'com.example.thing.', 'com.1example.thing', 'com.example.th-ing',
    'com.example.fooBar', 'Com.Example.thing', 'com.example.thing1', 'com.example.1thing', 'a.b.c', 'com..thing',
    'com.exa_mple.thing', 'com.example.' + 'a'.repeat(70)],
  cid: [RAW_CID, 'QmbWqxBEKC3P8tqsKc98xmWNzrzDtRLMiMPL8wBuTGsMnR', CBOR_CID.toUpperCase(),
    'zb2rhe5P4gXftAwvA4eXQ5HJwsER2owDyS9sKaQRRVQPn93bA', 'bafy', 'b', 'bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hp',
    'bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpmq', 'bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm '],
  language: ['EN', 'en-US', 'en-us', 'zh-Hant', 'i-klingon', 'x-private', 'xx-yyy-zzz', 'en--US', 'e', 'eng', 'english',
    'ja-Latn-JP-hepburn', 'de-DE-1901-1901', 'en-a-bbb-a-ccc', 'en-x-', '123', 'zh-min-nan', 'sgn-BE-FR', 'art-lojban',
    'en-GB-oed', 'x', 'qaa', 'en-Latn', 'en-Latn-US-x-y', 'en-US-u-ca-gregory', 'tlh', 'en_US', 'En', 'en-', '-en',
    'zh-yue-HK', 'abcd', 'abcde', 'abcdefghi', 'en-123', 'en-1234', 'en-12345', 'hy-Latn-IT-arevela', 'en-a-b'],
  tid: ['3KAAAAAAAAAA2', '3kaaaaaaaaaa', 'zzzzzzzzzzzzz', '3kaaaaaaaaaa1', '2222222222222', 'kaaaaaaaaaaaa'],
  'record-key': ['.', '..', 'a:b', 'a~b', 'a/b', '', 'x'.repeat(513), 'a b', '%20'],
}
const ODD_VALUES = [0, -1, 1, 'x', '', true, false, [], {}, { $link: CBOR_CID }, { $bytes: 'AAAA' },
  { $type: 'blob', ref: { $link: RAW_CID }, mimeType: 'image/png', size: 100 }, 9007199254740991, -9007199254740991]

const out = []
let n = 0
const emit = (collection, rkey, record, note) => {
  out.push(JSON.stringify({ id: n++, collection, rkey, raw: JSON.stringify(record), note }))
}

const full = (ref, docId) => {
  const plain = ref.startsWith('#') ? `${docId}${ref}` : ref
  return plain.includes('#') ? plain : `${plain}#main`
}
const defOf = (fullRef) => {
  const [id, name] = fullRef.split('#')
  return [docs[id]?.defs?.[name], id]
}
const typeName = (fullRef) => fullRef.replace(/#main$/, '')

// A valid value for a schema; `pick` chooses union members by position.
function good(schema, docId, depth = 0, pick = 0) {
  if (depth > 12) return undefined
  switch (schema.type) {
    case 'string': {
      if (schema.const !== undefined) return schema.const
      if (schema.enum) return schema.enum[0]
      if (schema.format) return FORMAT_GOOD[schema.format]
      if (schema.knownValues) return schema.knownValues[0]
      return schema.minLength ? 'a'.repeat(schema.minLength) : 'text'
    }
    case 'integer': {
      if (schema.const !== undefined) return schema.const
      if (schema.enum) return schema.enum[0]
      return schema.minimum ?? 0
    }
    case 'boolean': return schema.const ?? true
    case 'bytes': return { $bytes: 'AAAA' }
    case 'cid-link': return { $link: CBOR_CID }
    case 'blob': {
      const mime = (schema.accept ?? ['image/png'])[0].replace('*', 'x').replace('/x', '/png')
      return { $type: 'blob', ref: { $link: RAW_CID }, mimeType: mime === 'x/png' ? 'image/png' : mime, size: 100 }
    }
    case 'array': {
      const count = Math.max(schema.minLength ?? 0, 1)
      return Array.from({ length: count }, () => good(schema.items, docId, depth + 1, pick))
    }
    case 'object': {
      const obj = {}
      for (const [k, v] of Object.entries(schema.properties ?? {})) {
        const g = good(v, docId, depth + 1, pick)
        if (g !== undefined) obj[k] = g
      }
      return obj
    }
    case 'ref': {
      const f = full(schema.ref, docId)
      const [def, id] = defOf(f)
      if (!def) return undefined
      if (def.type === 'token') return typeName(f)
      return good(def, id, depth + 1, pick)
    }
    case 'union': {
      const refs = schema.refs.map((r) => full(r, docId))
      const f = refs[pick % refs.length]
      const [def, id] = defOf(f)
      if (!def) return { $type: typeName(f) }
      return { $type: typeName(f), ...good(def, id, depth + 1, pick) }
    }
    case 'unknown': return { a: 1 }
    default: return undefined
  }
}

const clone = (x) => JSON.parse(JSON.stringify(x))
const setAt = (obj, p, value) => {
  const c = clone(obj)
  let at = c
  for (const k of p.slice(0, -1)) at = at[k]
  if (value === undefined) delete at[p[p.length - 1]]
  else at[p[p.length - 1]] = value
  return c
}

// Each field of a valid record, with its schema, so it can be changed.
function* fields(value, schema, docId, p = [], depth = 0) {
  if (depth > 12 || value === undefined) return
  yield { p, schema, docId, value }
  switch (schema.type) {
    case 'array':
      if (Array.isArray(value) && value.length) yield* fields(value[0], schema.items, docId, [...p, 0], depth + 1)
      break
    case 'object':
      for (const [k, v] of Object.entries(schema.properties ?? {})) {
        yield* fields(value?.[k], v, docId, [...p, k], depth + 1)
      }
      break
    case 'ref': {
      const f = full(schema.ref, docId)
      const [def, id] = defOf(f)
      if (def && def.type !== 'token') yield* fields(value, def, id, p, depth + 1)
      break
    }
    case 'union': {
      const f = full(schema.refs.find((r) => typeName(full(r, docId)) === value?.$type) ?? schema.refs[0], docId)
      const [def, id] = defOf(f)
      if (def) yield* fields(value, def, id, p, depth + 1)
      break
    }
  }
}

function graphemes(count) {
  return '\u{1F468}\u200D\u{1F469}\u200D\u{1F467}'.repeat(count)
}

for (const [collection, doc] of Object.entries(docs)) {
  const main = doc.defs.main
  if (main?.type !== 'record') continue
  const key = main.key ?? 'any'
  const rkey = key.startsWith('literal:') ? key.slice(8) : key === 'nsid' ? 'com.example.thing' : '3kaaaaaaaaaa2'
  const maxUnion = 6
  for (let pick = 0; pick < maxUnion; pick++) {
    const base = { $type: collection, ...good(main.record, collection, 0, pick) }
    emit(collection, rkey, base, `valid, union pick ${pick}`)
    if (pick > 0) continue
    // Required-only record.
    const minimal = { $type: collection }
    for (const r of main.record.required ?? []) minimal[r] = base[r]
    emit(collection, rkey, minimal, 'required only')
    emit(collection, rkey, (({ $type, ...rest }) => rest)(base), 'no $type')
    // Keys.
    for (const k of ['self', '3kaaaaaaaaaa2', 'com.example.thing', 'a:b', '.', 'x'.repeat(512), 'other', '3KAAAAAAAAAA2']) {
      emit(collection, k, base, `rkey ${k.slice(0, 20)}`)
    }
    // Description, which every lexicon that has one bounds.
    for (const d of ['x'.repeat(3001), graphemes(301), 5, { a: 1 }, null]) {
      emit(collection, rkey, { ...base, description: d }, 'description')
    }
    // Legacy blob shape somewhere.
    emit(collection, rkey, { ...base, other: { cid: RAW_CID, mimeType: 'image/png' } }, 'legacy blob shape')
    emit(collection, rkey, { ...base, other: { $type: 'blob', ref: { $link: CBOR_CID }, mimeType: 'image/png', size: 1 } }, 'blob with a dag-cbor ref, unknown field')
    for (const { p, schema, docId, value } of fields(base, main.record, collection)) {
      if (p.length === 0) continue
      const at = (v, note) => emit(collection, rkey, setAt(base, p, v), `${p.join('/')}: ${note}`)
      at(undefined, 'removed')
      at(null, 'null')
      for (const v of ODD_VALUES) at(v, `odd ${JSON.stringify(v).slice(0, 40)}`)
      const t = schema.type === 'ref' ? defOf(full(schema.ref, docId))[0]?.type : schema.type
      if (schema.type === 'string') {
        if (schema.maxLength) { at('a'.repeat(schema.maxLength), 'maxLength'); at('a'.repeat(schema.maxLength + 1), 'maxLength+1'); at('\u00e9'.repeat(Math.ceil((schema.maxLength + 1) / 2)), 'maxLength+1 two-byte') }
        if (schema.minLength) at('a'.repeat(schema.minLength - 1), 'minLength-1')
        if (schema.maxGraphemes) {
          at(graphemes(schema.maxGraphemes), 'maxGraphemes family')
          at(graphemes(schema.maxGraphemes + 1), 'maxGraphemes+1 family')
          at('e\u0301'.repeat(schema.maxGraphemes + 1), 'maxGraphemes+1 combining')
          at('\u{1F1FA}\u{1F1F8}'.repeat(schema.maxGraphemes), 'maxGraphemes flags')
          at('\u{1F1FA}'.repeat(schema.maxGraphemes * 2 + 1), 'odd regional indicators')
          at('\r\n'.repeat(schema.maxGraphemes), 'crlf at maxGraphemes')
          at('\u0915\u094D\u0937'.repeat(schema.maxGraphemes), 'devanagari conjuncts')
          at('\u{1F44B}\u{1F3FD}'.repeat(schema.maxGraphemes), 'skin tones')
          at('a\u200D'.repeat(schema.maxGraphemes), 'zwj after letter')
          at('\u1100\u1161\u11A8'.repeat(schema.maxGraphemes), 'hangul jamo')
        }
        if (schema.format) for (const v of FORMAT_ODD[schema.format] ?? []) at(v, `format ${schema.format} ${v.slice(0, 40)}`)
        if (schema.enum) at('not-in-enum', 'enum')
        if (schema.const !== undefined) at('not-const', 'const')
        if (schema.knownValues) at('com.example.other', 'unknown knownValue')
        at('\ud800', 'lone surrogate')
      }
      if (schema.type === 'integer') {
        if (schema.minimum !== undefined) { at(schema.minimum - 1, 'min-1'); at(schema.minimum, 'min') }
        if (schema.maximum !== undefined) { at(schema.maximum + 1, 'max+1'); at(schema.maximum, 'max') }
        if (schema.enum) at(12345, 'enum')
        if (schema.const !== undefined) at(schema.const + 1, 'const')
        at(1.5, 'fraction')
        at(1.0, 'one point zero')
        at(2 ** 53, 'two to the 53')
        at(-(2 ** 53), 'minus two to the 53')
      }
      if (schema.type === 'boolean' && schema.const !== undefined) at(!schema.const, 'const')
      if (schema.type === 'array') {
        if (schema.maxLength !== undefined) {
          at(Array(schema.maxLength).fill(value[0]), 'maxLength items')
          at(Array(schema.maxLength + 1).fill(value[0]), 'maxLength+1 items')
        }
        if (schema.minLength) at(Array(schema.minLength - 1).fill(value[0]), 'minLength-1 items')
        at([], 'empty')
        at([null], 'null item')
      }
      if (schema.type === 'bytes') {
        if (schema.maxLength) at({ $bytes: Buffer.alloc(schema.maxLength + 1).toString('base64').replace(/=+$/, '') }, 'bytes maxLength+1')
        if (schema.minLength) at({ $bytes: '' }, 'bytes empty')
        at({ $bytes: 'AAAA====' }, 'bytes padded')
        at({ $bytes: 'AA-_' }, 'bytes url alphabet')
      }
      if (schema.type === 'cid-link') {
        at({ $link: RAW_CID }, 'raw cid link')
        at({ $link: 'QmbWqxBEKC3P8tqsKc98xmWNzrzDtRLMiMPL8wBuTGsMnR' }, 'cidv0 link')
        at({ $link: 'nonsense' }, 'bad link')
      }
      if (schema.type === 'blob') {
        const b = value
        at({ ...b, size: -1 }, 'blob size -1')
        at({ ...b, size: 0 }, 'blob size 0')
        if (schema.maxSize) { at({ ...b, size: schema.maxSize }, 'blob maxSize'); at({ ...b, size: schema.maxSize + 1 }, 'blob maxSize+1') }
        at({ ...b, mimeType: 'image' }, 'blob mime without slash')
        at({ ...b, mimeType: '' }, 'blob mime empty')
        at({ ...b, mimeType: 'image/gif' }, 'blob mime gif')
        at({ ...b, mimeType: 'video/mp4' }, 'blob mime video')
        at({ ...b, mimeType: 'IMAGE/PNG' }, 'blob mime upper')
        at({ ...b, mimeType: 'image/png; charset=x' }, 'blob mime params')
        at({ ...b, mimeType: 'image/*' }, 'blob mime star')
        at({ ...b, ref: { $link: CBOR_CID } }, 'blob dag-cbor ref')
        at({ ...b, extra: 1 }, 'blob extra key')
        at((({ size, ...r }) => r)(b), 'blob no size')
        at((({ $type, ...r }) => r)(b), 'blob no $type')
        at({ cid: RAW_CID, mimeType: b.mimeType }, 'legacy blob')
        at({ ...b, size: 1.5 }, 'blob size fraction')
        at({ ...b, ref: RAW_CID }, 'blob ref as string')
      }
      if (t === 'object' && schema.type === 'ref') {
        const f = full(schema.ref, docId)
        at({ ...value, $type: typeName(f) }, 'typed object with its $type')
        at({ ...value, $type: f }, 'typed object with #main')
        at({ ...value, $type: 'com.example.other' }, 'typed object with another $type')
        at({ ...value, $type: 5 }, 'typed object with a numeric $type')
      }
      if (schema.type === 'union') {
        const refs = schema.refs.map((r) => full(r, docId))
        for (const f of refs) {
          const [def, id] = defOf(f)
          const g = def ? good(def, id, 1) : {}
          at({ $type: typeName(f), ...g }, `member ${typeName(f)}`)
          at({ ...g, $type: f.endsWith('#main') ? f : `${f}#main` }, `member ${f} with #main`)
          at({ $type: typeName(f) }, `member ${typeName(f)} empty`)
          at({ $type: f, bogus: 1, ...(def?.type === 'object' ? Object.fromEntries((def.required ?? []).map((r) => [r, 'x'])) : {}) }, `member ${f} as #main with wrong fields`)
        }
        at({ $type: 'com.example.other' }, 'unknown member')
        at({ $type: 'com.example.other', x: { $type: 'blob' } }, 'unknown member holding a bad blob')
        at({ ...value, $type: undefined }, 'member with no $type')
        at({ ...value, $type: 5 }, 'member with a numeric $type')
        at({ ...value, $type: '' }, 'member with an empty $type')
        at({ $type: 'blob', ref: { $link: RAW_CID }, mimeType: 'image/png', size: 1 }, 'blob as member')
      }
    }
  }
}
// Types without a document here, and unknown ones.
for (const c of ['site.standard.document', 'site.standard.publication', 'social.grain.photo', 'com.example.thing', 'place.stream.livestream']) {
  emit(c, '3kaaaaaaaaaa2', { $type: c, title: 't', site: 'https://example.com', publishedAt: FORMAT_GOOD.datetime }, 'compiled-only or unknown')
  emit(c, '3kaaaaaaaaaa2', { $type: c, nonsense: true }, 'compiled-only or unknown, nonsense')
}
console.log(out.join('\n'))
