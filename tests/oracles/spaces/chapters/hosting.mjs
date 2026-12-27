// What an account does with the spaces it is the authority of, by its own
// session: making, changing, listing and deleting them, their members, what
// is published of them, and moving what their host keeps. Test use only.
import { archive, meta } from '../book.mjs'
import { NOTE, PERSONAL, ROOM, arrive, credentialFor, managed, member, note, spaceOf, writers } from '../people.mjs'
import { metaOf, revAt } from '../archives.mjs'
import { desk } from './records.mjs'

const S = 'com.atproto.space.'
const M = 'com.atproto.memberspace.'
const FRIENDS = ['did:web:a.test', 'did:web:b.test', 'did:web:c.test']
const one = (did, read = true, write = true) => ({ did, read, write })

export const spaces = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const { app } = me
  const make = (more) => app.post(`${S}createSpace`, { spaceType: ROOM, policy: PERSONAL, ...more })
  const get = (space) => app.get(`${S}getSpace`, { space })
  const change = (space, policy) => app.post(`${S}updateSpace`, { space, policy })
  const remove = (space) => app.post(`${S}deleteSpace`, { space })
  const list = (more = {}) => app.get(`${S}listSpaces`, more)
  const space = spaceOf(me, 'one')
  const theirs = `at:space/did:web:other.test/${ROOM}/one`

  await page.step('no spaces', () => list())
  await page.must('a personal space', () => make({ skey: 'one' }))
  await page.step('the same again', () => make({ skey: 'one' }))
  await page.step('one without a key', () => make({}))
  await page.step('one with a key that is none', () => make({ skey: 'no/key' }))
  await page.step('one of a type that is none', () => make({ spaceType: 'room', skey: 'x' }))
  await page.step('one with a policy nobody has', () => make({ skey: 'x', policy: { $type: 'test.solar.policy' } }))
  await page.step('one with a policy without its type', () => make({ skey: 'x', policy: {} }))
  await page.step('one managed by an app that is no service', () => make({ skey: 'x', policy: managed('did:web:app.test') }))
  await page.step('one managed by no app', () => make({ skey: 'x', policy: { $type: 'com.atproto.managedspace.policy' } }))
  await page.step('one with a policy that says a word where it should say yes or no', () => make({ skey: 'x', policy: member({ publicRead: 'yes' }) }))
  await page.step('one with something more in its policy', () => make({ skey: 'more', policy: { ...member(), colour: 'green' } }), async () => (await get(spaceOf(me, 'more'))).json)
  await page.step('one managed by an app', () => make({ skey: 'managed', policy: managed('did:web:app.test#manager') }), async () => (await get(spaceOf(me, 'managed'))).json)
  await page.step('one for members', () => make({ skey: 'members', policy: member({ allowedApps: ['https://app.test/client.json'] }) }), async () => (await get(spaceOf(me, 'members'))).json)

  await page.step('looking at a personal one', () => get(space))
  await page.step('looking at one that is not there', () => get(spaceOf(me, 'nowhere')))
  await page.step("looking at another's", () => get(theirs))
  await page.step('changing a policy', () => change(space, member({ publicRead: true })), async () => (await get(space)).json)
  await page.step('changing it again, with what is left out as it was made', () => change(space, member({ publicWrite: true })), async () => (await get(space)).json)
  await page.step('changing one that is not there', () => change(spaceOf(me, 'nowhere'), PERSONAL))
  await page.step("changing another's", () => change(theirs, PERSONAL))
  await page.step('changing to a policy nobody has', () => change(space, { $type: 'test.solar.policy' }))
  await page.step("changing another's to a policy nobody has", () => change(theirs, { $type: 'test.solar.policy' }))
  await page.step('changing one that is not there to a policy nobody has', () => change(spaceOf(me, 'nowhere'), { $type: 'test.solar.policy' }))

  // The list of them.
  await page.step('all my spaces', () => list(), ({ json }) => ({ ...json, spaces: json.spaces.filter(({ space }) => !/\/3[a-z2-7]{12}$/.test(space)) }))
  await desk(me, space).create('one', note('one'))
  await desk(me, theirs).create('one', note('one'))
  await page.step('those I wrote in say so', () => list(), ({ json }) => json.spaces.filter(({ repoRev }) => repoRev))
  await page.step('those of one authority', () => list({ spaceDid: 'did:web:other.test' }), ({ json }) => json)
  await page.step('those of one type', () => list({ spaceType: `${ROOM}s` }), ({ json }) => json)
  await page.step('those of an authority nobody is', () => list({ spaceDid: 'nonsense' }))
  await page.step('two to a page', async () => {
    const all = []
    let cursor
    do {
      const { json } = await list({ limit: 2, cursor })
      all.push({ cursor: json.cursor ? json.cursor === json.spaces.at(-1).space : null, spaces: json.spaces.length })
      cursor = json.cursor
    } while (cursor && all.length < 9)
    return all
  })
  await page.step('from a cursor that is none', () => list({ cursor: 'nonsense' }))
  await page.step('a hundred and one to a page', () => list({ limit: 101 }))

  // Deleting one.
  await page.must('deleting one', () => remove(space))
  await page.step('deleting it again', () => remove(space))
  await page.step('deleting one that never was', () => remove(spaceOf(me, 'nowhere')))
  await page.step("deleting another's", () => remove(theirs))
  await page.step('looking at it', () => get(space))
  await page.step('it is in the list no more', () => list(), ({ json }) => json.spaces.some((one) => one.space === space))
  await page.step('what I wrote in it is gone', () => desk(me, space).get('one'))
  await page.step('its commit', () => desk(me, space).commit())
  await page.step('writing in it', () => desk(me, space).create('two', note('two')))
  await page.step('a credential for it', async () => (await credentialFor(server, space, me)).answer)
  await page.step('making it again', () => make({ skey: 'one', policy: member() }))
  await page.step('it is empty', () => desk(me, space).list(), ({ json }) => json)
  await page.step('writing in it now', () => desk(me, space).create('two', note('two')), ({ status }) => status)
}

export const members = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const { app } = me
  const space = spaceOf(me, 'club')
  const mine = spaceOf(me, 'mine')
  const put = (members, where = space) => app.post(`${M}putMembers`, { space: where, members })
  const drop = (dids, where = space) => app.post(`${M}removeMembers`, { space: where, dids })
  const list = (more = {}, where = space) => app.get(`${M}listMembers`, { space: where, ...more })
  await page.must('a space for members', () => app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'club', policy: member() }))
  await page.must('a personal one', () => app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'mine', policy: PERSONAL }))
  await page.step('nobody in it', () => list())
  await page.step('three of them', () => put(FRIENDS.map((did) => one(did))))
  await page.step('who they are', () => list(), ({ json }) => json)
  await page.step('two to a page', () => list({ limit: 2 }), ({ json }) => json)
  await page.step('the page after', () => list({ limit: 2, cursor: FRIENDS[1] }), ({ json }) => json)
  await page.step('the page after the last', () => list({ limit: 2, cursor: FRIENDS[2] }), ({ json }) => json)
  await page.step('from a cursor that is none', () => list({ cursor: 'nonsense' }))
  await page.step('one of them changed', () => put([one(FRIENDS[0], true, false)]), async () => (await list()).json.members[0])
  await page.step('the same twice, of which the last counts', () => put([one(FRIENDS[0], false, false), one(FRIENDS[0], false, true)]), async () => (await list()).json.members[0])
  await page.step('one taken off, and one who was not on it', () => drop([FRIENDS[1], 'did:web:nobody.test']), async () => (await list()).json.members.map(({ did }) => did))
  await page.step('a hundred', () => put(Array.from({ length: 100 }, (_, i) => one(`did:web:m${i}.test`))), async () => (await list({ limit: 1000 })).json.members.length)
  await page.step('a hundred and one', () => put(Array.from({ length: 101 }, (_, i) => one(`did:web:m${i}.test`))))
  await page.step('nobody', () => put([]))
  await page.step('one who is no DID', () => put([one('a.test')]))
  await page.step('one of whom it is not said whether they may write', () => put([{ did: FRIENDS[0], read: true }]))
  await page.step('in a personal space', () => put([one(FRIENDS[0])], mine))
  await page.step('taken off a personal space', () => drop(FRIENDS, mine))
  await page.step('the list of a personal space', () => list({}, mine))
  await page.step('the list of a personal space from a cursor that is none', () => list({ cursor: 'nonsense' }, mine))
  await page.step('in a space that is not there', () => put([one(FRIENDS[0])], spaceOf(me, 'nowhere')))
  await page.step("in another's space", () => put([one(FRIENDS[0])], `at:space/did:web:other.test/${ROOM}/club`))
  await page.step('another policy of the same kind keeps them', () => app.post(`${S}updateSpace`, { space, policy: member({ publicRead: true }) }), async () => (await list({ limit: 1000 })).json.members.length)
  await page.step('one of another kind does not', async () => {
    await app.post(`${S}updateSpace`, { space, policy: PERSONAL })
    return app.post(`${S}updateSpace`, { space, policy: member() })
  }, async () => (await list()).json)
}

// What the server itself publishes of a space.
export const published = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const { app } = me
  const space = spaceOf(me, 'open')
  const own = desk(me, space)
  const held = async () => (await archive((await own.repo()).bytes)).records
  const change = (more) => app.post(`${S}updateSpace`, { space, policy: member(more) })
  await page.must('a space that publishes its policy', () => app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'open', policy: member({ publishPolicy: true }) }))
  await page.step('it is written at once', () => own.list(), ({ json }) => json)
  await page.step('and who wrote it is a writer', async () => writers(server, await credentialFor(server, space, me)), ({ json }) => json.repos.map(({ repo }) => repo))
  await page.step('members are not, unless asked for', () => app.post(`${M}putMembers`, { space, members: [one(FRIENDS[0]), one(FRIENDS[1], true, false)] }), held)
  await page.step('asked for', () => change({ publishPolicy: true, publishMembers: true }), async () => (await own.list()).json)
  await page.step('one more and one less', async () => {
    const before = (await own.commit()).json.commit.rev
    await app.post(`${M}putMembers`, { space, members: [one(FRIENDS[2]), one(FRIENDS[1], true, true)] })
    await app.post(`${M}removeMembers`, { space, dids: [FRIENDS[0]] })
    return own.ops({ since: before })
  }, ({ json }) => json.ops.map(({ rkey, cid, prev, value }) => ({ rkey, cid, prev, value: value ?? null })))
  await own.create('one', note('one'))
  await page.step('clearing leaves them', () => own.clear(), held)
  await page.step('an archive cannot bring others', async () => app.ask('POST', `${S}importRepo`, {
    body: await (await import('../archives.mjs')).archiveOf(space, me.did, { [`${NOTE}/one`]: note('one'), 'com.atproto.memberspace.member/did:web:z.test': { $type: 'com.atproto.memberspace.member', did: 'did:web:z.test', read: true, write: true } }),
    type: 'application/vnd.dasl.star',
  }), held)
  await page.step('members asked for no more', () => change({ publishPolicy: true }), held)
  await page.step('nor the policy', () => change({}), held)
}

// What a space's host keeps, as an archive.
export const hostArchives = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const { app } = me
  const space = spaceOf(me, 'club')
  const give = (where = space) => app.get(`${S}exportSpaceMeta`, { space: where })
  const bring = (body) => app.ask('POST', `${S}importSpaceMeta`, { body, type: 'application/vnd.dasl.star' })
  const list = async () => (await app.get(`${M}listMembers`, { space })).json.members
  const seen = async () => (await writers(server, await credentialFor(server, space, me))).json.repos
  await page.must('a space', () => app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'club', policy: member({ publicRead: true }) }))
  await app.post(`${M}putMembers`, { space, members: [one(FRIENDS[0]), one(FRIENDS[1], true, false)] })
  await desk(me, space).create('one', note('one'))
  const kept = await page.must('what is kept of it', () => give(), ({ bytes }) => meta(bytes))
  await page.step('of one that is not there', () => give(spaceOf(me, 'nowhere')))
  await page.step("of another's", () => give(`at:space/did:web:other.test/${ROOM}/club`))
  await page.step('what is no archive', () => bring(Buffer.from('nonsense')))
  await page.step('one cut short', () => bring(kept.bytes.subarray(0, kept.bytes.length - 5)))
  await page.step("another's", async () => bring(await metaOf(`at:space/did:web:other.test/${ROOM}/club`, member())))
  await page.step('one with a policy nobody has', async () => bring(await metaOf(space, { $type: 'test.solar.policy' })))
  await page.step('one with a policy that does not keep to its lexicon', async () => bring(await metaOf(space, { ...member(), publicRead: 'yes' })))
  await page.step('one with something kept that nobody knows', async () => bring(await metaOf(space, member(), { state: [{ key: 'test.solar.thing/one', value: { a: 1 } }] })))
  await page.step('one with a member under a name that is no DID', async () => bring(await metaOf(space, member(), { state: [{ key: 'com.atproto.memberspace.member/nobody', value: { $type: 'com.atproto.memberspace.member', read: true, write: true } }] })))
  await page.step('members in a personal space', async () => bring(await metaOf(space, PERSONAL, { state: [{ key: `com.atproto.memberspace.member/${FRIENDS[0]}`, value: { $type: 'com.atproto.memberspace.member', read: true, write: true } }] })))
  await page.step('nothing of those is taken', async () => ({ policy: (await app.get(`${S}getSpace`, { space })).json.policy, members: await list(), writers: await seen() }))
  await page.step('a good one, in the place of what there is', async () => bring(await metaOf(space, member({ publicWrite: true }), {
    state: [{ key: `com.atproto.memberspace.member/${FRIENDS[2]}`, value: { $type: 'com.atproto.memberspace.member', read: true, write: true } }],
    writers: [{ did: FRIENDS[2], repoRev: revAt(-20), data: new Uint8Array(32), spaceRev: revAt(-10) }],
  })), async ({ status }) => ({ status, policy: (await app.get(`${S}getSpace`, { space })).json.policy, members: await list(), writers: await seen() }))
  await page.step('the one from before, back again', () => bring(kept.bytes), async ({ status }) => ({ status, policy: (await app.get(`${S}getSpace`, { space })).json.policy, members: await list(), writers: await seen() }))
  await page.step('and given again, it is the same', async () => (await give()).bytes.equals(kept.bytes))
  await app.post(`${S}deleteSpace`, { space })
  await page.step('it brings back a space that was deleted', () => bring(kept.bytes), async () => ({ policy: (await app.get(`${S}getSpace`, { space })).json.policy, members: await list(), records: (await desk(me, space).list()).json.records }))
  await page.step('and one that never was', async () => bring(await metaOf(spaceOf(me, 'new'), member())), async () => (await app.get(`${S}getSpace`, { space: spaceOf(me, 'new') })).json)
}

// What an app may, by what it was given.
export const grants = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const space = spaceOf(me, 'main')
  const other = spaceOf(me, 'other')
  for (const skey of ['main', 'other']) await page.must(`the space ${skey}`, () => me.app.post(`${S}createSpace`, { spaceType: ROOM, skey, policy: member() }))
  await desk(me, space).create('one', note('one'))
  let keys = 0
  const ask = {
    'reads its own repo': (app) => app.get(`${S}getRecord`, { space, repo: me.did, collection: NOTE, rkey: 'one' }),
    'gets a delegation token': (app) => app.get(`${S}getDelegationToken`, { space }),
    'writes a note': (app) => app.post(`${S}createRecord`, { space, repo: me.did, collection: NOTE, record: note('x') }),
    'writes something else': (app) => app.post(`${S}createRecord`, { space, repo: me.did, collection: 'test.solar.other', record: {} }),
    'puts what is not there': (app) => app.post(`${S}putRecord`, { space, repo: me.did, collection: NOTE, rkey: `never${++keys}`, record: note('x') }),
    'puts over what is there': (app) => app.post(`${S}putRecord`, { space, repo: me.did, collection: NOTE, rkey: 'one', record: note('x') }),
    'takes out what is not there': (app) => app.post(`${S}deleteRecord`, { space, repo: me.did, collection: NOTE, rkey: 'none' }),
    'writes in the other space': (app) => app.post(`${S}createRecord`, { space: other, repo: me.did, collection: NOTE, record: note('x') }),
    'writes in the space of another': (app) => app.post(`${S}createRecord`, { space: `at:space/did:web:other.test/${ROOM}/main`, repo: me.did, collection: NOTE, record: note('x') }),
    'lists all spaces': (app) => app.get(`${S}listSpaces`),
    'lists my rooms': (app) => app.get(`${S}listSpaces`, { spaceDid: me.did, spaceType: ROOM }),
    'looks at the policy': (app) => app.get(`${S}getSpace`, { space }),
    'changes the policy': (app) => app.post(`${S}updateSpace`, { space, policy: member() }),
    'makes a space': (app) => app.post(`${S}createSpace`, { spaceType: ROOM, policy: PERSONAL }),
    'deletes a space': (app) => app.post(`${S}deleteSpace`, { space: spaceOf(me, 'none') }),
  }
  const scopes = {
    'everything of mine in notes': `space:${ROOM}?collection=${NOTE}`,
    'to read': `space:${ROOM}?action=read`,
    'to read only its own': `space:${ROOM}?action=read_self`,
    'to make notes': `space:${ROOM}?collection=${NOTE}&action=create`,
    'to change and take out notes': `space:${ROOM}?collection=${NOTE}&action=update&action=delete`,
    'one space by its key': `space:${ROOM}?skey=other&collection=*`,
    'every authority': `space:${ROOM}?authority=*&collection=*`,
    'one authority by its DID': `space:${ROOM}?authority=${me.did}&collection=*`,
    'to manage': `space:${ROOM}?action=read_self&manage=create&manage=update&manage=delete`,
    'to make spaces': `space:${ROOM}?action=read_self&manage=create`,
    'every type': `space:*?collection=*`,
    'another type': `space:${ROOM}s?collection=*`,
    'its own rooms, by what the type says is in them': `space:${ROOM}`,
    'to read a type nobody has written down': 'space:test.nowhere.room?action=read',
    'to write in a type nobody has written down': 'space:test.nowhere.room',
  }
  for (const [what, scope] of Object.entries(scopes)) {
    const app = await page.step(`an app given ${what}`, () => server.letIn(me, `atproto ${scope}`), (one) => one.granted())
    // One server lets this one in and another does not, so what it may do is
    // not asked.
    if (!app || what.endsWith('nobody has written down')) continue
    await page.step(`what an app given ${what} may`, async () => {
      const answers = {}
      for (const [words, one] of Object.entries(ask)) {
        const { status, json } = await one(app)
        answers[words] = status === 403 ? json.message : `${status}${json?.error ? ` ${json.error}` : ''}`
      }
      return answers
    })
  }
  await page.step('an app given a scope that is none', () => server.letIn(me, `atproto space:${ROOM}?action=dance`), (one) => one.granted())
}

// An account that is not active.
export const inactive = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const { app } = me
  const space = spaceOf(me, 'club')
  const own = desk(me, space)
  await page.must('a space', () => app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'club', policy: member({ publicRead: true }) }))
  await own.create('one', note('one'))
  const credential = await credentialFor(server, space, me)
  const kept = (await app.get(`${S}exportSpaceMeta`, { space })).bytes
  const repo = (await own.repo()).bytes
  await page.step('put to sleep', () => server.deactivate(me).then(() => 'done'))
  const steps = {
    'reading a record': () => own.get('one'),
    'reading the archive': async () => (await own.repo()).status,
    'listing spaces': () => app.get(`${S}listSpaces`),
    'looking at the policy': () => app.get(`${S}getSpace`, { space }),
    'giving what is kept': async () => (await app.get(`${S}exportSpaceMeta`, { space })).status,
    'the list of members': () => app.get(`${M}listMembers`, { space }),
    'a delegation token': () => app.get(`${S}getDelegationToken`, { space }),
    'writing': () => own.create('two', note('two')),
    'clearing': () => own.clear(),
    'making a space': () => app.post(`${S}createSpace`, { spaceType: ROOM, policy: PERSONAL }),
    'changing a policy': () => app.post(`${S}updateSpace`, { space, policy: member() }),
    'deleting a space': () => app.post(`${S}deleteSpace`, { space }),
    'members': () => app.post(`${M}putMembers`, { space, members: [] }),
    'taking in what is kept': () => app.ask('POST', `${S}importSpaceMeta`, { body: kept, type: 'application/vnd.dasl.star' }),
    'taking in an archive': () => app.ask('POST', `${S}importRepo`, { body: repo, type: 'application/vnd.dasl.star' }),
    'a credential for its space': async () => (await credentialFor(server, space)).answer,
    'the writers of its space': () => writers(server, credential),
    'reading it with a credential': async () => {
      const { read } = await import('../people.mjs')
      return read(server, credential, me.did, 'listRecords', { repo: me.did })
    },
  }
  for (const [name, ask] of Object.entries(steps)) await page.step(name, ask)
  await page.step('awake again', () => server.activate(me).then(() => 'done'))
  await page.step('writing again', () => own.create('three', note('three')), ({ status }) => status)
}
