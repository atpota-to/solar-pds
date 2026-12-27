// Writes tests/vectors/oauth/clients.json: what the reference's own code,
// @atproto/oauth-provider and @atproto/oauth-types, says of a table of client
// ids, redirect URIs, client documents, authorization requests and answers.
//
//   npm ci && node client-vectors.mjs
//   node client-vectors.mjs <a node_modules folder> [<file to write>]
//
// The first uses the version that comes with @atproto/pds here; the second,
// one put somewhere else. No network is used: where the reference would fetch
// a client's document or keys, it is handed them. Test use only.

import { readFileSync, writeFileSync } from 'node:fs'
import { fileURLToPath, pathToFileURL } from 'node:url'
import path from 'node:path'

const HERE = path.dirname(fileURLToPath(import.meta.url))
const modules = path.resolve(process.argv[2] ?? path.join(HERE, 'node_modules'))
const VECTORS = path.join(HERE, '../../vectors/oauth')
const out = process.argv[3] ?? path.join(VECTORS, 'clients.json')

// Most of what is wanted is not among what the packages export, so files are
// loaded by their path.
const load = (file) => import(pathToFileURL(path.join(modules, '@atproto', file)).href)
const version = (name) =>
  JSON.parse(readFileSync(path.join(modules, '@atproto', name, 'package.json'), 'utf8')).version

const types = await load('oauth-types/dist/index.js')
const { ClientManager } = await load('oauth-provider/dist/client/client-manager.js')
const { RequestManager } = await load('oauth-provider/dist/request/request-manager.js')
const { compareRedirectUri } = await load('oauth-provider/dist/lib/util/redirect-uri.js')
const { sendRedirect } = await load('oauth-provider/dist/router/assets/send-redirect.js')
const { buildMetadata } = await load('oauth-provider/dist/metadata/build-metadata.js')
const { buildErrorPayload } = await load('oauth-provider/dist/errors/error-parser.js')
const { isPARResponseError } = await load('oauth-provider/dist/types/par-response-error.js')

const server = buildMetadata('https://pds.example.com')

/** A cache that keeps nothing, so that each case is judged afresh. */
const noCache = { get: async () => undefined, set: async () => {}, del: async () => {} }

/** The reference's client manager, with `answer(url)` in place of a network. */
const manager = (answer) => {
  const fetch = async (request) =>
    new Response(answer(request.url), { headers: { 'content-type': 'application/json' } })
  const args = [server, {}, null, types.atprotoLoopbackClientMetadata, fetch, noCache, noCache]
  // In some versions a set of keys comes second. It is not used here.
  if (ClientManager.length === 4) args.splice(1, 0, undefined)
  return new ClientManager(...args)
}

/** What went wrong, as the reference would answer it. */
const refusal = (error) => {
  const payload = buildErrorPayload(error)
  return { error: payload.error, says: payload.error_description }
}
const attempt = async (run) => {
  try {
    return await run()
  } catch (error) {
    return refusal(error)
  }
}

/** What the server keeps of a client it accepted. */
const kept = (client) => ({
  ok: {
    redirect_uris: client.metadata.redirect_uris,
    scope: client.metadata.scope,
    refresh: client.metadata.grant_types.includes('refresh_token'),
    native: client.metadata.application_type === 'native',
    auth: client.metadata.token_endpoint_auth_method
  }
})

// Documents to start from.

const WEB_ID = 'https://app.acme.org/oauth-client-metadata.json'
const web = {
  client_id: WEB_ID,
  client_name: 'Acme',
  client_uri: 'https://app.acme.org',
  redirect_uris: ['https://app.acme.org/oauth/callback'],
  scope: 'atproto transition:generic',
  grant_types: ['authorization_code', 'refresh_token'],
  response_types: ['code'],
  token_endpoint_auth_method: 'none',
  application_type: 'web',
  dpop_bound_access_tokens: true
}
const native = { ...web, application_type: 'native', redirect_uris: ['org.acme.app:/callback'] }
// The public half of a key made for these files, and used for nothing else.
const KEY = {
  kty: 'EC',
  crv: 'P-256',
  x: 'be3Krdp6uQUXfsxzAS-xeTfBRHntB8d4l4T2W2a-dL8',
  y: 'd1VLMZgiGhkRYQQaSZvI1UHYBDX2CxKhJ3U7xOb2WY4',
  kid: 'k1',
  use: 'sig',
  alg: 'ES256'
}
const { alg: _alg, use: _use, ...BARE } = KEY
const { kid: _kid, ...NAMELESS } = KEY
const keyed = {
  ...web,
  token_endpoint_auth_method: 'private_key_jwt',
  token_endpoint_auth_signing_alg: 'ES256',
  jwks: { keys: [KEY] }
}
const RSA = { kty: 'RSA', kid: 'r1', alg: 'RS256', n: 'AQAB'.repeat(60), e: 'AQAB' }

/** What the reference makes of a document found at `id`. */
const judge = (id, document) =>
  attempt(async () =>
    kept(
      await manager((url) =>
        url.endsWith('/jwks.json') ? JSON.stringify({ keys: [KEY] }) : JSON.stringify(document)
      ).getClient(id)
    )
  )

// Client ids.

const CLIENT_IDS = [
  // Apps under development.
  'http://localhost',
  'http://localhost/',
  'http://localhost?',
  'http://localhost/?',
  'http://localhost?scope=atproto',
  'http://localhost?scope=atproto+transition%3Ageneric',
  'http://localhost?scope=atproto%20transition:generic',
  'http://localhost?scope=atproto transition:generic',
  'http://localhost/?redirect_uri=http%3A%2F%2F127.0.0.1%3A3000%2Foauth%2Fcallback&scope=atproto+transition%3Ageneric',
  'http://localhost?redirect_uri=http://127.0.0.1/cb&redirect_uri=http://[::1]/cb',
  'http://localhost?redirect_uri=http://127.0.0.1',
  'http://localhost?redirect_uri=http://127.0.0.1:8080/cb?a=b',
  'http://localhost?&scope=atproto&',
  'http://localhost?%73cope=atproto',
  'http://localhost?scope=',
  'http://localhost?scope',
  'http://localhost?scope=transition:generic',
  'http://localhost?scope=atproto++x',
  'http://localhost?scope=atproto+atproto',
  'http://localhost?scope=atproto&scope=atproto',
  'http://localhost?scope=atproto+%22x%22',
  'http://localhost?scope=atproto+%C3%A9',
  'http://localhost?scope=atproto+%zz',
  'http://localhost?redirect_uri=',
  'http://localhost?redirect_uri=http://localhost/cb',
  'http://localhost?redirect_uri=http://127.0.0.2/cb',
  'http://localhost?redirect_uri=https://127.0.0.1/cb',
  'http://localhost?redirect_uri=https://app.acme.org/cb',
  'http://localhost?redirect_uri=org.acme.app:/cb',
  'http://localhost?redirect_uri=http://127.0.0.1@evil.org/cb',
  'http://localhost?redirect_uri=http://me:pw@127.0.0.1/cb',
  'http://localhost?redirect_uri=http://127.0.0.1/cb%23part',
  'http://localhost?redirect_uri=http://127.1/cb',
  'http://localhost?redirect_uri=http://[0:0:0:0:0:0:0:1]/cb',
  'http://localhost?redirect_uri=http://127.0.0.1:99999/cb',
  'http://localhost?redirect_uri=http://127.0.0.1/a b',
  'http://localhost?client_name=x',
  'http://localhost?=x',
  'http://localhost#',
  'http://localhost?#',
  'http://localhost/#x',
  'http://localhost:3000',
  'http://localhost/app',
  'http://localhost//',
  'http://localhostevil.org',
  'http://localhost.evil.org/a',
  'http://LOCALHOST',
  'HTTP://localhost',
  'http://127.0.0.1',
  'http://[::1]',
  'https://localhost',
  'https://localhost/a',
  // Apps with a document.
  WEB_ID,
  'https://acme.org/a',
  'https://acme.org/a/b.json?v=1',
  'https://acme.org/a?',
  'https://acme.org/a%20b',
  "https://acme.org/~a/(b)/c;d=1,2/e'f@g:h!$&*+=",
  'https://acme.org//a',
  'https://acme.org/a//b',
  'https://acme.org/a[1]',
  'https://acme.org/...',
  'https://acme.org/.well-known/client.json',
  'https://xn--bcher-kva.org/a',
  'https://xn--acme.org/a',
  'https://bücher.org/a',
  'https://аpple.com/a',
  'https://a.b.c.d.acme.org/a',
  'https://1.acme.org/a',
  'https://acme.org',
  'https://acme.org/',
  'https://acme.org/?x=/a',
  'https://acme.org/a/',
  'https://acme.org/a/?x',
  'https://acme.org/a#',
  'https://acme.org/a#b',
  'https://acme.org/./a',
  'https://acme.org/a/../b',
  'https://acme.org/a/..',
  'https://acme.org/a/%2e%2E/b',
  'https://acme.org/%2e/a',
  'https://acme.org/.%2e/a',
  'https://acme.org\\a',
  'https://acme.org/a\\b',
  'https://acme.org/a b',
  'https://acme.org/a|b',
  'https://acme.org/a%zz',
  'https://acme.org/a%',
  'https://acme.org/é',
  'https://acme.org/<a>',
  'https://acme.org/a\n',
  ' https://acme.org/a',
  'https://acme.org:443/a',
  'https://acme.org:8443/a',
  'https://acme.org:/a',
  'https://acme.org:x/a',
  'https://ACME.org/a',
  'https://acme.org./a',
  'https://acme..org/a',
  'https://-acme.org/a',
  'https://my_app.acme.org/a',
  'https://ac%6de.org/a',
  'https://me@acme.org/a',
  'https://me:pw@acme.org/a',
  'https://@acme.org/a',
  'https://acme.org@evil.org/a',
  'https://acme/a',
  'https://acme.local/a',
  'https://acme.test/a',
  'https://acme.example/a',
  'https://acme.invalid/a',
  'https://acme.localhost/a',
  'https://acme.TEST/a',
  'https://93.184.216.34/a',
  'https://127.0.0.1/a',
  'https://0x7f.1/a',
  'https://2130706433/a',
  'https://acme.123/a',
  'https://[2606:2800:220:1::1]/a',
  'https:/acme.org/a',
  'https:acme.org/a',
  'https:///acme.org/a',
  'HTTPS://acme.org/a',
  'http://acme.org/a',
  'ftp://acme.org/a',
  'javascript:alert(1)',
  'did:web:acme.org',
  'acme.org/a',
  'junk',
  ''
]

const href = (text) => {
  try {
    return new URL(text)
  } catch {
    return null
  }
}

const clientIds = []
for (const id of CLIENT_IDS) {
  // The document says the address as the reference compares it.
  const url = href(id)
  const document = { ...web, client_id: url?.href, client_uri: undefined }
  const says = await judge(id, document)
  const loopback = id.startsWith('http://localhost')
  if (says.ok && !loopback) says.ok = { host: url.host }
  clientIds.push({ id, ...says })
}

// Redirect URIs in a document.

const REDIRECT_URIS = [
  'https://app.acme.org/cb',
  'https://app.acme.org',
  'https://app.acme.org/',
  'https://app.acme.org?x=1',
  'https://app.acme.org/cb?x=1&y=%20',
  'https://app.acme.org/cb#part',
  'https://app.acme.org/cb#',
  'https://app.acme.org:8443/cb',
  'https://app.acme.org:443/cb',
  'https://app.acme.org:99999/cb',
  'https://other.org/cb',
  'https://OTHER.org/cb',
  'https://other.org./cb',
  'https://my_app.other.org/cb',
  'https://bücher.org/cb',
  'https://xn--bcher-kva.org/cb',
  'https://xn--other.org/cb',
  'https://93.184.216.34/cb',
  'https://127.0.0.2/cb',
  'https://1.2.3/cb',
  'https://other.123/cb',
  'https://[2606:2800:220:1::1]/cb',
  'https://127.0.0.1/cb',
  'https://[::1]/cb',
  'https://localhost/cb',
  'https://other/cb',
  'https://other.local/cb',
  'https://other.test/cb',
  'https://other.localhost/cb',
  'https://me@app.acme.org/cb',
  'https://me:pw@app.acme.org/cb',
  'https://app.acme.org@evil.org/cb',
  'https://app.acme.org\\@evil.org/cb',
  'https://app.acme.org/a b',
  'https://app.acme.org/é',
  'https://app.acme.org/a%zz',
  'https://app.acme.org/cb?a={b}|"<c>^`\\d',
  'https://app.acme.org/cb\r\nset-cookie:a=b',
  'https://app.acme.org/a/../b',
  'http://app.acme.org/cb',
  'http://127.0.0.1/cb',
  'http://127.0.0.1',
  'http://127.0.0.1:3000/cb',
  'http://127.0.0.1:0/cb',
  'http://[::1]/cb',
  'http://[::1]:3000/cb',
  'http://127.1/cb',
  'http://127.0.0.2/cb',
  'http://0.0.0.0/cb',
  'http://localhost/cb',
  'http://localhost:3000/cb',
  'http://localhost.acme.org/cb',
  'http://10.0.0.1/cb',
  'org.acme.app:/cb',
  'org.acme.app:/',
  'org.acme.app:/cb?x=1',
  'org.acme.app:/cb/..//d',
  'org.acme.app:///cb',
  'org.acme.app://cb',
  'org.acme.app://app.acme.org/cb',
  'org.acme.app:cb',
  'org.acme.app:cb://d',
  'org.acme.app:',
  'org.acme.app',
  'Org.Acme.App:/cb',
  'org.acme:/cb',
  'org.acme.app.beta:/cb',
  'app.acme.org:/cb',
  'com.other.app:/cb',
  'test.acme.app:/cb',
  'acme:/cb',
  'acme://cb',
  'HTTPS://app.acme.org/cb',
  'HTTP://127.0.0.1/cb',
  'https:app.acme.org/cb',
  'https:/app.acme.org/cb',
  'https://',
  'http://',
  'javascript:alert(1)',
  'java.script:alert(1)',
  'data:text/html,x',
  'file:///etc/passwd',
  '//app.acme.org/cb',
  '/cb',
  'cb',
  ''
]
const redirectUris = []
for (const uri of REDIRECT_URIS) {
  const answer = async (base) => {
    const says = await judge(WEB_ID, { ...base, redirect_uris: [uri] })
    return says.ok ? 'ok' : says
  }
  redirectUris.push({ uri, web: await answer(web), native: await answer(native) })
}

// Redirect URIs asked for, against one that is registered.

const MATCHES = [
  ['https://app.acme.org/cb', 'https://app.acme.org/cb'],
  ['https://app.acme.org/cb', 'https://app.acme.org/cb/'],
  ['https://app.acme.org/cb', 'https://app.acme.org/cb?x=1'],
  ['https://app.acme.org/cb', 'https://app.acme.org/cb#x'],
  ['https://app.acme.org/cb', 'https://app.acme.org:443/cb'],
  ['https://app.acme.org/cb', 'https://app.acme.org:8443/cb'],
  ['https://app.acme.org/cb', 'https://APP.acme.org/cb'],
  ['https://app.acme.org/cb', 'https://app.acme.org/CB'],
  ['https://app.acme.org/cb', 'http://app.acme.org/cb'],
  ['https://app.acme.org/cb', 'https://evil.org/cb'],
  ['https://app.acme.org', 'https://app.acme.org/'],
  ['https://app.acme.org/cb', 'junk'],
  ['org.acme.app:/cb', 'org.acme.app:/cb'],
  ['org.acme.app:/cb', 'org.acme.app:/cb/d'],
  ['org.acme.app:/cb', 'ORG.acme.app:/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:3000/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:80/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:65535/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:65536/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:3000/cb/'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:3000/'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:3000/cb?x=1'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:3000/cb?'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:3000/cb#x'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:3000/a/../cb'],
  ['http://127.0.0.1/cb', 'http://me@127.0.0.1:3000/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1:3000@evil.org/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.1.evil.org:3000/cb'],
  ['http://127.0.0.1/cb', 'http://127.0.0.2:3000/cb'],
  ['http://127.0.0.1/cb', 'http://127.1:3000/cb'],
  ['http://127.0.0.1/cb', 'http://localhost:3000/cb'],
  ['http://127.0.0.1/cb', 'http://[::1]:3000/cb'],
  ['http://127.0.0.1/cb', 'https://127.0.0.1:3000/cb'],
  ['http://127.0.0.1/cb?x=1', 'http://127.0.0.1:3000/cb?x=1'],
  ['http://127.0.0.1/cb?x=1', 'http://127.0.0.1:3000/cb'],
  ['http://127.0.0.1', 'http://127.0.0.1:3000/'],
  ['http://127.0.0.1/', 'http://127.0.0.1:3000'],
  ['http://127.0.0.1:80/cb', 'http://127.0.0.1:3000/cb'],
  ['http://127.0.0.1:3000/cb', 'http://127.0.0.1:3000/cb'],
  ['http://127.0.0.1:3000/cb', 'http://127.0.0.1:4000/cb'],
  ['http://127.0.0.1:3000/cb', 'http://127.0.0.1/cb'],
  ['http://[::1]/cb', 'http://[::1]:3000/cb'],
  ['http://[::1]/cb', 'http://127.0.0.1:3000/cb'],
  ['http://[::1]:3000/cb', 'http://[::1]:3001/cb']
]
const redirectMatches = MATCHES.map(([registered, asked]) => {
  // A request's redirect URI has to pass the schema before it is compared.
  let match = false
  try {
    match =
      types.oauthRedirectUriSchema.safeParse(asked).success && compareRedirectUri(registered, asked)
  } catch {
    // It was no URL, and the schema threw where it should have refused.
  }
  return { registered, asked, match }
})

// Documents.

const BASES = { web, native, keyed }
/** What to call the case, the document to start from, what to set, what to take out. */
const DOCUMENTS = [
  ['the web client as it is', 'web', {}],
  ['the native client as it is', 'native', {}],
  ['the client with a key as it is', 'keyed', {}],
  ['only what is needed', 'web', {}, [
    'client_name', 'client_uri', 'grant_types', 'response_types', 'application_type'
  ]],
  ['members nobody defined', 'web', { x_colour: 'red', software_id: 'a', nested: { a: [1, null] } }],
  ['every member that is only for show', 'web', {
    logo_uri: 'https://cdn.acme.org/logo.png', tos_uri: 'https://legal.org/tos',
    policy_uri: 'https://legal.org/privacy', contacts: ['a@acme.org'], require_auth_time: true,
    request_object_signing_alg: 'none', authorization_signed_response_alg: 'ES256'
  }],
  ['no client_id', 'web', {}, ['client_id']],
  ['client_id of another', 'web', { client_id: 'https://app.acme.org/other.json' }],
  ['client_id spelt another way', 'web', { client_id: 'https://APP.acme.org/oauth-client-metadata.json' }],
  ['client_id empty', 'web', { client_id: '' }],
  ['client_id null', 'web', { client_id: null }],
  ['client_id a number', 'web', { client_id: 1 }],
  ['client_name null', 'web', { client_name: null }],
  ['client_name empty', 'web', { client_name: '' }],
  ['client_uri with a slash', 'web', { client_uri: 'https://app.acme.org/' }],
  ['client_uri with the port written', 'web', { client_uri: 'https://app.acme.org:443/' }],
  ['client_uri in capitals', 'web', { client_uri: 'https://APP.acme.org' }],
  ['client_uri a page of the site', 'web', { client_uri: 'https://app.acme.org/#home' }],
  ['client_uri the id itself', 'web', { client_uri: WEB_ID }],
  ['client_uri part of the id but not a parent', 'web', { client_uri: 'https://app.acme.org/oauth' }],
  ['client_uri beside the id', 'web', { client_uri: 'https://app.acme.org/about' }],
  ['client_uri on the parent domain', 'web', { client_uri: 'https://acme.org' }],
  ['client_uri on another port', 'web', { client_uri: 'https://app.acme.org:8443' }],
  ['client_uri with http', 'web', { client_uri: 'http://app.acme.org' }],
  ['client_uri local', 'web', { client_uri: 'https://app.test' }],
  ['client_uri junk', 'web', { client_uri: 'junk' }],
  ['logo_uri data', 'web', { logo_uri: 'data:image/png;base64,AAAA' }],
  ['logo_uri http', 'web', { logo_uri: 'http://acme.org/logo.png' }],
  ['logo_uri on this machine', 'web', { logo_uri: 'http://localhost:3000/logo.png' }],
  ['logo_uri with a space', 'web', { logo_uri: 'https://acme.org/a logo.png' }],
  ['tos_uri javascript', 'web', { tos_uri: 'javascript:alert(1)' }],
  ['policy_uri null', 'web', { policy_uri: null }],
  ['policy_uri with one label', 'web', { policy_uri: 'https://acme/p' }],
  ['contacts that are not addresses', 'web', { contacts: ['the office'] }],
  ['require_auth_time a string', 'web', { require_auth_time: 'yes' }],
  ['request_object_signing_alg a number', 'web', { request_object_signing_alg: 5 }],
  ['no scope', 'web', {}, ['scope']],
  ['scope without atproto', 'web', { scope: 'transition:generic' }],
  ['scope with atproto inside another', 'web', { scope: 'xatproto atprotox' }],
  ['scope twice the same', 'web', { scope: 'atproto a b a' }],
  ['scope with two spaces', 'web', { scope: 'atproto  a' }],
  ['scope ending in a space', 'web', { scope: 'atproto ' }],
  ['scope with a line end', 'web', { scope: 'atproto\na' }],
  ['scope with a quotation mark', 'web', { scope: 'atproto "a"' }],
  ['scope with other letters', 'web', { scope: 'atproto blob:é' }],
  ['scope a list', 'web', { scope: ['atproto'] }],
  ['scope with openid', 'web', { scope: 'atproto openid' }],
  ['grant_types without refreshing', 'web', { grant_types: ['authorization_code'] }],
  ['grant_types in the other order', 'web', { grant_types: ['refresh_token', 'authorization_code'] }],
  ['grant_types only refreshing', 'web', { grant_types: ['refresh_token'] }],
  ['grant_types empty', 'web', { grant_types: [] }],
  ['grant_types twice the same', 'web', { grant_types: ['authorization_code', 'authorization_code'] }],
  ['grant_types refreshing twice', 'web', { grant_types: ['authorization_code', 'refresh_token', 'refresh_token'] }],
  ['grant_types implicit', 'web', { grant_types: ['authorization_code', 'implicit'] }],
  ['grant_types password', 'web', { grant_types: ['authorization_code', 'password'] }],
  ['grant_types unheard of', 'web', { grant_types: ['authorization_code', 'x'] }],
  ['grant_types a string', 'web', { grant_types: 'authorization_code' }],
  ['grant_types null', 'web', { grant_types: null }],
  ['response_types more than code', 'web', { response_types: ['code', 'code id_token'] }],
  ['response_types without code', 'web', { response_types: ['token'] }],
  ['response_types code within another', 'web', { response_types: ['code id_token'] }],
  ['response_types empty', 'web', { response_types: [] }],
  ['response_types unheard of', 'web', { response_types: ['code', 'x'] }],
  ['response_types null', 'web', { response_types: null }],
  ['subject_type public', 'web', { subject_type: 'public' }],
  ['subject_type pairwise', 'web', { subject_type: 'pairwise' }],
  ['subject_type unheard of', 'web', { subject_type: 'x' }],
  ['application_type unheard of', 'web', { application_type: 'browser' }],
  ['application_type null', 'web', { application_type: null }],
  ['tokens not bound to a key', 'web', { dpop_bound_access_tokens: false }],
  ['nothing about binding tokens', 'web', {}, ['dpop_bound_access_tokens']],
  ['binding tokens a string', 'web', { dpop_bound_access_tokens: 'true' }],
  ['tokens bound to a certificate', 'web', { tls_client_certificate_bound_access_tokens: true }],
  ['tokens not bound to a certificate', 'web', { tls_client_certificate_bound_access_tokens: false }],
  ['default_max_age', 'web', { default_max_age: 60 }],
  ['userinfo_signed_response_alg', 'web', { userinfo_signed_response_alg: 'ES256' }],
  ['userinfo_encrypted_response_alg', 'web', { userinfo_encrypted_response_alg: 'x' }],
  ['id_token_signed_response_alg', 'web', { id_token_signed_response_alg: 'ES256' }],
  ['authorization_encrypted_response_enc', 'web', { authorization_encrypted_response_enc: 'A128CBC-HS256' }],
  ['authorization_details_types', 'web', { authorization_details_types: ['a'] }],
  ['authorization_details_types empty', 'web', { authorization_details_types: [] }],
  ['no redirect_uris', 'web', {}, ['redirect_uris']],
  ['redirect_uris empty', 'web', { redirect_uris: [] }],
  ['redirect_uris a string', 'web', { redirect_uris: 'https://app.acme.org/cb' }],
  ['redirect_uris with a number in it', 'web', { redirect_uris: ['https://app.acme.org/cb', 1] }],
  ['redirect_uris with one that is bad', 'web', { redirect_uris: ['https://app.acme.org/cb', 'http://acme.org/cb'] }],
  ['redirect_uris twice the same', 'web', { redirect_uris: ['https://app.acme.org/cb', 'https://app.acme.org/cb'] }],
  ['redirect_uris of every kind', 'native', {
    redirect_uris: ['org.acme.app:/cb', 'http://127.0.0.1/cb', 'http://[::1]/cb', 'https://acme.org/cb']
  }],
  ['no auth method', 'web', {}, ['token_endpoint_auth_method']],
  ['auth method null', 'web', { token_endpoint_auth_method: null }],
  ['auth method client_secret_post', 'web', { token_endpoint_auth_method: 'client_secret_post' }],
  ['auth method unheard of', 'web', { token_endpoint_auth_method: 'x' }],
  ['auth method none with an algorithm', 'web', { token_endpoint_auth_signing_alg: 'ES256' }],
  ['auth method none with an empty algorithm', 'web', { token_endpoint_auth_signing_alg: '' }],
  ['auth method none with keys', 'web', { jwks: { keys: [KEY] } }],
  ['auth method none with keys that are not', 'web', { jwks: { keys: 'x' } }],
  ['a native client with a key', 'keyed', { application_type: 'native' }],
  ['keys and where they are', 'keyed', { jwks_uri: 'https://app.acme.org/jwks.json' }],
  ['keys and where they are with auth method none', 'web', {
    jwks: { keys: [KEY] }, jwks_uri: 'https://app.acme.org/jwks.json'
  }],
  ['where the keys are', 'keyed', { jwks_uri: 'https://app.acme.org/jwks.json' }, ['jwks']],
  ['keys on another host', 'keyed', { jwks_uri: 'https://keys.other.org/jwks.json' }, ['jwks']],
  ['keys on another port', 'keyed', { jwks_uri: 'https://app.acme.org:8443/jwks.json' }, ['jwks']],
  ['keys at an address and not a name', 'keyed', { jwks_uri: 'https://93.184.216.34/jwks.json' }, ['jwks']],
  ['keys on this machine', 'keyed', { jwks_uri: 'http://127.0.0.1/jwks.json' }, ['jwks']],
  ['keys by http', 'keyed', { jwks_uri: 'http://app.acme.org/jwks.json' }, ['jwks']],
  ['keys on a local name', 'keyed', { jwks_uri: 'https://keys.local/jwks.json' }, ['jwks']],
  ['no keys anywhere', 'keyed', {}, ['jwks']],
  ['no algorithm', 'keyed', {}, ['token_endpoint_auth_signing_alg']],
  ['an empty algorithm', 'keyed', { token_endpoint_auth_signing_alg: '' }],
  ['another algorithm named than the key has', 'keyed', { token_endpoint_auth_signing_alg: 'RS256' }],
  ['jwks empty', 'keyed', { jwks: { keys: [] } }],
  ['jwks with no keys member', 'keyed', { jwks: {} }],
  ['jwks a list', 'keyed', { jwks: [KEY] }],
  ['jwks null', 'keyed', { jwks: null }],
  ['a key with only what makes it one', 'keyed', { jwks: { keys: [BARE] } }],
  ['a key without a kid', 'keyed', { jwks: { keys: [NAMELESS] } }],
  ['a key with an empty kid', 'keyed', { jwks: { keys: [{ ...KEY, kid: '' }] } }],
  ['a private key', 'keyed', { jwks: { keys: [{ ...KEY, use: undefined, d: 'AQAB' }] } }],
  ['a symmetric key', 'keyed', { jwks: { keys: [{ kty: 'oct', kid: 'o1', k: 'AQAB' }] } }],
  ['an RSA key alone', 'keyed', { jwks: { keys: [RSA] } }],
  ['an RSA key before a good one', 'keyed', { jwks: { keys: [RSA, KEY] } }],
  ['junk before a good key', 'keyed', { jwks: { keys: [1, null, {}, KEY] } }],
  ['a private key before a good one', 'keyed', { jwks: { keys: [{ ...KEY, kid: 'p1', use: undefined, d: 'AQAB' }, KEY] } }],
  ['a key for another algorithm', 'keyed', { jwks: { keys: [{ ...KEY, alg: 'ES256K' }] } }],
  ['a key for no algorithm that is one', 'keyed', { jwks: { keys: [{ ...KEY, alg: null }] } }],
  ['a key for encrypting', 'keyed', { jwks: { keys: [{ ...KEY, use: 'enc' }] } }],
  ['a key for a use unheard of', 'keyed', { jwks: { keys: [{ ...KEY, use: 'x' }] } }],
  ['a key said to be for checking', 'keyed', { jwks: { keys: [{ ...BARE, key_ops: ['verify'] }] } }],
  ['a key said to be for signing alone', 'keyed', { jwks: { keys: [{ ...BARE, key_ops: ['sign'] }] } }],
  ['a key said to be for nothing', 'keyed', { jwks: { keys: [{ ...BARE, key_ops: [] }] } }],
  ['a key for another algorithm before a good one', 'keyed', { jwks: { keys: [{ ...KEY, kid: 'k2', alg: 'ES256K' }, KEY] } }]
]
const documents = []
for (const [name, base, set, drop = []] of DOCUMENTS) {
  const document = { ...BASES[base], ...set }
  for (const member of drop) delete document[member]
  // As it goes over the wire, so that `undefined` is not there.
  const says = await judge(WEB_ID, JSON.parse(JSON.stringify(document)))
  documents.push({ name, base, set: JSON.parse(JSON.stringify(set)), drop, ...says })
}

// Documents that are in use, kept beside the file this writes.

const realDocuments = []
for (const file of ['simcluster-client-metadata.json']) {
  const document = JSON.parse(readFileSync(path.join(VECTORS, file), 'utf8'))
  const id = document.client_id
  realDocuments.push({ file, id, ...(await judge(id, document)) })
}

// Authorization requests.

const CHALLENGE = 'E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM'
const asking = {
  client_id: WEB_ID,
  response_type: 'code',
  redirect_uri: 'https://app.acme.org/oauth/callback',
  code_challenge: CHALLENGE,
  code_challenge_method: 'S256',
  state: 'abc',
  scope: 'atproto transition:generic'
}
/** What to call the case, what to set, what to take out, and which client. */
const REQUESTS = [
  ['as it is', {}],
  ['only what is needed', {}, ['redirect_uri', 'state']],
  ['parameters nobody defined', { resource: 'x', x: '1' }],
  ['no response_type', {}, ['response_type']],
  ['response_type token', { response_type: 'token' }],
  ['response_type unheard of', { response_type: 'x' }],
  ['response_mode query', { response_mode: 'query' }],
  ['response_mode fragment', { response_mode: 'fragment' }],
  ['response_mode form_post', { response_mode: 'form_post' }],
  ['response_mode unheard of', { response_mode: 'x' }],
  ['no scope', {}, ['scope']],
  ['less scope than declared', { scope: 'atproto' }],
  ['scope in another order', { scope: 'transition:generic atproto' }],
  ['scope twice the same', { scope: 'atproto transition:generic atproto' }],
  ['scope without atproto', { scope: 'transition:generic' }],
  ['scope not declared', { scope: 'atproto transition:email' }],
  ['scope covered by one declared', { scope: 'atproto blob:image/png' }, [], 'many'],
  ['scope that nobody knows', { scope: 'atproto unknown:x' }, [], 'many'],
  ['scope with two spaces', { scope: 'atproto  transition:generic' }],
  ['scope with a tab', { scope: 'atproto\ttransition:generic' }],
  ['scope openid not declared', { scope: 'atproto openid' }],
  ['scope openid declared', { scope: 'atproto openid' }, [], 'many'],
  ['no challenge', {}, ['code_challenge']],
  ['no challenge and no method', {}, ['code_challenge', 'code_challenge_method']],
  ['no challenge method', {}, ['code_challenge_method']],
  ['challenge method plain', { code_challenge_method: 'plain' }],
  ['challenge method unheard of', { code_challenge_method: 'S512' }],
  ['a challenge that is no SHA-256', { code_challenge: 'abc' }],
  ['a thumbprint', { dpop_jkt: CHALLENGE }],
  ['a thumbprint that is none', { dpop_jkt: 'abc' }],
  ['prompt none from a public client', { prompt: 'none' }],
  ['prompt none from a client with a key', { prompt: 'none' }, [], 'keyed'],
  ['prompt login', { prompt: 'login' }],
  ['prompt consent', { prompt: 'consent' }],
  ['prompt select_account', { prompt: 'select_account' }],
  ['prompt create', { prompt: 'create' }],
  ['prompt of two', { prompt: 'login consent' }],
  ['prompt unheard of', { prompt: 'x' }],
  ['login_hint a handle', { login_hint: 'alice.example.com' }],
  ['login_hint a handle in capitals', { login_hint: 'Alice.Example.COM' }],
  ['login_hint a DID', { login_hint: 'did:plc:abqp36iodrdpajuied3h3spq' }],
  ['login_hint a web DID', { login_hint: 'did:web:example.com' }],
  ['login_hint a DID of the wrong length', { login_hint: 'did:plc:short' }],
  ['login_hint a DID of another method', { login_hint: 'did:key:zQ3shokFTS3brHcDQrn82RUDfCZESWL1ZdCEJwekUDPQiYBme' }],
  ['login_hint an address', { login_hint: 'alice@example.com' }],
  ['login_hint with an at sign', { login_hint: '@alice.example.com' }],
  ['login_hint a server', { login_hint: 'https://pds.example.com' }],
  ['login_hint one word', { login_hint: 'alice' }],
  ['redirect_uri not registered', { redirect_uri: 'https://app.acme.org/other' }],
  ['redirect_uri of someone else', { redirect_uri: 'https://evil.org/oauth/callback' }],
  ['redirect_uri javascript', { redirect_uri: 'javascript:alert(1)' }],
  ['redirect_uri left out where there are two', {}, ['redirect_uri'], 'many'],
  ['nonce', { nonce: 'x' }],
  ['claims', { claims: '{"userinfo":{"email":null}}' }],
  ['authorization_details', { authorization_details: '[{"type":"a"}]' }],
  ['max_age', { max_age: '60' }],
  ['max_age that is no number', { max_age: 'soon' }],
  ['display page', { display: 'page' }],
  ['display unheard of', { display: 'x' }],
  ['ui_locales', { ui_locales: 'fr-CA fr en' }],
  ['ui_locales that are none', { ui_locales: '!' }]
]
const CLIENTS = {
  web,
  keyed,
  many: {
    ...web,
    scope: 'atproto transition:generic blob:image/* openid unknown:x',
    redirect_uris: ['https://app.acme.org/oauth/callback', 'https://app.acme.org/second']
  }
}
// Only what checking a request looks at. No permission sets are looked up.
const checker = Object.assign(Object.create(RequestManager.prototype), {
  metadata: server,
  lexiconManager: { getPermissionSetsFromScope: async () => new Map() }
})
const requests = []
for (const [name, set, drop = [], who = 'web'] of REQUESTS) {
  const parameters = { ...asking, ...set }
  for (const parameter of drop) delete parameters[parameter]
  const client = await manager(() => JSON.stringify(CLIENTS[who])).getClient(WEB_ID)
  const says = await attempt(async () => {
    const parsed = types.oauthAuthorizationRequestParSchema.parse(parameters)
    const checked = await checker.validate(client, { method: 'none' }, parsed)
    return {
      ok: {
        redirect_uri: checked.redirect_uri,
        scope: checked.scope,
        login_hint: checked.login_hint
      }
    }
  })
  // The endpoint answers with fewer codes than the checks have.
  if (says.error && !isPARResponseError(says.error)) says.error = 'invalid_request'
  requests.push({ name, client: who, set, drop, ...says })
}

// Answers.

const ISS = ['iss', 'https://pds.example.com']
const good = [ISS, ['state', 'abc'], ['code', 'cod_-1']]
const ANSWERS = [
  ['https://app.acme.org/cb', good],
  ['https://app.acme.org/', good],
  ['https://app.acme.org', good],
  ['https://app.acme.org/cb?x=1', good],
  ['https://app.acme.org/cb?', good],
  ['https://app.acme.org/cb?x=1&y=&z', good],
  ['https://app.acme.org/cb?x=a%20b&y=a+b', good],
  ['https://app.acme.org/cb?state=old&x=1&code=old&%69ss=old', good],
  ['http://127.0.0.1:3000/cb', good],
  ['http://[::1]:3000/cb?x=1', good],
  ['org.acme.app:/cb', good],
  ['org.acme.app:/cb?x=1', good],
  ['https://app.acme.org/cb', [ISS, ['code', 'c']]],
  ['https://app.acme.org/cb', [ISS, ['state', ''], ['code', 'c']]],
  ['https://app.acme.org/cb', [
    ISS, ['state', 'a b+c&d=e#f%20/?:@!$\'()*,;~-._"<>\\^`{|}[]'], ['code', 'c']
  ]],
  ['https://app.acme.org/cb', [ISS, ['state', '\r\nset-cookie: a=b\0\t\x7f'], ['code', 'c']]],
  ['https://app.acme.org/cb', [ISS, ['state', 'é \u{1f331} \u202e'], ['code', 'c']]],
  ['https://app.acme.org/cb', [
    ISS, ['state', 'abc'], ['error', 'access_denied'], ['error_description', 'The user rejected the request']
  ]]
]
const answers = []
for (const [redirect_uri, params] of ANSWERS) {
  const location = (mode) => {
    let head
    const res = {
      setHeader() {},
      writeHead(status, headers) {
        head = { status, ...headers }
        return { end() {} }
      }
    }
    sendRedirect(res, { mode, redirectUri: redirect_uri, params })
    if (head.status !== 303) throw new Error(`status ${head.status}`)
    return head.Location
  }
  answers.push({ redirect_uri, params, query: location('query'), fragment: location('fragment') })
}

// The file.

const list = (cases) => `[\n${cases.map((item) => `    ${JSON.stringify(item)}`).join(',\n')}\n  ]`
const sections = {
  client_ids: list(clientIds),
  redirect_uris: list(redirectUris),
  redirect_matches: list(redirectMatches),
  bases: JSON.stringify(BASES),
  documents: list(documents),
  real_documents: list(realDocuments),
  request: JSON.stringify(asking),
  request_clients: JSON.stringify(CLIENTS),
  requests: list(requests),
  answers: list(answers)
}
const made = {
  'oauth-provider': version('oauth-provider'),
  'oauth-types': version('oauth-types'),
  node: process.versions.node
}
const body = Object.entries(sections).map(([name, text]) => `  "${name}": ${text}`)
writeFileSync(out, `{\n  "made_with": ${JSON.stringify(made)},\n${body.join(',\n')}\n}\n`)
console.log(
  `${out}: ${clientIds.length} client ids, ${redirectUris.length} redirect URIs, ` +
    `${redirectMatches.length} pairs of them, ${documents.length} documents, ` +
    `${requests.length} requests, ${answers.length} answers`
)
