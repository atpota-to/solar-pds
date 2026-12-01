// Does a service built on the reference's xrpc-server route a mixed-case
// method name to the real method, and accept a service token whose lxm is
// that mixed-case name? If so, a PDS that checks privileged and protected
// methods case-sensitively can be made to mint tokens the service accepts.
const base = '/home/user/solar-pds/tests/oracles/reference-ts/node_modules/@atproto'
const { createServer, createServiceJwt, verifyJwt, parseReqNsid } = await import(`${base}/xrpc-server/dist/index.js`)
const { schemas } = await import(`${base}/api/dist/index.js`)
const { Secp256k1Keypair } = await import(`${base}/crypto/dist/index.js`)

const key = await Secp256k1Keypair.create()
const iss = 'did:plc:pppppppppppppppppppppppp'
const aud = 'did:web:api.bsky.chat'
const server = createServer(schemas, { validateResponse: false })
let handled = []
server.method('chat.bsky.convo.sendMessage', {
  auth: async ({ req }) => {
    const lxm = parseReqNsid(req)
    const token = (req.headers.authorization ?? '').replace(/^Bearer /, '')
    const payload = await verifyJwt(token, aud, lxm, async () => key.did())
    return { credentials: { iss: payload.iss, lxm: payload.lxm } }
  },
  handler: async ({ auth, input }) => {
    handled.push(auth.credentials.lxm)
    return { encoding: 'application/json', body: { id: 'm1', rev: 'r', text: input.body.message.text, sender: { did: iss }, sentAt: new Date().toISOString() } }
  },
})
const listener = server.router.listen(0, '127.0.0.1')
await new Promise((r) => listener.once('listening', r))
const { port } = listener.address()

for (const lxm of ['chat.bsky.convo.sendMessage', 'CHAT.bsky.convo.sendMessage', 'chat.BSKY.convo.sendMessage', 'Chat.Bsky.convo.sendMessage']) {
  const jwt = await createServiceJwt({ iss, aud, lxm, keypair: key })
  const res = await fetch(`http://127.0.0.1:${port}/xrpc/${lxm}`, {
    method: 'POST',
    headers: { authorization: `Bearer ${jwt}`, 'content-type': 'application/json' },
    body: JSON.stringify({ convoId: 'c1', message: { text: 'hi' } }),
  })
  console.log(lxm, res.status, (await res.text()).slice(0, 120))
}
console.log('handled with lxm:', handled)
listener.close()
