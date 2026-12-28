// Signs in to a running Solar PDS with the reference's own client library,
// `@atproto/api`, which the Bluesky app is built on, and does what the app
// does with the server itself: posts, uploads an image and posts it, edits
// the profile, likes and unlikes, keeps preferences, lists the app passwords
// and revokes one, refreshes the session and signs out. Each answer is read
// back and checked. The account has a birth date, 1990-05-17, which `solarpds
// birth-date` gave it.
//
//   node client-oracle.mjs <http:// base URL> <handle> <app password> <did> <did:key> <privileged app password>
//     <one that is called spare, to be revoked>
//
// What the client asks the AppView and the chat service goes through the
// server to `appview-standin.mjs`, which the server must have been pointed
// at: it checks each service token the server makes with the reference's
// own verifier. Whatever it is asked with a good token it answers with 200 and
// what it saw. Test use only: nothing but this machine is asked.

import assert from 'node:assert/strict'
import fs from 'node:fs'
import { AtpAgent } from '@atproto/api'
import { verifyJwt } from '@atproto/xrpc-server'

const [, , service, handle, password, did, didKey, privilegedPassword, sparePassword] = process.argv
if (!service || !handle || !password || !did || !didKey) {
  console.error('usage: node client-oracle.mjs <http:// base> <handle> <app password> <did> <did:key>')
  process.exit(2)
}

const checked = []
const check = (what) => checked.push(what)

const agent = new AtpAgent({ service })
const signedIn = await agent.login({ identifier: handle, password })
assert.equal(signedIn.data.did, did)
assert.equal(signedIn.data.handle, handle)
assert.equal(agent.session?.did, did)
check('signed in by handle with an app password')

// A wrong password is refused as the client expects.
const stranger = new AtpAgent({ service })
await assert.rejects(stranger.login({ identifier: handle, password: 'aaaa-bbbb-cccc-dddd' }), (err) => {
  assert.equal(err.status, 401)
  return true
})
check('a wrong password refused with 401')

const session = await agent.com.atproto.server.getSession()
assert.equal(session.data.did, did)
check('getSession')

// A post, read back.
const createdAt = new Date().toISOString()
const posted = await agent.post({ text: 'hello from the reference client', createdAt })
assert.match(posted.uri, new RegExp(`^at://${did}/app\\.bsky\\.feed\\.post/`))
const rkey = posted.uri.split('/').pop()
const got = await agent.com.atproto.repo.getRecord({ repo: did, collection: 'app.bsky.feed.post', rkey })
assert.equal(got.data.value.text, 'hello from the reference client')
assert.equal(got.data.cid, posted.cid)
check('post, and read it back')

// An image, uploaded and posted, and served.
const image = new Uint8Array(150_000)
for (let i = 0; i < image.length; i++) image[i] = (i * 31 + 7) % 251
const uploaded = await agent.uploadBlob(image, { encoding: 'image/png' })
assert.equal(uploaded.data.blob.mimeType, 'image/png')
assert.equal(uploaded.data.blob.size, image.length)
const withImage = await agent.post({
  text: 'with an image',
  createdAt,
  embed: { $type: 'app.bsky.embed.images', images: [{ alt: 'a test pattern', image: uploaded.data.blob }] },
})
const blobCid = uploaded.data.blob.ref.toString()
const blob = await agent.com.atproto.sync.getBlob({ did, cid: blobCid })
assert.deepEqual(new Uint8Array(blob.data), image)
check('upload an image, post it, and fetch it back')

// The profile, edited as the app edits it: read, change, put back with the
// record expected.
await agent.upsertProfile((existing) => ({ ...(existing ?? {}), displayName: 'Solar' }))
await agent.upsertProfile((existing) => ({ ...(existing ?? {}), description: 'on a windowsill' }))
const profile = await agent.com.atproto.repo.getRecord({ repo: did, collection: 'app.bsky.actor.profile', rkey: 'self' })
assert.equal(profile.data.value.displayName, 'Solar')
assert.equal(profile.data.value.description, 'on a windowsill')
check('edit the profile twice')

// A like, and taking it back.
const like = await agent.like(withImage.uri, withImage.cid)
await agent.deleteLike(like.uri)
await assert.rejects(
  agent.com.atproto.repo.getRecord({ repo: did, collection: 'app.bsky.feed.like', rkey: like.uri.split('/').pop() }),
)
check('like and unlike')

// A like that is made once more, as by an app that lost the answer to the first:
// one is left, and taking that back leaves none.
await agent.like(withImage.uri, withImage.cid)
const second = await agent.like(withImage.uri, withImage.cid)
const likes = async () => {
  const listed = await agent.com.atproto.repo.listRecords({ repo: did, collection: 'app.bsky.feed.like' })
  return listed.data.records.map((record) => record.uri)
}
assert.deepEqual(await likes(), [second.uri])
await agent.deleteLike(second.uri)
assert.deepEqual(await likes(), [])
check('like twice, and unlike once')

// Deleting the first post.
await agent.deletePost(posted.uri)
await assert.rejects(agent.com.atproto.repo.getRecord({ repo: did, collection: 'app.bsky.feed.post', rkey }))
check('delete a post')

// Preferences, through the client's own helpers.
await agent.setAdultContentEnabled(false)
await agent.addSavedFeeds([{ type: 'timeline', value: 'following', pinned: true }])
const prefs = await agent.getPreferences()
assert.equal(prefs.moderationPrefs.adultContentEnabled, false)
assert.ok(prefs.savedFeeds.some((f) => f.type === 'timeline' && f.value === 'following'))
check('keep preferences')

// How old the owner is, as the app reads it, after it has saved something. The
// birth date itself is not for it, and it cannot set one.
assert.deepEqual(prefs.declaredAge, { isOverAge13: true, isOverAge16: true, isOverAge18: true })
assert.equal(prefs.birthDate, undefined)
await assert.rejects(agent.setPersonalDetails({ birthDate: '2015-01-01T00:00:00.000Z' }), (err) => {
  assert.equal(err.status, 400)
  return true
})
assert.deepEqual((await agent.getPreferences()).declaredAge, prefs.declaredAge)
check('told an age and no birth date')

// A service token, as the app asks for one before uploading a video, checked
// by the reference's own verifier against the account's key.
const audience = 'did:web:video.bsky.app'
const serviceAuth = await agent.com.atproto.server.getServiceAuth({
  aud: audience,
  lxm: 'com.atproto.repo.uploadBlob',
  exp: Math.floor(Date.now() / 1000) + 30 * 60,
})
const verified = await verifyJwt(serviceAuth.data.token, audience, 'com.atproto.repo.uploadBlob', async (iss) => {
  assert.equal(iss, did)
  return didKey
})
assert.equal(verified.iss, did)
assert.equal(verified.aud, audience)
check('a service token, verified by the reference')

// The AppView, through the server, as the app asks it: naming the service
// in the atproto-proxy header, and not naming it.
const appview = agent.withProxy('bsky_appview', 'did:web:api.bsky.app')
const timeline = await appview.app.bsky.feed.getTimeline({ limit: 5 })
assert.deepEqual(timeline.data.feed, [])
assert.equal(timeline.data.cursor, 'standin')
assert.equal(timeline.data.seen.iss, did)
assert.equal(timeline.data.seen.aud, 'did:web:api.bsky.app')
assert.equal(timeline.data.seen.lxm, 'app.bsky.feed.getTimeline')
assert.equal(timeline.data.seen.query, '?limit=5')
assert.equal(timeline.data.seen.proxyHeader, null)
const unnamed = await agent.app.bsky.feed.getTimeline({ limit: 7 })
assert.equal(unnamed.data.seen.query, '?limit=7')
assert.equal(unnamed.data.seen.aud, 'did:web:api.bsky.app')
const seenAt = new Date().toISOString()
const updated = await appview.app.bsky.notification.updateSeen({ seenAt })
assert.equal(updated.success, true)
check('the AppView through the server, its service tokens verified by the reference')

// What is done by a command here is refused with words that name it, for the
// app to show, and the session goes on.
await assert.rejects(agent.com.atproto.server.createAppPassword({ name: 'another' }), (err) => {
  assert.equal(err.status, 501)
  assert.equal(err.error, 'MethodNotImplemented')
  assert.match(err.message, /`solarpds app-password`/)
  return true
})
assert.equal(agent.session?.did, did)
check('an account call refused with the command that does it')

// The app passwords, newest first, and one taken away, twice. What had signed in
// with it is signed out at once.
const spare = new AtpAgent({ service })
await spare.login({ identifier: handle, password: sparePassword })
const names = async () => {
  const { data } = await agent.com.atproto.server.listAppPasswords()
  for (const one of data.passwords) assert.ok(!Number.isNaN(Date.parse(one.createdAt)))
  return data.passwords.map((one) => [one.name, one.privileged])
}
assert.deepEqual(await names(), [['spare', true], ['owner', true], ['oracle', false]])
await agent.com.atproto.server.revokeAppPassword({ name: 'spare' })
await agent.com.atproto.server.revokeAppPassword({ name: 'spare' })
assert.deepEqual(await names(), [['owner', true], ['oracle', false]])
await assert.rejects(spare.com.atproto.server.getSession())
check('app passwords listed, and one revoked')

// Everything that the reference answers itself about accounts and servers, by
// its own source, is asked for here with a good token, and none of it reaches
// the AppView. Two of them look up what may be anybody's, and are left out.
const source = new URL('../reference-pds/node_modules/@atproto/pds/dist/api/com/atproto/', import.meta.url)
const registered = new Set()
for (const group of ['admin', 'identity', 'repo', 'server', 'sync', 'temp']) {
  for (const file of fs.readdirSync(new URL(group, source)).filter((name) => name.endsWith('.js'))) {
    const code = fs.readFileSync(new URL(`${group}/${file}`, source), 'utf8').split('\n//# source')[0]
    for (const [, name] of code.matchAll(/server\.add\((com\.atproto\.\w+\.\w+)/g)) registered.add(name)
  }
}
assert.ok(registered.size > 60, `only ${registered.size} methods found in the reference`)
registered.delete('com.atproto.identity.resolveHandle')
registered.delete('com.atproto.repo.getRecord')
for (const name of registered) {
  for (const method of ['GET', 'POST']) {
    const answer = await fetch(`${service}/xrpc/${name}`, {
      method,
      headers: { authorization: `Bearer ${agent.session.accessJwt}`, 'content-type': 'application/json' },
      body: method === 'POST' ? '{}' : undefined,
    })
    const text = await answer.text()
    assert.ok(!text.includes('"seen"'), `${method} ${name} was passed on: ${text}`)
  }
}
check(`${registered.size} methods the reference answers itself, none passed on`)

// Direct messages: refused with an ordinary app password, passed on with a
// privileged one, which must be given.
await assert.rejects(
  agent.withProxy('bsky_chat', 'did:web:api.bsky.chat').chat.bsky.convo.listConvos({}),
  (err) => {
    assert.equal(err.status, 400)
    assert.equal(err.error, 'InvalidToken')
    return true
  },
)
if (privilegedPassword) {
  const owner = new AtpAgent({ service })
  await owner.login({ identifier: handle, password: privilegedPassword })
  const convos = await owner.withProxy('bsky_chat', 'did:web:api.bsky.chat').chat.bsky.convo.listConvos({})
  assert.deepEqual(convos.data.convos, [])
  assert.equal(convos.data.seen.aud, 'did:web:api.bsky.chat')
  assert.equal(convos.data.seen.lxm, 'chat.bsky.convo.listConvos')
  // And as an app asks that names no service.
  const unnamedConvos = await owner.chat.bsky.convo.listConvos({})
  assert.equal(unnamedConvos.data.seen.aud, 'did:web:api.bsky.chat')
  await owner.logout()
  check('direct messages: refused, then passed on with a privileged password, the service named or not')
} else {
  throw new Error('no privileged app password was given')
}

// A video, as the app hands one to the video service: a service token for
// this server and for uploads, and the upload made with it, with no session,
// as the video service makes it.
const { data: described } = await agent.com.atproto.server.describeServer()
assert.equal(described.blobUploadLimit, 128 * 1024 * 1024)
const uploadAuth = await agent.com.atproto.server.getServiceAuth({
  aud: described.did,
  lxm: 'com.atproto.repo.uploadBlob',
  exp: Math.floor(Date.now() / 1000) + 30 * 60,
})
const video = new Uint8Array(200_000)
for (let i = 0; i < video.length; i++) video[i] = (i * 17 + 3) % 249
const videoService = new AtpAgent({ service })
const videoUpload = await videoService.com.atproto.repo.uploadBlob(video, {
  encoding: 'video/mp4',
  headers: { authorization: `Bearer ${uploadAuth.data.token}` },
})
assert.equal(videoUpload.data.blob.mimeType, 'video/mp4')
assert.equal(videoUpload.data.blob.size, video.length)
const withVideo = await agent.post({
  text: 'with a video',
  createdAt,
  embed: { $type: 'app.bsky.embed.video', video: videoUpload.data.blob },
})
assert.match(withVideo.uri, /app\.bsky\.feed\.post/)
check('a video uploaded as the video service uploads it, and posted')

// Refreshing the session, then using it.
const before = agent.session.refreshJwt
await agent.sessionManager.refreshSession()
assert.notEqual(agent.session.refreshJwt, before)
const again = await agent.com.atproto.server.getSession()
assert.equal(again.data.did, did)
check('refresh the session and carry on')

// Signing out: the session is gone.
const refreshJwt = agent.session.refreshJwt
await agent.logout()
const resumed = new AtpAgent({ service })
await assert.rejects(
  resumed.com.atproto.server.refreshSession(undefined, { headers: { authorization: `Bearer ${refreshJwt}` } }),
)
check('sign out')

console.log(`the reference client (@atproto/api): ${checked.length} checks passed: ${checked.join('; ')}`)
