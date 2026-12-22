// Signs in to Solar PDS with the reference's own OAuth client library for
// Node, `@atproto/oauth-client-node`, as three kinds of app: one under
// development on this machine, one with a key in its document, and one with
// its keys at an address of their own. Then each uses what it was given,
// refreshes, and signs out.
//
//   node oauth-oracle.mjs <oauth-standin program> <store.db> <did> <handle> <account password>
//
// The library believes it speaks to https://pds.test and to the rest of the
// internet. Its requests are carried here: the server is a program on this
// machine, started by this script, and the rest is `world.mjs`. The person
// is played by `person()`, which reads the page and presses a button. Test
// use only.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import readline from 'node:readline'
import { Agent } from '@atproto/api'
import { JoseKey } from '@atproto/jwk-jose'
import { NodeOAuthClient } from '@atproto/oauth-client-node'
import { World } from './world.mjs'

const [, , program, store, did, handle, password] = process.argv
if (!program || !store || !did || !handle || !password) {
  console.error('usage: node oauth-oracle.mjs <oauth-standin> <store.db> <did> <handle> <account password>')
  process.exit(2)
}
const ORIGIN = 'https://pds.test'
const checked = []
const check = (what) => checked.push(what)

const world = new World()
const standin = await world.listen()
const child = spawn(program, [store, 'pds.test', standin], { stdio: ['ignore', 'pipe', 'inherit'] })
process.on('exit', () => child.kill())
const [listening] = await new Promise((resolve) => {
  readline.createInterface({ input: child.stdout }).once('line', (line) => resolve([line]))
})
const base = `http://${listening.split(' ').pop()}`

// The document of the account, which the library looks up to see that the
// server speaks for it.
world.json(`https://plc.directory/${did}`, {
  '@context': ['https://www.w3.org/ns/did/v1'],
  id: did,
  alsoKnownAs: [`at://${handle}`],
  verificationMethod: [],
  service: [{ id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: ORIGIN }],
})

// Every request the library makes comes through here.
const said = []
const carried = async (input, init) => {
  const request = new Request(input, init)
  const url = new URL(request.url)
  if (url.origin === ORIGIN) {
    const answer = await fetch(new Request(base + url.pathname + url.search, request))
    said.push({ method: request.method, path: url.pathname, status: answer.status })
    return answer
  }
  const found = world.at.get(url.href) ?? world.at.get(decodeURIComponent(url.href))
  if (!found) return new Response('nothing there', { status: 404 })
  return new Response(found.body, { status: 200, headers: { 'content-type': found.type } })
}

// The person at the page: reads the form, fills it in and presses a button.
const unescape = (text) =>
  text.replace(/&(amp|lt|gt|quot|#39|#x27);/g, (_, name) => ({ amp: '&', lt: '<', gt: '>', quot: '"', '#39': "'", '#x27': "'" })[name])
const person = async (url, action, typed = { handle, password }) => {
  url = new URL(url)
  assert.equal(url.origin + url.pathname, `${ORIGIN}/oauth/authorize`)
  const page = await fetch(base + url.pathname + url.search, { redirect: 'manual' })
  if (page.status === 303) return { to: new URL(page.headers.get('location')) }
  const html = await page.text()
  if (page.status !== 200) return { status: page.status, html }
  const form = new URLSearchParams()
  for (const [tag] of html.matchAll(/<input\b[^>]*>/g)) {
    const name = /\bname="([^"]*)"/.exec(tag)?.[1]
    if (name) form.set(name, unescape(/\bvalue="([^"]*)"/.exec(tag)?.[1] ?? ''))
  }
  for (const [name, value] of Object.entries(typed)) form.set(name, value)
  form.set('action', action)
  const press = async () => {
    const answer = await fetch(`${base}/oauth/authorize`, {
      method: 'POST',
      redirect: 'manual',
      headers: { origin: ORIGIN, 'sec-fetch-site': 'same-origin' },
      body: form,
    })
    const to = answer.headers.get('location')
    return { status: answer.status, to: to && new URL(to), html, answer: await answer.text(), press }
  }
  return press()
}

const stores = () => {
  const make = () => {
    const kept = new Map()
    return {
      kept,
      get: async (key) => kept.get(key),
      set: async (key, value) => void kept.set(key, value),
      del: async (key) => void kept.delete(key),
    }
  }
  return { stateStore: make(), sessionStore: make() }
}
const handleResolver = { resolve: async (asked) => (asked === handle ? did : null) }
const make = (clientMetadata, more = {}) => {
  const kept = stores()
  const client = new NodeOAuthClient({ clientMetadata, handleResolver, fetch: carried, ...kept, ...more })
  return Object.assign(client, { kept })
}

const SET = 'com.example.app.authBasic'
const ASKED = `atproto include:${SET}?aud=did:web:api.example.com%23notes`
await world.publish(
  SET,
  [
    { type: 'permission', resource: 'repo', collection: ['com.example.app.note'], action: ['create', 'delete'] },
    { type: 'permission', resource: 'rpc', lxm: ['com.example.app.getNotes'], inheritAud: true },
  ],
  { title: 'Notes', detail: 'Keep notes in your repo.' },
)

const now = () => new Date().toISOString()
// Signs in all the way and gives back the session.
const signIn = async (client, scope, input = handle) => {
  const url = await client.authorize(input, { scope, state: 'what the app remembers' })
  const { to, status, answer } = await person(url, 'allow')
  assert.ok(to, `no way back: ${status} ${answer}`)
  assert.equal(to.searchParams.get('iss'), ORIGIN)
  const { session, state } = await client.callback(to.searchParams)
  assert.equal(state, 'what the app remembers')
  assert.equal(session.did, did)
  return session
}

// ── An app under development, whose id says all there is to say of it ──
{
  const scope = 'atproto repo:app.bsky.feed.post blob:image/*'
  const redirect = 'http://127.0.0.1:8080/callback'
  const client = make({
    client_id: `http://localhost?${new URLSearchParams({ scope, redirect_uri: redirect })}`,
    redirect_uris: [redirect],
    scope,
    response_types: ['code'],
    grant_types: ['authorization_code', 'refresh_token'],
    application_type: 'native',
    token_endpoint_auth_method: 'none',
    dpop_bound_access_tokens: true,
  })
  world.asked.length = 0
  const session = await signIn(client, scope)
  assert.deepEqual(world.asked, [], 'nothing is fetched for an app under development')
  check('an app under development: signed in, with nothing fetched')

  const info = await session.getTokenInfo(false)
  assert.equal(info.scope, scope)
  assert.equal(info.aud, `${ORIGIN}/`)
  check('the scope comes back as it was asked')

  const agent = new Agent(session)
  assert.equal((await agent.com.atproto.server.getSession()).data.did, did)
  const post = await agent.post({ text: 'signed in with OAuth', createdAt: now() })
  const image = new Uint8Array(70_000).fill(7)
  const blob = (await agent.uploadBlob(image, { encoding: 'image/png' })).data.blob
  await agent.post({
    text: 'with an image',
    createdAt: now(),
    embed: { $type: 'app.bsky.embed.images', images: [{ alt: 'plain', image: blob }] },
  })
  await agent.deletePost(post.uri)
  check('posts, uploads an image and deletes')

  await assert.rejects(agent.like(post.uri, post.cid), (err) => {
    assert.equal(err.status, 403)
    assert.equal(err.error, 'ScopeMissingError')
    assert.match(err.message, /repo:app\.bsky\.feed\.like\?action=create/)
    return true
  })
  await assert.rejects(agent.uploadBlob(new Uint8Array(10), { encoding: 'video/mp4' }), { status: 403 })
  await assert.rejects(agent.com.atproto.server.createAppPassword({ name: 'more' }), { status: 403 })
  check('is refused what was not agreed to, and is told which scope it lacks')

  // Many at once, as an app opening a page does.
  said.length = 0
  await Promise.all(Array.from({ length: 20 }, () => agent.com.atproto.server.getSession()))
  assert.ok(said.every((one) => one.status === 200 || one.status === 401))
  assert.equal(said.filter((one) => one.status === 200).length, 20)
  check('twenty requests at once')

  // Refreshing: once, then from two copies of the session at the same time.
  const before = client.kept.sessionStore.kept.get(did).tokenSet
  await session.getTokenInfo(true)
  const after = client.kept.sessionStore.kept.get(did).tokenSet
  assert.notEqual(after.refresh_token, before.refresh_token)
  assert.notEqual(after.access_token, before.access_token)
  assert.equal(after.scope, before.scope)
  assert.equal((await agent.com.atproto.server.getSession()).data.did, did)
  check('refreshed, and still signed in')

  const twin = make(client.clientMetadata, {})
  twin.kept.sessionStore.kept.set(did, structuredClone(client.kept.sessionStore.kept.get(did)))
  const other = await twin.restore(did, false)
  await Promise.all([session.getTokenInfo(true), other.getTokenInfo(true)])
  for (const one of [session, other]) {
    assert.equal((await new Agent(one).com.atproto.server.getSession()).data.did, did)
  }
  check('two copies of the app refresh at the same moment, and both stay signed in')

  await session.signOut()
  await assert.rejects(client.restore(did))
  // Refused, the other copy tries to refresh, and is told that it is over.
  await assert.rejects(new Agent(other).com.atproto.server.getSession())
  await assert.rejects(twin.restore(did, true))
  assert.equal(twin.kept.sessionStore.kept.size, 0, 'the other copy knows it is signed out')
  check('signed out, everywhere')
}

// ── Apps with a document, and a key ──
const keyed = async (host, apart) => {
  const key = await JoseKey.generate(['ES256'], `key-of-${host}`)
  const metadata = {
    client_id: `https://${host}/client-metadata.json`,
    client_name: 'Notes',
    client_uri: `https://${host}`,
    redirect_uris: [`https://${host}/callback`],
    scope: `${ASKED} transition:generic`,
    response_types: ['code'],
    grant_types: ['authorization_code', 'refresh_token'],
    application_type: 'web',
    token_endpoint_auth_method: 'private_key_jwt',
    token_endpoint_auth_signing_alg: 'ES256',
    dpop_bound_access_tokens: true,
  }
  const keys = { keys: [key.publicJwk] }
  if (apart) {
    metadata.jwks_uri = `https://${host}/jwks.json`
    world.json(metadata.jwks_uri, keys)
  } else {
    metadata.jwks = keys
  }
  world.json(metadata.client_id, metadata)
  return make(metadata, { keyset: [key] })
}
for (const apart of [false, true]) {
  const host = apart ? 'apart.example.com' : 'notes.example.com'
  const client = await keyed(host, apart)
  const session = await signIn(client, ASKED)
  const kind = apart ? 'an app with its keys apart' : 'an app with a key'
  check(`${kind}: signed in`)

  const { scope } = await session.getTokenInfo(false)
  assert.equal(
    scope,
    'atproto repo:com.example.app.note?action=create&action=delete rpc:com.example.app.getNotes?aud=did:web:api.example.com%23notes',
  )
  check(`${kind}: its permission set was read from its publisher and written out`)

  const agent = new Agent(session)
  const note = { $type: 'com.example.app.note', text: 'a note' }
  const made = await agent.com.atproto.repo.createRecord({ repo: did, collection: 'com.example.app.note', record: note })
  const rkey = made.data.uri.split('/').pop()
  await assert.rejects(
    agent.com.atproto.repo.putRecord({ repo: did, collection: 'com.example.app.note', rkey, record: note }),
    { status: 403 },
  )
  await agent.com.atproto.repo.deleteRecord({ repo: did, collection: 'com.example.app.note', rkey })
  await assert.rejects(agent.post({ text: 'no', createdAt: now() }), { status: 403 })
  const { token } = (
    await agent.com.atproto.server.getServiceAuth({ aud: 'did:web:api.example.com#notes', lxm: 'com.example.app.getNotes' })
  ).data
  assert.equal(JSON.parse(Buffer.from(token.split('.')[1], 'base64url')).lxm, 'com.example.app.getNotes')
  await assert.rejects(
    agent.com.atproto.server.getServiceAuth({ aud: 'did:web:api.example.com#notes', lxm: 'com.example.app.getOthers' }),
    { status: 403 },
  )
  check(`${kind}: may do what its set says and nothing else`)

  await session.getTokenInfo(true)
  assert.equal((await agent.com.atproto.server.getSession()).data.did, did)
  await session.signOut()
  await assert.rejects(client.restore(did))
  check(`${kind}: refreshed and signed out`)
}

// ── When it does not go as asked ──
{
  const client = await keyed('other.example.com', false)
  const ask = () => client.authorize(ORIGIN, { scope: 'atproto', state: 's' })
  const denied = await person(await ask(), 'deny')
  assert.equal(denied.status, 303)
  await assert.rejects(client.callback(denied.to.searchParams), (err) => {
    assert.equal(err.params.get('error'), 'access_denied')
    assert.equal(err.state, 's')
    return true
  })
  check('the person says no, and the app is told')

  const url = await ask()
  const wrong = await person(url, 'allow', { handle, password: 'aaaaa-bbbbb-ccccc-ddddd' })
  assert.equal(wrong.status, 400)
  assert.equal(wrong.to, null)
  const right = await person(url, 'allow')
  assert.equal(right.status, 303)
  const twice = await right.press()
  assert.equal(twice.to?.href, right.to.href, 'pressing Allow twice gives the same answer')
  await client.callback(right.to.searchParams)
  for (const late of [await right.press(), await person(url, 'allow')]) {
    assert.equal(late.status, 400)
    assert.ok(!late.to, 'once the code was used, the request is over')
  }
  check('a wrong password, then the right one, pressed twice')

  const silent = await person(await client.authorize(ORIGIN, { scope: 'atproto', prompt: 'none' }), 'allow')
  assert.equal(silent.to.searchParams.get('error'), 'login_required')
  check('an app that wants no page is told that there has to be one')

  await assert.rejects(client.authorize(ORIGIN, { scope: 'atproto repo:app.bsky.feed.post' }), (err) => {
    assert.equal(err.error, 'invalid_scope')
    return true
  })
  check('an app may not ask for more than its document says')
}

console.log(`the reference's OAuth client: ${checked.length} checks passed`)
for (const what of checked) console.log(`  ${what}`)
process.exit(0)
