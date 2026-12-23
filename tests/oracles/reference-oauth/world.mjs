// The rest of the internet, for a server started with
// `crates/server/examples/oauth-standin.rs`: the documents apps describe
// themselves in, a permission set in its publisher's repo with all that
// leads to it, and other servers, by a map from their names to where they
// are on this machine. The repo and the proof out of it are made with the
// reference's own library, `@atproto/repo`. Test use only.
import http from 'node:http'
import { Secp256k1Keypair } from '@atproto/crypto'
import { MemoryBlockstore, Repo, WriteOpAction, getRecords } from '@atproto/repo'

// The real one, whatever a test puts in its place.
const carried = globalThis.fetch

export class World {
  // What is at each address, and in each name's TXT records.
  at = new Map()
  txt = new Map()
  // Where a name leads, such as `pds.a.test` or `plc.directory`: the address
  // of a program on this machine, or a function that is given a Request and
  // gives back a Response. A name that is not here leads nowhere.
  names = new Map()
  // Every address and name asked for.
  asked = []

  put(url, type, body) {
    this.at.set(url, { type, body })
  }

  json(url, value) {
    this.put(url, 'application/json', JSON.stringify(value))
  }

  // A request for an address, as `fetch` takes it: what was put there, or
  // else what whoever has the name answers. An address on this machine is
  // asked as it is. Clients and servers written in JavaScript are given this
  // in the place of `fetch`.
  fetch = async (input, init = {}) => {
    // The reference sends its own way out along, which leads to the internet.
    const { dispatcher, ...rest } = init
    const request = new Request(input, rest)
    const url = new URL(request.url)
    const found = this.at.get(url.href) ?? this.at.get(decodeURIComponent(url.href))
    if (found) return new Response(found.body, { headers: { 'content-type': found.type } })
    if (url.hostname === '127.0.0.1') return carried(request)
    const there = this.names.get(url.host)
    if (typeof there === 'function') {
      // Whoever asks may give up before there is an answer.
      const { signal } = request
      const gone = new Promise((_, reject) => signal.addEventListener('abort', () => reject(signal.reason), { once: true }))
      return Promise.race([there(request), gone])
    }
    if (!there) throw new TypeError('fetch failed', { cause: new Error(`nothing is at ${url.host}`) })
    return carried(new Request(new URL(url.pathname + url.search, there), request))
  }

  // Listens where the server asks. The address it asks for is written after
  // the question mark as it is.
  async listen() {
    this.server = http.createServer(async (req, res) => {
      const [path, ...rest] = req.url.split('?')
      const what = rest.join('?')
      this.asked.push(what)
      if (path === '/ask') return this.passOn(what, req, res)
      const found = path === '/txt' ? { type: 'text/plain', body: this.txt.get(what) } : this.at.get(what)
      if (found?.body) return res.writeHead(200, { 'content-type': found.type }).end(found.body)
      if (path === '/get') {
        const { host } = new URL(what)
        if (this.names.has(host)) return this.passOn(what, req, res)
        // Where something is put at an address, the rest of that server has
        // nothing. A name nobody has leads to no server that could say so.
        if (![...this.at.keys()].some((url) => new URL(url).host === host)) return res.destroy()
      }
      res.writeHead(404).end()
    })
    await new Promise((resolve) => this.server.listen(0, '127.0.0.1', resolve))
    return `http://127.0.0.1:${this.server.address().port}`
  }

  // Asks whoever has the name, and gives back the answer as it is. If there
  // is nobody, or no answer comes, it hangs up.
  async passOn(url, req, res) {
    try {
      const body = []
      for await (const piece of req) body.push(piece)
      const headers = {}
      for (const name of ['accept', 'authorization', 'content-type']) {
        if (req.headers[name]) headers[name] = req.headers[name]
      }
      const answer = await this.fetch(url, {
        method: req.method,
        headers,
        redirect: 'manual',
        body: body.length ? Buffer.concat(body) : undefined,
      })
      const back = {}
      for (const name of ['content-type', 'retry-after', 'location']) {
        if (answer.headers.has(name)) back[name] = answer.headers.get(name)
      }
      const whole = Buffer.from(await answer.arrayBuffer())
      res.writeHead(answer.status, back).end(whole)
    } catch {
      res.destroy()
    }
  }

  // Publishes a permission set.
  async publish(nsid, permissions, more = {}) {
    await this.publishAll([{ lexicon: 1, id: nsid, defs: { main: { type: 'permission-set', permissions, ...more } } }])
  }

  // Publishes lexicons, which are all there are from then on: one account
  // has them in its repo, whatever their names. The reference PDS goes to no
  // server under example.com, so one it is to ask needs another name.
  async publishAll(lexicons, server = 'https://sets.example.com') {
    const did = 'did:plc:setpublisher222222222222'
    const key = await Secp256k1Keypair.create()
    const storage = new MemoryBlockstore()
    const collection = 'com.atproto.lexicon.schema'
    const writes = lexicons.map((lexicon) => ({
      action: WriteOpAction.Create,
      collection,
      rkey: lexicon.id,
      record: { $type: collection, ...lexicon },
    }))
    const repo = await Repo.create(storage, did, key, writes)
    this.json(`https://plc.directory/${did}`, {
      '@context': ['https://www.w3.org/ns/did/v1'],
      id: did,
      alsoKnownAs: [],
      verificationMethod: [
        { id: `${did}#atproto`, type: 'Multikey', controller: did, publicKeyMultibase: key.did().slice('did:key:'.length) },
      ],
      service: [{ id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: server }],
    })
    for (const { id } of lexicons) {
      const car = []
      for await (const piece of getRecords(storage, repo.cid, [{ collection, rkey: id }])) car.push(piece)
      this.txt.set(`_lexicon.${id.split('.').slice(0, -1).reverse().join('.')}`, `did=${did}\n`)
      this.put(
        `${server}/xrpc/com.atproto.sync.getRecord?did=${did}&collection=${collection}&rkey=${id}`,
        'application/vnd.ipld.car',
        Buffer.concat(car),
      )
    }
  }
}
