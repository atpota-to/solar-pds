// What a space's host and a member's server say to somebody who comes with
// a paper: a space credential, a delegation token, an attestation, a notice
// from another server. Everything a paper can have wrong with it. Most are
// written by DIDs whose keys the test holds, since no server would write
// them so. Test use only.
import { P256Keypair, Secp256k1Keypair } from '@atproto/crypto'
import { clock, documents, world } from '../scene.mjs'
import { token, until } from '../book.mjs'
import {
  NOTE, PERSONAL, ROOM, app, arrive, authorize, credentialFor, credentialToken, delegation, delegationToken, jwt, keyPair, macFor, managed, member, note, read, serviceToken, signed, spaceOf,
  stray, writers
} from '../people.mjs'
import { revAt } from '../archives.mjs'
import { desk } from './records.mjs'
import { heard } from './together.mjs'

const S = 'com.atproto.space.'
const M = 'com.atproto.memberspace.'
const make = (person, skey, policy) => person.app.post(`${S}createSpace`, { spaceType: ROOM, skey, policy })
// Two that are nobody's: the name of one leads to no server, which may be so
// only just now, and of the other the directory says that it has no such DID.
const NOBODY = { 'nobody has': 'did:web:nobody.test', 'the directory does not have': 'did:plc:nobodyhasthisone22222222' }

// ── Credentials ──
// Bob's server is asked for his repo in a space whose authority is somebody
// the test plays, so that it can write any credential there could be.
export const credentials = (server) => async (page) => {
  const bob = await arrive(page, server, 'bob')
  const authority = await stray(page, 'the authority')
  const space = spaceOf(authority, 'club')
  const mine = desk(bob, space)
  await page.must('bob writes in it', () => mine.create('one', note('from Bob')))
  const key = await keyPair()
  const good = { space, key, token: await credentialToken(authority, space, key) }
  const list = (credential, query = {}, audience = bob.did, more = {}) => read(server, credential, audience, 'listRecords', { repo: bob.did, ...query }, more)
  const by = async (more = {}, header = {}, holder = key, from = authority) => ({ space, key: holder, token: await credentialToken(from, space, holder, more, header) })

  await page.must('a good one', () => list(good))
  await page.step('the same request again', () => list(good), ({ status }) => status)

  // What it reads, and what must be asked for with it.
  for (const [nsid, query] of Object.entries({ getRecord: { collection: NOTE, rkey: 'one' }, getLatestCommit: {}, listRepoOps: {}, getRepo: {} })) {
    await page.step(`${nsid} without a MAC asked for`, () => read(server, good, bob.did, nsid, { repo: bob.did, ...query }))
    await page.step(`${nsid} with one`, async () => {
      const mac = await macFor(bob.did, nsid === 'getRecord' ? 'record' : 'commit')
      return { mac, answer: await read(server, good, bob.did, nsid, { repo: bob.did, ...query }, mac.header) }
    }, ({ mac, answer }) => ({ status: answer.status, good: nsid === 'getRepo' ? !!answer.headers['atproto-space-commit'] : mac.good(answer) }))
  }
  await page.step('listBlobs', () => read(server, good, bob.did, 'listBlobs', { repo: bob.did }))
  await page.step('getBlob of none', () => read(server, good, bob.did, 'getBlob', { repo: bob.did, cid: 'bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy' }))
  await page.step('a record that is not there', async () => read(server, good, bob.did, 'getRecord', { repo: bob.did, collection: NOTE, rkey: 'none' }, (await macFor(bob.did, 'record')).header))
  await page.step('a repo that is not in the space', async () => {
    const other = await arrive(page, server, 'somebody else here')
    return read(server, good, other.did, 'getLatestCommit', { repo: other.did }, (await macFor(other.did, 'commit')).header)
  })
  await page.step('a repo that is not here', () => read(server, good, 'did:web:other.test', 'listRecords', { repo: 'did:web:other.test' }))
  await page.step('a method for sessions', () => server.ask('GET', `${S}getDelegationToken`, { query: { space }, headers: {} }))

  // How it is sent.
  const with_ = async (change, query = {}) => {
    const headers = await signed(good, bob.did)
    change(headers)
    return server.ask('GET', `${S}listRecords`, { query: { space, repo: bob.did, ...query }, headers })
  }
  await page.step('for another audience', () => list(good, {}, authority.did))
  await page.step('for an audience that is no DID', () => list(good, {}, 'bob'))
  await page.step('for an audience with its service', () => list(good, {}, `${bob.did}#atproto_pds`))
  await page.step('without an audience', () => with_((headers) => delete headers['atproto-space-audience']))
  await page.step('with its audience twice', () => with_((headers) => (headers['atproto-space-audience'] = [bob.did, bob.did])))
  await page.step('without a signature', () => with_((headers) => delete headers.signature))
  await page.step('without what is signed', () => with_((headers) => delete headers['signature-input']))
  await page.step('signed by another key', async () => list({ ...good, key: await keyPair() }))
  await page.step('with its audience changed after it was signed', () => with_((headers) => (headers['atproto-space-audience'] = authority.did)))
  await page.step('with a signature under another label', () => with_((headers) => {
    headers.signature = headers.signature.replace('sig=', 'other=')
    headers['signature-input'] = headers['signature-input'].replace('sig=', 'other=')
  }), ({ status }) => status)
  await page.step('with a signature under a label nothing is signed for', () => with_((headers) => (headers.signature = headers.signature.replace('sig=', 'other='))))
  await page.step('with another tag', () => with_((headers) => (headers['signature-input'] = headers['signature-input'].replace('tag="atproto-space-credential"', 'tag="other"'))))
  await page.step('with less signed', () => with_((headers) => (headers['signature-input'] = headers['signature-input'].replace(' "atproto-space-audience"', ''))))
  await page.step('with more signed', () => with_((headers) => (headers['signature-input'] = headers['signature-input'].replace('("authorization"', '("@method" "authorization"'))))
  await page.step('with a signature that is no form at all', () => with_((headers) => (headers['signature-input'] = '((')))
  // Signed as it stands, with what else may be said of a signature.
  const saying = async (params, credential = good) => {
    const authorization = `Atproto-Space-Credential ${credential.token}`
    const input = `("authorization" "atproto-space-audience");${params}`
    const base = `"authorization": ${authorization}\n"atproto-space-audience": ${bob.did}\n"@signature-params": ${input}`
    const signature = Buffer.from(await credential.key.sign(Buffer.from(base))).toString('base64')
    return server.ask('GET', `${S}listRecords`, { query: { space, repo: bob.did }, headers: { authorization, 'atproto-space-audience': bob.did, 'signature-input': `sig=${input}`, signature: `sig=:${signature}:` } })
  }
  const tag = 'tag="atproto-space-credential"'
  await page.step('with its algorithm named', () => saying(`alg="ecdsa-p256-sha256";${tag}`), ({ status }) => status)
  await page.step('with another algorithm named', () => saying(`alg="ed25519";${tag}`))
  await page.step('with its key named', () => saying(`keyid="${key.did()}";${tag}`), ({ status }) => status)
  await page.step('with another key named', () => saying(`keyid="${authority.kem.did()}";${tag}`))
  await page.step('with the time it was signed at', () => saying(`created=${clock.seconds()};${tag}`), ({ status }) => status)

  // What it says.
  const now = clock.seconds()
  const wrong = {
    'of another type': [{}, { typ: 'JWT' }],
    'without a type': [{}, { typ: undefined }],
    'by another key of the authority': [{}, { kid: '#other' }],
    'without the name of its key': [{}, { kid: undefined }],
    'that has ended': [{ iat: now - 700, exp: now - 100 }],
    'that has ended a moment ago': [{ iat: now - 600, exp: now - 2 }],
    'from a time to come': [{ iat: now + 60, exp: now + 600 }],
    'from a moment to come': [{ iat: now + 3, exp: now + 600 }],
    'that lasts an hour': [{ iat: now, exp: now + 3600 }],
    'that lasts longer': [{ iat: now, exp: now + 3601 }],
    'that ends before it begins': [{ iat: now, exp: now - 1 }],
    'without an end': [{ exp: undefined }],
    'without a beginning': [{ iat: undefined }],
    'without its number': [{ jti: undefined }],
    'bound to no key': [{ cnf: undefined }],
    'bound to what is no DID': [{ cnf: { kid: 'key' } }],
    'without a space': [{ sub: undefined }],
    'for what is no space': [{ sub: 'club' }],
    'for a space of another authority': [{ sub: `at:space/did:web:other.test/${ROOM}/club` }],
    'by what is no DID': [{ iss: 'authority' }],
    'with an audience, which it does not need': [{ aud: 'did:web:other.test' }],
  }
  for (const [name, [more, header]] of Object.entries(wrong)) await page.step(`one ${name}`, async () => list(await by(more, header)), ({ status }) => status)
  await page.step('one bound to a key of the other curve', async () => {
    const other = await Secp256k1Keypair.create()
    return list({ ...(await by({ cnf: { kid: other.did() } })), key })
  })
  // Each is asked for its own space, as nobody has to look for who made a
  // credential that is for another.
  for (const [name, did] of Object.entries(NOBODY)) {
    await page.step(`one by a DID ${name}`, async () => list({ ...(await by({ iss: did, sub: spaceOf({ did }, 'club') })), space: spaceOf({ did }, 'club') }))
  }
  await page.step('one signed by somebody else', async () => list(await by({}, {}, key, { ...authority, key: await Secp256k1Keypair.create() })))
  await page.step('one with nothing in it', () => list({ ...good, token: 'nonsense' }))
  await page.step('one of two parts', () => list({ ...good, token: good.token.split('.').slice(0, 2).join('.') }))
  await page.step('one for another space than is asked for', async () => {
    const other = spaceOf(authority, 'other')
    return server.ask('GET', `${S}listRecords`, { query: { space: other, repo: bob.did }, headers: await signed(good, bob.did) })
  })

  // A signature that is not made with the key that is known has the document
  // looked at afresh. How often is for each server to say, so each of these is
  // about somebody whose document has not been looked at for that before.
  const another = async (part) => {
    const from = await stray(page, part)
    const at = spaceOf(from, 'club')
    await desk(bob, at).create('one', note('from Bob'))
    const one = { space: at, key, token: await credentialToken(from, at, key) }
    const { status } = await list(one)
    if (status !== 200) throw new Error(`${part} is not known: ${status}`)
    return { from, one }
  }
  const changed = (from, next) => {
    const document = documents.get(from.did)
    const [, ...rest] = document.verificationMethod
    documents.set(from.did, { ...document, verificationMethod: [{ ...document.verificationMethod[0], publicKeyMultibase: next.did().slice(8) }, ...rest] })
    return { ...from, key: next }
  }
  const spoilt = ({ token, ...one }) => ({ ...one, token: `${token.slice(0, -2)}${token.at(-2) === 'A' ? 'B' : 'A'}${token.at(-1)}` })
  const second = await another('a second authority')
  await page.step('one with a letter changed', () => list(spoilt(second.one)))
  await page.step('another with a letter changed, a moment later', async () => list(spoilt({ ...second.one, token: await credentialToken(second.from, second.one.space, key) })))
  await page.step('and a good one', () => list(second.one), ({ status }) => status)
  await page.step('one by a key the authority has since changed to, a moment after those', async () => {
    const from = changed(second.from, await Secp256k1Keypair.create())
    return list({ ...second.one, token: await credentialToken(from, second.one.space, key) })
  }, ({ status }) => status)
  const third = await another('a third authority')
  const fresh = { ...third.one, token: await credentialToken(changed(third.from, await Secp256k1Keypair.create()), third.one.space, key) }
  await page.step('one by a key the authority has since changed to', () => list(fresh), ({ status }) => status)
  await page.step('one of a minute ago, by the key it had before', async () => list({ ...third.one, token: await credentialToken(third.from, third.one.space, key, { iat: clock.seconds() - 60, exp: clock.seconds() + 540 }) }))

  // Bob's account sleeps.
  await server.deactivate(bob)
  await page.step('while the account sleeps', () => list(fresh))
  await server.activate(bob)
  await page.step('when it is awake again', () => list(fresh), ({ status }) => status)
}

// ── Asking to be let in ──
export const lettingIn = (host, guest) => async (page) => {
  // A server that has just started may take a token from before that for one
  // that was used already. The oldest that is to be let in here was made ten
  // seconds ago.
  await host.hasRunFor(12)
  const alice = await arrive(page, host, 'alice')
  const bob = await arrive(page, guest, 'bob')
  const space = spaceOf(alice, 'club')
  await page.must('a space of members', () => make(alice, 'club', member()))
  await page.must('a member', () => alice.app.post(`${M}putMembers`, { space, members: [{ did: bob.did, read: true, write: true }] }))
  const key = await keyPair()
  const ask = (more = {}) => authorize(host, { space, credentialKey: key.did(), ...more })
  const as = async (person, more = {}) => ask({ delegationToken: await delegation(person, space), ...more })

  await page.step('a delegation token', () => delegation(bob, space), token)
  await page.step('a delegation token for a space nobody has', () => delegation(bob, `at:space/did:web:other.test/${ROOM}/none`), token)
  await page.must('the member', () => as(bob), ({ json }) => ({ ...token(json.credential), rest: Object.keys(json).sort() }))
  await page.step('the authority, before anybody wrote', () => as(alice), ({ json }) => Object.keys(json).sort())
  await desk(alice, space).create('one', note('one'))
  await page.step('the authority, once she wrote', () => as(alice), ({ json }) => Object.keys(json).sort())
  await page.step('nobody', () => ask())
  await page.step('the same token twice', async () => {
    const delegationToken = await delegation(bob, space)
    const first = await ask({ delegationToken })
    const second = await ask({ delegationToken })
    return { first: first.status, second: second.json }
  })
  await page.step('a session along with it, which is not looked at', async () =>
    authorize(host, { space, credentialKey: key.did(), delegationToken: await delegation(bob, space) }, { authorization: 'Bearer nonsense' }), ({ status }) => status)

  // The key, the space.
  await page.step('a key of the other curve', async () => as(bob, { credentialKey: (await Secp256k1Keypair.create()).did() }))
  await page.step('a key that is none', () => as(bob, { credentialKey: 'did:web:other.test' }))
  await page.step('a space that is not there', async () => ask({ space: spaceOf(alice, 'none'), delegationToken: await delegation(bob, spaceOf(alice, 'none')) }))
  await page.step('a space of an authority that is not here', async () => ask({ space: `at:space/${bob.did}/${ROOM}/club` }))
  await page.step('a token for another space', async () => ask({ delegationToken: await delegation(bob, spaceOf(alice, 'none')) }))

  // Tokens nobody's server would write.
  const erin = await stray(page, 'erin')
  await alice.app.post(`${M}putMembers`, { space, members: [{ did: erin.did, read: true, write: true }] })
  const by = async (more, header, from = erin) => ask({ delegationToken: await delegationToken(from, space, more, header) })
  await page.must('one by a member with a server of her own', () => by(), ({ status }) => status)
  const now = clock.seconds()
  const wrong = {
    'for another audience': [{ aud: 'did:web:other.test#atproto_pds' }],
    'for the authority without its service': [{ aud: alice.did }],
    'without an audience': [{ aud: undefined }],
    'of another type': [{}, { typ: 'JWT' }],
    'by another key': [{}, { kid: '#other' }],
    'that has ended': [{ iat: now - 120, exp: now - 60 }],
    'from a time to come': [{ iat: now + 60, exp: now + 120 }],
    'without a number': [{ jti: undefined }],
    'by what is no DID': [{ iss: 'erin' }],
    ...Object.fromEntries(Object.entries(NOBODY).map(([name, iss]) => [`by a DID ${name}`, [{ iss }]])),
    'by another member, but signed by her': [{ iss: bob.did }],
    'for what is no space': [{ sub: 'club' }],
  }
  for (const [name, [more, header]] of Object.entries(wrong)) await page.step(`one ${name}`, () => by(more, header))
  await page.step('one that ended a moment ago', () => by({ iat: clock.seconds() - 10, exp: clock.seconds() - 2 }))
  await page.step('one that lasts ten minutes', () => by({ exp: clock.seconds() + 600 }), ({ status }) => status)
  await page.step('one that lasts a year', () => by({ exp: clock.seconds() + 365 * 86400 }))
  await page.step('one with nothing in it', () => ask({ delegationToken: 'nonsense' }))
  await page.step('a space credential in its place', async () => ask({ delegationToken: await credentialToken(erin, space, key) }))
  const frank = await stray(page, 'frank')
  await page.step('one by somebody who is no member', () => by({}, {}, frank))

  // Apps.
  const known = await app(page, 'known-app')
  const other = await app(page, 'other-app')
  const audience = `${alice.did}#atproto_pds`
  await page.must('a space for one app', () => alice.app.post(`${S}updateSpace`, { space, policy: member({ allowedApps: [known.id] }) }))
  await page.step('without an attestation', () => as(bob))
  await page.step('a stranger without one', () => by({}, {}, frank))
  await page.step('with one', async () => as(bob, { clientAttestation: await known.attest(audience) }), ({ status }) => status)
  await page.step('with one, twice', async () => {
    const clientAttestation = await known.attest(audience)
    return { first: (await as(bob, { clientAttestation })).status, second: (await as(bob, { clientAttestation })).json }
  })
  await page.step('by another app', async () => as(bob, { clientAttestation: await other.attest(audience) }))
  await page.step('for another audience', async () => as(bob, { clientAttestation: await known.attest('did:web:other.test#atproto_pds') }))
  await page.step('signed by the key of another app', async () => as(bob, { clientAttestation: await (await import('@atproto/space')).createClientAttestation({ clientId: known.id, aud: audience, kid: 'one', keypair: other.key }) }))
  await page.step('by a key it does not have', async () => as(bob, { clientAttestation: await (await import('@atproto/space')).createClientAttestation({ clientId: known.id, aud: audience, kid: 'two', keypair: known.key }) }))
  await page.step('by an app nobody finds', async () => as(bob, { clientAttestation: await (await import('@atproto/space')).createClientAttestation({ clientId: 'https://nowhere.apps.internal/client.json', aud: audience, kid: 'one', keypair: known.key }) }))
  await page.step('that has nothing in it', () => as(bob, { clientAttestation: 'nonsense' }))
  await page.step('a wrong one where none is needed', async () => {
    await alice.app.post(`${S}updateSpace`, { space, policy: member() })
    return as(bob, { clientAttestation: 'nonsense' })
  })

  // Policies.
  const open = async (name, policy) => {
    await alice.app.post(`${S}updateSpace`, { space, policy })
    await page.step(`${name}: nobody`, () => ask(), ({ status }) => status)
    await page.step(`${name}: a stranger`, () => by({}, {}, frank), ({ status }) => status)
    await page.step(`${name}: a member`, () => as(bob), ({ status }) => status)
  }
  await open('open to read', member({ publicRead: true }))
  await open('open to write only', member({ publicWrite: true }))
  await open('open to read, by one app', member({ publicRead: true, allowedApps: [known.id] }))
  await open('open to no app', member({ allowedApps: [] }))
  await open('personal', PERSONAL)

  // The host sleeps, the space goes.
  await page.step('the authority sleeps', async () => {
    await host.deactivate(alice)
    try {
      return await ask()
    } finally {
      await host.activate(alice)
    }
  })
  await alice.app.post(`${S}updateSpace`, { space, policy: member() })
  await alice.app.post(`${S}deleteSpace`, { space })
  await page.step('a space that is deleted, for a member', () => as(bob))
  await page.step('a space that is deleted, for nobody', () => ask())
  await page.step('a space that is deleted, with a token that is none', () => ask({ delegationToken: 'nonsense' }))

  // A personal one, of which nobody else ever heard.
  const mine = spaceOf(alice, 'mine')
  await alice.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'mine', policy: PERSONAL })
  await alice.app.post(`${S}deleteSpace`, { space: mine })
  await page.step('a personal space that is deleted, for its owner', async () => ask({ space: mine, delegationToken: await delegation(alice, mine) }))
  await page.step('a personal space that is deleted, for nobody', () => ask({ space: mine }))
}

// The writers of a space, for whoever has a credential.
export const whoWrote = (host, guest) => async (page) => {
  const alice = await arrive(page, host, 'alice')
  const bob = await arrive(page, guest, 'bob')
  const space = spaceOf(alice, 'club')
  await page.must('a space', () => make(alice, 'club', member({ publicWrite: true })))
  const credential = await credentialFor(host, space, alice)
  await page.step('nobody yet', () => writers(host, credential))
  await desk(alice, space).create('one', note('one'))
  await desk(bob, space).create('one', note('one'))
  await heard(host, alice, space, bob, guest)
  await page.step('two of them', () => writers(host, credential))
  await page.step('one to a page', async () => {
    const first = await writers(host, credential, { limit: 1 })
    const second = await writers(host, credential, { limit: 1, cursor: first.json.cursor })
    const third = await writers(host, credential, { limit: 1, cursor: second.json.cursor })
    return [first, second, third].map(({ json }) => ({ repos: json.repos.map(({ repo }) => repo), cursor: json.cursor ? json.cursor === json.repos.at(-1)?.spaceRev : null }))
  })
  await page.step('from a cursor that is none', () => writers(host, credential, { cursor: 'nonsense' }))
  await page.step('for another audience', () => read(host, credential, bob.did, 'listWriters', {}))
  await page.step('of another space', async () => host.ask('GET', `${S}listWriters`, { query: { space: spaceOf(alice, 'other') }, headers: await signed(credential, alice.did) }))
  await page.step('at a server that is not its host', () => read(guest, credential, alice.did, 'listWriters', {}))
  await page.step('one writes again and is last', async () => {
    await desk(alice, space).create('two', note('two'))
    return writers(host, credential)
  }, ({ json }) => json.repos.map(({ repo }) => repo))
  await page.step('one is taken out', async () => {
    await alice.app.post(`${S}removeWriter`, { space, repo: bob.did })
    return writers(host, credential)
  }, ({ json }) => json.repos)
  await page.step('one who never wrote', () => alice.app.post(`${S}removeWriter`, { space, repo: 'did:web:other.test' }))
  await page.step('out of a space that is not there', () => alice.app.post(`${S}removeWriter`, { space: spaceOf(alice, 'none'), repo: bob.did }))
  await page.step("out of another's space", () => alice.app.post(`${S}removeWriter`, { space: `at:space/did:web:other.test/${ROOM}/club`, repo: bob.did }))
}

// ── Notices from one server to another ──
export const notices = (server) => async (page) => {
  const alice = await arrive(page, server, 'alice')
  const dora = await arrive(page, server, 'dora')
  const erin = await stray(page, 'erin')
  const frank = await stray(page, 'frank')
  const space = spaceOf(alice, 'club')
  await page.must('a space', () => make(alice, 'club', member()))
  await page.must('a member with a server of her own', () => alice.app.post(`${M}putMembers`, { space, members: [{ did: erin.did, read: true, write: true }] }))
  const reader = await credentialFor(server, space, alice)
  // What the host has now, and whether it is another revision of the space
  // than when it was last looked at.
  let last
  const list = async () => {
    const [{ spaceRev, ...one }] = (await writers(server, reader)).json.repos
    const moved = spaceRev !== last
    last = spaceRev
    return { ...one, moved }
  }
  const lxm = `${S}notifyRepoUpdate`
  const data = (byte) => ({ $bytes: Buffer.alloc(32, byte).toString('base64').replace(/=+$/, '') })
  const tell = async (body = {}, { from = erin, header, ...claims } = {}) =>
    server.ask('POST', lxm, {
      json: { space, repo: erin.did, repoRev: revAt(), data: data(1), ...body },
      headers: { authorization: `Bearer ${await serviceToken(from, { aud: `${alice.did}#atproto_pds`, lxm, ...claims }, header)}` },
    })
  const first = page.know(revAt(-120), 'the first rev')
  await page.must('a notice', () => tell({ repoRev: first }), async ({ status }) => ({ status, list: await list() }))
  const second = page.know(revAt(-60), 'the second rev')
  await page.step('a later one, addressed to the authority alone', () => tell({ repoRev: second, data: data(2) }, { aud: alice.did }), async ({ status }) => ({ status, list: await list() }))
  await page.step('an earlier one, which changes nothing', () => tell({ repoRev: first, data: data(3) }), async ({ status }) => ({ status, list: await list() }))
  await page.step('the same again', () => tell({ repoRev: second, data: data(4) }), async ({ status }) => ({ status, list: await list() }))
  await page.step('one from a time to come', () => tell({ repoRev: revAt(600) }))
  await page.step('one from a little ahead', () => tell({ repoRev: page.know(revAt(120), 'a rev a little ahead') }), async ({ status }) => ({ status, list: await list() }))
  await page.step('one with a rev that is none', () => tell({ repoRev: 'nonsense' }))
  await page.step("about another's repo", () => tell({ repo: frank.did }))
  await page.step('for another audience', () => tell({}, { aud: 'did:web:other.test' }))
  await page.step('for another service of the authority', () => tell({}, { aud: `${alice.did}#other` }))
  await page.step('for another method', () => tell({}, { lxm: `${S}getRecord` }))
  await page.step('for no method', () => tell({}, { lxm: undefined }))
  await page.step('that has ended', () => tell({}, { iat: clock.seconds() - 120, exp: clock.seconds() - 60 }))
  await page.step('of another type', () => tell({}, { header: { typ: 'at+jwt' } }))
  for (const [name, did] of Object.entries(NOBODY)) await page.step(`by a DID ${name}`, () => tell({ repo: did }, { iss: did }))
  await page.step('signed by somebody else', () => tell({}, { from: { ...erin, key: frank.key } }))
  await page.step('with nothing to say who sends it', () => server.ask('POST', lxm, { json: { space, repo: erin.did, repoRev: revAt(), data: data(1) } }))
  await page.step('with what is no token', () => server.ask('POST', lxm, { json: { space, repo: erin.did, repoRev: revAt(), data: data(1) }, headers: { authorization: 'Bearer nonsense' } }))
  await page.step('a space that is not there', () => tell({ space: spaceOf(alice, 'none') }))
  await page.step('a space of an authority that is not here', () => tell({ space: spaceOf(frank, 'club') }, { aud: frank.did }))
  await page.step('by somebody who is no member', () => tell({ repo: frank.did }, { from: frank }))
  await page.step('a personal space, by somebody', async () => {
    await make(alice, 'mine', PERSONAL)
    return tell({ space: spaceOf(alice, 'mine') })
  })
  await page.step('after she is taken off', async () => {
    await alice.app.post(`${M}removeMembers`, { space, dids: [erin.did] })
    return tell({ repoRev: revAt(200) })
  })
  await page.step('a neighbour who is a member writes, and it is known at once', async () => {
    await alice.app.post(`${M}putMembers`, { space, members: [{ did: dora.did, read: true, write: true }] })
    await desk(dora, space).create('one', note('from Dora'))
    return heard(server, alice, space, dora, server)
  }, ({ repo, data }) => ({ repo, data }))
  await page.step('after the space is deleted', async () => {
    await alice.app.post(`${S}deleteSpace`, { space })
    return tell({ repoRev: revAt(250) })
  })
}

// Credentials taken back by the authority that gave them.
export const takenBack = (server) => async (page) => {
  const bob = await arrive(page, server, 'bob')
  const authority = await stray(page, 'the authority')
  const other = await stray(page, 'another authority')
  const space = spaceOf(authority, 'club')
  await page.must('bob writes in it', () => desk(bob, space).create('one', note('one')))
  const key = await keyPair()
  const give = async (jti) => ({ space, key, token: await credentialToken(authority, space, key, { jti }) })
  const see = (credential) => read(server, credential, bob.did, 'listRecords', { repo: bob.did, excludeValues: true })
  const lxm = `${S}notifyCredentialsRevoked`
  const tell = async (body = {}, { from = authority, header, ...claims } = {}) =>
    server.ask('POST', lxm, { json: { space, credentials: ['first'], ...body }, headers: { authorization: `Bearer ${await serviceToken(from, { aud: bob.did, lxm, ...claims }, header)}` } })
  const [first, second] = [await give('first'), await give('second')]
  await page.must('before', async () => ({ first: (await see(first)).status, second: (await see(second)).status }))
  await page.must('one is taken back', () => tell(), ({ status }) => status)
  await page.step('it reads no more', () => see(first))
  await page.step('the other does', () => see(second), ({ status }) => status)
  await page.step('said again', () => tell(), ({ status }) => status)
  await page.step('one that nobody has seen', () => tell({ credentials: ['never seen'] }), ({ status }) => status)
  await page.step('a hundred', () => tell({ credentials: Array.from({ length: 100 }, (_, i) => `n${i}`) }), ({ status }) => status)
  await page.step('a hundred and one', () => tell({ credentials: Array.from({ length: 101 }, (_, i) => `n${i}`) }))
  await page.step('none', () => tell({ credentials: [] }))
  await page.step('one without a name', () => tell({ credentials: [''] }))
  await page.step('by another authority', () => tell({ credentials: ['second'] }, { from: other }))
  await page.step("for another authority's space", () => tell({ space: spaceOf(other, 'club'), credentials: ['second'] }, { from: other }), async ({ status }) => ({ status, still: (await see(second)).status }))
  await page.step('for an audience that is not here', () => tell({}, { aud: 'did:web:other.test' }))
  await page.step('for the service of an account here', () => tell({}, { aud: `${bob.did}#atproto_pds` }))
  await page.step('for another method', () => tell({}, { lxm: `${S}notifyRepoUpdate` }))
  await page.step('signed by somebody else', () => tell({}, { from: { ...authority, key: other.key } }))
  await page.step('about a space in which nobody here wrote', () => tell({ space: spaceOf(authority, 'empty') }), ({ status }) => status)
}

// What a member's server sends to the host of a space elsewhere, seen from
// there: the authority's server is played by the test.
export const sending = (server) => async (page) => {
  let answer = () => [200]
  const bob = await arrive(page, server, 'bob')
  const authority = await stray(page, 'the authority', (request) => answer(request))
  const space = spaceOf(authority, 'club')
  const mine = desk(bob, space)
  const sent = () => authority.heard.filter(({ nsid }) => nsid === `${S}notifyRepoUpdate`)
  const tidy = async ({ method, nsid, headers, json }) => {
    const { commit } = (await mine.commit()).json
    const [scheme, jwtoken] = headers.authorization.split(' ')
    return { method, nsid, type: headers['content-type'], body: { ...json, repoRev: json.repoRev === commit.rev ? 'the head' : json.repoRev, data: json.data }, scheme, token: token(jwtoken) }
  }
  await page.must('a first write', () => mine.create('one', note('one')), ({ status }) => status)
  await page.step('is told before it is answered', async () => sent().length)
  await page.must('what is told', () => until('a notice', () => sent().at(-1)), tidy)
  await page.step('a second write', () => mine.create('two', note('two')).then(() => until('the head to be told', async () => {
    const { commit } = (await mine.commit()).json
    return sent().find(({ json }) => json.repoRev === commit.rev)
  })), async (one) => (await tidy(one)).body)
  await page.step('what changes nothing tells nothing', async () => {
    const before = sent().length
    await mine.remove('none')
    await mine.apply([])
    return sent().length - before
  })
  // Refused, or not answered, a write stands.
  const head = async () => (await mine.commit()).json.commit.rev
  const refusals = {
    'the host knows no such space': [400, { error: 'SpaceNotFound', message: 'none' }],
    'the host says no': [403, { error: 'Forbidden', message: 'no' }],
  }
  for (const [name, said] of Object.entries(refusals)) {
    answer = () => said
    await page.step(`${name}: the write`, () => mine.put('three', note(name)), ({ status }) => status)
    const rev = await head()
    await until('it to be told', () => sent().some(({ json }) => json.repoRev === rev)).catch(() => {})
    answer = () => [200]
    const before = sent().length
    clock.moveOn(3600)
    await page.step(`${name}: an hour on`, async () => {
      // Longer than the reference takes between two looks.
      await new Promise((resolve) => setTimeout(resolve, 11_000))
      return sent().slice(before).length
    })
  }
}
