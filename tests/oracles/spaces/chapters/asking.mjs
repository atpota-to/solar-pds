// Who may ask for what, and what is said to a request that is not one: all
// 29 methods, by the account's own session of each kind and by nobody.
import { clock, world } from '../scene.mjs'
import { headers } from '../book.mjs'
import { NOTE, ROOM, arrive, credentialFor, keyPair, member, note, signed, spaceOf } from '../people.mjs'
import { archiveOf, metaOf } from '../archives.mjs'

const short = (nsid) => nsid.split('.').slice(2).join('.')

// Every method, with a request that is good for somebody who may: `space` is
// a room of `me` with one note, `blob`, in it. In the order they can be
// asked in, since the last take away what the first need.
const requests = async ({ me, space, blob }) => {
  const mine = { space, repo: me.did }
  const at = { collection: NOTE, rkey: 'one' }
  return [
    ['GET', 'com.atproto.space.listSpaces', { query: {} }],
    ['POST', 'com.atproto.space.createSpace', { json: { spaceType: ROOM, skey: 'another', policy: member() } }],
    ['GET', 'com.atproto.space.getSpace', { query: { space } }],
    ['POST', 'com.atproto.space.updateSpace', { json: { space, policy: member({ publicRead: true }) } }],
    ['GET', 'com.atproto.space.getDelegationToken', { query: { space } }],
    ['POST', 'com.atproto.space.createRecord', { json: { ...mine, collection: NOTE, rkey: 'two', record: note('two') } }],
    ['POST', 'com.atproto.space.putRecord', { json: { ...mine, ...at, record: note('one again') } }],
    ['POST', 'com.atproto.space.applyWrites', { json: { ...mine, writes: [{ $type: 'com.atproto.space.applyWrites#create', collection: NOTE, rkey: 'three', value: note('three') }] } }],
    ['POST', 'com.atproto.space.deleteRecord', { json: { ...mine, collection: NOTE, rkey: 'two' } }],
    ['GET', 'com.atproto.space.getRecord', { query: { ...mine, ...at } }],
    ['GET', 'com.atproto.space.listRecords', { query: mine }],
    ['GET', 'com.atproto.space.getLatestCommit', { query: mine }],
    ['GET', 'com.atproto.space.listRepoOps', { query: mine }],
    ['GET', 'com.atproto.space.getRepo', { query: mine }],
    ['GET', 'com.atproto.space.listBlobs', { query: mine }],
    ['GET', 'com.atproto.space.getBlob', { query: { ...mine, cid: blob } }],
    ['GET', 'com.atproto.space.listWriters', { query: { space } }],
    ['POST', 'com.atproto.space.authorizeSpaceSync', { json: { space, credentialKey: (await keyPair()).did() } }],
    ['POST', 'com.atproto.space.notifyRepoUpdate', { json: { ...mine, repoRev: '3l4aaaaaaaa22', data: { $bytes: 'aaaa' } } }],
    ['POST', 'com.atproto.space.notifyCredentialsRevoked', { json: { space, credentials: ['one'] } }],
    ['POST', 'com.atproto.memberspace.putMembers', { json: { space, members: [{ did: 'did:web:friend.test', read: true, write: true }] } }],
    ['GET', 'com.atproto.memberspace.listMembers', { query: { space } }],
    ['POST', 'com.atproto.memberspace.removeMembers', { json: { space, dids: ['did:web:friend.test'] } }],
    ['GET', 'com.atproto.space.exportSpaceMeta', { query: { space } }],
    ['POST', 'com.atproto.space.importSpaceMeta', { body: await metaOf(space, member()), type: 'application/vnd.dasl.star' }],
    ['POST', 'com.atproto.space.importRepo', { body: await archiveOf(space, me.did, { [`${NOTE}/one`]: note('one') }), type: 'application/vnd.dasl.star' }],
    ['POST', 'com.atproto.space.removeWriter', { json: { space, repo: me.did } }],
    ['POST', 'com.atproto.space.clearRecords', { json: mine }],
    ['POST', 'com.atproto.space.deleteSpace', { json: { space } }],
  ]
}

const furnish = async (page, me) => {
  const space = spaceOf(me, 'main')
  const { json } = await page.must('a blob', () => me.app.ask('POST', 'com.atproto.repo.uploadBlob', { body: Buffer.from('a picture, as far as anyone knows'), type: 'image/png' }))
  await page.must('a room', () => me.app.post('com.atproto.space.createSpace', { spaceType: ROOM, skey: 'main', policy: member() }))
  await page.must('a note in it', () =>
    me.app.post('com.atproto.space.createRecord', { space, repo: me.did, collection: NOTE, rkey: 'one', record: { ...note('one'), picture: json.blob } }))
  return { me, space, blob: json.blob.ref.$link }
}

// Each of the 29 by nobody and by sessions that may not.
export const whoMayAsk = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const room = await furnish(page, me)
  const all = await requests(room)
  const askers = {
    nobody: server.nobody(),
    'an app password': await server.signIn(me, await server.appPassword(me, 'plain'), 'app password'),
    'a privileged app password': await server.signIn(me, await server.appPassword(me, 'privileged', true), 'app password'),
    'an app let in without a word of spaces': await server.letIn(me, 'atproto transition:generic transition:chat.bsky blob:*/*'),
  }
  for (const [who, session] of Object.entries(askers)) {
    for (const [method, nsid, request] of all) {
      await page.step(`${short(nsid)} by ${who}`, () => session.ask(method, nsid, request))
    }
  }
  for (const [method, nsid, request] of all) {
    await page.step(`${short(nsid)} by an app that may`, () => me.app.ask(method, nsid, request))
  }
}

// What the header that says who asks can have wrong with it.
export const wrongWords = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const { space } = await furnish(page, me)
  const get = (nsid, authorization, more = {}) =>
    server.ask('GET', `com.atproto.space.${nsid}`, { query: { space, ...(nsid === 'getSpace' ? {} : { repo: me.did, collection: NOTE, rkey: 'one' }) }, headers: { ...(authorization ? { authorization } : {}), ...more } })
  const { token, key } = await credentialFor(server, space, me)
  for (const nsid of ['getSpace', 'getRecord']) {
    await page.step(`${nsid} with one word`, () => get(nsid, 'Bearer'))
    await page.step(`${nsid} with three words`, () => get(nsid, 'Bearer one two'))
    await page.step(`${nsid} with a scheme nobody has`, () => get(nsid, 'Digest one'))
    await page.step(`${nsid} with no token at all in it`, () => get(nsid, 'Bearer nonsense'))
    await page.step(`${nsid} with a space credential as a bearer`, () => get(nsid, `Bearer ${token}`))
    await page.step(`${nsid} with a DPoP token and no proof`, () => get(nsid, 'DPoP nonsense'), ({ status, json }) => ({ status, error: json.error }))
  }
  await page.step('getSpace with a space credential', async () => get('getSpace', undefined, await signed({ token, key }, me.did)))
  await page.step('getSpace with a space credential, its scheme in small letters', async () =>
    get('getSpace', undefined, { ...(await signed({ token, key }, me.did)), authorization: `atproto-space-credential ${token}` }))

  // Requests that are no such request.
  const mine = { space, repo: me.did }
  const { app } = me
  await page.step('a method that reads, asked to write', () => app.ask('POST', 'com.atproto.space.getSpace', { json: { space } }))
  await page.step('a method that writes, asked to read', () => app.ask('GET', 'com.atproto.space.createSpace', { query: { space } }))
  for (const nsid of ['com.atproto.space.nothing', 'com.atproto.space.confirmRegistration', 'com.atproto.space.notifySpaceUpdate', 'com.atproto.managedspace.checkAccess']) {
    await page.step(`${short(nsid)}, which is not served`, () => app.ask('GET', nsid, { query: { space } }))
  }
  await page.step('no space named', () => app.get('com.atproto.space.getSpace', {}))
  await page.step('a space that is no space', () => app.get('com.atproto.space.getSpace', { space: 'at://nonsense' }))
  await page.step('a record in the place of a space', () => app.get('com.atproto.space.getSpace', { space: `${space}/${me.did}/${NOTE}/one` }))
  await page.step('a repo that is no DID', () => app.get('com.atproto.space.listRecords', { space, repo: me.handle }))
  await page.step('a page of none', () => app.get('com.atproto.space.listRecords', { ...mine, limit: 0 }))
  await page.step('a page of too many', () => app.get('com.atproto.space.listRecords', { ...mine, limit: 1001 }))
  await page.step('a page of a word', () => app.get('com.atproto.space.listRecords', { ...mine, limit: 'many' }))
  await page.step('a body that is no JSON', () => app.ask('POST', 'com.atproto.space.deleteSpace', { body: '{', type: 'application/json' }), ({ status, json }) => ({ status, error: json?.error }))
  await page.step('a body without what it must have', () => app.post('com.atproto.space.createRecord', { space, repo: me.did, collection: NOTE }))
  await page.step('a body packed in a way nobody knows', () => app.ask('POST', 'com.atproto.space.updateSpace', { json: { space, policy: member() }, headers: { 'content-encoding': 'nonsense' } }))
  await page.step('no body', () => app.ask('POST', 'com.atproto.space.deleteSpace', {}))
  await page.step('an archive said to be JSON', () => app.ask('POST', 'com.atproto.space.importRepo', { body: '{}', type: 'application/json' }))
  await page.step('a method with another service named, which is answered here all the same', () =>
    app.get('com.atproto.space.getSpace', { space }, { 'atproto-proxy': 'did:web:other.test#other' }))

  // A method for another service, none of which is there to be found, so that
  // nothing has to be sent on.
  const phone = await server.signIn(me, await server.appPassword(me, 'phone'), 'app password')
  const strangers = {
    'whose DID nobody has': 'did:plc:nobodyhasthisone22222222#other',
    'whose server says it has no such DID': 'did:web:none.test#other',
    'whose DID does not name it': `${me.did}#other`,
    'whose DID names it in capitals': `${me.did}#ATPROTO_PDS`,
    'of a DID of a kind nobody knows': 'did:example:other#other',
    'whose server does not answer': 'did:web:nowhere.test#other',
  }
  world.names.set('none.test', () => new Response('', { status: 404 }))
  for (const [which, named] of Object.entries(strangers)) {
    await page.step(`a method for a service ${which}`, () => phone.get('test.solar.getThing', {}, { 'atproto-proxy': named }))
  }

  // An access token lasts two hours, and is then of no use by itself.
  const session = await server.signIn(me, await server.appPassword(me, 'old'), 'app password')
  clock.moveOn(3 * 3600)
  await page.step('a session that has ended', () => session.get('com.atproto.space.getSpace', { space }))
}

// Tokens another service would take as the account's word on spaces.
export const tokensForOthers = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const plain = await server.signIn(me, await server.appPassword(me, 'plain'), 'app password')
  const any = await server.letIn(me, 'atproto rpc:*?aud=did:web:other.test%23other')
  const one = await server.letIn(me, 'atproto rpc:com.atproto.managedspace.checkAccess?aud=*')
  for (const name of ['space.notifyRepoUpdate', 'space.notifyCredentialsRevoked', 'space.notifySpaceUpdate', 'managedspace.checkAccess', 'space.getRecord']) {
    for (const [who, session] of Object.entries({ 'an app password': plain, 'an app that may call every method': any, 'an app that may call checkAccess': one })) {
      await page.step(`a token for ${name}, for ${who}`, () =>
        session.get('com.atproto.server.getServiceAuth', { aud: 'did:web:other.test#other', lxm: `com.atproto.${name}` }), ({ status, json }) => ({ status, token: typeof json.token }))
    }
  }
}

// The headers a client in a browser reads if they are there, and those an
// answer may depend on.
const WANTED = ['atproto-space-commit', 'atproto-space-record', 'signature-input', 'signature', 'dpop-nonce', 'www-authenticate', 'retry-after']
const VARIES = ['authorization', 'accept-signature']
export const forBrowsers = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const { space, blob } = await furnish(page, me)
  const mine = { space, repo: me.did }
  const mac = { 'accept-signature': `mac=("atproto-space-commit";sf);keyid="${(await keyPair()).did()}";tag="atproto-space-commit"` }
  const list = (value) => value?.split(',').map((one) => one.trim().toLowerCase()).sort() ?? null
  // Not the headers themselves, of which a server may send more, but what
  // comes of them for a page and for what lies between it and the server.
  const look = ({ status, headers: sent }) => {
    const [open, shown, vary] = ['access-control-allow-origin', 'access-control-expose-headers', 'vary'].map((name) => list(sent[name]) ?? [])
    return {
      status,
      open: open.includes('*') || open.includes(origin.origin),
      hidden: WANTED.filter((name) => name in sent && !shown.includes(name)),
      private: list(sent['cache-control'])?.includes('private') ?? false,
      varies: VARIES.filter((name) => vary.includes(name)),
      type: sent['content-type']?.split(';')[0] ?? null,
      challenge: sent['www-authenticate'] ?? null,
      file: sent['content-disposition'] ?? null,
      policy: sent['content-security-policy'] ?? null,
      sniff: sent['x-content-type-options'] ?? null,
    }
  }
  const origin = { origin: 'https://app.test' }
  const { token, key } = await credentialFor(server, space, me)
  const steps = {
    'a record, for a session': () => me.app.get('com.atproto.space.getRecord', { ...mine, collection: NOTE, rkey: 'one' }, origin),
    'a commit with a MAC, for a session': () => me.app.get('com.atproto.space.getLatestCommit', mine, { ...origin, ...mac }),
    'an archive, for a session': () => me.app.get('com.atproto.space.getRepo', mine, origin),
    'a blob, for a session': () => me.app.get('com.atproto.space.getBlob', { ...mine, cid: blob }, origin),
    'a commit with a MAC, for a credential': async () =>
      server.ask('GET', 'com.atproto.space.getLatestCommit', { query: mine, headers: { ...origin, ...mac, ...(await signed({ token, key }, me.did)) } }),
    'a page of records, for a credential': async () =>
      server.ask('GET', 'com.atproto.space.listRecords', { query: mine, headers: { ...origin, ...(await signed({ token, key }, me.did)) } }),
    'a refusal, for a session': () => me.app.get('com.atproto.space.getRecord', { ...mine, collection: NOTE, rkey: 'none' }, origin),
    'a refusal, for a credential': async () =>
      server.ask('GET', 'com.atproto.space.listRecords', { query: mine, headers: { ...origin, ...(await signed({ token, key }, 'did:web:other.test')) } }),
    'a refusal, for nobody': () => server.ask('GET', 'com.atproto.space.listRecords', { query: mine, headers: origin }),
  }
  // Refusals are looked at here as answers are, so the step gives a copy.
  for (const [name, ask] of Object.entries(steps)) await page.step(name, async () => look(await ask()))
  await page.step('what may be sent, asked beforehand', async () => {
    const answer = await server.request('OPTIONS', `/xrpc/com.atproto.space.getRepo?${new URLSearchParams(mine)}`, {
      headers: { ...origin, 'access-control-request-method': 'GET', 'access-control-request-headers': 'accept-signature,atproto-space-audience,authorization,dpop,signature,signature-input' },
    })
    return { status: answer.status, ...headers(answer, 'access-control-allow-origin', 'access-control-max-age'), headers: list(answer.headers['access-control-allow-headers']) }
  })
}
