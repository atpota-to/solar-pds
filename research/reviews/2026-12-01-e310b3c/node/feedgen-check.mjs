// What a feed generator that checks its viewer makes of the token Solar
// sends for getFeed (aud the AppView, lxm getFeed) and of the one the
// reference sends (aud the feed generator, lxm getFeedSkeleton). The check
// is the reference verifier, as the feed-generator starter kit calls it.
const base = '/home/user/solar-pds/tests/oracles/reference-ts/node_modules/@atproto'
const { createServiceJwt, verifyJwt } = await import(`${base}/xrpc-server/dist/index.js`)
const { Secp256k1Keypair } = await import(`${base}/crypto/dist/index.js`)
const key = await Secp256k1Keypair.create()
const iss = 'did:plc:pppppppppppppppppppppppp'
const feedDid = 'did:web:feeds.test'
for (const [name, aud, lxm] of [
  ['solar', 'did:web:api.bsky.app', 'app.bsky.feed.getFeed'],
  ['reference', feedDid, 'app.bsky.feed.getFeedSkeleton'],
]) {
  const jwt = await createServiceJwt({ iss, aud, lxm, keypair: key })
  for (const checkLxm of [null, 'app.bsky.feed.getFeedSkeleton']) {
    try {
      const p = await verifyJwt(jwt, feedDid, checkLxm, async () => key.did())
      console.log(name, 'lxm check', checkLxm, '-> viewer', p.iss)
    } catch (err) {
      console.log(name, 'lxm check', checkLxm, '-> refused:', err.error ?? '', err.message)
    }
  }
}
