// How Node hands several header lines of one name to the reference, over a real socket; and how a browser-style Headers object joins them.
import { createServer } from 'node:http'
import { connect } from 'node:net'
import { save } from './lib.mjs'
const cases = []
const server = createServer((req, res) => { seen = { headers: req.headers }; res.end() })
let seen
await new Promise((r) => server.listen(0, '127.0.0.1', r))
const ask = (lines) => new Promise((resolve) => {
  seen = undefined
  const s = connect(server.address().port, '127.0.0.1'); let out = ''
  s.on('data', (d) => (out += d)); s.on('close', () => resolve({ status: out.split(' ')[1], ...seen })); s.on('error', () => {})
  s.end(['GET / HTTP/1.1', 'Host: x', 'Connection: close', ...lines, '', ''].join('\r\n'), 'latin1')
})
for (const [name, lines, key] of [
  ['authorization twice: the first is kept', ['Authorization: A 1', 'Authorization: A 2'], 'authorization'],
  ['atproto-space-audience twice: joined', ['Atproto-Space-Audience: did:plc:a', 'Atproto-Space-Audience: did:plc:b'], 'atproto-space-audience'],
  ['signature-input twice: joined', ['Signature-Input: a=1', 'signature-input: b=2'], 'signature-input'],
  ['signature twice: joined', ['Signature: a=:AAAA:', 'SIGNATURE: b=:AAAA:'], 'signature'],
  ['accept-signature twice: joined', ['Accept-Signature: a=()', 'Accept-Signature: b=()'], 'accept-signature'],
  ['the second is empty', ['Signature-Input: a=1', 'Signature-Input:'], 'signature-input'],
  ['the first is empty', ['Signature-Input:', 'Signature-Input: a=1'], 'signature-input'],
  ['white space around a value', ['Signature-Input: \t a=1 \t '], 'signature-input'],
  ['authorization with two spaces inside', ['Authorization: A  1'], 'authorization'],
  ['a line folded', ['Signature-Input: a=1,', '  b=2'], 'signature-input'],
  ['bytes over ASCII, UTF-8', ['Signature-Input: a="\u00c3\u00a9"'], 'signature-input'],
  ['empty', ['Accept-Signature:'], 'accept-signature'],
]) { const r = await ask(lines); cases.push({ name, lines, status: r.status, reaches_handler: !!r.headers, value: r.headers?.[key] }) }
server.close()
save('http-joining', 'Node ' + process.version + ' http: request lines sent raw, and the value the reference then reads.', { cases })
console.log(cases.map((c) => `${c.status} ${c.name}: ${JSON.stringify(c.value)}`).join('\n'))
