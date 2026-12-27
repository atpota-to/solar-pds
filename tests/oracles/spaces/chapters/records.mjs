// A repo in a space, by the session of the account it belongs to: what may
// be written, what is refused, and every way of reading it back. The room is
// a personal space, so there is nobody else to tell. Test use only.
import { sleep } from '../scene.mjs'
import { archive, headers } from '../book.mjs'
import { NOTE, PERSONAL, PHOTO, ROOM, arrive, keyPair, macFor, member, note, spaceOf } from '../people.mjs'
import { archiveOf, revAt } from '../archives.mjs'

const S = 'com.atproto.space.'
const op = (kind, collection, rkey, value) => ({ $type: `${S}applyWrites#${kind}`, collection, rkey, ...(value ? { value } : {}) })

// One person's own requests about one of their repos.
const desk = (me, space) => {
  const mine = { space, repo: me.did }
  const { app } = me
  return {
    mine,
    app,
    create: (rkey, record, more = {}) => app.post(`${S}createRecord`, { ...mine, collection: record.$type ?? NOTE, rkey, record, ...more }),
    put: (rkey, record, more = {}) => app.post(`${S}putRecord`, { ...mine, collection: record.$type ?? NOTE, rkey, record, ...more }),
    remove: (rkey, collection = NOTE) => app.post(`${S}deleteRecord`, { ...mine, collection, rkey }),
    apply: (writes, more = {}) => app.post(`${S}applyWrites`, { ...mine, writes, ...more }),
    clear: () => app.post(`${S}clearRecords`, mine),
    get: (rkey, collection = NOTE) => app.get(`${S}getRecord`, { ...mine, collection, rkey }),
    list: (more = {}) => app.get(`${S}listRecords`, { ...mine, ...more }),
    ops: (more = {}, header) => app.get(`${S}listRepoOps`, { ...mine, ...more }, header),
    commit: (header) => app.get(`${S}getLatestCommit`, mine, header),
    repo: (header) => app.get(`${S}getRepo`, mine, header),
    blobs: (more = {}) => app.get(`${S}listBlobs`, { ...mine, ...more }),
    blob: (cid) => app.get(`${S}getBlob`, { ...mine, cid }),
    upload: async (words, type = 'image/png') => (await app.ask('POST', 'com.atproto.repo.uploadBlob', { body: Buffer.from(words), type })).json.blob,
  }
}

export const writing = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const space = spaceOf(me, 'mine')
  const own = desk(me, space)
  const commit = async (name) => page.step(name, () => own.commit())

  // Before there is such a space.
  await page.step('a record in a space of my own that is not there', () => own.create('one', note('one')))
  await page.step('putting one in it', () => own.put('one', note('one')))
  await page.step('taking one out of it', () => own.remove('one'))
  await page.step('a batch in it', () => own.apply([op('create', NOTE, 'one', note('one'))]))
  await page.step('clearing it', () => own.clear())
  await page.must('making it', () => me.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'mine', policy: PERSONAL }))
  await commit('its commit before anything is written')

  await page.must('a record', () => own.create('one', note('one')))
  await commit('the commit after it')
  await page.step('the same key again', () => own.create('one', note('another')))
  await page.step('putting over it', () => own.put('one', note('one, changed')))
  await page.step('putting the same again', () => own.put('one', note('one, changed')))
  await page.step('putting what was not there', () => own.put('two', note('two')))
  await page.step('a record without a key', () => own.create(undefined, note('three')), ({ json }) => ({ ...json, cid: json.cid }))
  await page.step('taking one out', () => own.remove('two'))
  await page.step('taking it out again', () => own.remove('two'))
  await page.step('every step of that, in the log', () => own.ops(), ({ json }) =>
    json.ops.map(({ collection, cid, prev, value }) => ({ collection, cid, prev, value: value ?? null })))

  // What a record may be.
  await page.step('a record without its type', () => own.create('typeless', { text: 'no type' }), async () => (await own.get('typeless')).json.value)
  await page.step('a record of another type', () => own.app.post(`${S}createRecord`, { ...own.mine, collection: NOTE, rkey: 'other', record: { $type: PHOTO } }))
  await page.step('a record that is no object', () => own.app.post(`${S}createRecord`, { ...own.mine, collection: NOTE, rkey: 'other', record: 'words' }))
  await page.step('a key that is none', () => own.create('no/key', note('x')))
  await page.step('a key of dots', () => own.create('..', note('x')))
  await page.step('a key with a DID in it', () => own.create('did:plc:abc:3l4aaaaaaaa22', note('x')), ({ json }) => json.uri)
  await page.step('a collection that is none', () => own.app.post(`${S}createRecord`, { ...own.mine, collection: 'notes', rkey: 'x', record: note('x') }))
  await page.step('a number that is no integer', () => own.create('fraction', { ...note('x'), size: 1.5 }))
  await page.step('a record nobody knows the lexicon of, to be checked', () => own.create('checked', note('x'), { validate: true }))
  await page.step('a record nobody knows the lexicon of, not to be checked', () => own.create('unchecked', note('x'), { validate: false }))
  const post = { $type: 'app.bsky.feed.post', text: 'known', createdAt: '2026-12-01T00:00:00.000Z' }
  await page.step('a record whose lexicon is known', () => own.create('3l4aaaaaaaa22', post), ({ json }) => json.validationStatus)
  await page.step('one that does not keep to it', () => own.create('3l4aaaaaaaa23', { ...post, createdAt: 'yesterday' }))
  await page.step('one that does not keep to it, not to be checked', () => own.create('3l4aaaaaaaa23', { ...post, createdAt: 'yesterday' }, { validate: false }))
  await page.step('a large record', () => own.create('large', note('x'.repeat(900_000))), async () => (await own.get('large')).json.value.text.length)
  await page.step('a record past what a request may hold', () => own.create('larger', note('x'.repeat(1_100_000))), ({ status }) => status)
  await page.step('taking the large one out', () => own.remove('large'))

  // Whose repo it is.
  await page.step('a repo that is not mine', () => own.create('one', note('one'), { repo: 'did:web:other.test' }))
  await page.step('taking a record out of a repo that is not mine', () => own.app.post(`${S}deleteRecord`, { ...own.mine, repo: 'did:web:other.test', collection: NOTE, rkey: 'one' }))
  await page.step('a batch in a repo that is not mine', () => own.apply([op('delete', NOTE, 'one')], { repo: 'did:web:other.test' }))
  await page.step('clearing a repo that is not mine', () => own.app.post(`${S}clearRecords`, { ...own.mine, repo: 'did:web:other.test' }))

  // What only the server writes.
  const published = {
    'com.atproto.space.policy': ['self', { $type: 'com.atproto.space.policy', policy: PERSONAL }],
    'com.atproto.memberspace.member': ['did:web:other.test', { $type: 'com.atproto.memberspace.member', read: true, write: true }],
  }
  for (const [collection, [rkey, record]] of Object.entries(published)) {
    await page.step(`writing ${collection}`, () => own.create(rkey, record))
    await page.step(`putting ${collection}`, () => own.put(rkey, record))
    await page.step(`taking out ${collection}`, () => own.remove(rkey, collection))
    await page.step(`${collection} in a batch`, () => own.apply([op('create', collection, rkey, record)]))
  }

  // Batches.
  await page.step('a batch that sees itself', () =>
    own.apply([op('create', NOTE, 'b1', note('1')), op('update', NOTE, 'b1', note('1, changed')), op('create', NOTE, 'b2', note('2')), op('delete', NOTE, 'b2')]))
  await page.step('its log, under one rev', () => own.ops({ limit: 1000 }), ({ json }) => {
    const last = json.ops.at(-1).rev
    return { head: json.commit.rev === last, ops: json.ops.filter(({ rev }) => rev === last).map(({ rkey, cid, prev }) => ({ rkey, cid, prev })) }
  })
  await page.step('a batch of nothing', () => own.apply([]))
  await page.step('a batch that takes out what is not there', () => own.apply([op('create', NOTE, 'b3', note('3')), op('delete', NOTE, 'none')]))
  await page.step('a batch that changes what is not there', () => own.apply([op('update', NOTE, 'none', note('x'))]))
  await page.step('a batch that makes what is there', () => own.apply([op('create', NOTE, 'b1', note('x'))]))
  await page.step('nothing of a batch refused is kept', () => own.get('b3'))
  await page.step('a batch without a key', () => own.apply([op('create', NOTE, undefined, note('x'))]), ({ json }) => json)
  await page.step('a batch of 200', () => own.apply(Array.from({ length: 200 }, (_, i) => op('create', PHOTO, `p${String(i).padStart(3, '0')}`, { $type: PHOTO, i }))), ({ json }) => json.results.length)
  await page.step('a batch of 201', () => own.apply(Array.from({ length: 201 }, (_, i) => op('delete', PHOTO, `p${i}`))))
  await page.step('a batch with a write that is none', () => own.apply([{ $type: `${S}applyWrites#move`, collection: NOTE, rkey: 'b1' }]))

  // Blobs.
  const picture = await own.upload('a picture')
  await page.step('a record with a blob', () => own.create('pictured', { ...note('with a picture'), picture }))
  await page.step('a record with a blob nobody sent', () => own.create('unpictured', { ...note('x'), picture: { ...picture, ref: { $link: 'bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy' } } }))
  const second = await own.upload('another picture')
  await page.step('a record with a blob said to be of another type', () => own.create('unpictured', { ...note('x'), picture: { ...second, mimeType: 'image/jpeg' } }))
  await page.step('a record with a blob said to be of another size', () => own.create('unpictured', { ...note('x'), picture: { ...second, size: 3 } }))
  await page.step('a public record with the same blob makes it public', async () => {
    const before = await server.ask('GET', 'com.atproto.sync.getBlob', { query: { did: me.did, cid: picture.ref.$link } })
    const listed = await server.ask('GET', 'com.atproto.sync.listBlobs', { query: { did: me.did } })
    const all = await server.letIn(me, 'atproto repo:* blob:*/*')
    const made = await all.post('com.atproto.repo.createRecord', { repo: me.did, collection: NOTE, record: { ...note('public'), picture } })
    const after = await server.ask('GET', 'com.atproto.sync.getBlob', { query: { did: me.did, cid: picture.ref.$link } })
    return { before: { status: before.status, error: before.json?.error }, listed: listed.json, made: made.status, after: after.status }
  })

  // Clearing.
  await page.step('clearing', () => own.clear())
  await commit('the commit of what was cleared')
  await page.step('the log of what was cleared', () => own.ops())
  await page.step('clearing again', () => own.clear())
  await page.step('which makes no new rev', async () => {
    const before = (await own.commit()).json.commit.rev
    await own.clear()
    return before === (await own.commit()).json.commit.rev
  })
  await page.step('writing on after it goes on from the last rev', async () => {
    const before = (await own.commit()).json.commit.rev
    await own.create('one', note('one'))
    return before < (await own.commit()).json.commit.rev
  })
}

export const reading = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const other = await arrive(page, server, 'neighbour')
  const space = spaceOf(me, 'mine')
  const own = desk(me, space)
  await page.must('a space', () => me.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'mine', policy: PERSONAL }))

  // One where nothing was written, one that is not there, and one that is
  // not mine to read.
  const nowhere = desk(me, spaceOf(me, 'nowhere'))
  for (const [where, it] of Object.entries({ 'where nothing is written': own, 'where there is no space': nowhere })) {
    await page.step(`a record ${where}`, () => it.get('one'))
    await page.step(`the records ${where}`, () => it.list())
    await page.step(`the commit ${where}`, () => it.commit())
    await page.step(`the log ${where}`, () => it.ops())
    await page.step(`the archive ${where}`, () => it.repo())
    await page.step(`the blobs ${where}`, () => it.blobs())
    await page.step(`a blob ${where}`, () => it.blob('bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy'))
  }
  for (const [name, query] of Object.entries({ getRecord: { collection: NOTE, rkey: 'one' }, listRecords: {}, getLatestCommit: {}, listRepoOps: {}, getRepo: {}, listBlobs: {}, getBlob: { cid: 'bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy' } })) {
    await page.step(`${name} of another's repo here`, () => me.app.get(S + name, { space, repo: other.did, ...query }))
  }
  await page.step("getRecord of another's repo elsewhere", () => me.app.get(`${S}getRecord`, { space, repo: 'did:web:other.test', collection: NOTE, rkey: 'one' }))

  const pictures = []
  for (const words of ['one picture', 'two pictures', 'three pictures']) pictures.push(await own.upload(words))
  await page.must('five notes', () => own.apply(['a', 'b', 'c', 'd', 'e'].map((key, i) => op('create', NOTE, key, { ...note(key), ...(i < 3 ? { picture: pictures[i] } : {}) }))))
  await page.must('two photos', () => own.apply(['a', 'b'].map((key) => op('create', PHOTO, key, { $type: PHOTO, picture: pictures[0] }))))

  await page.step('a record', () => own.get('a'))
  await page.step('a record that is not there', () => own.get('none'))
  await page.step('all records', () => own.list(), ({ json }) => json)
  await page.step('all records without what is in them', () => own.list({ excludeValues: true }), ({ json }) => json)
  await page.step('the records of one collection', () => own.list({ collection: PHOTO, excludeValues: true }), ({ json }) => json)
  await page.step('the records of a collection whose name begins like one there is', () => own.list({ collection: `${NOTE}s` }), ({ json }) => json)
  // A page after another, and what the cursor says.
  const pages = async (ask, limit) => {
    const all = []
    let cursor
    for (let i = 0; i < 12; i++) {
      const { json } = await ask({ limit, cursor })
      all.push(json)
      if (!json.cursor) break
      cursor = json.cursor
    }
    return all
  }
  const trimmed = (all, name, look) => all.map((one) => ({ cursor: one.cursor ?? null, [name]: one[name].map(look) }))
  await page.step('records, three to a page', () => pages((more) => own.list({ ...more, excludeValues: true }), 3), (all) => trimmed(all, 'records', ({ collection, rkey }) => `${collection}/${rkey}`))
  await page.step('records, seven to a page, which is all of them', () => pages((more) => own.list({ ...more, excludeValues: true }), 7), (all) => trimmed(all, 'records', ({ collection, rkey }) => `${collection}/${rkey}`))
  await page.step('records from a cursor that is none', () => own.list({ cursor: 'nonsense' }))
  await page.step('blobs', () => own.blobs(), ({ json }) => json)
  await page.step('blobs, two to a page', () => pages(own.blobs, 2), (all) => all)
  await page.step('a blob', () => own.blob(pictures[0].ref.$link), (answer) => ({ ...headers(answer, 'content-type', 'content-length', 'content-disposition'), words: answer.text }))
  await page.step('a blob I have, but that nothing in this space has', async () => own.blob((await own.upload('unused')).ref.$link))
  await page.step('a blob that is no CID', () => own.blob('nonsense'))

  await page.step('a change, a removal and a new one', async () => {
    const answers = [await own.put('a', note('a, changed')), await own.remove('b'), await own.create('f', note('f'))]
    return answers.map(({ status }) => status)
  })
  const log = await page.step('the log', () => own.ops(), ({ json }) => json)
  await page.step('the log without what was written', () => own.ops({ excludeValues: true }), ({ json }) => json)
  await page.step('the log, four to a page', () => pages(own.ops, 4), (all) => trimmed(all, 'ops', ({ rev, rkey }) => `${rev} ${rkey}`))
  await page.step('the log, ten to a page, which is all of it', () => pages(own.ops, 10), (all) => trimmed(all, 'ops', ({ rkey }) => rkey))
  const revs = [...new Set(log?.json.ops.map(({ rev }) => rev))]
  await page.step('the log since the first rev', () => own.ops({ since: revs[0] }), ({ json }) => json.ops.map(({ rkey }) => rkey))
  await page.step('the log since the last', () => own.ops({ since: revs.at(-1) }), ({ json }) => ({ ops: json.ops, head: json.commit.rev === revs.at(-1) }))
  await page.step('the log since a rev to come', () => own.ops({ since: revAt(60) }), ({ json }) => ({ ops: json.ops, head: json.commit.rev === revs.at(-1) }))
  await page.step('the log since what is no rev', () => own.ops({ since: 'nonsense' }))
  await page.step('the log from a cursor that is none', () => own.ops({ cursor: 'nonsense' }))
  await page.step('the log from a cursor and since a later rev', () => own.ops({ cursor: `${revs[0]}/2`, since: revs[1] }), ({ json }) => json.ops.map(({ rkey }) => rkey))
  await page.step('the log from a cursor and since an earlier rev', () => own.ops({ cursor: `${revs[1]}/0`, since: revs[0] }), ({ json }) => json.ops.map(({ rkey }) => rkey))
  await page.step('the archive', () => own.repo(), async ({ headers, bytes }) => ({ type: headers['content-type'], ...(await archive(bytes)) }))
  await page.step('the commit is the same everywhere', async () => {
    const { commit } = await archive((await own.repo()).bytes)
    const said = (await own.commit()).json.commit
    const { json } = await own.ops()
    return { archive: commit.rev === said.rev && commit.data.$bytes === said.data.$bytes, log: json.commit.rev === said.rev && json.commit.data.$bytes === said.data.$bytes }
  })

  // The MAC, which a session gets if it asks.
  const kinds = { commit: ['the commit', own.commit], log: ['the log', (header) => own.ops({}, header)] }
  for (const [name, ask] of Object.values(kinds)) {
    await page.step(`${name} with a MAC`, async () => {
      const mac = await macFor(me.did, 'commit')
      return { answer: await ask(mac.header), mac }
    }, ({ answer, mac }) => ({ good: mac.good(answer), ...headers(answer, 'atproto-space-commit'), input: answer.headers['signature-input'] }))
  }
  await page.step('the archive with a MAC', async () => {
    const mac = await macFor(me.did, 'commit')
    return { answer: await own.repo(mac.header), mac }
  }, async ({ answer, mac }) => ({ good: mac.good({ ...answer, json: await archive(answer.bytes) }), ...headers(answer, 'atproto-space-commit') }))
  await page.step('a record with a MAC', async () => {
    const mac = await macFor(me.did, 'record')
    return { answer: await me.app.get(`${S}getRecord`, { ...own.mine, collection: NOTE, rkey: 'c' }, mac.header), mac }
  }, ({ answer, mac }) => ({ good: mac.good(answer), ...headers(answer, 'atproto-space-record') }))
  const share = (await keyPair()).did()
  const asked = (inner, params) => own.commit({ 'accept-signature': `one=(${inner});${params}` })
  const good = '"atproto-space-commit";sf'
  await page.step('a MAC under another label, with its algorithm named', () => asked(good, `keyid="${share}";alg="hmac-sha256";tag="atproto-space-commit"`), (answer) => ({ input: answer.headers['signature-input'], under: answer.headers.signature.split('=')[0] }))
  await page.step('a MAC of another kind is not looked at', () => asked('"atproto-space-record";sf', `keyid="${share}";tag="atproto-space-record"`), (answer) => headers(answer, 'signature', 'atproto-space-record'))
  await page.step('a MAC without its key', () => asked(good, 'tag="atproto-space-commit"'))
  await page.step('a MAC with a key of the other curve', () => asked(good, 'keyid="did:key:zQ3shokFTS3brHcDQrn82RUDfCZESWL1ZdCEJwekUDPQiYBme";tag="atproto-space-commit"'))
  await page.step('a MAC over something else', () => asked('"date"', `keyid="${share}";tag="atproto-space-commit"`))
  await page.step('a MAC over the field as it stands', () => asked('"atproto-space-commit"', `keyid="${share}";tag="atproto-space-commit"`))
  await page.step('a MAC by another algorithm', () => asked(good, `keyid="${share}";alg="hmac-sha512";tag="atproto-space-commit"`))
  await page.step('a MAC with more asked of it', () => asked(good, `created;keyid="${share}";tag="atproto-space-commit"`))
  await page.step('two MACs asked for', () => own.commit({ 'accept-signature': `one=(${good});keyid="${share}";tag="atproto-space-commit", two=(${good});keyid="${share}";tag="atproto-space-commit"` }))
  await page.step('a MAC asked for in no such form', () => own.commit({ 'accept-signature': '((' }))
}

// Archives taken in.
export const takingIn = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const space = spaceOf(me, 'mine')
  const own = desk(me, space)
  const bring = (body) => me.app.ask('POST', `${S}importRepo`, { body, type: 'application/vnd.dasl.star' })
  const pictured = { ...note('with a picture'), picture: { $type: 'blob', ref: { $link: 'bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy' }, mimeType: 'image/png', size: 4 } }
  const { jsonToLex } = await import('@atproto/lex-json')
  const records = { [`${NOTE}/one`]: note('one'), [`${NOTE}/two`]: jsonToLex(pictured), [`${PHOTO}/one`]: { $type: PHOTO }, 'com.atproto.space.policy/self': { $type: 'com.atproto.space.policy', policy: PERSONAL } }
  const good = await archiveOf(space, me.did, records)

  await page.step('an archive for a space of mine that is not there', () => bring(good))
  await page.must('a space', () => me.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'mine', policy: PERSONAL }))
  await page.must('a record that will go', () => own.create('gone', note('gone')))
  const before = (await own.commit()).json.commit.rev
  await page.step('what is no archive', () => bring(Buffer.from('nonsense')))
  await page.step('an archive cut short', () => bring(good.subarray(0, good.length - 20)))
  await page.step('an archive with a byte changed', () => {
    const bad = Buffer.from(good)
    bad[bad.length - 3] ^= 1
    return bring(bad)
  })
  await page.step("another's archive", async () => bring(await archiveOf(space, 'did:web:other.test', { [`${NOTE}/one`]: note('one') })))
  await page.step('an archive whose digest is of something else', async () => bring(await archiveOf(space, me.did, records, { data: new Uint8Array(32) })))
  await page.step('an archive of another version', async () => bring(await archiveOf(space, me.did, records, { ver: 2 })))
  await page.step('nothing of those is kept', () => own.list({ excludeValues: true }), ({ json }) => json)
  await page.must('a good one', () => bring(good))
  await page.step('what it held', () => own.repo(), async ({ bytes }) => archive(bytes))
  await page.step('its rev is a new one', () => own.commit(), ({ json }) => json.commit.rev > before)
  await page.step('its log is empty', () => own.ops(), ({ json }) => json)
  await page.step('its blobs are listed though nobody has sent them', () => own.blobs(), ({ json }) => json)
  await page.step('one of them, before it is sent', () => own.blob('bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy'))
  await page.step('writing on after it', async () => {
    const { rev } = (await own.commit()).json.commit
    const answer = await own.create('after', note('after'))
    const { json } = await own.ops({ since: rev })
    return { status: answer.status, ops: json.ops.map(({ rkey }) => rkey) }
  })
  await page.step('the archive the server gives is one it takes', async () => bring((await own.repo()).bytes), async () => (await archive((await own.repo()).bytes)).records)
  await page.step('an archive of nothing', async () => bring(await archiveOf(space, me.did, {})), async () => archive((await own.repo()).bytes))
  await page.step("an archive for another authority's space, of which nothing is known here", async () => {
    const theirs = `at:space/did:web:other.test/${ROOM}/theirs`
    const answer = await bring(await archiveOf(theirs, me.did, { [`${NOTE}/one`]: note('one') }))
    return { answer: answer.status, held: (await archive((await desk(me, theirs).repo()).bytes)).records }
  })
}

// Many writes at once, which must come out in some order and all be there.
export const atOnce = (server) => async (page) => {
  const me = await arrive(page, server, 'me')
  const own = desk(me, spaceOf(me, 'mine'))
  await page.must('a space', () => me.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'mine', policy: PERSONAL }))
  await page.step('twenty writes at once', () => Promise.all(Array.from({ length: 20 }, (_, i) => own.create(`n${i}`, note(String(i))))), (all) => all.map(({ status }) => status))
  await sleep(50)
  await page.step('each has its own rev', () => own.ops({ limit: 100, excludeValues: true }), ({ json }) => {
    const revs = json.ops.map(({ rev }) => rev)
    return { ops: revs.length, revs: new Set(revs).size, rising: revs.every((rev, i) => !i || rev > revs[i - 1]), data: json.commit.data }
  })
}

export { desk, op, member }
