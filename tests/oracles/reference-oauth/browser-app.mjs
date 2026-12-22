// A small app in a page, for `browser-oracle.mjs`: the reference's OAuth
// client for browsers, `@atproto/oauth-client-browser`, set up as its own
// documentation says, with what it can do left on `window` for the test to
// call. Test use only.
import { Agent } from '@atproto/api'
import { BrowserOAuthClient } from '@atproto/oauth-client-browser'

const loopback = location.protocol === 'http:'
const scope = 'atproto repo:app.bsky.feed.post'
const clientId = loopback
  ? `http://localhost?${new URLSearchParams({ scope, redirect_uri: `${location.origin}/` })}`
  : `${location.origin}/client-metadata.json`

// How the answer comes back: after the # as the client has it, or after the ?
// if the test asks for that. The client looks only where it is told to, so
// on the way back it has to be told again.
const asked = new URLSearchParams(location.search)
const responseMode = asked.get('mode') ?? (asked.has('state') ? 'query' : undefined)

let session
const ended = []
const ready = (async () => {
  const client = await BrowserOAuthClient.load({
    clientId,
    handleResolver: 'https://pds.test',
    responseMode,
    onSessionDeleted: (sub, cause) => ended.push(`${sub} ${cause?.constructor?.name}`),
  })
  const found = await client.init()
  session = found?.session
  return client
})()

window.app = {
  scope,
  // The sessions the client has given up, and why.
  ended: () => ended,
  // Who is signed in, and what the app remembered from before it asked.
  who: async () => (await ready, session?.did ?? null),
  failed: () => ready.then(() => null, (err) => ({ error: err.params?.get('error') ?? null, message: String(err) })),
  // Leaves for the server's page. The promise never ends: the page does.
  signIn: async (who) => void (await ready).signInRedirect(who, { scope, state: 'before' }),
  // The same in a window of its own.
  signInPopup: async (who) => {
    session = await (await ready).signInPopup(who, { scope })
    return session.did
  },
  post: async (text) => {
    const made = await new Agent(session).post({ text, createdAt: new Date().toISOString() })
    return made.uri
  },
  like: async (uri) =>
    new Agent(session).like(uri, 'bafyreih5gq2bcdsqwl6qxqnhnsm4nbpwd3b3hyt6cuaxvyqwz5zvbyttcy').then(
      () => null,
      (err) => ({ status: err.status, error: err.error }),
    ),
  account: async () => (await new Agent(session).com.atproto.server.getSession()).data,
  refresh: async () => (await session.getTokenInfo(true)).scope,
  signOut: async () => void (await session.signOut()),
}
