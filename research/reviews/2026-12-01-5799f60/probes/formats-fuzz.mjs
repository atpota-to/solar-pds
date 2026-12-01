// Makes strings for each lexicon string format, by mutating good and odd
// ones at random, and says for each whether the reference's record
// validation (@atproto/lex-schema 0.4.0, isStringFormat, strict) takes it.
// Writes JSON lines: format, value, ok.
//
//   node formats-fuzz.mjs <worktree> [count per format] > formats.jsonl
import path from 'node:path'

const root = process.argv[2]
const count = Number(process.argv[3] ?? 3000)
const nm = path.join(root, 'tests/oracles/reference-pds/node_modules/@atproto')
const { isStringFormat } = await import(path.join(nm, 'lex-schema/dist/core/string-format.js'))

const DID = 'did:plc:ewvi7nxzyoun6zhxrhs64oiz'
const seeds = {
  datetime: ['2026-12-01T00:00:00.000Z', '2026-12-01T00:00:00+05:30', '1985-04-12T23:20:50.123456Z', '0000-01-01T00:00:00Z',
    '9999-12-31T23:59:59.999Z', '2024-02-29T12:00:00-08:00', '2026-12-01T00:00:00Z'],
  uri: ['https://example.com/a?b=c#d', 'at://did:plc:x/a.b.c/d', 'mailto:a@b', 'dns:x', 'a:b', 'urn:isbn:1', 'h://x/y'],
  'at-uri': [`at://${DID}/app.bsky.feed.post/3kaaaaaaaaaa2`, 'at://alice.test', `at://${DID}/com.example.thing`,
    `at://${DID}/app.bsky.feed.post/self#/a/b`, 'at://did:web:example.com/a.b.c/x:y'],
  did: [DID, 'did:web:example.com', 'did:web:localhost%3A8080', 'did:example:a.b-c_d:e', 'did:key:zQ3sh'],
  handle: ['alice.test', 'a.b.c.d', 'xn--ls8h.test', 'a-b.c-d.e', 'x.y', '1a.b2', 'a.b-1'],
  'at-identifier': [DID, 'alice.test', 'did:web:x.y'],
  nsid: ['com.example.thing', 'app.bsky.feed.post', 'a.b.c', 'com.example.fooBar', 'com.ex-ample.thing', 'a1.b2.c'],
  cid: ['bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm', 'bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy',
    'QmbWqxBEKC3P8tqsKc98xmWNzrzDtRLMiMPL8wBuTGsMnR'],
  language: ['en', 'en-US', 'zh-Hant-TW', 'i-klingon', 'x-a', 'sgn-BE-FR', 'de-DE-1901', 'en-a-bbb-x-ccc', 'qaa-Qaaa-QM-x-southern'],
  tid: ['3kaaaaaaaaaa2', '2222222222222', 'jzzzzzzzzzzzz'],
  'record-key': ['self', '3kaaaaaaaaaa2', 'a:b~c_d-e.f', '..a', 'x'],
}
const alphabet = 'aZ09.-_:/~#?%@!$&\'()*+,;= \t\n\u00a0\u0085\ufeff\u2028\u3000\u00e9T Z+-'.split('')
let state = 0x12345678
const rand = (n) => {
  state ^= state << 13; state >>>= 0; state ^= state >>> 17; state ^= state << 5; state >>>= 0
  return state % n
}
function mutate(s) {
  const kind = rand(6)
  const at = rand(s.length + 1)
  const c = alphabet[rand(alphabet.length)]
  switch (kind) {
    case 0: return s.slice(0, at) + c + s.slice(at)
    case 1: return s.slice(0, at) + s.slice(at + 1)
    case 2: return s.slice(0, at) + c + s.slice(at + 1)
    case 3: return s.toUpperCase()
    case 4: return s.slice(0, at) + s.slice(at, at + 1).repeat(1 + rand(4)) + s.slice(at + 1)
    default: return s + s.slice(rand(s.length))
  }
}
const lines = []
for (const [format, list] of Object.entries(seeds)) {
  const seen = new Set()
  const add = (v) => {
    if (seen.has(v)) return
    seen.add(v)
    let ok
    try { ok = isStringFormat(v, format) } catch (e) { ok = 'threw' }
    lines.push(JSON.stringify({ format, value: v, ok }))
  }
  list.forEach(add)
  for (let i = 0; i < count; i++) {
    let v = list[rand(list.length)]
    const steps = 1 + rand(3)
    for (let j = 0; j < steps; j++) v = mutate(v)
    add(v)
  }
}
console.log(lines.join('\n'))
