// What stands on this machine in the place of the internet, and the time of
// day. Loaded before anything of the reference's, which takes up `fetch`,
// the names' records and the clock as it is loaded. Test use only.
//
// Every server has an https name under .test. Clients, the reference and
// Solar PDS each find where a name leads through the same map
// (`world.names`): the first two in the place of `fetch`, the last through
// `crates/server/examples/oauth-standin.rs`. So no DID document says
// anything here that it would not say outside.
import dns from 'node:dns'
import fs from 'node:fs'
import http from 'node:http'
import { syncBuiltinESMExports } from 'node:module'
import { World } from '../reference-oauth/world.mjs'

// The reference's log, in a file, for finding out why it said something.
process.env.LOG_ENABLED = String(!!process.env.ORACLE_LOG)
if (process.env.ORACLE_LOG) process.env.LOG_DESTINATION = process.env.ORACLE_LOG

// ── The time ──
const Real = globalThis.Date
let ahead = 0
let file
globalThis.Date = class Date extends Real {
  constructor(...given) {
    if (given.length) super(...given)
    else super(Date.now())
  }

  static now() {
    return Real.now() + ahead * 1000
  }
}

export const clock = {
  // The file `clock.c` reads, for the servers that are programs of their own.
  keepIn(path) {
    file = path
    this.moveOn(0)
  },
  // Moves the time of day on, for everybody at once.
  moveOn(seconds) {
    ahead += seconds
    const bytes = Buffer.alloc(8)
    bytes.writeBigInt64LE(BigInt(ahead))
    // In place: a new file would not be the one they have open.
    if (file) fs.writeFileSync(file, bytes, { flag: fs.existsSync(file) ? 'r+' : 'w' })
  },
  seconds: () => Math.floor(globalThis.Date.now() / 1000),
}

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

// ── The names ──
// Nothing waits longer than this for an answer.
export const PATIENCE = 20_000

export const world = new World()
// Every request that went by a name, whoever sent it, in the order they were
// answered: { host, method, nsid, status }. No answer is no status.
export const traffic = []
const { fetch } = world
world.fetch = async (input, init = {}) => {
  const limit = AbortSignal.timeout(PATIENCE)
  const signal = init.signal ? AbortSignal.any([init.signal, limit]) : limit
  const url = new URL(input instanceof Request ? input.url : input)
  const method = init.method ?? (input instanceof Request ? input.method : 'GET')
  const one = { host: url.host, method, nsid: url.pathname.replace(/^\/xrpc\//, '') }
  try {
    const answer = await fetch(input, { ...init, signal })
    traffic.push({ ...one, status: answer.status })
    return answer
  } catch (error) {
    traffic.push(one)
    throw error
  }
}
globalThis.fetch = world.fetch
const texts = async (name) => {
  const found = world.txt.get(name)
  if (!found) throw Object.assign(new Error(`queryTxt ENOTFOUND ${name}`), { code: 'ENOTFOUND' })
  return found.trimEnd().split('\n').map((line) => [line])
}
dns.promises.resolveTxt = texts
dns.promises.Resolver.prototype.resolveTxt = texts
dns.resolveTxt = (name, done) => void texts(name).then((found) => done(null, found), done)
syncBuiltinESMExports()

// The PLC directory: the reference's own, and before it the documents of
// DIDs a test has to have under a name it did not make itself. `write`
// makes a document of what the directory holds of a DID, as plc.directory
// does today: the version there is to run here still writes keys as in 2019.
export const documents = new Map()
export const startFront = async (directory, write) => {
  const server = http.createServer(async (req, res) => {
    const did = decodeURIComponent(req.url.slice(1))
    // One the test plays, or one put at the address the directory has.
    const put = world.at.get(`https://plc.directory/${did}`)
    let made = documents.get(did) ?? (put && JSON.parse(put.body))
    if (!made && req.method === 'GET' && /^did:plc:[a-z2-7]{24}$/.test(did)) {
      const held = await fetch(`${directory}/${did}/data`)
      if (held.ok) made = write(await held.json())
    }
    if (made) return res.writeHead(200, { 'content-type': 'application/did+ld+json' }).end(JSON.stringify(made))
    const there = new URL(req.url, directory)
    const onward = http.request(there, { method: req.method, headers: { ...req.headers, host: there.host } }, (answer) => {
      res.writeHead(answer.statusCode, answer.headers)
      answer.pipe(res)
    })
    onward.on('error', () => res.destroy())
    req.pipe(onward)
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  server.unref()
  const at = `http://127.0.0.1:${server.address().port}`
  world.names.set('plc.directory', at)
  return at
}

// A server played by the test, under a name: `answer` is given the request
// and what its body says, and gives back [status, body, headers], or
// nothing for a method it does not have. `heard` keeps every request.
export const play = (host, answer) => {
  const heard = []
  world.names.set(host, async (request) => {
    const url = new URL(request.url)
    const text = await request.text()
    let json
    try {
      json = JSON.parse(text)
    } catch {}
    const one = {
      method: request.method,
      path: url.pathname,
      nsid: url.pathname.replace(/^\/xrpc\//, ''),
      query: Object.fromEntries(url.searchParams),
      headers: Object.fromEntries(request.headers),
      json,
      at: Real.now(),
    }
    heard.push(one)
    const [status, body, headers = {}] = (await answer(one)) ?? [501, { error: 'MethodNotImplemented', message: 'Not here' }]
    const none = body === undefined || body instanceof Uint8Array
    return new Response(none ? body : JSON.stringify(body), {
      status,
      headers: { ...(none ? {} : { 'content-type': 'application/json' }), ...headers },
    })
  })
  return heard
}
