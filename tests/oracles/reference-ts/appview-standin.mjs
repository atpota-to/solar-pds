// Stands in for the AppView and the chat service on this machine, for a
// Solar PDS to pass requests on to. Each request's service token is checked
// with the reference's own verifier, `verifyJwt` from @atproto/xrpc-server,
// as a service checks it: signed by the account's key, for this service and
// this method, not expired. The answer says what was checked and what came,
// for the client oracle to read.
//
//   node appview-standin.mjs <account did> <account did:key>
//
// Prints `listening on <host:port>` once it is listening. Test use only.

import http from 'node:http'
import { verifyJwt } from '@atproto/xrpc-server'

const [, , did, didKey] = process.argv
if (!did || !didKey) {
  console.error('usage: node appview-standin.mjs <did> <did:key>')
  process.exit(2)
}

const answer = (res, status, body) => {
  const bytes = Buffer.from(JSON.stringify(body))
  res.writeHead(status, { 'content-type': 'application/json', 'content-length': bytes.length })
  res.end(bytes)
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://standin')
  const lxm = url.pathname.replace(/^\/xrpc\//, '')
  const aud = lxm.startsWith('chat.bsky.') ? 'did:web:api.bsky.chat' : 'did:web:api.bsky.app'
  let body = ''
  for await (const chunk of req) body += chunk
  const token = (req.headers.authorization ?? '').replace(/^Bearer /, '')
  let payload
  try {
    payload = await verifyJwt(token, aud, lxm, async (iss) => {
      if (iss !== did) throw new Error(`a token from ${iss}`)
      return didKey
    })
  } catch (err) {
    return answer(res, 401, { error: 'AuthFailed', message: String(err) })
  }
  const seen = {
    iss: payload.iss,
    aud: payload.aud,
    lxm: payload.lxm,
    method: req.method,
    query: url.search,
    body,
    proxyHeader: req.headers['atproto-proxy'] ?? null,
    cookie: req.headers.cookie ?? null,
  }
  if (lxm === 'app.bsky.feed.getTimeline') {
    return answer(res, 200, { feed: [], cursor: 'standin', seen })
  }
  if (lxm === 'chat.bsky.convo.listConvos') {
    return answer(res, 200, { convos: [], seen })
  }
  return answer(res, 200, { seen })
})

server.listen(0, '127.0.0.1', () => {
  const { address, port } = server.address()
  console.log(`listening on ${address}:${port}`)
})
