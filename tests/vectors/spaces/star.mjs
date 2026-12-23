import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { decode, encode } from '@atproto/lex-cbor'
import { cidForCbor } from '@atproto/lex-data'
import { LtHash, readRepoStar, readSpaceMetaStar, writeRepoStar, writeSpaceMetaStar } from '@atproto/space'
import { readStar } from '@atproto/star'
import { AUTHORITY, REV, SPACE, USER, b64, hex, save, unhex, utf8, verdict } from './lib.mjs'
const cat = (...p) => Buffer.concat(p.map((x) => (typeof x === 'string' ? utf8(x) : Uint8Array.from(x))))
const vi = (n) => { const o = []; while (n >= 128) { o.push((n % 128) | 128); n = Math.floor(n / 128) } o.push(n); return Buffer.from(o) }
const MAGIC = [0x2a, 0x6c, 1, 0]
const frame = (b) => cat(vi(b.length), b)
const pair = (k, v) => cat([1], frame(typeof k === 'string' ? utf8(k) : k), frame(v))
const archive = (meta, pairs, tail = [0]) => cat(MAGIC, frame(meta instanceof Uint8Array ? meta : encode(meta)), ...pairs, tail)
const all = async (g) => { const o = []; for await (const c of g) o.push(c); return Buffer.concat(o) }
const show = (b) => (b.length <= 4096 ? { hex: hex(b) } : { hex_start: hex(b.subarray(0, 64)), length: b.length })

// ---- STAR itself, with no limits ----
const dir = process.argv[2]
if (!dir) throw new Error('usage: node star.mjs <packages/star/tests/interop of github.com/bluesky-social/atproto>')
const framing = []
const readAll = async (b, opts) => { const r = await readStar([b], opts); const pairs = []; for await (const p of r.pairs) pairs.push([hex(p.key), hex(p.value)]); return { meta: hex(encode(r.meta)), pairs } }
for (const [file, want] of [['valid-star-fixtures.json', true], ['invalid-star-fixtures.json', false]])
  for (const f of JSON.parse(readFileSync(join(dir, file), 'utf8'))) {
    const v = await verdict(() => readAll(unhex(f.star_hex))); if (v.accepted !== want) throw new Error('interop: ' + f.comment)
    framing.push({ name: 'microcosm interop: ' + f.comment, hex: f.star_hex.toLowerCase(), ...v })
  }
const M = encode({ $type: 'x' })
for (const [name, bytes, opts] of [
  ['one byte at a time is the same', archive(M, [pair('a', [1])])],
  ['nine-byte varint, value 2^56 (longer than the input)', cat(MAGIC, [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01])],
  ['key at the limit', archive(M, [pair('k'.repeat(4), [1])]), { maxKeyLength: 4 }],
  ['key over the limit', archive(M, [pair('k'.repeat(5), [1])]), { maxKeyLength: 4 }],
  ['value over the limit, refused before it is there', cat(MAGIC, frame(M), [1], frame(utf8('k')), vi(6)), { maxValueLength: 5 }],
  ['meta over the limit', archive(M, []), { maxMetaLength: M.length - 1 }],
]) framing.push({ name, hex: hex(bytes), ...(opts && { limits: opts }), ...(await verdict(() => readAll(bytes, opts))) })

// ---- atproto-space-repo ----
const rec = { $type: 'com.example.post', text: 'hello', n: 1 }, R = Buffer.from(encode(rec))
async function repo(pairs, over = {}, { tail, metaBytes, digest } = {}) {
  const h = new LtHash()
  for (const [k, v] of pairs) h.add(`${Buffer.from(typeof k === 'string' ? utf8(k) : k)}/${await cidForCbor(v)}`)
  const meta = { $type: 'atproto-space-repo', ver: 1, repo: USER, space: SPACE, rev: REV, data: digest ?? h.digest(), ...over }
  for (const k of Object.keys(meta)) if (meta[k] === undefined) delete meta[k]
  return archive(metaBytes ?? meta, pairs.map(([k, v]) => pair(k, v)), tail)
}
const repos = []
async function a(name, bytes) {
  const v = await verdict(async () => { const r = await readRepoStar([bytes]); const records = []; for await (const x of r.records) records.push({ collection: x.collection, rkey: x.rkey, cid: x.cid.toString() }); return { commit: { ...r.commit, data: hex(r.commit.data) }, records: records.length > 5 ? records.length : records } })
  repos.push({ name, ...show(bytes), ...v })
}
const P = (s) => 'com.example.post/' + s
await a('no records', await repo([]))
await a('two records', await repo([[P('a'), R], [P('b'), R]]))
{ // the reference's own writer gives the same bytes
  const h = new LtHash(); const cid = await cidForCbor(R); h.add(P('a') + '/' + cid)
  const theirs = await all(writeRepoStar({ ver: 1, repo: USER, space: SPACE, rev: REV, data: h.digest() }, [{ collection: 'com.example.post', rkey: 'a', bytes: R }]))
  if (hex(theirs) !== hex(await repo([[P('a'), R]]))) throw new Error('writer differs')
}
await a('collections in byte order, not by length', await repo([['com.example.a.b/x', R], ['com.example.aa/x', R]]))
await a('"." sorts before "/": a longer collection comes first', await repo([['com.example.a.b/x', R], ['com.example.a/x', R]]))
await a('and the other way is refused', await repo([['com.example.a/x', R], ['com.example.a.b/x', R]]))
await a('upper case before lower', await repo([[P('B'), R], [P('a'), R]]))
await a('a field more in the metadata', await repo([], { extra: 1 }))
await a('data of 31 bytes', await repo([], { data: new Uint8Array(31) }))
await a('ver 2', await repo([], { ver: 2 }))
await a('ver as text', await repo([], { ver: '1' }))
await a('no repo', await repo([], { repo: undefined }))
await a('repo is a handle', await repo([], { repo: 'alice.example.com' }))
await a('space is a record URI', await repo([], { space: `${SPACE}/${USER}/com.example.post/a` }))
await a('space has a fragment', await repo([], { space: SPACE + '#/x' }))
await a('rev is not a TID', await repo([], { rev: 'abc' }))
await a('no data', await repo([], { data: undefined }))
await a('data as text', await repo([], { data: 'x' }))
await a('another $type', await repo([], { $type: 'atproto-space-meta' }))
await a('keys out of order', await repo([[P('b'), R], [P('a'), R]]))
await a('a key twice', await repo([[P('a'), R], [P('a'), R]]))
await a('another digest', await repo([[P('a'), R]], {}, { digest: new Uint8Array(32) }))
await a('a record left out', await repo([], { data: (() => new LtHash().add('x').digest())() }))
await a('no slash in a key', await repo([['com.example.post', R]]))
await a('two slashes in a key', await repo([[P('a/b'), R]]))
await a('slash in front', await repo([['/' + P('a'), R]]))
await a('collection is not an NSID', await repo([['example/a', R]]))
await a('rkey is ..', await repo([[P('..'), R]]))
await a('empty rkey', await repo([[P(''), R]]))
await a('empty key', await repo([['', R]]))
await a('key starts with a byte order mark', await (async () => { const k = cat([0xef, 0xbb, 0xbf], P('a')); const h = new LtHash().add(P('a') + '/' + await cidForCbor(R)); return repo([[k, R]], {}, { digest: h.digest() }) })())
await a('key is not UTF-8', await repo([[cat(P('a'), [0xff]), R]]))
await a('record is not a map', await repo([[P('a'), encode([1])]]))
await a('record is a CID link', await repo([[P('a'), encode(await cidForCbor(R))]]))
await a('record with no $type', await repo([[P('a'), encode({ a: 1 })]]))
await a('empty record map', await repo([[P('a'), encode({})]]))
await a('empty value', await repo([[P('a'), new Uint8Array(0)]]))
await a('record with two CBOR items', await repo([[P('a'), cat(R, [0xf6])]]))
const cb = (s) => unhex(s)
await a('map keys not in order (b, a)', await repo([[P('a'), cb('a2616201616101')]]))
await a('map keys in plain byte order, longer first (aa, b)', await repo([[P('a'), cb('a262616101616201')]]))
await a('map key twice', await repo([[P('a'), cb('a2616101616101')]]))
await a('integer not in its shortest form', await repo([[P('a'), cb('a161611801')]]))
await a('length not in its shortest form', await repo([[P('a'), cb('a1780161' + '01')]]))
await a('indefinite length map', await repo([[P('a'), cb('bf616101ff')]]))
await a('a float 1.5 in 64 bits', await repo([[P('a'), cb('a16161fb3ff8000000000000')]]))
await a('a float 1.0 in 64 bits', await repo([[P('a'), cb('a16161fb3ff0000000000000')]]))
await a('a float in 16 bits', await repo([[P('a'), cb('a16161f93e00')]]))
await a('NaN', await repo([[P('a'), cb('a16161fb7ff8000000000000')]]))
await a('undefined', await repo([[P('a'), cb('a16161f7')]]))
await a('integer above 2^53', await repo([[P('a'), cb('a161611b0020000000000001')]]))
await a('integer 2^53 - 1', await repo([[P('a'), cb('a161611b001fffffffffffff')]]))
await a('tag 0', await repo([[P('a'), cb('a16161c0613a')]]))
await a('integer map key', await repo([[P('a'), cb('a10101')]]))
await a('text that is not UTF-8', await repo([[P('a'), cb('a1616161ff')]]))
await a('nested 40 deep', await repo([[P('a'), cat(cb('a16161'), new Uint8Array(40).fill(0x81), [1])]]))
await a('nested 300 deep', await repo([[P('a'), cat(cb('a16161'), new Uint8Array(300).fill(0x81), [1])]]))
await a('key at 4096 bytes is over what an NSID and rkey can be', await repo([[P('a'.repeat(4096 - 17)), R]]))
await a('key at 4097 bytes', await repo([[P('a'.repeat(4097 - 17)), R]]))
const big = (n) => encode({ a: new Uint8Array(n - 8) })
if (big(1048576).length !== 1048576) throw new Error('size ' + big(1048576).length)
await a('record of 1,048,576 bytes', await repo([[P('a'), big(1048576)]]))
await a('record of 1,048,577 bytes', await repo([[P('a'), big(1048577)]]))
await a('metadata of over 65,536 bytes', await repo([], { x: 'x'.repeat(65536) }))
await a('no end byte', await repo([[P('a'), R]], {}, { tail: [] }))
await a('bytes after the end', await repo([[P('a'), R]], {}, { tail: [0, 0] }))
await a('control byte 2', await repo([[P('a'), R]], {}, { tail: [2] }))
await a('metadata with keys out of order', await repo([], {}, { metaBytes: cat([0xa6], ...['$type', 'ver', 'repo', 'space', 'rev', 'data'].map((k) => cat(encode(k), encode({ $type: 'atproto-space-repo', ver: 1, repo: USER, space: SPACE, rev: REV, data: new LtHash().digest() }[k])))) }))

// ---- atproto-space-meta ----
const metas = [], D = new LtHash().digest()
const W = encode({ repoRev: REV, data: D, spaceRev: REV }), POL = encode({ $type: 'com.atproto.memberspace.policy', publicRead: false }), VAL = encode({ a: 1 })
const mt = (over) => { const m = { $type: 'atproto-space-meta', ver: 1, space: SPACE, ...over }; for (const k of Object.keys(m)) if (m[k] === undefined) delete m[k]; return m }
async function m(name, pairs, over) {
  const bytes = archive(mt(over), pairs.map(([k, v]) => pair(k, v)))
  const v = await verdict(async () => { const r = await readSpaceMetaStar([bytes]); return { space: r.space, policy: hex(encode(r.policy)), policyState: r.policyState.map((p) => p.key), writers: r.writers.map((w) => ({ ...w, data: hex(w.data) })) } })
  metas.push({ name, ...show(bytes), ...v })
}
const PS = 'com.atproto.memberspace.member/', WR = 'writer/'
await m('policy alone', [['policy', POL]])
await m('all three sections', [['policy', POL], [PS + 'did:plc:aaa', VAL], [PS + 'did:plc:bbb', VAL], [WR + USER, W], [WR + AUTHORITY, W]])
{ const theirs = await all(writeSpaceMetaStar({ space: SPACE, policy: { a: 1 }, policyState: [{ key: PS + 'b', value: { a: 1 } }, { key: PS + 'a', value: { a: 1 } }], writers: [{ did: USER, repoRev: REV, data: D, spaceRev: REV }] }))
  if (hex(theirs) !== hex(archive(mt(), [pair('policy', VAL), pair(PS + 'a', VAL), pair(PS + 'b', VAL), pair(WR + USER, W)]))) throw new Error('writer differs') }
const W1 = WR + USER, W2 = WR + AUTHORITY // aaaabbbb… sorts before ewvi7…
await m('two writers in order', [['policy', POL], [W1, W], [W2, W]])
await m('nothing at all', [])
await m('no policy, but a writer', [[W1, W]])
await m('policy twice', [['policy', POL], ['policy', POL]])
await m('policy after its state', [[PS + 'a', VAL], ['policy', POL]])
await m('policy last', [[W1, W], ['policy', POL]])
await m('state after the writers', [['policy', POL], [W1, W], [PS + 'a', VAL]])
await m('state out of order', [['policy', POL], [PS + 'b', VAL], [PS + 'a', VAL]])
await m('state key twice', [['policy', POL], [PS + 'a', VAL], [PS + 'a', VAL]])
await m('writers out of order', [['policy', POL], [W2, W], [W1, W]])
await m('state key that sorts after writer/ but comes before it', [['policy', POL], ['zzz/a', VAL], [W1, W]])
await m('state key with no slash', [['policy', POL], ['whatever', VAL]])
await m('empty state key', [['policy', POL], ['', VAL]])
await m('writer alone is a state key', [['policy', POL], ['writer', VAL]])
await m('writer/ with no DID', [['policy', POL], [WR, W]])
await m('writer/ with a handle', [['policy', POL], [WR + 'alice.example.com', W]])
await m('writer with %3A for the colons', [['policy', POL], [WR + USER.replaceAll(':', '%3A'), W]])
await m('writer has a field more', [['policy', POL], [W1, encode({ repoRev: REV, data: D, spaceRev: REV, x: 1 })]])
await m('writer has no data', [['policy', POL], [W1, encode({ repoRev: REV, spaceRev: REV })]])
await m('writer repoRev is not a TID', [['policy', POL], [W1, encode({ repoRev: 'x', data: D, spaceRev: REV })]])
await m('writer has empty data', [['policy', POL], [W1, encode({ repoRev: REV, data: new Uint8Array(0), spaceRev: REV })]])
await m('policy is not a map', [['policy', encode(1)]])
await m('policy is not CBOR', [['policy', cb('ff')]])
await m('policy is empty', [['policy', new Uint8Array(0)]])
await m('policy with its keys out of order', [['policy', cb('a2616201616101')]])
await m('ver 2', [['policy', POL]], { ver: 2 })
await m('no ver', [['policy', POL]], { ver: undefined })
await m('no space', [['policy', POL]], { space: undefined })
await m('space has a fragment', [['policy', POL]], { space: SPACE + '#/x' })
await m('a field more in the metadata', [['policy', POL]], { x: 1 })
await m('$type of a repo', [['policy', POL]], { $type: 'atproto-space-repo' })
save('star', 'STAR archives in hex: the framing alone, then the two profiles as readRepoStar and readSpaceMetaStar take them. The first 56 framing cases are the fixtures of microcosm.blue/star, MIT or Apache-2.0, copied from packages/star/tests/interop.', { framing, repos, space_metas: metas })
