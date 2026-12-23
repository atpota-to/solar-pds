import { createPrivateKey, sign as nodeSign } from 'node:crypto'
import { createSpaceCredential, createSpaceSig, createSpaceSigHeaders, verifyCredentialSig } from '@atproto/space'
import { AUTHORITY, SEEDS, SPACE, USER, b64, hex, keys, save, unhex, utf8, verdict } from './lib.mjs'

const holder = keys.holderP256, kid = holder.did()
// The jti is random in the reference, so this credential was made once and is pasted in.
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
const jwtFile = new URL('./credential.jwt', import.meta.url)
if (!existsSync(jwtFile)) writeFileSync(jwtFile, await createSpaceCredential({ iss: AUTHORITY, sub: SPACE, keyId: kid, keypair: keys.authorityK256 }))
const jwt = readFileSync(jwtFile, 'utf8')
const authorization = `Atproto-Space-Credential ${jwt}`, audience = USER
const { headers: H } = await createSpaceSigHeaders({ authorization, audience, keypair: holder })
const baseOf = (auth, aud, params) => `"authorization": ${auth.trim()}\n"atproto-space-audience": ${aud.trim()}\n"@signature-params": ${params}`
const C = '("authorization" "atproto-space-audience")', T = ';tag="atproto-space-credential"'
{ // the base written out here is the one the reference signed
  const s = await holder.sign(utf8(baseOf(authorization, audience, C + T)))
  if (H.signature !== `sig=:${b64(s)}:`) throw new Error('base differs')
}
const signed = async (params, o = {}) => b64(await (o.key ?? holder).sign(utf8(baseOf(o.auth ?? authorization, o.aud ?? audience, params))))
const N = 0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551n
const flipS = (b) => { const s = Buffer.from(b, 'base64'); const v = N - BigInt('0x' + s.subarray(32).toString('hex')); return Buffer.concat([s.subarray(0, 32), Buffer.from(v.toString(16).padStart(64, '0'), 'hex')]).toString('base64') }
const der = (b) => { const s = Buffer.from(b, 'base64'); const i = (x) => { let y = x; while (y.length > 1 && y[0] === 0 && !(y[1] & 128)) y = y.subarray(1); if (y[0] & 128) y = Buffer.concat([Buffer.of(0), y]); return Buffer.concat([Buffer.of(2, y.length), y]) }; const body = Buffer.concat([i(s.subarray(0, 32)), i(s.subarray(32))]); return Buffer.concat([Buffer.of(0x30, body.length), body]).toString('base64') }

const cases = []
/** `params` is what goes after `sig=`; `canonical` what the signature is made over, if not the same. */
async function c(name, { input, sig, params, canonical, signature, headers = {}, kid: k = kid, ...o } = {}) {
  const p = params ?? C + T
  const b = sig ?? await signed(canonical ?? p, o)
  const h = { authorization: o.auth ?? authorization, 'atproto-space-audience': o.aud ?? audience, 'signature-input': input ?? `sig=${p}`, signature: signature ?? `sig=:${b}:`, ...headers }
  for (const key of Object.keys(h)) if (h[key] === undefined) delete h[key]
  const v = await verdict(() => verifyCredentialSig(h, k))
  delete v.value
  cases.push({ name, headers: h, cnf_kid: k, signed_params: canonical ?? p, ...v })
}
const good = await signed(C + T)
await c('as the reference makes it', { sig: good })
await c('high S', { sig: flipS(good) })
await c('another label', { input: `x*-_.9=${C + T}`, signature: `x*-_.9=:${good}:` })
await c('alg named', { params: `${C};alg="ecdsa-p256-sha256"${T}` })
await c('keyid named', { params: `${C};keyid="${kid}"${T}` })
await c('created and expires, long past', { params: `${C};created=1;expires=2${T}` })
await c('created far ahead, nonce', { params: `${C};created=9999999999;nonce="abc"${T}` })
await c('unknown parameter', { params: `${C};foo;bar=?0;baz=tok${T}` })
await c('tag first, then created', { params: `${C}${T};created=5` })
await c('spaces that go in canonical form', { params: `(  "authorization"   "atproto-space-audience"  );  tag="atproto-space-credential"`, canonical: C + T })
await c('spaces kept in what is signed', { params: `( "authorization" "atproto-space-audience" )${T}` })
await c('created=007 signed as 7', { params: `${C};created=007${T}`, canonical: `${C};created=7${T}` })
await c('created=007 signed as written', { params: `${C};created=007${T}` })
await c('x=1.0 signed as 1.0, as RFC 9651 has it', { params: `${C};x=1.0${T}` })
await c('x=1.0 signed as 1, as the reference writes it', { params: `${C};x=1.0${T}`, canonical: `${C};x=1${T}` })
await c('x=1.50 signed as 1.5', { params: `${C};x=1.50${T}`, canonical: `${C};x=1.5${T}` })
await c('flag=?1 signed as flag', { params: `${C};flag=?1${T}`, canonical: `${C};flag${T}` })
await c('tag twice, the last one right', { params: `${C};tag="x";created=1${T}`, canonical: `${C};tag="atproto-space-credential";created=1` })
await c('tag twice, the last one wrong', { params: `${C}${T};tag="x"`, canonical: `${C};tag="x"` })
await c('byte sequence parameter without padding, signed with it', { params: `${C};n=:YQ:${T}`, canonical: `${C};n=:YQ==:${T}` })
await c('byte sequence parameter without padding, signed as written', { params: `${C};n=:YQ:${T}` })
await c('a date parameter (RFC 9651)', { params: `${C};created=@5${T}` })
await c('a display string parameter (RFC 9651)', { params: `${C};x=%"a"${T}` })
await c('another signature first', { input: `a=("@method");tag="other", sig=${C + T}`, signature: `a=:AAAA:, sig=:${good}:` })
await c('another signature that is not an inner list', { input: `a=1, sig=${C + T}`, signature: `sig=:${good}:` })
await c('another signature with a broken value of its own', { input: `a=("@method");tag="other", sig=${C + T}`, signature: `a="x", sig=:${good}:` })
await c('another signature whose base64 is short', { input: `a=("@method");tag="other", sig=${C + T}`, signature: `a=:A:, sig=:${good}:` })
await c('another signature that does not parse', { input: `a=("@method" ;tag="other", sig=${C + T}`, signature: `sig=:${good}:` })
await c('label given twice in Signature-Input, the last one right', { input: `sig=("@method");tag="other", sig=${C + T}`, sig: good })
await c('label given twice in Signature, the last one right', { signature: `sig=:AAAA:, sig=:${good}:` })
await c('label given twice in Signature, the last one wrong', { signature: `sig=:${good}:, sig=:AAAA:` })
await c('signature without base64 padding', { sig: good.replace(/=+$/, '') })
await c('white space around the values', { headers: { authorization: `  ${authorization} `, 'atproto-space-audience': ` ${audience}\t` } })
await c('two audiences on one line, signed so', { aud: `${audience}, ${audience}` })
await c('authorization scheme in lower case, signed so', { auth: authorization.toLowerCase().slice(0, 24) + authorization.slice(24) })
await c('signature for the scheme in the usual case', { sig: good, auth: authorization.toLowerCase().slice(0, 24) + authorization.slice(24) })
// Refused.
await c('no authorization', { headers: { authorization: undefined } })
await c('empty authorization', { headers: { authorization: '' } })
await c('no audience', { headers: { 'atproto-space-audience': undefined } })
await c('no Signature-Input', { headers: { 'signature-input': undefined } })
await c('no Signature', { headers: { signature: undefined } })
await c('empty Signature-Input', { input: '' })
await c('two signatures with the tag', { input: `sig=${C + T}, b=${C + T}`, signature: `sig=:${good}:, b=:${good}:` })
await c('no tag', { params: C })
await c('another tag', { params: `${C};tag="atproto-space-commit"` })
await c('tag in other case', { params: `${C};tag="Atproto-Space-Credential"` })
await c('tag as a token', { params: `${C};tag=atproto-space-credential` })
await c('components the other way round', { params: `("atproto-space-audience" "authorization")${T}` })
await c('one component', { params: `("authorization")${T}` })
await c('one component more', { params: `("authorization" "atproto-space-audience" "@method")${T}` })
await c('component with a parameter', { params: `("authorization";sf "atproto-space-audience")${T}` })
await c('component in upper case', { params: `("Authorization" "atproto-space-audience")${T}` })
await c('component as a token', { params: `(authorization atproto-space-audience)${T}` })
await c('another alg', { params: `${C};alg="ecdsa-p384-sha384"${T}` })
await c('alg as a token', { params: `${C};alg=ecdsa-p256-sha256${T}` })
await c('alg in upper case', { params: `${C};alg="ECDSA-P256-SHA256"${T}` })
await c('another keyid', { params: `${C};keyid="${keys.otherP256.did()}"${T}` })
await c('keyid as cnf.kid without did:key:', { params: `${C};keyid="${kid.slice(8)}"${T}` })
await c('signed by another key', { key: keys.otherP256 })
await c('for another audience', { sig: good, headers: { 'atproto-space-audience': AUTHORITY } })
await c('for another credential', { sig: good, headers: { authorization: authorization.slice(0, -2) + 'AA' } })
await c('DER signature', { sig: der(good) })
await c('63 bytes', { sig: b64(Buffer.from(good, 'base64').subarray(0, 63)) })
await c('65 bytes', { sig: b64(Buffer.concat([Buffer.from(good, 'base64'), Buffer.of(0)])) })
await c('r and s are zero', { sig: b64(new Uint8Array(64)) })
await c('base64url', { sig: good.replaceAll('+', '-').replaceAll('/', '_') })
await c('signature is a string', { signature: `sig="${good}"` })
await c('signature is a token', { signature: `sig=abc` })
await c('signature has a parameter', { signature: `sig=:${good}:;a=1` })
await c('signature in an inner list', { signature: `sig=(:${good}:)` })
await c('signature under another label', { signature: `b=:${good}:` })
await c('one base64 character', { signature: `sig=:a:` })
await c('five base64 characters', { signature: `sig=:YWJjZ:` })
await c('padding in the middle', { signature: `sig=:YQ==YQ==:` })
await c('only padding', { signature: `sig=:====:` })
await c('empty byte sequence', { signature: `sig=::` })
await c('label in upper case', { input: `Sig=${C + T}`, signature: `Sig=:${good}:` })
await c('space before the semicolon', { params: `${C} ${T}`, canonical: C + T })
await c('space around the equals sign', { input: `sig =${C + T}`, sig: good })
await c('tab between components', { params: `("authorization"\t"atproto-space-audience")${T}`, canonical: C + T })
await c('comma at the end', { input: `sig=${C + T},`, sig: good })
await c('tab in front', { input: `\tsig=${C + T}`, sig: good })
await c('space in front and behind', { input: `  sig=${C + T}  `, sig: good })
await c('tab behind', { input: `sig=${C + T}\t`, sig: good })
await c('cnf.kid on K-256', { kid: keys.userK256.did(), key: keys.userK256 })
await c('header given as an array', { headers: { signature: [`sig=:${good}:`] } })

const example = { credential: jwt, holder_private: hex(SEEDS.holderP256), headers: H, signature_base: baseOf(authorization, audience, C + T), signature_base_hex: hex(utf8(baseOf(authorization, audience, C + T))) }
save('credential-signature', 'verifyCredentialSig(headers, cnf.kid): the HTTP message signature on a request that carries a space credential. Header names are in lower case, as Node gives them. signed_params is what the signature was made over.', { example, cases })
