// Signs in to a running Solar PDS with the reference's own client library,
// `@atproto/api`, which the Bluesky app is built on, and does what the app
// does with the server itself: posts, uploads an image and posts it, edits
// the profile, likes and unlikes, keeps preferences, refreshes the session
// and signs out. Each answer is read back and checked.
//
//   node client-oracle.mjs <http:// base URL> <handle> <app password> <did> <did:key> <privileged app password>
//
// What the client asks the AppView and the chat service goes through the
// server to `appview-standin.mjs`, which the server must have been pointed
// at: it checks each service token the server makes with the reference's
// own verifier. Test use only: nothing but this machine is asked.

import assert from 'node:assert/strict'
import { AtpAgent } from '@atproto/api'
import { verifyJwt } from '@atproto/xrpc-server'

const [, , service, handle, password, did, didKey, privilegedPassword] = process.argv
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
  await owner.logout()
  check('direct messages: refused, then passed on with a privileged password')
} else {
  throw new Error('no privileged app password was given')
}

// A video, as the app hands one to the video service: a service token for
// this server and for uploads, and the upload made with it, with no session,
// as the video service makes it.
const { data: described } = await agent.com.atproto.server.describeServer()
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
