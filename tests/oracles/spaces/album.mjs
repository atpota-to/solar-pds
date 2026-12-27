// What an app does in spaces from a page in a browser, for
// `../reference-oauth/browser-app.mjs`: the reference's client for spaces,
// with the session of its OAuth client for browsers. So every answer comes
// from another site than the page, and the browser hides what the server does
// not let it read. Test use only.
import { jsonToLex } from '@atproto/lex-json'
import { l } from '@atproto/lex-schema'
import { SpaceClient, SpaceReader } from '@atproto/lex-space'

export const ROOM = 'com.example.album.room'
export const NOTE = 'com.example.album.note'
export const PHOTO = 'com.example.album.photo'
export const SET = 'com.example.album.authMember'
export const DIARY = 'com.example.app.diary'
// What it asks for: a permission set, one more type of space by itself, and
// to send files.
export const ASKED = `atproto include:${SET} space:${DIARY}?manage=create blob:image/*`

const type = (id, title, collections, key) => ({ lexicon: 1, id, defs: { main: { type: 'space', key, title, collections } } })
const permission = (more) => ({ type: 'permission', resource: 'space', spaceType: ROOM, ...more })
// What its maker has published of all that.
export const LEXICONS = [
  type(ROOM, 'Album', [NOTE, PHOTO], 'any'),
  type(DIARY, 'Diary', [NOTE], 'literal:self'),
  {
    lexicon: 1,
    id: SET,
    defs: {
      main: {
        type: 'permission-set',
        title: 'Shared albums',
        detail: 'See the albums you are in, and put pictures there.',
        permissions: [permission({ authority: '*' }), permission({ authority: 'self', manage: ['create', 'update'] })],
      },
    },
  },
]

const noteType = l.record('any', NOTE, l.object({ text: l.string() }))
const photoType = l.record('any', PHOTO, l.object({ picture: l.blob({ allowLegacy: false }) }))
const roomType = l.space('any', ROOM, [l.typedRef(() => noteType), l.typedRef(() => photoType)])
const diaryType = l.space('literal:self', DIARY, [l.typedRef(() => noteType)])
const MEMBERS = { $type: 'com.atproto.memberspace.policy' }
const S = '/xrpc/com.atproto.space.'

const refused = (err) => ({ status: err.status, error: err.error, name: err.name })
const words = async (body) => new TextDecoder().decode(await new Response(body).arrayBuffer())
const all = async (list) => {
  const rows = []
  for await (const one of list) rows.push(one)
  return rows
}
// The names of the headers a script can read, of all there are.
const readable = (answer) => [...answer.headers.keys()].sort()

export const album = {
  // Makes a space, writes in it, and reads it back as the person.
  make: async (session, skey) => {
    const space = await SpaceClient.createSpace(session, roomType, { skey, policy: MEMBERS })
    const { did } = session
    await space.create({ $type: NOTE, text: 'from a page' }, { rkey: 'one' })
    await space.put({ $type: NOTE, text: 'changed in a page' }, { rkey: 'one' })
    const sent = await session.fetchHandler('/xrpc/com.atproto.repo.uploadBlob', {
      method: 'POST',
      headers: { 'content-type': 'image/png' },
      body: new TextEncoder().encode('a picture'),
    })
    const picture = jsonToLex((await sent.json()).blob)
    await space.create({ $type: PHOTO, picture }, { rkey: 'two' })
    const cid = picture.ref.toString()
    return {
      uri: space.uri,
      cid,
      text: (await space.get(NOTE, { rkey: 'one' })).value.text,
      records: (await all(space.records({ repo: did }))).map(({ collection, rkey, valid }) => ({ collection, rkey, valid })),
      picture: await words((await space.getBlob({ cid })).body),
    }
  },
  // Reads it all again as any reader does, the person's own server or not:
  // with a credential, each request signed, and each answer held against
  // what is said for it in its head.
  read: async (session, uri, cid) => {
    const heads = {}
    const safeFetch = async (input, init) => {
      const answer = await fetch(input, init)
      heads[new URL(input.url ?? input).pathname.split('.').pop()] = readable(answer)
      return answer
    }
    const delegationTokenProvider = async (space) => {
      const answer = await session.fetchHandler(`${S}getDelegationToken?${new URLSearchParams({ space })}`)
      return (await answer.json()).token
    }
    const reader = SpaceReader.openSpace(roomType, uri, { safeFetch, delegationTokenProvider })
    const repo = session.did
    return {
      writers: (await all(reader.writers())).map((one) => one.repo),
      text: (await reader.getRecord(NOTE, 'one', { repo })).body.value.text,
      commit: (await reader.getLatestCommit({ repo })).body.commit.rev,
      archive: (await all((await reader.getRepo({ repo })).records)).map(({ collection, rkey }) => `${collection}/${rkey}`),
      whole: (await all(reader.allRecords())).map(({ collection, rkey, valid }) => ({ collection, rkey, valid })),
      picture: await words((await reader.getBlob({ repo, cid })).body),
      heads,
    }
  },
  // A space of the other type it asked for, and what it asked for nowhere.
  diary: async (session) => {
    const diary = await SpaceClient.createSpace(session, diaryType, { policy: { $type: 'com.atproto.personalspace.policy' } })
    await diary.put({ $type: NOTE, text: 'to myself' }, { rkey: 'one' })
    return (await diary.get(NOTE, { rkey: 'one' })).value.text
  },
  tooMuch: async (session, uri) => {
    const other = l.space('any', 'com.example.other.room', [l.typedRef(() => noteType)])
    const post = (method, body) =>
      session.fetchHandler(S + method, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })
    const gone = await post('deleteSpace', { space: uri })
    return {
      another: await SpaceClient.createSpace(session, other, { skey: 'one', policy: MEMBERS }).then(() => 'made', refused),
      deleted: { status: gone.status, error: (await gone.json()).error },
    }
  },
  // What a script can read in the head of what its session is told, of what
  // nobody in particular is told, and of a space that is not there.
  heads: async (session, uri) => {
    const query = new URLSearchParams({ space: uri, repo: session.did })
    const mine = await session.fetchHandler(`${S}getLatestCommit?${query}`)
    const nobody = await fetch(`https://pds.test${S}getLatestCommit?${query}`)
    return {
      mine: { status: mine.status, heads: readable(mine) },
      nobody: { status: nobody.status, heads: readable(nobody), error: (await nobody.json()).error },
      nowhere: await SpaceClient.openSpace(roomType, `${uri}-not`, { agent: session }).authorize().then(() => 'let in', refused),
    }
  },
}
