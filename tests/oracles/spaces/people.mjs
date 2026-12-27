// The people of a chapter and what they hold: accounts, their sessions,
// space credentials made and used by hand, and DIDs that are nobody's
// account, whose keys the test has. Test use only.
import { ECDH } from 'node:crypto'
import { P256Keypair, Secp256k1Keypair } from '@atproto/crypto'
import {
  createClientAttestation,
  createSpaceSigHeaders,
  encapsulate,
  formatMacRequest,
  verifyCommitMac,
  verifyRecordMac,
} from '@atproto/space'
import { jsonToLex } from '@atproto/lex-json'
import { parseCid } from '@atproto/lex-data'
import { clock, documents, play, world } from './scene.mjs'

// ── What the chapters write about ──
export const ROOM = 'test.solar.room'
export const NOTE = 'test.solar.note'
export const PHOTO = 'test.solar.photo'
export const PERSONAL = { $type: 'com.atproto.personalspace.policy' }
export const member = (more = {}) => ({ $type: 'com.atproto.memberspace.policy', ...more })
export const managed = (managingApp, more = {}) => ({ $type: 'com.atproto.managedspace.policy', managingApp, ...more })
export const note = (text) => ({ $type: NOTE, text })
export const spaceOf = (person, skey, type = ROOM) => `at:space/${person.did}/${type}/${skey}`

const ACTIONS = 'action=read&action=create&action=update&action=delete&manage=create&manage=update&manage=delete'
export const EVERYTHING = `atproto blob:*/* space:*?authority=*&collection=*&${ACTIONS}`

let count = 0
// A new account on a server, known by its part in the chapter, with an app
// let in that may do everything in spaces.
export const arrive = async (page, server, part, { scope = EVERYTHING } = {}) => {
  const person = await server.account(`${part.replaceAll(/\W/g, '').slice(0, 12)}${++count}`)
  page.know(person.did, part)
  page.know(person.handle, `${part}'s handle`)
  if (scope) person.app = await server.letIn(person, scope)
  return person
}

// ── Space credentials by hand ──
export const keyPair = () => P256Keypair.create()

export const delegation = async (person, space) =>
  (await person.app.get('com.atproto.space.getDelegationToken', { space })).json?.token

export const authorize = (server, body, headers) =>
  server.ask('POST', 'com.atproto.space.authorizeSpaceSync', { json: body, headers })

// A credential for a space, got as `person`, or as nobody.
export const credentialFor = async (host, space, person, more = {}) => {
  const key = await keyPair()
  const answer = await authorize(host, {
    space,
    credentialKey: key.did(),
    ...(person ? { delegationToken: await delegation(person, space) } : {}),
    ...more,
  })
  return { answer, key, space, token: answer.json?.credential, spaceRev: answer.json?.spaceRev }
}

export const signed = async ({ token, key }, audience) =>
  (await createSpaceSigHeaders({ authorization: `Atproto-Space-Credential ${token}`, audience, keypair: key })).headers

// Reads with a credential.
export const read = async (server, credential, audience, nsid, query, more = {}) =>
  server.ask('GET', `com.atproto.space.${nsid}`, {
    query: { space: credential.space, ...query },
    headers: { ...(await signed(credential, audience)), ...more },
  })

// Everybody who wrote in a space, as its host says.
export const writers = async (host, credential, query = {}) =>
  read(host, credential, credential.space.split('/')[1], 'listWriters', query)

// ── MACs by hand ──
const MACS = { commit: 'atproto-space-commit', record: 'atproto-space-record' }
export const kemKey = async (did) => {
  const document = await (await world.fetch(`https://plc.directory/${did}`)).json()
  const found = document.verificationMethod?.find(({ id }) => id.endsWith('#atproto_kem'))
  return found && `did:key:${found.publicKeyMultibase}`
}

// Asks for a MAC: the header, and what says whether an answer has it.
export const macFor = async (did, kind) => {
  const secret = await encapsulate(await kemKey(did))
  return {
    header: { 'accept-signature': formatMacRequest(MACS[kind], secret.keyShare) },
    good(answer) {
      const params = { ...secret, headers: new Headers(answer.headers) }
      if (kind === 'record') verifyRecordMac(answer.json.uri, parseCid(answer.json.cid), params)
      else verifyCommitMac(jsonToLex(answer.json.commit), params)
      return true
    },
  }
}

// ── DIDs without an account ──
// A DID whose keys the test holds, with a server of its own that the test
// plays. `answer` as in `play`.
export const stray = async (page, part, answer = () => [200, {}], { services = {}, curve = Secp256k1Keypair } = {}) => {
  const key = await curve.create({ exportable: true })
  const kem = await P256Keypair.create()
  const letters = 'abcdefghijklmnopqrstuvwxyz234567'
  const did = `did:plc:${Array.from({ length: 24 }, () => letters[Math.floor(Math.random() * 32)]).join('')}`
  const host = `pds.${part.replaceAll(/\W/g, '-')}-${++count}.test`
  page.know(did, part)
  page.know(host, `${part}'s server`)
  const known = (id, one) => ({ id: `${did}#${id}`, type: 'Multikey', controller: did, publicKeyMultibase: one.did().slice(8) })
  documents.set(did, {
    '@context': ['https://www.w3.org/ns/did/v1', 'https://w3id.org/security/multikey/v1'],
    id: did,
    alsoKnownAs: [`at://${host}`],
    verificationMethod: [known('atproto', key), known('atproto_kem', kem)],
    service: [
      { id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: `https://${host}` },
      ...Object.entries(services).map(([id, serviceEndpoint]) => ({ id: `#${id}`, type: 'TestService', serviceEndpoint })),
    ],
  })
  return { did, key, kem, host, heard: play(host, answer) }
}

const encoded = (value) => Buffer.from(JSON.stringify(value)).toString('base64url')
// A token with anything in it, signed with a key.
export const jwt = async (key, header, payload) => {
  const body = `${encoded({ alg: key.jwtAlg, ...header })}.${encoded(payload)}`
  return `${body}.${Buffer.from(await key.sign(Buffer.from(body))).toString('base64url')}`
}

let serial = 0
const unique = () => `${process.pid.toString(16)}${Date.now().toString(16)}${(++serial).toString(16)}`

// What a server sends to prove for whom it asks.
export const serviceToken = (from, { aud, lxm, ...more }, header = {}) =>
  jwt(from.key, { typ: 'JWT', ...header }, {
    iss: from.did,
    aud,
    lxm,
    iat: clock.seconds(),
    exp: clock.seconds() + 60,
    jti: unique(),
    ...more,
  })

export const delegationToken = (from, space, more = {}, header = {}) =>
  jwt(from.key, { typ: 'atproto-space-delegation+jwt', kid: '#atproto', ...header }, {
    iss: from.did,
    sub: space,
    aud: `${space.split('/')[1]}#atproto_pds`,
    iat: clock.seconds(),
    exp: clock.seconds() + 60,
    jti: unique(),
    ...more,
  })

export const credentialToken = (from, space, holder, more = {}, header = {}) =>
  jwt(from.key, { typ: 'atproto-space-credential+jwt', kid: '#atproto', ...header }, {
    iss: from.did,
    sub: space,
    cnf: { kid: holder.did() },
    iat: clock.seconds(),
    exp: clock.seconds() + 600,
    jti: unique(),
    ...more,
  })

const jwkOf = (key) => {
  const point = ECDH.convertKey(key.publicKeyBytes(), 'prime256v1', undefined, undefined, 'uncompressed')
  return { kty: 'EC', crv: 'P-256', x: point.subarray(1, 33).toString('base64url'), y: point.subarray(33).toString('base64url') }
}

// An app that can prove what it is: a client document and its key, at a name.
// That ends in .internal, which nobody can have either: neither server lets
// anybody sign in to an app under .test, and Solar PDS holds an attestation to
// the same rule. The reference goes to nothing under example.com or its like.
export const app = async (page, label) => {
  const key = await P256Keypair.create({ exportable: true })
  const host = `${label}-${++count}.apps.internal`
  const id = `https://${host}/client.json`
  page.know(id, label)
  world.json(id, {
    client_id: id,
    client_name: label,
    client_uri: `https://${host}`,
    redirect_uris: [`https://${host}/callback`],
    scope: 'atproto',
    grant_types: ['authorization_code', 'refresh_token'],
    response_types: ['code'],
    application_type: 'web',
    token_endpoint_auth_method: 'private_key_jwt',
    token_endpoint_auth_signing_alg: 'ES256',
    dpop_bound_access_tokens: true,
    jwks: { keys: [{ ...jwkOf(key), kid: 'one', alg: 'ES256', use: 'sig' }] },
  })
  return { id, key, attest: (aud, more = {}) => createClientAttestation({ clientId: id, aud, kid: 'one', keypair: key, ...more }) }
}
