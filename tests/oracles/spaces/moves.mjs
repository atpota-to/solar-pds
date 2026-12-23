// Moves an account with all its spaces from one server to the other, as its
// owner would. The reference has methods for it, which are asked here in the
// order it gives them; Solar PDS does it from its command line, whichever
// end it is at. Test use only.
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { plc } from '../reference-pds/pds.mjs'

const S = 'com.atproto.space.'
const Database = createRequire(new URL('../reference-pds/pds.mjs', import.meta.url))('better-sqlite3')

// Why the two of these cannot do it, if they cannot.
export const cannot = (from, to) =>
  from.kind === 'solar' && to.kind === 'solar' ? 'Solar PDS takes an account from a server that can email its owner a code, and sends one to a server that makes accounts by request, and is neither' : undefined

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

const into = async (person, from, to) => {
  const words = ['move-in', to.store, '--from', from.address.origin, '--handle', person.handle, '--password', person.password, '--hostname', to.hostname, '--plc', to.directory]
  await to.command(...words)
  await to.command(...words, '--token', code(from, person.did))
  const password = /^account password\b.*: (\S+)$/m.exec(await to.command('password', to.store, person.did))[1]
  return { name: person.name, did: person.did, handle: person.handle, password, server: to }
}

const outOf = async (person, from, to, handle) => {
  await from.command('move-out', from.store, person.did, '--to', to.address.origin, '--password', person.password, '--handle', handle, '--email', `${person.name}@example.com`, '--plc', from.directory)
  const moved = { name: person.name, did: person.did, handle, password: person.password, server: to }
  moved.whole = await to.signIn(moved, person.password, 'password')
  return moved
}

// The same person at the new server, with an app let in there.
export const move = async (person, from, to, scope) => {
  const handle = `${person.name}-moved.${to.name}.test`
  const moved =
    from.kind === 'solar' ? await outOf(person, from, to, handle) : to.kind === 'solar' ? await into(person, from, to) : await byRequest(person, from, to, handle)
  moved.app = await to.letIn(moved, scope)
  return moved
}

// Where a DID's document says it is.
export const home = async (directory, did) => (await new plc.Client(directory).getDocumentData(did)).services.atproto_pds.endpoint
