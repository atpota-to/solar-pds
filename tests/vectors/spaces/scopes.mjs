// What @atproto/oauth-scopes, the reference's own library, answers about
// `space:` scopes. Writes scopes.json beside this file.
//
//   node scopes.mjs [folder that has node_modules/@atproto/oauth-scopes]
//
// The folder is ../vectors-oauth unless one is given. Test use only.
import { readFileSync, writeFileSync } from 'node:fs'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { resolve } from 'node:path'

const here = fileURLToPath(new URL('.', import.meta.url))
const from = resolve(process.argv[2] ?? `${here}/../vectors-oauth`)
const pkg = (name) => `${from}/node_modules/@atproto/${name}`
const version = (name) => JSON.parse(readFileSync(`${pkg(name)}/package.json`, 'utf8')).version
const lib = await import(pathToFileURL(`${pkg('oauth-scopes')}/dist/index.js`))
const { isAtprotoOauthScope, normalizeAtprotoOauthScopeValue, SpacePermission, IncludeScope,
  ScopePermissions, ScopePermissionsTransition, listSpacePermissions } = lib
const attempt = (fn) => { try { return { value: fn() } } catch (e) { return { throws: e.name } } }

const T = 'net.example.rooms'
const PLC = 'did:plc:abcdefghijklmnopqrstuvwx'
const OTHER = 'did:plc:zzzzzzzzzzzzzzzzzzzzzzzz'
const ME = 'did:plc:mmmmmmmmmmmmmmmmmmmmmmmm'
const GROUP = 'did:plc:abqp36iodrdpajuied3h3spq'
const A = 'net.example.a', B = 'net.example.b', C = 'com.other.c'
const s = (q) => `space:${T}?${q}`

// ── 1. one scope: read or refused, what was read, and its normal form ────────
const S = {
  'the name and the type': [
    'space', 'space:', 'space?', 'space:?', 'space:*', 'space:%2A', 'space:**', 'space:*?', `space:${T}`, `space:${T}?`,
    `SPACE:${T}`, `Space:${T}`, `space::${T}`, `space:${T}:x`, `space:${T}#x`, `space:${T}/a`, ` space:${T}`, `space:${T}+`, `space:${T}%20`,
    'space:net.example.*', 'space:net.*', 'space:*.example.rooms', 'space:net.example', 'space:net', 'space:self', `space:${PLC}`,
    'space:net.example.my-rooms', 'space:net.example.my_rooms', 'space:net.example.1rooms', 'space:net.example.rooms1', 'space:1net.example.rooms',
    'space:net.1example.rooms', 'space:net.ex-ample.rooms', 'space:net.-example.rooms', 'space:NET.Example.Rooms', 'space:net.example.Rooms',
    'space:net..rooms', 'space:.net.example.rooms', 'space:net.example.rooms.', 'space:net%2Eexample%2Erooms', 'space:net.example.%72ooms',
    `space:net.example.${'a'.repeat(63)}`, `space:net.example.${'a'.repeat(64)}`, `space:net.${'a'.repeat(63)}.rooms`, `space:net.${'a'.repeat(64)}.rooms`,
    `space:${T},net.example.other`, `space:${T}|net.example.other`, 'space:%', 'space:%zz', 'space:net.example.%zz', `space%3A${T}`
  ],
  'the type by its name': [
    `space?spaceType=${T}`, 'space?spaceType=*', 'space?spaceType=', `space?type=${T}`, `space?spacetype=${T}`, `space:${T}?spaceType=${T}`,
    `space?spaceType=${T}&spaceType=${T}`, `space?spaceType=${T}&spaceType=net.example.other`, `space?authority=self&spaceType=${T}`, 'space?authority=*',
    `space:?spaceType=${T}`, `space?spaceType=${T}&skey=self&collection=${A}`
  ],
  'authority': [
    s('authority=self'), s('authority=*'), s('authority=%2A'), s(`authority=${PLC}`), s(`authority=${encodeURIComponent(PLC)}`), s(`authority=${PLC.replaceAll(':', '%3a')}`), s('authority='), s('authority'),
    s('authority=SELF'), s('authority=example.com'), s('authority=did'), s('authority=did:'), s('authority=did:plc'), s('authority=did:plc:'), s('authority=did:plc:short'),
    s('authority=did:plc:ABCDEFGHIJKLMNOPQRSTUVWX'), s('authority=did:web:example.com'), s('authority=did:web:EXAMPLE.com'), s('authority=did:web:example.com:path'),
    s('authority=did:web:localhost%3A8080'), s('authority=did:web:localhost%253A8080'), s('authority=did:web:example.com:'), s('authority=did:web:a%2525'), s('authority=did:key:zQ3shunBKsXixLxKtC5qeSG9E4J5RkGN57im31pcTzbNQnm5w'),
    s('authority=did:example:a.b-c_d'), s('authority=did:EXAMPLE:abc'), s(`authority=${PLC}%23x`), s(`authority=${PLC}#x`), s('authority=did:web:a/b'), s('authority=self&authority=self'), s(`authority=self&authority=${PLC}`),
    s('Authority=*'), s('authority=*&'), s('&authority=*'), `space:*?authority=*`, `space:*?authority=self`, `space:*?authority=${PLC}`,
    s(`authority=did:web:${'a'.repeat(2040)}`), s(`authority=did:web:${'a'.repeat(2041)}`)
  ],
  'skey': [
    s('skey=self'), s('skey=*'), s('skey='), s('skey'), s('skey=.'), s('skey=..'), s('skey=...'), s('skey=a.b'), s('skey=a:b'), s('skey=a%3Ab'), s('skey=~'), s('skey=%7E'), s('skey=_'), s('skey=-'), s('skey=3lbtbz4dmks2v'),
    s('skey=SELF'), s('skey=a/b'), s('skey=a%2Fb'), s('skey=a%20b'), s('skey=a+b'), s('skey=a%2Bb'), s('skey=%40'), s('skey=@'), s("skey='"), s('skey=(a)'), s('skey=a!'), s('skey=a,b'), s('skey=%C3%A9'), s('skey=self&skey=self'), s('skey=a&skey=b'), s('skey=**'), s('skey=a*'),
    s(`skey=${'a'.repeat(512)}`), s(`skey=${'a'.repeat(513)}`), s('skey=a%zz'), s('skey=%'), s('rkey=self')
  ],
  'collection': [
    s(`collection=${A}`), s('collection=*'), s('collection=%2A'), s('collection='), s('collection'), s('collection=not_an_nsid'), s('collection=net.example.*'), s(`collection=${C}`), s(`collection=${T}`),
    s(`collection=${B}&collection=${A}`), s(`collection=${A}&collection=${A}`), s('collection=*&collection=*'), s(`collection=${A}&collection=*`), s(`collection=*&collection=${A}`), s(`collection=${A}&collection=`), s(`collection=${A}&collection=bad`),
    s(`collection=${A},${B}`), s(`collection[]=${A}`), s('collection=net.example.B&collection=net.example.a'), s('collection=net.example.a&collection=NET.example.a'), s('collection=net.example.ab&collection=net.example.a&collection=com.zed.a'),
    `space:*?collection=${A}`, 'space:*?collection=*', s(Array.from({ length: 40 }, (_, i) => `collection=net.example.c${40 - i}`).join('&'))
  ],
  'action': [
    s('action=read'), s('action=read_self'), s('action=create'), s('action=update'), s('action=delete'), s('action=*'), s('action='), s('action'), s('action=READ'), s('action=write'), s('action=manage'), s('action=readSelf'), s('action=read-self'), s('action=bogus'),
    s('action=read&action=bogus'), s('action=read,create'), s('action=read&action=read'), s('action=read&action=read_self'), s('action=read_self&action=read'), s('action=delete&action=update&action=create&action=read'), s('action=read&action=create&action=update'),
    s('action=read&action=create&action=update&action=delete&action=read_self'), s('action=create&action=update&action=delete'), s('action=delete&action=read_self'), s(`action=create&collection=${A}`), s(`action=read&collection=${A}`)
  ],
  'manage': [
    s('manage=create'), s('manage=update'), s('manage=delete'), s('manage=*'), s('manage='), s('manage'), s('manage=read'), s('manage=true'), s('manage=bogus'), s('manage=create&manage=bogus'), s('manage=delete&manage=create'), s('manage=delete&manage=update&manage=create'), s('manage=create&manage=create'),
    s('manage=create,update'), s('action=read&manage=create'), s('action=read_self&manage=create'), s(`manage=create&collection=${A}`), 'space:*?manage=create', 'space:*?authority=*&manage=create&manage=update&manage=delete'
  ],
  'order, spelling and what is not known': [
    `space:${T}?manage=create&action=read&collection=${A}&skey=self&authority=${PLC}`, `space:${T}?authority=self&skey=*&action=read&action=create&action=update&action=delete`,
    s('foo=bar'), s('foo='), s('foo'), s('action=read&foo=bar'), s('title=x'), s('type=permission'), s('resource=space'), s('aud=*'), s('lxm=*'), s('%61ction=read'), s('action=%72ead'), s('ACTION=read'), s('action=read&'), s('&action=read'), s('action=read&&manage=create'), s('action=read?'), s('?action=read'), s('action=read#x'),
    s('action=read;manage=create'), s('='), s('=x'), s('action==read'), s(' action=read'), s('+action=read'), s('action=+read'),
    `space:${T}\t`, `space:${T}\n`, `spaces:${T}`, `space-x:${T}`
  ],
  'as real apps write them (simcluster.net, the published sets)': [
    `space:net.simcluster.rooms?authority=${GROUP}&skey=self&collection=net.simcluster.message&collection=net.simcluster.thread&collection=net.simcluster.reply&collection=net.simcluster.experiment&collection=net.simcluster.vote&collection=net.simcluster.score&collection=net.simcluster.answer&collection=net.simcluster.presence&collection=net.simcluster.drawing&collection=net.simcluster.note&collection=net.simcluster.poll&collection=net.simcluster.ballot&collection=net.simcluster.question`,
    `space:dev.rainshare.board?authority=${GROUP}&skey=self&collection=dev.rainshare.seed&collection=dev.rainshare.take&collection=dev.rainshare.delivery&collection=dev.rainshare.comment&collection=dev.rainshare.profile`,
    `space:at.redth.forum?authority=${GROUP}&skey=self&collection=at.redth.forum.post&collection=at.redth.forum.comment&collection=at.redth.forum.vote`,
    'space:net.simcluster.settings?skey=self&manage=create&collection=net.simcluster.preferences',
    `space:net.simcluster.rooms?authority=${GROUP}&skey=self&collection=com.atproto.label.record`,
    `space:social.grain.group.pool?authority=${GROUP}&skey=self&collection=social.grain.gallery&collection=social.grain.gallery.item&collection=social.grain.photo&collection=social.grain.photo.exif&collection=social.grain.favorite&collection=social.grain.comment`
  ],
  "the proposal's own examples": [
    'space:com.atmoboards.forum', 'space:com.atmoboards.forum?authority=*', 'space:com.atmoboards.forum?authority=*&action=read', 'space:com.atmoboards.forum?action=read_self', 'space:*?authority=*&action=read', 'space:*?authority=*&collection=*&manage=create&manage=update&manage=delete'
  ]
}
const seen = new Set()
const syntax = []
for (const [about, list] of Object.entries(S)) {
  for (const scope of list) {
    if (seen.has(scope)) continue
    seen.add(scope)
    const valid = attempt(() => isAtprotoOauthScope(scope))
    const norm = attempt(() => normalizeAtprotoOauthScopeValue(scope))
    const read = attempt(() => SpacePermission.fromString(scope))
    const threw = valid.throws ?? norm.throws ?? read.throws
    if (threw) { syntax.push({ about, scope, valid: false, normalized: null, parsed: null, reference_throws: threw }); continue }
    const p = read.value
    const again = norm.value == null ? null : normalizeAtprotoOauthScopeValue(norm.value)
    if ((p != null) !== valid.value) throw new Error(`read and not valid: ${scope}`)
    syntax.push({
      about, scope, valid: valid.value, normalized: norm.value ?? null, ...(again !== (norm.value ?? null) ? { normalized_again: again } : {}),
      parsed: p && { spaceType: p.spaceType, authority: p.authority, skey: p.skey, collection: p.collection ?? null, action: p.action, manage: p.manage ?? null }
    })
  }
}

// ── 2. at issue: the declared collections and the user's DID put in ──────────
const issued = []
const issue = (scope, declared, note) => {
  const p = SpacePermission.fromString(scope)
  const done = p.withDefaultCollections(declared).withResolvedAuthority(ME)
  issued.push({ scope, declared, user: ME, issued: done.toString(), ...(note ? { note } : {}) })
}
for (const [scope, declared, note] of [
  [`space:${T}`, [A, B]], [`space:${T}`, [B, A, B], 'sorted, and each once'], [`space:${T}`, [], 'a declaration with no collections leaves the scope without any'],
  [`space:${T}`, [C], 'a declared collection may be of any domain'], [s(`collection=${A}`), [B], 'a scope that names collections takes none from the declaration'], [s('collection=*'), [A]],
  [s('authority=self'), [A]], [s(`authority=${PLC}`), [A]], [s('authority=*'), [A]], [s('action=read'), [A], 'put in even where no write is asked for'], [s('action=read_self'), [A]], [s('manage=create'), [A]],
  ['space:*', [], 'no declaration is looked for'], ['space:*?authority=*', []], ['space:*?collection=*', []], [s('skey=self&manage=create'), [A, B]]
]) issue(scope, declared, note)

// ── 3. what a grant lets through ─────────────────────────────────────────────
const at = (spaceType, authority, skey, rest) => ({ spaceType, authority, skey, ...rest })
const home = (rest) => at(T, PLC, 'self', rest)
const requests = {
  read: home({ action: 'read' }), read_self: home({ action: 'read_self' }),
  'create a': home({ action: 'create', collection: A }), 'update a': home({ action: 'update', collection: A }), 'delete a': home({ action: 'delete', collection: A }),
  'create b': home({ action: 'create', collection: B }), 'create c of another domain': home({ action: 'create', collection: C }),
  'create any': home({ action: 'create', collection: '*' }), 'update any': home({ action: 'update', collection: '*' }), 'delete any': home({ action: 'delete', collection: '*' }),
  'manage create': home({ manage: 'create' }), 'manage update': home({ manage: 'update' }), 'manage delete': home({ manage: 'delete' }),
  'read, another key': at(T, PLC, 'other', { action: 'read' }), 'create a, another key': at(T, PLC, 'other', { action: 'create', collection: A }), 'manage create, another key': at(T, PLC, 'other', { manage: 'create' }),
  'read, another authority': at(T, OTHER, 'self', { action: 'read' }), 'create a, another authority': at(T, OTHER, 'self', { action: 'create', collection: A }), 'manage update, another authority': at(T, OTHER, 'self', { manage: 'update' }),
  'read, another type': at('net.example.other', PLC, 'self', { action: 'read' }), 'read, the type in capitals': at('net.example.Rooms', PLC, 'self', { action: 'read' }), 'create a, another type': at('net.example.other', PLC, 'self', { action: 'create', collection: A }),
  'list all': at('*', '*', '*', { action: 'read_self' }), 'list of the type': at(T, '*', '*', { action: 'read_self' }), 'list of the authority': at('*', PLC, '*', { action: 'read_self' }), 'list of both': at(T, PLC, '*', { action: 'read_self' })
}
const needed = Object.fromEntries(Object.entries(requests).map(([name, q]) => [name, SpacePermission.scopeNeededFor(q)]))
const HERE = `authority=${PLC}`
const allowed = [
  '', 'atproto', 'atproto transition:generic', 'atproto transition:generic transition:chat.bsky', 'repo:*', `rpc:*?aud=did:web:example.com%23x`,
  `space:${T}`, s(`collection=${A}`), s(HERE), s(`${HERE}&skey=self`), s(`${HERE}&skey=other`), s(`${HERE}&collection=${A}`), s(`${HERE}&collection=${A}&collection=${B}`), s(`${HERE}&collection=*`),
  s(`${HERE}&collection=${A}&action=read`), s(`${HERE}&collection=${A}&action=read_self`), s(`${HERE}&action=read_self`), s(`${HERE}&collection=${A}&action=create`), s(`${HERE}&collection=*&action=delete`), s(`${HERE}&action=create`),
  s(`${HERE}&manage=create`), s(`${HERE}&manage=update&action=read_self`), s(`${HERE}&manage=create&manage=update&manage=delete&action=create`), s(`${HERE}&skey=self&manage=create`),
  s('authority=*'), s(`authority=*&collection=${A}`), s(`authority=*&skey=self&collection=${A}`), s('authority=*&action=read_self'), s('authority=*&action=create&collection=*'), s('authority=*&manage=update'),
  'space:*', `space:*?${HERE}`, `space:*?${HERE}&action=read_self`, 'space:*?authority=*', 'space:*?authority=*&action=read_self', 'space:*?authority=*&skey=self', `space:*?authority=*&collection=${A}`, 'space:*?authority=*&collection=*&manage=create&manage=update&manage=delete',
  // Several scopes do not add up to one: each question has to be answered by one of them.
  `${s(`${HERE}&action=read`)} ${s(`${HERE}&action=create&collection=${A}`)}`, `${s(`${HERE}&skey=self&collection=${A}&action=create`)} ${s(`authority=*&skey=other&collection=${B}`)}`, `${s(`authority=did:web:example.com&collection=*`)} bogus space:x`
].map((scopes) => {
  const ask = (Kind, q) => new Kind(scopes === '' ? undefined : scopes.split(' ')).allowsSpace(...(q.action == null ? [q, { manage: q.manage }] : [q, { action: q.action, ...(q.collection ? { collection: q.collection } : {}) }]))
  const yes = [], no = []
  for (const [name, q] of Object.entries(requests)) {
    const a = ask(ScopePermissionsTransition, q)
    if (a !== ask(ScopePermissions, q)) throw new Error('the transition scopes change an answer')
    ;(a ? yes : no).push(name)
  }
  return { scopes, allowed: yes, refused: no }
})

// ── 4. permission sets ───────────────────────────────────────────────────────
const SETS = []
const set = (...permissions) => ({ type: 'permission-set', title: 'x', permissions })
const p = (o) => ({ type: 'permission', resource: 'space', ...o })
const expand = (note, permissionSet, include = 'include:net.example.authBasic') => {
  const scope = IncludeScope.fromString(include)
  const r = attempt(() => [...scope.toScopes(permissionSet)])
  SETS.push({ note, include, permissionSet, scopes: r.value ?? null, ...(r.throws ? { reference_throws: r.throws } : {}) })
}
expand('the type alone', set(p({ spaceType: T })))
expand('every parameter', set(p({ spaceType: T, authority: PLC, skey: 'self', collection: [B, A], action: ['create', 'read'], manage: ['delete', 'create'] })))
expand('authority self is left out of the normal form', set(p({ spaceType: T, authority: 'self' })))
expand('any authority is allowed in a set', set(p({ spaceType: T, authority: '*' })))
expand('any type is not', set(p({ spaceType: '*' })))
expand('a type further down', set(p({ spaceType: 'net.example.deep.rooms' })))
expand('a type of a sibling with the same beginning', set(p({ spaceType: 'net.examples.rooms' })))
expand('a type of another domain', set(p({ spaceType: 'com.other.rooms' })))
expand('a type above the set', set(p({ spaceType: T })), 'include:net.example.deep.authBasic')
expand('a type in other capitals', set(p({ spaceType: 'NET.example.rooms' })))
expand('collections of another domain are allowed', set(p({ spaceType: T, collection: [C, 'com.atproto.label.record'] })))
expand('any collection is allowed', set(p({ spaceType: T, collection: ['*'] })))
expand('any collection beside a named one', set(p({ spaceType: T, collection: [A, '*'] })))
expand('collection not in a list', set(p({ spaceType: T, collection: A })))
expand('collection an empty list', set(p({ spaceType: T, collection: [] })))
expand('collection null', set(p({ spaceType: T, collection: null })))
expand('action not in a list', set(p({ spaceType: T, action: 'read' })))
expand('action an empty list', set(p({ spaceType: T, action: [] })))
expand('action not known', set(p({ spaceType: T, action: ['read', 'bogus'] })))
expand('action repeated', set(p({ spaceType: T, action: ['read', 'read'] })))
expand('the four usual actions', set(p({ spaceType: T, action: ['read', 'create', 'update', 'delete'] })))
expand('manage not in a list', set(p({ spaceType: T, manage: 'create' })))
expand('manage an empty list', set(p({ spaceType: T, manage: [] })))
expand('type in a list', set(p({ spaceType: [T] })))
expand('authority in a list', set(p({ spaceType: T, authority: ['*'] })))
expand('skey in a list', set(p({ spaceType: T, skey: ['self'] })))
expand('skey a number', set(p({ spaceType: T, skey: 1 })))
expand('skey empty', set(p({ spaceType: T, skey: '' })))
expand('authority a handle', set(p({ spaceType: T, authority: 'example.com' })))
expand('no type', set(p({ authority: '*' })))
expand('a parameter that is not known', set(p({ spaceType: T, foo: 'x' })))
expand('a description', set(p({ spaceType: T, description: 'x' })))
expand('inheritAud', set(p({ spaceType: T, inheritAud: true })))
expand('one bad entry leaves the others', set(p({ spaceType: '*' }), p({ spaceType: T, action: ['read'] }), { type: 'permission', resource: 'repo', collection: [A] }))
expand('an audience on the include changes nothing', set(p({ spaceType: T })), 'include:net.example.authBasic?aud=did:web:example.com%23x')
expand('two entries that say the same', set(p({ spaceType: T }), p({ spaceType: T, authority: 'self' })))

const listed = listSpacePermissions(`atproto include:net.example.authBasic space:${T}?action=read include:net.example.authMissing repo:*`,
  (nsid) => nsid === 'net.example.authBasic' ? set(p({ spaceType: T, authority: '*' }), { type: 'permission', resource: 'repo', collection: [A] }) : undefined).map(String)

const counts = {
  syntax: syntax.length, read: syntax.filter((c) => c.valid).length, throws: syntax.filter((c) => c.reference_throws).length,
  issued: issued.length, requests: Object.keys(requests).length, grants: allowed.length, answers: allowed.length * Object.keys(requests).length, sets: SETS.length
}
const about = [
  'Answers of the reference library about space: scopes, none of them made up by hand.',
  'syntax: valid is isAtprotoOauthScope, normalized is normalizeAtprotoOauthScopeValue, parsed is what SpacePermission.fromString holds, in the order given and not in normal form (null: not given, and no default).',
  'normalized_again: only where the normal form read once more has another normal form.',
  'reference_throws: the library throws instead of answering; valid false is our reading of it.',
  "issued: withDefaultCollections(declared).withResolvedAuthority(user), which is what the reference's token gets.",
  'requests: the questions; needed: the scope a refusal names for each; grants: which of them each list of scopes lets through, by ScopePermissionsTransition and by ScopePermissions alike. scopes "" is no scope at all.',
  'sets: IncludeScope.toScopes. An entry it does not take is left out without a word.',
  'listed: listSpacePermissions, with one set there and one missing.'
]
const rows = (a) => `[\n${a.map((r) => '    ' + JSON.stringify(r)).join(',\n')}\n  ]`
const map = (o) => `{\n${Object.entries(o).map(([k, v]) => `    ${JSON.stringify(k)}: ${JSON.stringify(v)}`).join(',\n')}\n  }`
writeFileSync(`${here}scopes.json`, `{\n  "about": ${rows(about)},\n  "library": ${JSON.stringify({ '@atproto/oauth-scopes': version('oauth-scopes'), '@atproto/syntax': version('syntax'), '@atproto/did': version('did') })},\n  "counts": ${JSON.stringify(counts)},\n  "syntax": ${rows(syntax)},\n  "issued": ${rows(issued)},\n  "requests": ${map(requests)},\n  "needed": ${map(needed)},\n  "grants": ${rows(allowed)},\n  "sets": ${rows(SETS)},\n  "listed": ${JSON.stringify(listed)}\n}\n`)
console.log(counts)
