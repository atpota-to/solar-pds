import { blake3 } from '@noble/hashes/blake3'
import { LtHash } from '@atproto/space'
import { hex, utf8, save } from './lib.mjs'

const CID = 'bafyreiclp443lavogvhj3d2ob2cxbfuscni2k5jk7bebjzg7khl3esabwq'
const longest = 'a.'.repeat(126) + 'b'.repeat(2) + '.' + 'c'.repeat(62) // 317
const elements = ['', 'a', 'one', 'two', `com.example.post/3kbcq3p7ad400/${CID}`,
  'x'.repeat(63), 'x'.repeat(64), 'x'.repeat(65), 'x'.repeat(127), 'x'.repeat(128), 'x'.repeat(129),
  `${longest}/${'r'.repeat(512)}/${CID}`, 'x'.repeat(1023), 'x'.repeat(1024), 'x'.repeat(1025), 'x'.repeat(2049)]
const expand = elements.map((element) => {
  const out = blake3(utf8(element), { dkLen: 2048 })
  return { element, bytes: utf8(element).length, xof_2048: hex(out), first_lanes: [out[0] | (out[1] << 8), out[2] | (out[3] << 8)] }
})

const states = []
const step = (name, h, extra = {}) => states.push({ name, ...extra, digest: hex(h.digest()), state: hex(h.state()), empty: h.isEmpty() })
let h = new LtHash()
step('empty', h, { ops: [] })
h = new LtHash().add('one').add('two')
step('add one, two', h, { ops: [['add', 'one'], ['add', 'two']] })
h = new LtHash().add('two').add('one')
step('add two, one: the same', h, { ops: [['add', 'two'], ['add', 'one']] })
h = new LtHash().add('one').add('one')
step('one twice is not empty and not one', h, { ops: [['add', 'one'], ['add', 'one']] })
h = new LtHash().add('one').add('two').remove('two')
step('add one, two, take two away: one alone', h, { ops: [['add', 'one'], ['add', 'two'], ['remove', 'two']] })
h = new LtHash().remove('one')
step('take one from nothing: lanes wrap', h, { ops: [['remove', 'one']] })
h = new LtHash().remove('one').add('one')
step('and put it back: empty', h, { ops: [['remove', 'one'], ['add', 'one']] })
const many = []
h = new LtHash()
for (let i = 0; i < 1000; i++) { const e = `com.example.post/${String(i).padStart(4, '0')}/${CID}`; h.add(e); many.push(['add', e]) }
step('1000 records', h, { ops: 'com.example.post/%04d/' + CID + ' for 0 to 999' })

const badState = []
for (const n of [0, 1, 2047, 2049, 4096]) {
  let r; try { new LtHash(new Uint8Array(n)); r = { accepted: true } } catch (e) { r = { accepted: false, error: e.constructor.name, message: e.message } }
  badState.push({ length: n, ...r })
}
save('lthash', 'BLAKE3 XOF expansion to 2048 bytes, and LtHash states with their SHA-256 digests. All hex.', { expand, states, bad_state: badState })
