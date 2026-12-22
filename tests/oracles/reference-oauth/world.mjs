// The rest of the internet, for a server started with
// `crates/server/examples/oauth-standin.rs`: the documents apps describe
// themselves in, and a permission set in its publisher's repo with all that
// leads to it. The repo and the proof out of it are made with the
// reference's own library, `@atproto/repo`. Test use only.
import http from 'node:http'
import { Secp256k1Keypair } from '@atproto/crypto'
import { MemoryBlockstore, Repo, WriteOpAction, getRecords } from '@atproto/repo'

export class World {
  // What is at each address, and in each name's TXT records.
  at = new Map()
  txt = new Map()
  // Every address and name asked for.
  asked = []

  put(url, type, body) {
    this.at.set(url, { type, body })
  }

  json(url, value) {
    this.put(url, 'application/json', JSON.stringify(value))
  }

  // Listens where the server asks. The address it asks for is written after
  // the question mark as it is.
  async listen() {
    this.server = http.createServer((req, res) => {
      const [path, ...rest] = req.url.split('?')
      const what = rest.join('?')
      this.asked.push(what)
      const found = path === '/txt' ? { type: 'text/plain', body: this.txt.get(what) } : this.at.get(what)
      if (!found?.body) return res.writeHead(404).end()
      res.writeHead(200, { 'content-type': found.type }).end(found.body)
    })
    await new Promise((resolve) => this.server.listen(0, '127.0.0.1', resolve))
    return `http://127.0.0.1:${this.server.address().port}`
  }

  // Publishes a permission set.
  async publish(nsid, permissions, more = {}) {
    const did = 'did:plc:setpublisher222222222222'
    const authority = nsid.split('.').slice(0, -1).reverse().join('.')
    const key = await Secp256k1Keypair.create()
    const storage = new MemoryBlockstore()
    const collection = 'com.atproto.lexicon.schema'
    const record = {
      $type: collection,
      lexicon: 1,
      id: nsid,
      defs: { main: { type: 'permission-set', permissions, ...more } },
    }
    const repo = await Repo.create(storage, did, key, [
      { action: WriteOpAction.Create, collection, rkey: nsid, record },
    ])
    const car = []
    for await (const piece of getRecords(storage, repo.cid, [{ collection, rkey: nsid }])) car.push(piece)
    this.txt.set(`_lexicon.${authority}`, `did=${did}\n`)
    this.json(`https://plc.directory/${did}`, {
      '@context': ['https://www.w3.org/ns/did/v1'],
      id: did,
      alsoKnownAs: [],
      verificationMethod: [
        { id: `${did}#atproto`, type: 'Multikey', controller: did, publicKeyMultibase: key.did().slice('did:key:'.length) },
      ],
      service: [{ id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: 'https://sets.example.com' }],
    })
    this.put(
      `https://sets.example.com/xrpc/com.atproto.sync.getRecord?did=${did}&collection=${collection}&rkey=${nsid}`,
      'application/vnd.ipld.car',
      Buffer.concat(car),
    )
  }
}
