// An account that moves from one server to the other, with a space of its
// own, a repo in somebody else's, and the pictures in both. The archives go
// from one server's hand into the other's, so this is also where each is
// held against what the other makes of it. Test use only.
import { archive, meta, until } from '../book.mjs'
import { EVERYTHING, NOTE, ROOM, arrive, authorize, credentialFor, delegation, keyPair, macFor, member, note, read, spaceOf, writers } from '../people.mjs'
import { home, move } from '../moves.mjs'
import { desk } from './records.mjs'
import { heard } from './together.mjs'

const S = 'com.atproto.space.'
const M = 'com.atproto.memberspace.'

export const moving = (host, guest) => async (page) => {
  const alice = await arrive(page, host, 'alice')
  const bob = await arrive(page, guest, 'bob')
  const dora = await arrive(page, host, 'dora')
  const [club, bobs] = [spaceOf(alice, 'club'), spaceOf(bob, 'club')]
  for (const [who, space] of [[alice, club], [bob, bobs]]) {
    await page.must(`${who.name.replace(/\d+$/, '')}'s space`, () => who.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'club', policy: member({ publishPolicy: true }) }))
    const members = [alice, bob, dora].filter((one) => one !== who).map(({ did }) => ({ did, read: true, write: true }))
    await page.must(`the members of ${who.name.replace(/\d+$/, '')}'s space`, () => who.app.post(`${M}putMembers`, { space, members }))
  }
  await page.must('an empty space', () => alice.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'empty', policy: { $type: 'com.atproto.personalspace.policy' } }))
  // One whose members are records too. Their keys are DIDs, which are others
  // each time, and so is the digest.
  const open = spaceOf(alice, 'open')
  await page.must('a space that shows its members', () => alice.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'open', policy: member({ publishMembers: true }) }))
  await alice.app.post(`${M}putMembers`, { space: open, members: [{ did: bob.did, read: true, write: false }] })
  page.know((await desk(alice, open).commit()).json.commit.data.$bytes, 'the digest with the members in it')
  const mine = desk(alice, club)
  const picture = await mine.upload('a picture of the club')
  await page.must('a record with a picture', () => mine.create('one', { ...note('one'), picture }), ({ json }) => json.cid)
  for (const rkey of ['two', 'three']) await mine.create(rkey, note(rkey))
  await mine.remove('two')
  await desk(alice, bobs).create('one', note('a guest'))
  await desk(bob, club).create('one', note('from Bob'))
  await desk(dora, club).create('one', note('from Dora'))
  await heard(host, alice, club, bob, guest)
  await heard(host, alice, club, dora, host)
  await heard(guest, bob, bobs, alice, host)

  // What there is of it, at either end.
  const held = async (person) => {
    const own = desk(person, club)
    const settings = (await person.app.get(`${S}getSpace`, { space: club })).json
    const { spaces } = (await person.app.get(`${S}listSpaces`)).json
    const { members } = (await person.app.get(`${M}listMembers`, { space: club })).json
    const kept = await meta((await person.app.get(`${S}exportSpaceMeta`, { space: club })).bytes)
    return {
      spaces: page.sorted(spaces, ({ space }) => space).map(({ space, data }) => ({ space, data: data ?? null })),
      policy: settings.policy,
      members: page.sorted(members, ({ did }) => did),
      repo: await archive((await own.repo()).bytes),
      elsewhere: await archive((await desk(person, bobs).repo()).bytes),
      blobs: (await own.blobs()).json.cids,
      picture: (await own.blob(picture.ref.$link)).text,
      kept: { ...kept, state: page.sorted(kept.state, ({ key }) => key), writers: page.sorted(kept.writers, ({ did }) => did) },
    }
  }
  await page.must('all there is before', () => held(alice), (all) => all)
  const rev = (await mine.commit()).json.commit.rev
  const spaceRev = (await credentialFor(host, club, alice)).spaceRev
  const old = await credentialFor(host, club, bob)

  const moved = await page.must('the move', () => move(alice, host, guest, EVERYTHING), () => 'done')
  await page.step('where the directory says she is', () => home(host.directory, alice.did), (at) => (at === guest.origin ? 'at her new server' : at))
  await page.step('all there is after', () => held(moved), (all) => all)
  const here = desk(moved, club)
  await page.step('the rev of her repo is later', () => here.commit(), ({ json }) => json.commit.rev > rev)
  await page.step('the space is at the revision it was, or later', () => credentialFor(guest, club, moved), (one) => one.spaceRev >= spaceRev)

  // The old server.
  const key = await keyPair()
  await page.step('the old server, asked to let somebody in', async () => authorize(host, { space: club, credentialKey: key.did(), delegationToken: await delegation(bob, club) }))
  await page.step('the old server, asked for her repo', () => read(host, old, alice.did, 'listRecords', { repo: alice.did }))
  await page.step('the old server, asked for the repo of one who stayed', () => read(host, old, dora.did, 'listRecords', { repo: dora.did, excludeValues: true }), ({ status }) => status)

  // The new one.
  const credential = await credentialFor(guest, club, bob)
  await page.step('a member is let in at the new server', () => credential.answer, ({ status }) => status)
  await page.step('and reads her repo there', async () => {
    const mac = await macFor(alice.did, 'commit')
    return { mac, answer: await read(guest, credential, alice.did, 'getLatestCommit', { repo: alice.did }, mac.header) }
  }, ({ mac, answer }) => ({ data: answer.json.commit.data, good: mac.good(answer) }))
  await page.step('she writes', () => here.create('four', note('four')), async () => heard(guest, moved, club, moved, guest).then(({ data }) => data))
  await page.step('a member at her new server writes', () => desk(bob, club).create('two', note('two')), async () => heard(guest, moved, club, bob, guest).then(({ data }) => data))
  await page.step('she writes in his space', () => desk(moved, bobs).create('two', note('two')), async () => heard(guest, bob, bobs, moved, guest).then(({ data }) => data))
  await page.step('a member who stayed at the old one writes', () => desk(dora, club).create('two', note('two')), ({ status }) => status)
  await page.step('and her new server hears of it', async () => {
    const { commit } = (await desk(dora, club).commit()).json
    return until('it to hear', async () => (await writers(guest, credential)).json.repos.find(({ repo, repoRev }) => repo === dora.did && repoRev === commit.rev), 15)
  }, ({ data }) => data)
  await page.step('one who stayed is let in', () => credentialFor(guest, club, dora), ({ answer }) => answer.status)
  await page.step('a new member', async () => {
    const erin = await arrive(page, host, 'erin')
    await moved.app.post(`${M}putMembers`, { space: club, members: [{ did: erin.did, read: true, write: false }] })
    return credentialFor(guest, club, erin)
  }, ({ answer }) => answer.status)
}
