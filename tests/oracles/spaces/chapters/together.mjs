// A space whose authority has its account on one server and a member on the
// other, as apps use it: with the published clients, each release of them.
// Test use only.
import { P256Keypair } from '@atproto/crypto'
import { l } from '@atproto/lex-schema'
import { clock, traffic, world } from '../scene.mjs'
import { until } from '../book.mjs'
import { NOTE, PHOTO, ROOM, app, arrive, credentialFor, delegation, member, note, read, spaceOf, writers } from '../people.mjs'
import { desk } from './records.mjs'

const S = 'com.atproto.space.'
const RELEASES = { '0.2.0': '@atproto/lex-space', '0.1.3': 'lex-space-0.1.3' }

// ── The types, as an app built on lexicons has them ──
const noteType = l.record('any', NOTE, l.object({ text: l.string(), picture: l.optional(l.blob({ allowLegacy: false })) }))
const photoType = l.record('any', PHOTO, l.object({ picture: l.blob({ allowLegacy: false }) }))
const roomType = l.space('any', ROOM, [l.typedRef(() => noteType), l.typedRef(() => photoType)])

// Waits until the host has heard of a repo as it is now.
export const heard = async (host, authority, space, person, server, seconds) => {
  const { json } = await server.sessionOf(person, 'any', person.app.fetchHandler).get(`${S}getLatestCommit`, { space, repo: person.did })
  const credential = await credentialFor(host, space, authority)
  return until(`the host to hear of ${person.name}`, async () => {
    const { json: said } = await writers(host, credential)
    return said?.repos?.find(({ repo, repoRev }) => repo === person.did && repoRev >= json.commit.rev)
  }, seconds)
}

// What a client asked of which server, in a form that says who is who. It
// asks these two alone. A server that owes word to a third, from a chapter
// before, tries again when the clock is moved on, and that is none of it.
const asked = (from, host, guest) =>
  traffic.slice(from).filter(({ host: at }) => at === host.hostname || at === guest.hostname).map(({ host: at, method, nsid, status }) => {
    const who = at === host.hostname ? 'host' : 'guest'
    return `${method} ${who} ${nsid.replace(/^\/did(:|%3A).*/, 'a document')} ${status ?? 'no answer'}`
  })

export const withClient = (release) => (host, guest) => async (page) => {
  const { SpaceClient, SpaceManager, SpaceReader, clientAttestationProviderFor } = await import(RELEASES[release])
  const alice = await arrive(page, host, 'alice')
  const bob = await arrive(page, guest, 'bob')
  const carol = await arrive(page, guest, 'carol')
  const ways = { fetch: world.fetch, safeFetch: world.fetch }
  const policy = member()
  const mine = await page.must('making a space', () => SpaceClient.createSpace(alice.app, roomType, { skey: 'club', policy }, ways), (space) => space.uri)
  const space = mine.uri
  const open = (person) => SpaceClient.openSpace(roomType, space, { agent: person.app, ...ways })
  const theirs = open(bob)
  const lifecycle = new SpaceManager(alice.app, space)
  const manager = await page.must('its manager', () => SpaceManager.open(alice.app, space), (one) => one.constructor.name)
  await page.must('members', () => manager.putMembers([{ did: bob.did, read: true, write: true }]), () => 'put')
  await page.step('who they are', () => manager.listMembers(), ({ members }) => members)

  const picture = (await bob.app.ask('POST', 'com.atproto.repo.uploadBlob', { body: Buffer.from('a picture of Bob'), type: 'image/png' })).json.blob
  const { jsonToLex } = await import('@atproto/lex-json')
  await page.must("the authority's note", () => mine.create(note('from Alice'), { rkey: 'a1' }), ({ uri, cid }) => ({ uri, cid }))
  await page.must("the member's note", () => theirs.create({ ...note('from Bob'), picture: jsonToLex(picture) }, { rkey: 'b1' }), ({ uri, cid }) => ({ uri, cid }))
  await page.step("the member's batch", () => theirs.applyWrites((op) => [op.create(note('second from Bob'), { rkey: 'b2' }), op.create({ $type: PHOTO, picture: jsonToLex(picture) }, { rkey: 'p1' })]), ({ body }) => body.results.map(({ uri }) => uri))
  await page.step("the member's change", () => theirs.put(note('second from Bob, changed'), { rkey: 'b2' }), ({ uri, cid }) => ({ uri, cid }))
  await page.step('the host hears of the member', () => heard(host, alice, space, bob, guest), ({ data }) => data)

  // The authority reads the member's repo, on the other server.
  const all = async (list) => {
    const rows = []
    for await (const one of list) rows.push(one)
    return rows
  }
  await page.step('everybody who wrote', () => all(mine.writers()), (rows) => rows.map(({ $type, repo, data }) => ({ $type, repo, data })))
  const readers = { 'the authority reads the member': [mine, bob], 'the member reads the authority': [theirs, alice], 'the member reads himself': [theirs, bob] }
  for (const [who, [from, of]] of Object.entries(readers)) {
    const repo = of.did
    const rkey = of === bob ? 'b1' : 'a1'
    await page.step(`${who}: a record`, () => from.get(NOTE, { repo, rkey }), ({ cid, value }) => ({ cid, text: value.text }))
    await page.step(`${who}: a record that is not there`, () => from.get(NOTE, { repo, rkey: 'none' }))
    await page.step(`${who}: a page of a collection`, () => from.list(NOTE, { repo }), ({ records }) => records.map(({ rkey, valid, value }) => ({ rkey, valid, text: value.text })))
    await page.step(`${who}: every record of a collection, one to a page`, () => all(from.listAll(NOTE, { repo, limit: 1 })), (rows) => rows.map(({ rkey }) => rkey))
    await page.step(`${who}: every record`, () => all(from.records({ repo })), (rows) => rows.map(({ collection, rkey, valid }) => ({ collection, rkey, valid })))
    await page.step(`${who}: the commit`, () => from.getLatestCommit({ repo }), ({ body }) => body.commit.data)
    await page.step(`${who}: the log`, () => from.listRepoOps({ repo }), ({ body }) => body.ops.map(({ collection, rkey }) => `${collection}/${rkey}`))
    await page.step(`${who}: the archive`, () => from.getRepo({ repo }), async (one) => (await all(one.records)).map(({ collection, rkey, cid }) => `${collection}/${rkey} ${cid}`))
    await page.step(`${who}: the blobs`, () => from.listBlobs({ repo }), ({ body }) => body.cids)
  }
  await page.step("the member's picture", () => mine.getBlob({ repo: bob.did, cid: picture.ref.$link }), ({ body, encoding }) => ({ words: Buffer.from(body).toString(), encoding }))
  await page.step('a picture that is not there', () => mine.getBlob({ repo: alice.did, cid: picture.ref.$link }))
  await page.step('the whole space', () => all(theirs.allRecords()), (rows) => rows.map(({ repo, collection, rkey, valid }) => ({ repo, collection, rkey, valid })).sort((x, y) => (x.collection + x.rkey < y.collection + y.rkey ? -1 : 1)))

  // Keeping up with a repo.
  let head
  const held = new Map()
  const lookup = (collection, rkey) => held.get(`${collection}/${rkey}`)
  const pull = () => mine.pullRepo({ repo: bob.did, head, lookup })
  const take = (pulled) => {
    head = pulled.head
    for (const { collection, rkey, cid } of pulled.records ?? pulled.changes) cid ? held.set(`${collection}/${rkey}`, cid) : held.delete(`${collection}/${rkey}`)
    return { type: pulled.type, what: (pulled.records ?? pulled.changes).map(({ collection, rkey, cid }) => `${collection}/${rkey} ${cid ?? 'gone'}`) }
  }
  await page.step('taking the repo the first time', pull, take)
  await page.step('taking it again, with nothing new', pull, take)
  await theirs.create(note('third from Bob'), { rkey: 'b3' }).catch(() => {})
  await theirs.delete(NOTE, { rkey: 'b1' }).catch(() => {})
  await page.step('taking what is new', pull, take)
  await theirs.clearRecords().catch(() => {})
  await theirs.create(note('after clearing'), { rkey: 'b4' }).catch(() => {})
  await page.step('taking it after it was cleared and written in', pull, take)

  // A reader that has nobody's account, only tokens it is given.
  const reader = SpaceReader.openSpace(roomType, space, { ...ways, delegationTokenProvider: () => delegation(bob, space) })
  await page.step('a reader with no account', () => all(reader.allRecords()), (rows) => rows.map(({ rkey }) => rkey).sort())

  // Credentials end after ten minutes, and are renewed a minute before. An
  // app's session has troubles of its own meanwhile, and those are left out:
  // a nonce that has gone stale, and an access token that has ended, which the
  // app renews with what goes with it. How long one is good for is for each
  // server to say, here 25 minutes and there an hour.
  const begin = async (what, seconds) => {
    clock.moveOn(seconds)
    const from = traffic.length
    await page.step(what, () => theirs.getLatestCommit({ repo: alice.did }), () => asked(from, host, guest).filter((line) => !/ (a document|\/oauth\/token|\/\.well-known\/oauth-\S+) /.test(line) && !line.endsWith(' 401')).sort())
  }
  await begin('a read with the credential there is', 0)
  await begin('a read when it is about to end', 545)
  await begin('a read long after it ended', 3000)

  // Those who may not.
  await page.step('a stranger asks to be let in', () => open(carol).authorize(), () => 'let in')
  await page.step('a stranger writes', () => open(carol).create(note('from Carol'), { rkey: 'c1' }), ({ uri }) => uri)
  await page.step('and is not among those who wrote', async () => {
    await theirs.create(note('to wait for'), { rkey: 'b5' })
    await heard(host, alice, space, bob, guest)
    return all(mine.writers())
  }, (rows) => rows.map(({ repo }) => repo))
  await page.step('open for all to read', () => manager.updatePolicy({ publicRead: true }), async () => {
    const stranger = open(carol)
    const nobody = SpaceReader.openSpace(roomType, space, ways)
    return { stranger: (await stranger.get(NOTE, { repo: alice.did, rkey: 'a1' })).value.text, nobody: (await nobody.getRecord(NOTE, 'a1', { repo: alice.did })).body.value.text }
  })
  await page.step('open for all to write', () => manager.updatePolicy({ publicWrite: true }), async () => {
    await open(carol).put(note('from Carol again'), { rkey: 'c1' })
    await heard(host, alice, space, carol, guest)
    return (await all(mine.writers())).map(({ repo }) => repo)
  })
  await page.step('a member who may not write, in a space all may write in', async () => {
    await manager.putMembers([{ did: carol.did, read: true, write: false }])
    await open(carol).put(note('from Carol once more'), { rkey: 'c1' })
    await theirs.put(note('to wait for again'), { rkey: 'b5' })
    await heard(host, alice, space, bob, guest)
    return all(mine.writers())
  }, (rows) => rows.map(({ $type, repo }) => ({ $type, repo })))

  // Apps that say what they are.
  const known = await app(page, 'known-app')
  const other = await app(page, 'other-app')
  const as = (one) => SpaceClient.openSpace(roomType, space, { agent: bob.app, ...ways, clientAttestationProvider: one && clientAttestationProviderFor(one.id, one.key, { kid: 'one' }) })
  await page.must('only for one app', () => manager.updatePolicy({ allowedApps: [known.id] }), () => 'done')
  await page.step('that app', () => as(known).authorize(), () => 'let in')
  await page.step('another app', () => as(other).authorize(), () => 'let in')
  await page.step('an app that does not say', () => as().authorize(), () => 'let in')
  await page.step('the authority, by an app that does not say', () => mine.authorize({ renew: true }), () => 'let in')
  await page.step('for members alone, by any app', () => manager.updatePolicy({ allowedApps: undefined, publicRead: false, publicWrite: false }), () => 'done')

  // Taking a member off, and the space away.
  await page.step('one writer taken out', () => lifecycle.removeWriter(bob.did), async () => (await all(mine.writers())).map(({ $type, repo }) => ({ $type, repo })))
  await page.step('who writes again and is back', async () => {
    await theirs.put(note('back again'), { rkey: 'b5' })
    return heard(host, alice, space, bob, guest)
  }, ({ repo }) => repo)
  await page.step('one member taken off', () => manager.removeMembers([bob.did]), async () => (await all(mine.writers())).map(({ $type, repo }) => ({ $type, repo })))
  await page.step('asks to be let in', () => open(bob).authorize(), () => 'let in')
  await page.step('and still writes at home', () => open(bob).put(note('to myself'), { rkey: 'b5' }), ({ uri }) => uri)
  await page.step('the space is deleted', () => lifecycle.deleteSpace(), () => 'done')
  await page.step('the authority asks for it', () => open(alice).authorize(), () => 'let in')
  await page.step('the member asks for it', () => open(bob).authorize(), () => 'let in')
  await page.step("the member's own repo in it", () => open(bob).get(NOTE, { rkey: 'b5' }), ({ value }) => value.text)
}

// What two people see of each other's personal spaces, and the repo a
// neighbour on the same server keeps.
export const personal = (host, guest) => async (page) => {
  const alice = await arrive(page, host, 'alice')
  const bob = await arrive(page, guest, 'bob')
  const dora = await arrive(page, host, 'dora')
  const space = spaceOf(alice, 'mine')
  await page.must('a personal space', () => alice.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'mine', policy: { $type: 'com.atproto.personalspace.policy' } }))
  await page.must('a note in it', () => desk(alice, space).create('one', note('for me')))
  const own = await credentialFor(host, space, alice)
  await page.step('a credential for herself', () => own.answer, ({ status, json }) => ({ status, keys: Object.keys(json).sort() }))
  await page.step('which reads it', () => read(host, own, alice.did, 'listRecords', { repo: alice.did }))
  for (const [who, person] of Object.entries({ 'somebody elsewhere': bob, 'a neighbour': dora, nobody: undefined })) {
    await page.step(`a credential for ${who}`, async () => (await credentialFor(host, space, person)).answer)
  }
  await page.step('a neighbour writes in it', () => desk(dora, space).create('one', note('from Dora')))
  await page.step('somebody elsewhere writes in it', () => desk(bob, space).create('one', note('from Bob')))
  await page.step('neither is among those who wrote', async () => writers(host, own), ({ json }) => json.repos.map(({ repo }) => repo))
}
