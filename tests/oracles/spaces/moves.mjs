// Moves an account with all its spaces from one server to the other, as its
// owner would. The reference has methods for it, which are asked here in the
// order it gives them; Solar PDS does it from its command line, whichever
// end it is at. Test use only.
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { plc } from '../reference-pds/pds.mjs'

const S = 'com.atproto.space.'
const Database = createRequire(new URL('../reference-pds/pds.mjs', import.meta.url))('better-sqlite3')

const well = (what, answer) => {
  assert.equal(answer.status, 200, `${what}: ${answer.status} ${answer.text}`)
  return answer.json
}

// The code the reference would have emailed.
const code = (from, did) => {
  const accounts = new Database(`${from.folder}/account.sqlite`, { readonly: true })
  try {
    return accounts.prepare("SELECT token FROM email_token WHERE purpose = 'plc_operation' AND did = ?").get(did).token
  } finally {
    accounts.close()
  }
}

const byRequest = async (person, from, to, handle) => {
  const old = person.whole
  const { token } = well('a token for the new server', await old.get('com.atproto.server.getServiceAuth', { aud: `did:web:${to.hostname}`, lxm: 'com.atproto.server.createAccount' }))
  const made = well('the account', await to.ask('POST', 'com.atproto.server.createAccount', {
    json: { did: person.did, handle, email: `${person.name}@example.com`, password: person.password },
    headers: { authorization: `Bearer ${token}` },
  }))
  const moved = { name: person.name, did: person.did, handle, password: person.password, server: to }
  moved.whole = to.bearer(moved, 'password', made.accessJwt)
  const next = moved.whole
  const repo = await old.get('com.atproto.sync.getRepo', { did: person.did })
  well('the public repo', await next.ask('POST', 'com.atproto.repo.importRepo', { body: repo.bytes, type: 'application/vnd.ipld.car' }))

  const { spaces } = well('the spaces', await old.get(`${S}listSpaces`, { limit: 100 }))
  const star = 'application/vnd.dasl.star'
  for (const { space } of spaces) {
    if (space.split('/')[1] !== person.did) continue
    const meta = await old.get(`${S}exportSpaceMeta`, { space })
    well(`what is kept of ${space}`, await next.ask('POST', `${S}importSpaceMeta`, { body: meta.bytes, type: star }))
  }
  for (const { space, repoRev } of spaces) {
    if (!repoRev) continue
    const mine = { space, repo: person.did }
    const archive = await old.get(`${S}getRepo`, mine)
    well(`the repo in ${space}`, await next.ask('POST', `${S}importRepo`, { body: archive.bytes, type: star }))
    for (const cid of well('its blobs', await old.get(`${S}listBlobs`, mine)).cids) {
      const blob = await old.get(`${S}getBlob`, { ...mine, cid })
      well('a blob', await next.ask('POST', 'com.atproto.repo.uploadBlob', { body: blob.bytes, type: blob.headers['content-type'] }))
    }
  }

  const wanted = well('what its document should say', await next.get('com.atproto.identity.getRecommendedDidCredentials'))
  well('asking for a code', await old.post('com.atproto.identity.requestPlcOperationSignature'))
  const { operation } = well('signing', await old.post('com.atproto.identity.signPlcOperation', { ...wanted, token: code(from, person.did) }))
  well('the directory', await next.post('com.atproto.identity.submitPlcOperation', { operation }))
  well('waking it', await next.post('com.atproto.server.activateAccount'))
  well('putting the old one to sleep', await old.post('com.atproto.server.deactivateAccount', {}))
  return moved
}

// The account's password at a Solar PDS, which it gets anew at each.
const passwordAt = async (server, did) => /^account password\b.*: (\S+)$/m.exec(await server.command('password', server.store, did))[1]

const into = async (person, from, to) => {
  const words = ['move-in', to.store, '--from', from.address.origin, '--handle', person.handle, '--password', person.password, '--hostname', to.hostname, '--plc', to.directory]
  await to.command(...words)
  await to.command(...words, '--token', code(from, person.did))
  return { name: person.name, did: person.did, handle: person.handle, password: await passwordAt(to, person.did), server: to }
}

// Each server is reached here by another address than it goes by.
const sentTo = (person, from, to, password, handle) =>
  from.command('move-out', '--yes', from.store, person.did, '--to', to.address.origin, '--address-in-did', to.origin, '--password', password, '--handle', handle, '--email', `${person.name}@example.com`, '--plc', from.directory)

const outOf = async (person, from, to, handle) => {
  await sentTo(person, from, to, person.password, handle)
  const moved = { name: person.name, did: person.did, handle, password: person.password, server: to }
  moved.whole = await to.signIn(moved, person.password, 'password')
  return moved
}

// From one Solar PDS to another, through the door that the new one opens.
const between = async (person, from, to, handle) => {
  const said = await to.command('let-in', to.store, person.did, '--hostname', to.hostname, '--handle', handle, '--plc', to.directory)
  await sentTo(person, from, to, /shown this once: (\S+)/.exec(said)[1], handle)
  return { name: person.name, did: person.did, handle, password: await passwordAt(to, person.did), server: to }
}

// The same person at the new server, with an app let in there.
export const move = async (person, from, to, scope) => {
  const handle = `${person.name}-moved.${to.name}.test`
  const [leaves, arrives] = [from, to].map(({ kind }) => kind === 'solar')
  const way = leaves ? (arrives ? between : outOf) : arrives ? into : byRequest
  const moved = await way(person, from, to, handle)
  moved.app = await to.letIn(moved, scope)
  return moved
}

// Where a DID's document says it is.
export const home = async (directory, did) => (await new plc.Client(directory).getDocumentData(did)).services.atproto_pds.endpoint
