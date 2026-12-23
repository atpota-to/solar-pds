import { readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { encode } from '@atproto/lex-cbor'
import { readSpaceMetaStar, writeSpaceMetaStar } from '@atproto/space'
import { AUTHORITY, REV, SPACE, USER, hex, save, unhex, verdict as judge } from './lib.mjs'

const dir = process.argv[2]
if (!dir) throw new Error('usage: node policies.mjs <node_modules/@atproto/pds, version 0.7.3>')
const load = (file) => import(pathToFileURL(join(resolve(dir), 'dist', file)).href)
const { areMembersPublished, isAppAuthorized, isPolicyPublished, parseArchivedPolicy } = await load('space-policy/policy.js')
const { memberStateEntry, parsePolicyState } = await load('space-policy/archive.js')
const { SpacePolicyManager } = await load('space-policy/manager.js')
const { assertNotPolicyRecord } = await load('space-policy/publish.js')
const { com } = await load('lexicons/index.js')

/** As `verdict`, with the name that the error goes out by where a PDS sends it. */
const verdict = async (fn) => {
  let code
  const v = await judge(async () => { try { return await fn() } catch (err) { code = err.customErrorName; throw err } })
  return code ? { ...v, code } : v
}

const personal = 'com.atproto.personalspace.policy', member = 'com.atproto.memberspace.policy', managed = 'com.atproto.managedspace.policy'
const APP = 'https://app.example.com/client-metadata.json', MANAGER = 'did:web:groups.example.com#space_manager'

// ---- a policy as it comes, and what is kept of it ----
const policies = []
async function p(name, value) {
  const v = await verdict(() => parseArchivedPolicy(value))
  // createSpace has the same schema for its input, and `InvalidRequest` for what does not fit it.
  if (v.accepted) {
    const { value: policy } = v
    const record = com.atproto.space.policy.$build({ policy })
    Object.assign(v, { value: JSON.parse(JSON.stringify(policy)), publishes_policy: isPolicyPublished(policy), publishes_members: areMembersPublished(policy), record: hex(encode(record)) })
  }
  policies.push({ name, policy: value, ...v })
}
await p('personal', { $type: personal })
await p('personal with a field more', { $type: personal, publishPolicy: true })
await p('member', { $type: member })
await p('member, all of it', { $type: member, publicRead: true, publicWrite: true, allowedApps: [APP, 'http://localhost'], publishPolicy: true, publishMembers: true })
await p('member, all of it said to be the default', { $type: member, publicRead: false, publicWrite: false, publishPolicy: false, publishMembers: false })
await p('member, open to read', { $type: member, publicRead: true })
await p('member, open to write', { $type: member, publicWrite: true })
await p('member, publishes the policy', { $type: member, publishPolicy: true })
await p('member, publishes the members', { $type: member, publishMembers: true })
await p('member, no app at all', { $type: member, allowedApps: [] })
await p('member, an app twice', { $type: member, allowedApps: [APP, APP] })
await p('member with a field more', { $type: member, publicRaed: true })
await p('member, publicRead is null', { $type: member, publicRead: null })
await p('member, publicRead is text', { $type: member, publicRead: 'true' })
await p('member, publicWrite is 1', { $type: member, publicWrite: 1 })
await p('member, publishPolicy is an array', { $type: member, publishPolicy: [] })
await p('member, publishMembers is null', { $type: member, publishMembers: null })
await p('member, allowedApps is null', { $type: member, allowedApps: null })
await p('member, allowedApps is text', { $type: member, allowedApps: APP })
await p('member, an app is a number', { $type: member, allowedApps: [1] })
await p('member, an app is empty', { $type: member, allowedApps: [''] })
await p('member, an app is no URI', { $type: member, allowedApps: ['app.example.com'] })
await p('member, an app has a space in it', { $type: member, allowedApps: ['https://app.example.com/a b'] })
await p('managed', { $type: managed, managingApp: MANAGER })
await p('managed, publishes the policy', { $type: managed, managingApp: MANAGER, publishPolicy: true })
await p('managed with a field more', { $type: managed, managingApp: MANAGER, allowedApps: [] })
await p('managed by a did:plc', { $type: managed, managingApp: USER + '#manager' })
await p('managed, nobody named', { $type: managed })
await p('managed, the app is null', { $type: managed, managingApp: null })
await p('managed, publishPolicy is text', { $type: managed, managingApp: MANAGER, publishPolicy: 'false' })
for (const [name, app] of [
  ['is empty', ''], ['is a DID alone', USER], ['has an empty service', USER + '#'], ['has two services', USER + '#a#b'], ['is a service alone', '#manager'],
  ['is a handle', 'groups.example.com#manager'], ['is an address', 'https://groups.example.com'], ['is another kind of DID', 'did:key:zQ3shWvyijpsQ2cCo7d4u9e3jdMgZM8Ry8bxNMSDt8vr7mm66#manager'],
  ['is a did:plc cut short', 'did:plc:aaaabbbb#manager'], ['is a did:web with a path', 'did:web:example.com:groups#manager'], ['is a did:web with a port', 'did:web:example.com%3A3000#manager'],
  ['is on this machine', 'did:web:localhost%3A3000#manager'], ['is on this machine, no port', 'did:web:localhost#manager'], ['has a space in the service', USER + '#man ager'], ['has a % in the service', USER + '#man%ager'],
  ['has an escape in the service', USER + '#man%20ager'], ['has other signs in the service', USER + "#a-._~!$&'()*+,;=:@/?b"], ['has letters outside ASCII in the service', USER + '#mänager'],
]) await p('managed, the app ' + name, { $type: managed, managingApp: app })
await p('another policy', { $type: 'com.example.space.policy', publicRead: true })
await p('a record type', { $type: 'com.atproto.space.policy' })
await p('the type with #main', { $type: member + '#main' })
await p('the type in capitals', { $type: member.toUpperCase() })
await p('no type', { publicRead: true })
await p('an empty type', { $type: '' })
await p('the type is a number', { $type: 1 })
await p('text', member)
await p('null', null)
await p('an array', [{ $type: member }])

// ---- who may ----
const OTHER = 'did:plc:zzzzyyyyxxxxwwwwvvvvuuuu', space = { spaceDid: AUTHORITY, toString: () => 'space' }
const who = []
for (const [name, policy] of [
  ['personal', { $type: personal }], ['member', { $type: member }], ['member, open to read', { $type: member, publicRead: true }], ['member, open to write', { $type: member, publicWrite: true }],
  ['member, open to both', { $type: member, publicRead: true, publicWrite: true }], ['managed', { $type: managed, managingApp: MANAGER }],
]) for (const repo of [undefined, AUTHORITY, OTHER]) for (const listed of repo === OTHER ? [undefined, ...[0, 1, 2, 3].map((n) => ({ read: !!(n & 1), write: !!(n & 2) }))] : [undefined]) for (const access of ['read', 'write']) {
  const manager = new SpacePolicyManager({ read: async (did, fn) => fn({ space: { getMember: async () => listed && { read: +listed.read, write: +listed.write } } }) })
  manager.checkAccess = async () => ({ [access]: 'ask' })
  const answer = await manager.authorizeRepo({ space, policy: parseArchivedPolicy(policy), repo, access })
  who.push({ policy: name, value: policy, ...(repo && { repo }), ...(listed && { listed }), access, answer: answer === 'ask' ? 'ask' : answer ? 'yes' : 'no' })
}

// ---- which apps ----
const apps = []
for (const [name, policy] of [
  ['personal', { $type: personal }], ['member, any app', { $type: member }], ['member, one app', { $type: member, allowedApps: [APP] }], ['member, no app', { $type: member, allowedApps: [] }], ['managed', { $type: managed, managingApp: MANAGER }],
]) for (const client of [undefined, APP, APP + '/', APP.toUpperCase(), 'https://app.example.com']) apps.push({ policy: name, value: policy, ...(client && { client }), may: isAppAuthorized(parseArchivedPolicy(policy), client) })

// ---- a member as a record, and in the archive of a space ----
const members = []
for (const did of [USER, 'did:web:example.com', 'did:web:localhost%3A2583', 'did:web:localhost%3a2583', 'did:web:example.com%3A8443', 'did:web:example.com%3Aab'])
  for (const access of [{ read: true, write: false }]) {
    const { key, value } = memberStateEntry({ did, access })
    const back = await verdict(() => parsePolicyState(parseArchivedPolicy({ $type: member }), [{ key, value }])[0].did)
    members.push({ did, ...access, key, record: hex(encode(value)), back: back.accepted ? back.value : null })
  }
const state = []
const s = async (name, key, value, policy = { $type: member }) => state.push({ name, policy, key, state: hex(encode(value)), ...(await verdict(() => parsePolicyState(parseArchivedPolicy(policy), [{ key, value }])[0])) })
const type = 'com.atproto.memberspace.member', good = { $type: type, read: true, write: false }
await s('good', `${type}/${USER}`, good)
await s('a port left as it is', `${type}/did:web:localhost:2583`, good)
await s('a path that is no port', `${type}/did:web:example.com:groups`, good)
await s('a field more', `${type}/${USER}`, { ...good, admin: true })
await s('no type', `${type}/${USER}`, { read: true, write: false })
await s('another type', `${type}/${USER}`, { ...good, $type: 'com.example.member' })
await s('no write', `${type}/${USER}`, { $type: type, read: true })
await s('read is 1', `${type}/${USER}`, { ...good, read: 1 })
await s('no DID', `${type}/`, good)
await s('a handle', `${type}/alice.example.com`, good)
await s('another collection', `com.example.member/${USER}`, good)
await s('no slash', type, good)
await s('nothing', '', good)
await s('a slash more', `${type}/${USER}/x`, good)
await s('under a personal policy', `${type}/${USER}`, good, { $type: personal })
await s('under a managed policy', `${type}/${USER}`, good, { $type: managed, managingApp: MANAGER })

const reserved = []
for (const collection of ['com.atproto.space.policy', 'com.atproto.memberspace.member', 'com.atproto.memberspace.policy', 'com.atproto.space.Policy', 'com.atproto.memberspace.memberx', 'app.bsky.feed.post'])
  reserved.push({ collection, ...(await verdict(() => { assertNotPolicyRecord(collection) })) })

// ---- the whole state of a space: what importSpaceMeta makes of an archive, and what exportSpaceMeta writes ----
const archives = []
async function m(name, bytes) {
  const v = await verdict(async () => {
    const { space, policy, policyState, writers } = await readSpaceMetaStar([bytes])
    const kept = parseArchivedPolicy(policy)
    return { space, policy: JSON.parse(JSON.stringify(kept)), members: parsePolicyState(kept, policyState).map((x) => ({ did: x.did, ...x.access })), writers: writers.map((w) => ({ ...w, data: hex(w.data) })) }
  })
  archives.push({ name, hex: hex(bytes), ...v })
}
// The cases of star.json that its reader alone was asked about.
for (const { name, hex: whole } of JSON.parse(readFileSync(new URL('./star.json', import.meta.url), 'utf8')).space_metas) await m(name, unhex(whole))
const write = async (policy, people = [], writers = []) => {
  const policyState = people.map(([did, read, write]) => memberStateEntry({ did, access: { read, write } })), out = []
  for await (const piece of writeSpaceMetaStar({ space: SPACE, policy, policyState, writers })) out.push(piece)
  return new Uint8Array(Buffer.concat(out))
}
const writer = (did, n = 1) => ({ did, repoRev: REV, data: new Uint8Array(32).fill(n), spaceRev: REV })
const all = parseArchivedPolicy({ $type: member, publicRead: true, allowedApps: [APP], publishMembers: true })
await m('written: personal, the authority has written', await write(parseArchivedPolicy({ $type: personal }), [], [writer(AUTHORITY)]))
await m('written: member, with members and writers', await write(all, [[USER, true, true], [AUTHORITY, true, false], ['did:web:example.com', false, false]], [writer(USER, 2), writer(AUTHORITY), writer('did:web:example.com', 3)]))
await m('written: members in the order of their keys, which is not that of their DIDs', await write(all, [['did:web:localhost%3A1', true, true], ['did:web:localhost-a', true, true], ['did:web:localhost', true, true]], [writer('did:web:localhost%3A1'), writer('did:web:localhost-a')]))
await m('written: managed', await write(parseArchivedPolicy({ $type: managed, managingApp: MANAGER, publishPolicy: true }), [], [writer(USER)]))
await m('a member under a personal policy', await write({ $type: personal }, [[USER, true, true]]))
await m('a member under a managed policy', await write({ $type: managed, managingApp: MANAGER }, [[USER, true, true]]))
await m('a policy that is not known', await write({ $type: 'com.example.policy' }))
await m('a policy that is not valid', await write({ $type: member, publicRead: 1 }))
await m('a member under a key with %3A', await (async () => {
  const { key, value } = memberStateEntry({ did: 'did:web:localhost%3A2583', access: { read: true, write: true } }), out = []
  for await (const piece of writeSpaceMetaStar({ space: SPACE, policy: { $type: member }, policyState: [{ key: key.replace(/:(?=2583)/, '%3A'), value }], writers: [] })) out.push(piece)
  return new Uint8Array(Buffer.concat(out))
})())
await m('a policy with its defaults left out', await write({ $type: member }, [[USER, true, true]]))

save('policies', 'The policies of spaces, with the functions of @atproto/pds 0.7.3: what is kept of one, who may do what under it, the records that it and its members are written as, and the archives that a space\'s state moves in. Records are DRISL in hex. An answer of "ask" is the managing app\'s to give.', { policies, who, apps, members, state, reserved, archives })
