import { createHmac } from 'node:crypto'
import { cidForCbor, parseCid } from '@atproto/lex-data'
import { COMMIT_MAC_PROFILE, LtHash, RECORD_MAC_PROFILE, createCommitMacHeaders, createRecordMacHeaders, decapsulate, formatMacRequest, parseMacRequest, verifyCommitMac, verifyRecordMac } from '@atproto/space'
import { REV, SPACE, USER, b64, hex, keys, save, unhex, utf8, verdict } from './lib.mjs'

const share = keys.ephemeralP256.did(), secret = decapsulate(keys.kemP256, share)
const CP = '("atproto-space-commit";sf)', RP = '("atproto-space-record";sf)'
const T = ';tag="atproto-space-commit"', K = `;keyid="${share}"`
const good = formatMacRequest(COMMIT_MAC_PROFILE, share)

// ---- Accept-Signature, as the host reads it ----
const requests = []
async function r(name, value, profile = COMMIT_MAC_PROFILE) {
  const v = await verdict(() => parseMacRequest(value, profile))
  const out = { name, profile, accept_signature: value === undefined ? null : value, ...v }
  if (v.accepted) { out.found = v.value !== undefined; out.value = v.value }
  // Whether the key share then decapsulates: the PDS answers InvalidSpaceMac to either failure.
  if (v.value) { const d = await verdict(() => decapsulate(keys.kemP256, v.value.keyShare)); out.usable = d.accepted; if (!d.accepted) out.key_error = `${d.error}: ${d.message}` }
  requests.push(out)
}
await r('as the reference makes it', good)
await r('for a record', formatMacRequest(RECORD_MAC_PROFILE, share), RECORD_MAC_PROFILE)
await r('no header', undefined)
await r('empty header', '')
await r('the other profile only', good, RECORD_MAC_PROFILE)
await r('both profiles', `${good}, r=${RP}${K};tag="atproto-space-record"`)
await r('both profiles, for the record', `${good}, r=${RP}${K};tag="atproto-space-record"`, RECORD_MAC_PROFILE)
await r('a request for another tag that is nonsense for us', `x=("@method" "@path");created;keyid="k";tag="web", ${good}`)
await r('tag before keyid', `mac=${CP}${T}${K}`)
await r('alg named', `mac=${CP}${K};alg="hmac-sha256"${T}`)
await r('extra spaces', `  mac=(  "atproto-space-commit";  sf  );  keyid="${share}";  tag="atproto-space-commit"  `)
await r('sf=?1', `mac=("atproto-space-commit";sf=?1)${K}${T}`)
await r('odd label', `*a.b-c_1=${CP}${K}${T}`)
await r('keyid twice, the last one right', `mac=${CP};keyid="did:key:zBad"${K}${T}`)
await r('label twice: the first is gone', `mac=${CP}${K}${T}, mac=("@method");tag="other"`)
await r('keyid that is a DID but not a key', `mac=${CP};keyid="did:plc:ewvi7nxzyoun6zhxrhs64oiz"${T}`)
await r('keyid on K-256', `mac=${CP};keyid="${keys.userK256.did()}"${T}`)
await r('keyid as a token', `mac=${CP};keyid=abc${T}`)
await r('no keyid', `mac=${CP}${T}`)
await r('keyid is not a DID', `mac=${CP};keyid="abc"${T}`)
await r('keyid is a bare multikey', `mac=${CP};keyid="${share.slice(8)}"${T}`)
await r('no tag', `mac=${CP}${K}`)
await r('tag as a token', `mac=${CP}${K};tag=atproto-space-commit`)
await r('created', `mac=${CP};created=1${K}${T}`)
await r('created with no value', `mac=${CP};created${K}${T}`)
await r('expires', `mac=${CP};expires=1${K}${T}`)
await r('nonce', `mac=${CP};nonce="a"${K}${T}`)
await r('unknown parameter', `mac=${CP}${K}${T};foo`)
await r('another alg', `mac=${CP}${K};alg="hmac-sha512"${T}`)
await r('alg as a token', `mac=${CP}${K};alg=hmac-sha256${T}`)
await r('two with the tag', `a=${CP}${K}${T}, b=${CP}${K}${T}`)
await r('component without sf', `mac=("atproto-space-commit")${K}${T}`)
await r('sf=?0', `mac=("atproto-space-commit";sf=?0)${K}${T}`)
await r('component with sf and bs', `mac=("atproto-space-commit";sf;bs)${K}${T}`)
await r('component with key', `mac=("atproto-space-commit";key="data")${K}${T}`)
await r('two components', `mac=("atproto-space-commit";sf "@status")${K}${T}`)
await r('no components', `mac=()${K}${T}`)
await r('the record header under the commit tag', `mac=${RP}${K}${T}`)
await r('component in upper case', `mac=("Atproto-Space-Commit";sf)${K}${T}`)
await r('component as a token', `mac=(atproto-space-commit;sf)${K}${T}`)
await r('not an inner list', `mac="atproto-space-commit"${K}${T}`)
await r('does not parse', `mac=(`)
await r('a member that does not parse beside ours', `${good}, B=1`)
await r('comma at the end', `${good},`)
await r('unquoted keyid with colons (a token)', `mac=${CP};keyid=${share}${T}`)
await r('a date in another member', `x=@1, ${good}`)

// ---- The response ----
const h = new LtHash().add('com.example.post/3kbcq3p7ad400/bafyreiclp443lavogvhj3d2ob2cxbfuscni2k5jk7bebjzg7khl3esabwq')
const commit = { ver: 1, repo: USER, space: SPACE, rev: REV, data: h.digest() }
const uri = `${SPACE}/${USER}/com.example.post/3kbcq3p7ad400`
const cid = parseCid('bafyreiclp443lavogvhj3d2ob2cxbfuscni2k5jk7bebjzg7khl3esabwq')
const responses = []
function answer(name, profile, accept, make) {
  const request = parseMacRequest(accept, profile)
  const { headers } = make({ ...request, sharedSecret: secret })
  const covered = headers[profile === COMMIT_MAC_PROFILE ? 'atproto-space-commit' : 'atproto-space-record']
  const base = `"${profile}";sf: ${covered}\n"@signature-params": ${request.signatureParams}`
  const mac = createHmac('sha256', secret).update(base).digest()
  if (headers.signature !== `${request.label}=:${b64(mac)}:`) throw new Error('base differs')
  responses.push({ name, profile, accept_signature: accept, label: request.label, signature_params: request.signatureParams, base, headers })
}
const mk = (p) => createCommitMacHeaders(commit, p), mr = (p) => createRecordMacHeaders(uri, cid, p)
answer('commit', COMMIT_MAC_PROFILE, good, mk)
answer('record', RECORD_MAC_PROFILE, formatMacRequest(RECORD_MAC_PROFILE, share), mr)
answer('the label and the order asked for are kept, the spaces are not', COMMIT_MAC_PROFILE, ` q.1=( "atproto-space-commit";sf=?1 );tag="atproto-space-commit";  alg="hmac-sha256";keyid="${share}"`, mk)

// ---- As the syncer checks it ----
const checks = []
const enc = { keyShare: share, sharedSecret: secret }
const sign = (header, params, key = secret) => b64(createHmac('sha256', key).update(`"atproto-space-commit";sf: ${header}\n"@signature-params": ${params}`).digest())
const H = responses[0].headers, HV = H['atproto-space-commit'], P = `${CP}${K}${T}`
async function k(name, change = {}, want = commit) {
  const headers = { ...H, ...change }
  for (const key of Object.keys(headers)) if (headers[key] === undefined) delete headers[key]
  const v = await verdict(() => verifyCommitMac(want, { ...enc, headers: new Headers(headers) })); delete v.value
  checks.push({ name, headers, commit: { ...want, data: b64(want.data) }, ...v })
}
const again = (header, params = P, key) => ({ 'atproto-space-commit': header, 'signature-input': `mac=${params}`, signature: `mac=:${sign(header, params, key)}:` })
const spaced = HV.replaceAll(', ', '  ,\t'), short = HV.replace(/=+:$/, ':')
await k('as made')
await k('members with other white space between: covered in canonical form', { 'atproto-space-commit': spaced })
await k('keys in another order, and so signed', again(HV.split(', ').reverse().join(', ')))
await k('an extra key, signed', again(HV + ', extra=1'))
await k('ver has a parameter, signed', again(HV.replace('ver=1', 'ver=1;x')))
await k('created in the answer, signed', again(HV, `${CP};created=5${K}${T}`))
await k('no keyid in the answer, signed', again(HV, `${CP}${T}`))
await k('data without padding, signed as written', again(short))
await k('keys in another order, signature unchanged', { 'atproto-space-commit': HV.split(', ').reverse().join(', ') })
await k('another key secret', again(HV, P, Buffer.alloc(32)))
await k('another keyid in the answer', again(HV, `${CP};keyid="${keys.otherP256.did()}"${T}`))
await k('another alg', again(HV, `${P};alg="hmac-sha512"`))
await k('no covered header', { 'atproto-space-commit': undefined })
await k('no Signature', { signature: undefined })
await k('no Signature-Input', { 'signature-input': undefined })
await k('MAC cut to 16 bytes', { signature: `mac=:${b64(Buffer.from(H.signature.slice(5, -1), 'base64').subarray(0, 16))}:` })
await k('ver is a string, signed', again(HV.replace('ver=1', 'ver="1"')))
await k('ver is 2, signed', again(HV.replace('ver=1', 'ver=2')))
await k('rev missing, signed', again(HV.replace(/rev="[^"]*", /, '')))
await k('data is a string, signed', again(HV.replace(/data=:(.*):$/, 'data="$1"')))
await k('another commit in the body', {}, { ...commit, rev: '3mwcj3b6uak2g' })
await k('repo in other case, signed', again(HV.replace('did:plc', 'DID:plc')))
await k('data missing, signed', again(HV.replace(/, data=.*$/, '')))

const rchecks = []
for (const [name, u, c, change] of [
  ['as made', uri, cid, {}], ['another uri', uri + 'x', cid, {}],
  ['another cid', uri, parseCid('bafyreigbtj4x7ip5legnfznufuopl4sg4knzc2cof6duas4b3q2fy6swua'), {}],
  ['a commit MAC in its place', uri, cid, H],
]) {
  const headers = change === H ? H : { ...responses[1].headers, ...change }
  const v = await verdict(() => verifyRecordMac(u, c, { ...enc, headers: new Headers(headers) })); delete v.value
  rchecks.push({ name, uri: u, cid: c.toString(), headers, ...v })
}
save('mac', 'Accept-Signature as the host parses it (found: false is no request for this profile, which is not an error there); the headers of the answers with their signature bases; and what a syncer accepts. The shared secret is that of keys kemP256 and ephemeralP256, kem.json good[0].',
  { shared_secret: hex(secret), kem_private: '41'.repeat(32), commit: { ...commit, data: b64(commit.data), data_hex: hex(commit.data) }, record: { uri, cid: cid.toString() }, requests, responses, commit_checks: checks, record_checks: rchecks })
