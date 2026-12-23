// simcluster.net as it is: its own client document and its own words for
// what it asks, and the requests it makes in the order it makes them. The
// group it belongs to is an account at the host here, so its DID is put in
// the place of the one in those words. Test use only.
import fs from 'node:fs'
import { TID } from '@atproto/common-web'
import { l } from '@atproto/lex-schema'
import { SpaceClient } from '@atproto/lex-space'
import { clock, world } from '../scene.mjs'
import { token, until } from '../book.mjs'
import { arrive, credentialFor, member, writers } from '../people.mjs'

const S = 'com.atproto.space.'
const M = 'com.atproto.memberspace.'
const VECTORS = new URL('../../../vectors/oauth/', import.meta.url)
const written = (file) => fs.readFileSync(new URL(file, VECTORS), 'utf8').trim()
const GROUP = 'did:plc:abqp36iodrdpajuied3h3spq'
// What it asks for besides, the first time somebody opens the photos.
const PHOTOS = `space:social.grain.group.pool?authority=${GROUP}&skey=self&${['gallery', 'gallery.item', 'photo', 'photo.exif', 'favorite', 'comment'].map((name) => `collection=social.grain.${name}`).join('&')} blob:image/*`

const ROOMS = 'net.simcluster.rooms'
const anyRecord = (nsid) => l.record('any', nsid, l.object({}))
const roomsType = l.space('literal:self', ROOMS, ['message', 'presence', 'vote', 'thread'].map((name) => {
  const type = anyRecord(`net.simcluster.${name}`)
  return l.typedRef(() => type)
}))

export const simcluster = (host, guest) => async (page) => {
  const group = await arrive(page, host, 'the group')
  const sam = await arrive(page, guest, 'sam', { scope: null })
  const max = await arrive(page, host, 'max', { scope: null })

  // The words, with the group that is here. The site has a name of its own
  // for each host, since a server keeps what it has read of an app for a
  // while, and the group in it is another.
  const site = `https://${host.name}.simcluster.net`
  page.know(site, 'the site')
  const here = (text) => text.replaceAll(GROUP, group.did).replaceAll('https://simcluster.net', site)
  const metadata = JSON.parse(here(written('simcluster-client-metadata.json')))
  const scope = here(written('simcluster-scope.txt'))
  world.json(metadata.client_id, metadata)
  await page.step('signing in for all it can ever ask', () => guest.letIn(sam, metadata.scope, metadata), (one) => one.granted())
  sam.app = await page.must('signing in', () => guest.letIn(sam, scope, metadata), (one) => one.granted())
  max.app = await host.letIn(max, scope, metadata)

  // Settings, in a space of one's own.
  const settings = `at:space/${sam.did}/net.simcluster.settings/self`
  const mine = { space: settings, repo: sam.did, collection: 'net.simcluster.preferences', rkey: 'self' }
  const chosen = { $type: 'net.simcluster.preferences', palette: 'dusk', updatedAt: '2026-12-01T00:00:00.000Z' }
  const save = () => sam.app.post(`${S}putRecord`, { ...mine, record: chosen })
  const make = () => sam.app.post(`${S}createSpace`, { spaceType: 'net.simcluster.settings', skey: 'self', policy: { $type: 'com.atproto.personalspace.policy' } })
  await page.step('settings, before there are any', () => sam.app.get(`${S}getRecord`, mine))
  await page.step('saving them, before there is a place', () => save())
  await page.must('making the place', () => make())
  await page.step('making it from another device', () => make())
  await page.step('settings, before any are saved', () => sam.app.get(`${S}getRecord`, mine))
  await page.must('saving them', () => save())
  await page.step('reading them', () => sam.app.get(`${S}getRecord`, mine))

  // The group's spaces.
  const members = [sam, max].map(({ did }) => ({ did, read: true, write: true }))
  const spaces = {}
  for (const type of ['org.atgrp.meta', 'org.atgrp.members', ROOMS, 'dev.rainshare.board', 'at.redth.forum', 'social.grain.group.pool']) {
    const made = await page.must(`the group's ${type}`, () => group.app.post(`${S}createSpace`, { spaceType: type, skey: 'self', policy: member() }))
    spaces[type] = made.json.space
    await group.app.post(`${M}putMembers`, { space: made.json.space, members })
  }
  await group.app.post(`${S}putRecord`, { space: spaces['org.atgrp.meta'], repo: group.did, collection: 'org.atgrp.group', rkey: 'self', record: { $type: 'org.atgrp.group', name: 'simcluster' } })

  // Joining: a confirmation is written, and the group's host is asked at
  // once whether it is there.
  const asGroup = await credentialFor(host, spaces['org.atgrp.members'], group)
  await page.step('joining', async () => {
    const answer = await sam.app.post(`${S}putRecord`, {
      space: spaces['org.atgrp.members'],
      repo: sam.did,
      collection: 'org.atgrp.confirmation',
      rkey: 'self',
      record: { $type: 'org.atgrp.confirmation', createdAt: '2026-12-01T00:00:00.000Z' },
    })
    const { json } = await writers(host, asGroup)
    return { status: answer.status, cid: answer.json.cid, known: json.repos.map(({ repo }) => repo) }
  })
  await page.step('a token to ask the group with', () => sam.app.get('com.atproto.server.getServiceAuth', { aud: 'did:web:canopy.site#atgrp', lxm: 'org.atgrp.internal.listSpaceRecords' }), ({ json }) => token(json.token))
  await page.step('a token for something it did not ask for', () => sam.app.get('com.atproto.server.getServiceAuth', { aud: 'did:web:canopy.site#atgrp', lxm: 'org.atgrp.internal.deleteGroup' }))

  // In the rooms.
  const rooms = { space: spaces[ROOMS], repo: sam.did }
  const says = (person, collection, rkey, record) => person.app.post(`${S}createRecord`, { ...rooms, repo: person.did, collection, rkey, record: { $type: collection, ...record } })
  const tid = () => page.know(TID.nextStr(), 'a key of its own')
  await page.step('being there', () => sam.app.post(`${S}putRecord`, { ...rooms, collection: 'net.simcluster.presence', rkey: 'self', record: { $type: 'net.simcluster.presence', room: 'chat', at: '2026-12-01T00:00:00.000Z' } }))
  const first = tid()
  const message = await page.must('a message', () => says(sam, 'net.simcluster.message', first, { text: 'hello', createdAt: '2026-12-01T00:00:01.000Z' }))
  await page.step('a vote on it, whose key has a DID in it', () => says(max, 'net.simcluster.vote', `${sam.did}:${first}`, { subject: message.json.uri, emoji: 'star' }), ({ status, json }) => ({ status, uri: json.uri }))
  await page.step('looking whether a write landed', () => sam.app.get(`${S}getRecord`, { ...rooms, collection: 'net.simcluster.message', rkey: first }))
  const slip = tid()
  await says(sam, 'net.simcluster.message', slip, { text: 'a slip' })
  await page.step('taking a message back', () => sam.app.post(`${S}deleteRecord`, { ...rooms, collection: 'net.simcluster.message', rkey: slip }))
  await page.step('looking whether that landed', () => sam.app.get(`${S}getRecord`, { ...rooms, collection: 'net.simcluster.message', rkey: slip }))
  await page.step('something no room is for', () => says(sam, 'net.simcluster.secret', 'one', {}))
  await page.step('looking at how the rooms are run', () => sam.app.get(`${S}getSpace`, { space: spaces[ROOMS] }))

  // Everybody's copy of the rooms, brought up to date.
  const ways = { fetch: world.fetch, safeFetch: world.fetch }
  const copies = Object.fromEntries([sam, max].map((person) => [person.name, { reader: SpaceClient.openSpace(roomsType, spaces[ROOMS], { agent: person.app, ...ways }), held: new Map(), heads: new Map() }]))
  const round = async (person) => {
    const { reader, held, heads } = copies[person.name]
    const news = []
    for await (const one of reader.writers({ limit: 1000 })) {
      if (!one.$type.endsWith('#repoWrite') || (heads.get(one.repo)?.rev ?? '') >= one.repoRev) continue
      const lookup = (collection, rkey) => held.get(`${one.repo}/${collection}/${rkey}`)
      const pulled = await reader.pullRepo({ repo: one.repo, head: heads.get(one.repo), lookup })
      heads.set(one.repo, pulled.head)
      for (const { collection, rkey, cid } of pulled.records ?? pulled.changes) {
        const name = `${one.repo}/${collection}/${rkey}`
        cid ? held.set(name, cid) : held.delete(name)
        news.push(`${pulled.type}: ${name} ${cid ? 'is there' : 'is gone'}`)
      }
    }
    return page.sorted(news, (line) => line)
  }
  const settled = async () => {
    const reader = await credentialFor(host, spaces[ROOMS], group)
    for (const [person, server] of [[sam, guest], [max, host]]) {
      const { json } = await server.sessionOf(person, 'any', person.app.fetchHandler).get(`${S}getLatestCommit`, { space: spaces[ROOMS], repo: person.did })
      await until(`the host to hear of ${person.name}`, async () => (await writers(host, reader)).json.repos.find(({ repo, repoRev }) => repo === person.did && repoRev >= json.commit.rev))
    }
  }
  const both = async () => {
    await settled()
    return { sam: await round(sam), max: await round(max) }
  }
  await page.step('a first round', () => both())
  await page.step('a round with nothing new', () => both())
  const second = tid()
  await says(max, 'net.simcluster.message', second, { text: 'hello to you' })
  await sam.app.post(`${S}deleteRecord`, { ...rooms, collection: 'net.simcluster.message', rkey: first })
  await page.step('a round after each wrote', () => both())
  clock.moveOn(700)
  await page.step('a round after the credentials ended', async () => {
    await says(sam, 'net.simcluster.message', tid(), { text: 'still here' })
    return both()
  })

  // Rainshare, redth.at and the photos say that nothing need be checked.
  const elsewhere = (person, type, collection, rkey, record) => person.app.post(`${S}createRecord`, { space: spaces[type], repo: person.did, collection, rkey, validate: false, record: { $type: collection, ...record } })
  await page.step('a seed on the board', () => elsewhere(sam, 'dev.rainshare.board', 'dev.rainshare.seed', 'one', { title: 'a seed' }))
  await page.step('a post in the forum', () => elsewhere(sam, 'at.redth.forum', 'at.redth.forum.post', 'one', { title: 'a post' }))
  const upload = async (words, type) => sam.app.ask('POST', 'com.atproto.repo.uploadBlob', { body: Buffer.from(words), type })
  const { blob } = (await page.must('a picture', () => upload('a picture of the rooms', 'image/jpeg'))).json
  await page.step('what is no picture', () => upload('a film of the rooms', 'video/mp4'))
  const pool = { space: spaces['social.grain.group.pool'], repo: sam.did }
  const album = (app) => app.post(`${S}applyWrites`, {
    ...pool,
    validate: false,
    writes: [
      { $type: `${S}applyWrites#create`, collection: 'social.grain.photo', rkey: 'one', value: { $type: 'social.grain.photo', photo: blob, alt: 'the rooms' } },
      { $type: `${S}applyWrites#create`, collection: 'social.grain.gallery', rkey: 'one', value: { $type: 'social.grain.gallery', title: 'Rooms' } },
    ],
  })
  await page.step('an album, before it has asked for the photos', () => album(sam.app))
  for (const [person, server] of [[sam, guest], [max, host]]) person.photos = await server.letIn(person, here(`${written('simcluster-scope.txt')} ${PHOTOS}`), metadata)
  await page.step('what it is given for the photos', () => sam.photos.granted(), (words) => words.filter((one) => one.startsWith('space:social.grain') || one.startsWith('blob:')))
  await page.must('an album', () => album(sam.photos))
  const photoType = anyRecord('social.grain.photo')
  const poolType = l.space('literal:self', 'social.grain.group.pool', [l.typedRef(() => photoType)])
  await page.step('the picture, as another member sees it', () => SpaceClient.openSpace(poolType, pool.space, { agent: max.photos, ...ways }).getBlob({ repo: sam.did, cid: blob.ref.$link }), ({ body, encoding }) => ({ words: Buffer.from(body).toString(), encoding }))
  await page.step('the picture, in the open', () => guest.ask('GET', 'com.atproto.sync.getBlob', { query: { did: sam.did, cid: blob.ref.$link } }))

  // Leaving.
  await page.step('leaving', () => sam.app.post(`${S}deleteRecord`, { space: spaces['org.atgrp.members'], repo: sam.did, collection: 'org.atgrp.confirmation', rkey: 'self' }))
  await page.step('and all of it cleared', () => sam.app.post(`${S}clearRecords`, rooms))
}
