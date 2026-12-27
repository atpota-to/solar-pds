// Writes the vectors for scopes and permission sets under tests/vectors/oauth:
// what @atproto/oauth-scopes, the reference's own library, answers to a table
// of questions. It comes with @atproto/pds, so its version is the one in
// package-lock.json here.
//
//   npm ci && node scope-vectors.mjs
//
// It writes scopes.json, and _expected-expansions.json beside the permission
// sets in permission-sets/, which it reads. Test use only.
import { readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import * as lib from '@atproto/oauth-scopes'
const VECTORS = fileURLToPath(new URL('../../vectors/oauth/', import.meta.url))
const PACKAGE = new URL('./node_modules/@atproto/oauth-scopes/package.json', import.meta.url)
const {
  isAtprotoOauthScope, normalizeAtprotoOauthScope, normalizeAtprotoOauthScopeValue,
  ScopePermissions, ScopePermissionsTransition, IncludeScope,
  RepoPermission, RpcPermission, BlobPermission, AccountPermission, IdentityPermission, SpacePermission
} = lib
const version = JSON.parse(readFileSync(PACKAGE, 'utf8')).version
const attempt = (fn) => { try { return { value: fn() } } catch (e) { return { throws: e.name } } }

// ── 1. syntax ────────────────────────────────────────────────────────────────
const PLC = 'did:plc:abcdefghijklmnopqrstuvwx'
const S = `
atproto|Atproto|ATPROTO|atproto:|atproto?|atproto:x|atproto?x=1
transition:generic|transition:email|transition:chat.bsky|transition|transition:|transition:Generic|transition:generic?x=1|transition:generic?|transition%3Ageneric|transition:chat.bsky.convo|transition:unknown
openid|profile|email|offline_access|unknown|repository:*|repo|repo:|repo?|repo:?|REPO:*|Repo:app.bsky.feed.post
repo:*|repo:%2A|repo:*?|repo:**|repo:app.bsky.feed.post|repo:app.bsky.feed.*|repo:app.bsky.*|repo:*.bsky.feed.post|repo:app.bsky|repo:app|repo:app.bsky.feed.post.
repo:app..bsky.post|repo:.app.bsky.post|repo:App.Bsky.Feed.Post|repo:app.bsky.feed.my-post|repo:app.b-sky.feed.post|repo:app.-bsky.feed.post|repo:app.bsky-.feed.post|repo:1app.bsky.feed.post|repo:app.1bsky.feed.post|repo:app.bsky.feed.1post|repo:app.bsky.feed.post1|repo:app.bsky.feed.po_st
repo:com.example.${'a'.repeat(63)}|repo:com.example.${'a'.repeat(64)}|repo:com.${'a'.repeat(63)}.post|repo:com.${'a'.repeat(64)}.post
repo:app.bsky.feed.post?action=create|repo:app.bsky.feed.post?action=*|repo:app.bsky.feed.post?action=|repo:app.bsky.feed.post?action|repo:app.bsky.feed.post?action=read|repo:app.bsky.feed.post?action=manage|repo:app.bsky.feed.post?action=CREATE|repo:app.bsky.feed.post?action=create,update|repo:app.bsky.feed.post?action=create%2Cupdate
repo:app.bsky.feed.post?action=create&action=update|repo:app.bsky.feed.post?action=update&action=create|repo:app.bsky.feed.post?action=delete&action=create&action=update|repo:app.bsky.feed.post?action=create&action=create|repo:app.bsky.feed.post?action=create&action=bogus|repo:app.bsky.feed.post?action=create&|repo:app.bsky.feed.post?&action=create|repo:app.bsky.feed.post?action=create&&action=delete
repo:app.bsky.feed.post?ACTION=create|repo:app.bsky.feed.post?foo=bar|repo:app.bsky.feed.post?action=create&foo=bar|repo:app.bsky.feed.post?collection=app.bsky.feed.like|repo?collection=app.bsky.feed.post|repo?collection=*|repo?collection=|repo?action=create|repo?collection=app.bsky.feed.post&collection=app.bsky.feed.like|repo?collection=app.bsky.feed.post&collection=*|repo?collection=app.bsky.feed.post&collection=app.bsky.feed.post
repo?collection=app.bsky.feed.post&collection=bad|repo?action=create&collection=app.bsky.feed.post|repo:?collection=app.bsky.feed.post|repo:app.bsky.feed.post,app.bsky.feed.like|repo:app%2Ebsky%2Efeed%2Epost|repo:app.bsky.feed.post%20|repo:app.bsky.feed.post+|repo?collection=app.bsky.feed.post+|repo:%zz|repo:%|repo:app.bsky.feed.post?action=%zz|repo:app.bsky.feed.post?%61ction=create|repo:app.bsky.feed.post#x|repo:app.bsky.feed.post?action=create#x|repo:app.bsky.feed.post?action=create?|repo:app.bsky.feed.post:x|repo:*?action=create|repo:*?action=delete&action=update&action=create
rpc|rpc:|rpc:*|rpc:*?aud=*|rpc:*?aud=did:web:api.bsky.app%23bsky_appview|rpc:*?aud=did:web:api.bsky.app#bsky_appview|rpc:*?aud=did:web:api.bsky.app|rpc:*?aud=did%3Aweb%3Aapi.bsky.app%23bsky_appview|rpc:app.bsky.feed.getFeed|rpc:app.bsky.feed.getFeed?aud=*|rpc:app.bsky.feed.getFeed?aud=|rpc:app.bsky.feed.getFeed?aud=did:web:example.com|rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23
rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23svc|rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23svc&aud=*|rpc:app.bsky.feed.getFeed?aud=*&aud=*|rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23a%23b|rpc:app.bsky.feed.getFeed?aud=%23svc|rpc:app.bsky.feed.getFeed?aud=${PLC}%23svc|rpc:app.bsky.feed.getFeed?aud=did:plc:short%23svc|rpc:app.bsky.feed.getFeed?aud=did:plc:ABCDEFGHIJKLMNOPQRSTUVWX%23svc|rpc:app.bsky.feed.getFeed?aud=did:key:zQ3shunBKsXixLxKtC5qeSG9E4J5RkGN57im31pcTzbNQnm5w%23svc
rpc:app.bsky.feed.getFeed?aud=did:web:example.com:path%23svc|rpc:app.bsky.feed.getFeed?aud=did:web:example.com%253A8080%23svc|rpc:app.bsky.feed.getFeed?aud=did:web:localhost%253A8080%23svc|rpc:app.bsky.feed.getFeed?aud=did:web:localhost%23svc|rpc:app.bsky.feed.getFeed?aud=did:web:EXAMPLE.com%23svc|rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23s%20vc|rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23a/b?c|rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23a%2526b
rpc?lxm=app.bsky.feed.getFeed&aud=*|rpc?aud=*&lxm=app.bsky.feed.getFeed|rpc?lxm=*&aud=*|rpc?lxm=*&lxm=app.bsky.feed.getFeed&aud=*|rpc?lxm=app.bsky.feed.getFeed&lxm=app.bsky.actor.getProfile&aud=*|rpc?lxm=app.bsky.feed.getFeed&lxm=*&aud=did:web:example.com%23svc|rpc?lxm=app.bsky.feed.getFeed&lxm=app.bsky.feed.getFeed&aud=*|rpc?aud=*|rpc:app.bsky.feed.getFeed?lxm=app.bsky.feed.getFeed&aud=*|rpc:app.bsky.*?aud=*|rpc:app.bsky.feed.getFeed?aud=*&action=call|rpc:app.bsky.feed.getFeed?aud=*&inheritAud=true|rpc:app.bsky.feed.getFeed?aud=com.example|rpc:app.bsky.feed.getFeed?aud=https://example.com
blob|blob:|blob:*|blob:*/*|blob:image/*|blob:image/png|blob:IMAGE/PNG|blob:Image/*|blob:*/png|blob:image|blob:image/|blob:/png|blob:image/png/x|blob:im*/png|blob:image/p*|blob:im*ge/*|blob:image/svg+xml|blob:image/svg%2Bxml|blob?accept=image/svg+xml|blob?accept=image/svg%2Bxml|blob:image%2Fpng|blob:image/png;q=1|blob:image/png,image/jpeg|blob:text/plain;%20charset=utf-8
blob?accept=image/png|blob?accept=image/png&accept=image/jpeg|blob?accept=image/jpeg&accept=image/png|blob?accept=image/png&accept=image/*|blob?accept=image/*&accept=video/*|blob?accept=image/*&accept=*/*|blob?accept=image/*&accept=video/mp4&accept=image/png|blob?accept=IMAGE/PNG&accept=image/png|blob?accept=image/png&accept=bad|blob?accept=|blob:image/png?accept=image/jpeg|blob:*/*?maxSize=1000|blob:*/*?size=10
account|account:|account:email|account:repo|account:status|account:*|account:handle|account:Email|account:email?action=read|account:email?action=manage|account:email?action=*|account:email?action=write|account:email?action=read&action=manage|account:email?action=manage&action=read|account:email?action=read&action=read|account:repo?action=manage|account:status?action=manage|account?attr=email|account?attr=email&attr=repo|account:email?attr=repo|account?attr=email&action=manage|account?action=manage|account:email?foo=1
identity|identity:|identity:*|identity:handle|identity:plc|identity:did|identity:Handle|identity?attr=handle|identity?attr=*|identity?attr=handle&attr=*|identity:handle?action=manage|identity:handle?attr=*|identity:%2a
include|include:|include:*|include:app.bsky.authFullApp|include:app.bsky|include:app.bsky.authFullApp?aud=*|include:app.bsky.authFullApp?aud=did:web:api.bsky.app%23bsky_appview|include:app.bsky.authFullApp?aud=did:web:api.bsky.app#bsky_appview|include:app.bsky.authFullApp?aud=did:web:api.bsky.app|include:app.bsky.authFullApp?aud=|include:app.bsky.authFullApp?aud=did:web:a.com%23x&aud=did:web:b.com%23x|include?nsid=app.bsky.authFullApp|include?nsid=app.bsky.authFullApp&aud=did:web:api.bsky.app%23bsky_appview|include?nsid=a.b.c&nsid=a.b.d|include:app.bsky.authFullApp?foo=1|include:app.bsky.authFullApp,app.bsky.authOther
space|space:|space:*|space:net.example.rooms|space:net.example.*|space:net.example.rooms?authority=self|space:net.example.rooms?authority=*|space:net.example.rooms?authority=${PLC}|space:net.example.rooms?authority=did:web:example.com|space:net.example.rooms?authority=did:key:abc|space:net.example.rooms?authority=example.com|space:net.example.rooms?skey=self|space:net.example.rooms?skey=*|space:net.example.rooms?skey=.|space:net.example.rooms?skey=..|space:net.example.rooms?skey=a%20b|space:net.example.rooms?skey=
space:net.example.rooms?collection=net.example.message|space:net.example.rooms?collection=net.example.b&collection=net.example.a|space:net.example.rooms?collection=net.example.a&collection=*|space:net.example.rooms?action=read|space:net.example.rooms?action=read_self|space:net.example.rooms?action=read&action=read_self|space:net.example.rooms?action=delete&action=read&action=create&action=update|space:net.example.rooms?action=manage|space:net.example.rooms?manage=create|space:net.example.rooms?manage=read|space:net.example.rooms?manage=delete&manage=create|space:net.example.rooms?type=net.example.rooms|space?spaceType=net.example.rooms|space:net.example.rooms?authority=${PLC}&skey=self&collection=net.example.message
blob:image/a~b|blob:image/a!b|blob?accept=image/svg%2Bxml&accept=video/mp4|blob:image/caf%C3%A9|blob?accept=image/%zz|blob:image/png?|blob:image/png?=x|repo:app.bsky.feed.post?=|account:email?&&
rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23a~b|rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23a%2Bb|rpc:app.bsky.feed.getFeed?aud=did:web:single%23svc|rpc:app.bsky.feed.getFeed?aud=did:web:127.0.0.1%23svc|rpc:app.bsky.feed.getFeed?aud=did:web:a_b.example.com%23svc|rpc:app.bsky.feed.getFeed?aud=did:web:localhost.example.com%23svc
`.trim().split('\n').flatMap((l) => l.split('|'))
// "|" is not a legal character of any case above, so it can separate them.
const LONG = [`rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23${'a'.repeat(2024)}`, `rpc:app.bsky.feed.getFeed?aud=did:web:example.com%23${'a'.repeat(2030)}`]
const dedupe = (a) => [...new Set(a)]
const syntax = dedupe([...S, ...LONG, '']).map((scope) => {
  const valid = attempt(() => isAtprotoOauthScope(scope))
  const norm = attempt(() => normalizeAtprotoOauthScopeValue(scope))
  if (valid.throws || norm.throws) return { scope, valid: false, normalized: null, reference_throws: valid.throws ?? norm.throws }
  return { scope, valid: valid.value, normalized: norm.value ?? null }
})

// ── 2. whole scope lists, normalised ─────────────────────────────────────────
const lists = [
  'atproto', 'transition:generic atproto', 'atproto atproto', 'atproto bogus repo:*', 'openid atproto',
  'repo:app.bsky.feed.post?action=delete&action=create atproto blob:*/*',
  'repo:app.bsky.feed.post repo?collection=app.bsky.feed.post', 'rpc:*?aud=* atproto', '', ' atproto', 'atproto  repo:*',
  'atproto transition:chat.bsky transition:email transition:generic', 'include:app.bsky.authFullApp atproto'
].map((scope) => ({ scope, normalized: normalizeAtprotoOauthScope(scope) }))

// ── 3. permission questions ──────────────────────────────────────────────────
const NEEDED = { repo: RepoPermission, rpc: RpcPermission, blob: BlobPermission, account: AccountPermission, identity: IdentityPermission, space: SpacePermission }
const METHOD = { repo: 'allowsRepo', rpc: 'allowsRpc', blob: 'allowsBlob', account: 'allowsAccount', identity: 'allowsIdentity', space: 'allowsSpace' }
const permissions = []
const ask = (scopes, resource, ...questions) => {
  const set = scopes === '' ? undefined : scopes.split(' ')
  for (const q of questions) {
    const run = (C) => attempt(() => new C(set)[METHOD[resource]](q))
    const a = run(ScopePermissionsTransition), strict = run(ScopePermissions)
    const needed = attempt(() => NEEDED[resource].scopeNeededFor(q))
    permissions.push({
      scopes, resource, question: q,
      allowed: a.throws ? false : a.value,
      allowed_without_transition: strict.throws ? false : strict.value,
      ...(a.throws ? { reference_throws: a.throws } : {}),
      needed: needed.value ?? null, ...(needed.throws ? { needed_throws: needed.throws } : {})
    })
  }
}
const repo = (collection, ...actions) => (actions.length ? actions : ['create', 'update', 'delete']).map((action) => ({ collection, action }))
const POST = 'app.bsky.feed.post', LIKE = 'app.bsky.feed.like'
ask('atproto', 'repo', ...repo(POST))
ask('', 'repo', ...repo(POST, 'create'))
ask('atproto repo:*', 'repo', ...repo(POST), ...repo('com.example.anything', 'create'), ...repo('chat.bsky.actor.declaration', 'create'))
ask('atproto repo:*?action=create', 'repo', ...repo(POST))
ask('atproto repo:app.bsky.feed.post', 'repo', ...repo(POST), ...repo(LIKE, 'create'), ...repo('app.bsky.feed.Post', 'create'), ...repo('APP.BSKY.FEED.POST', 'create'), ...repo('app.bsky.feed.postgate', 'create'), ...repo('app.bsky.feed', 'create'))
ask('atproto repo:app.bsky.feed.post?action=create', 'repo', ...repo(POST))
ask('atproto repo:app.bsky.feed.post?action=create repo:app.bsky.feed.post?action=delete', 'repo', ...repo(POST))
ask('atproto repo:app.bsky.feed.post?action=create&action=update', 'repo', ...repo(POST))
ask('atproto repo?collection=app.bsky.feed.post&collection=app.bsky.feed.like&action=create', 'repo', ...repo(POST, 'create', 'delete'), ...repo(LIKE, 'create', 'delete'), ...repo('app.bsky.feed.repost', 'create'))
ask('atproto repo?collection=app.bsky.feed.post&collection=*', 'repo', ...repo('com.example.anything', 'create'))
ask('atproto repo:app.bsky.*', 'repo', ...repo(POST, 'create'))
ask('atproto repo:app.bsky.feed.post?action=*', 'repo', ...repo(POST, 'create'))
ask('atproto repo:app.bsky.feed.post?foo=bar', 'repo', ...repo(POST, 'create'))
ask('repo:app.bsky.feed.post', 'repo', ...repo(POST, 'create'))
ask('atproto repo:%zz repo:app.bsky.feed.post', 'repo', ...repo(POST, 'create'))
ask('atproto transition:generic', 'repo', ...repo(POST), ...repo('com.example.anything'))
ask('transition:generic', 'repo', ...repo(POST, 'create'))
ask('atproto Transition:Generic', 'repo', ...repo(POST, 'create'))
ask('atproto transition:generic?x=1', 'repo', ...repo(POST, 'create'))
ask('atproto transition:email', 'repo', ...repo(POST, 'create'))
ask('atproto transition:chat.bsky', 'repo', ...repo(POST, 'create'), ...repo('chat.bsky.actor.declaration', 'create'))
ask('atproto account:repo?action=manage', 'repo', ...repo(POST, 'create'))
ask('atproto include:app.bsky.authFullApp', 'repo', ...repo(POST, 'create'))

const AV = 'did:web:api.bsky.app#bsky_appview', CHAT = 'did:web:api.bsky.chat#bsky_chat', BARE = 'did:web:api.bsky.app'
const rpc = (lxm, ...auds) => auds.map((aud) => ({ lxm, aud }))
const TL = 'app.bsky.feed.getTimeline', LC = 'chat.bsky.convo.listConvos'
ask('atproto', 'rpc', ...rpc(TL, AV))
ask('atproto rpc:*?aud=did:web:api.bsky.app%23bsky_appview', 'rpc', ...rpc(TL, AV, CHAT, BARE, 'did:web:api.bsky.app#other', 'did:web:API.bsky.app#bsky_appview', '*'), ...rpc('*', AV, BARE), ...rpc(LC, AV))
ask('atproto rpc:*?aud=did:web:api.bsky.app#bsky_appview', 'rpc', ...rpc(TL, AV))
ask('atproto rpc:*?aud=*', 'rpc', ...rpc(TL, AV), ...rpc('*', '*'))
ask('atproto rpc:app.bsky.feed.getTimeline?aud=*', 'rpc', ...rpc(TL, AV, CHAT, BARE, '*', ''), ...rpc('app.bsky.feed.getFeed', AV), ...rpc('*', AV), ...rpc('app.bsky.feed.gettimeline', AV), ...rpc('APP.BSKY.FEED.getTimeline', AV))
ask('atproto rpc:app.bsky.feed.getTimeline?aud=did:web:api.bsky.app%23bsky_appview', 'rpc', ...rpc(TL, AV, BARE, 'did:web:api.bsky.app#bsky_appview2', 'did:web:api.bsky.app%23bsky_appview'), ...rpc('*', AV))
ask('atproto rpc?lxm=app.bsky.feed.getTimeline&lxm=app.bsky.feed.getFeed&aud=did:web:api.bsky.app%23bsky_appview', 'rpc', ...rpc(TL, AV), ...rpc('app.bsky.feed.getFeed', AV), ...rpc('app.bsky.feed.getFeedSkeleton', AV))
ask('atproto rpc:app.bsky.feed.getTimeline', 'rpc', ...rpc(TL, AV))
ask('atproto rpc:app.bsky.*?aud=*', 'rpc', ...rpc(TL, AV))
ask('atproto rpc:app.bsky.feed.getTimeline?aud=did:web:api.bsky.app', 'rpc', ...rpc(TL, AV, BARE))
ask('atproto rpc:app.bsky.feed.getTimeline?aud=did:web:a.com%23svc rpc:app.bsky.feed.getFeed?aud=did:web:b.com%23svc', 'rpc', ...rpc(TL, 'did:web:a.com#svc', 'did:web:b.com#svc'), ...rpc('app.bsky.feed.getFeed', 'did:web:a.com#svc', 'did:web:b.com#svc'))
ask('atproto transition:generic', 'rpc', ...rpc(TL, AV, BARE, '*'), ...rpc('*', AV, BARE), ...rpc(LC, CHAT, AV), ...rpc('chat.bsky', CHAT), ...rpc('chat.bsky.', CHAT), ...rpc('chat.bskyx.foo.bar', CHAT), ...rpc('CHAT.BSKY.convo.listConvos', CHAT), ...rpc('Chat.bsky.convo.listConvos', CHAT), ...rpc('com.atproto.server.createAccount', 'did:web:example.com'), ...rpc('com.atproto.identity.signPlcOperation', AV), ...rpc('tools.ozone.moderation.emitEvent', 'did:web:mod.example#atproto_labeler'))
ask('atproto transition:chat.bsky', 'rpc', ...rpc(LC, CHAT, AV, 'did:web:api.bsky.chat'), ...rpc(TL, AV), ...rpc('*', CHAT), ...rpc('CHAT.BSKY.convo.listConvos', CHAT), ...rpc('chat.bsky.', CHAT))
ask('atproto transition:generic transition:chat.bsky', 'rpc', ...rpc(LC, CHAT), ...rpc(TL, AV), ...rpc('*', CHAT))
ask('atproto rpc:chat.bsky.convo.listConvos?aud=*', 'rpc', ...rpc(LC, CHAT), ...rpc('chat.bsky.convo.getLog', CHAT))
ask('atproto transition:email', 'rpc', ...rpc(TL, AV))
ask('atproto repo:*', 'rpc', ...rpc(TL, AV))
ask('atproto include:app.bsky.authFullApp?aud=did:web:api.bsky.app%23bsky_appview', 'rpc', ...rpc(TL, AV))

const mime = (...m) => m.map((mime) => ({ mime }))
ask('atproto', 'blob', ...mime('image/png'))
ask('atproto blob:*/*', 'blob', ...mime('image/png', 'video/mp4', 'application/octet-stream', '*/*', 'image', '', 'image/', 'image/*', 'text/plain;charset=utf-8', 'text/plain; charset=utf-8'))
ask('atproto blob:image/*', 'blob', ...mime('image/png', 'image/svg+xml', 'IMAGE/PNG', 'video/mp4', 'images/png', 'image/*', '*/*', 'image/png;q=1', 'image/a/b'))
ask('atproto blob:image/png', 'blob', ...mime('image/png', 'image/PNG', 'image/jpeg', 'image/png;q=1', 'image/pngx'))
ask('atproto blob:IMAGE/PNG', 'blob', ...mime('image/png', 'IMAGE/PNG'))
ask('atproto blob:Image/*', 'blob', ...mime('image/png', 'Image/png'))
ask('atproto blob:image/svg+xml', 'blob', ...mime('image/svg+xml'))
ask('atproto blob?accept=image/svg+xml', 'blob', ...mime('image/svg+xml'))
ask('atproto blob?accept=image/svg%2Bxml', 'blob', ...mime('image/svg+xml'))
ask('atproto blob?accept=image/*&accept=video/mp4', 'blob', ...mime('image/png', 'video/mp4', 'video/webm'))
ask('atproto blob:*', 'blob', ...mime('image/png'))
ask('atproto blob:*/png', 'blob', ...mime('image/png'))
ask('atproto transition:generic', 'blob', ...mime('image/png', '*/*', ''))
ask('atproto transition:email', 'blob', ...mime('image/png'))
ask('atproto repo:*', 'blob', ...mime('image/png'))

const acct = (attr, ...actions) => (actions.length ? actions : ['read', 'manage']).map((action) => ({ attr, action }))
ask('atproto', 'account', ...acct('email'), ...acct('repo'), ...acct('status'))
ask('atproto account:email', 'account', ...acct('email'), ...acct('repo'), ...acct('status'))
ask('atproto account:email?action=manage', 'account', ...acct('email'), ...acct('repo'))
ask('atproto account:email?action=read&action=manage', 'account', ...acct('email'))
ask('atproto account:email?action=*', 'account', ...acct('email'))
ask('atproto account:repo', 'account', ...acct('repo'))
ask('atproto account:repo?action=manage', 'account', ...acct('repo'), ...acct('email'))
ask('atproto account:status?action=manage', 'account', ...acct('status'))
ask('atproto account:*?action=manage', 'account', ...acct('email'))
ask('atproto transition:email', 'account', ...acct('email'), ...acct('repo', 'read'), ...acct('status', 'read'))
ask('atproto transition:generic', 'account', ...acct('email'), ...acct('repo'), ...acct('status'))
ask('atproto transition:generic transition:email', 'account', ...acct('email'))

const id = (...a) => a.map((attr) => ({ attr }))
ask('atproto', 'identity', ...id('handle', '*'))
ask('atproto identity:handle', 'identity', ...id('handle', '*'))
ask('atproto identity:*', 'identity', ...id('handle', '*'))
ask('atproto identity:handle?action=manage', 'identity', ...id('handle'))
ask('atproto transition:generic', 'identity', ...id('handle', '*'))
ask('atproto transition:generic transition:email transition:chat.bsky', 'identity', ...id('handle', '*'))
ask('atproto account:email?action=manage account:repo?action=manage account:status?action=manage', 'identity', ...id('handle', '*'))

const D = PLC, ROOM = 'net.example.rooms', MSG = 'net.example.message'
const sp = (o) => ({ spaceType: ROOM, authority: D, skey: 'self', ...o })
ask('atproto transition:generic', 'space', sp({ action: 'read' }), sp({ action: 'create', collection: MSG }))
ask('atproto space:net.example.rooms', 'space', sp({ action: 'read' }))
ask(`atproto space:net.example.rooms?authority=${D}&skey=self&collection=net.example.message`, 'space', sp({ action: 'read' }), sp({ action: 'read_self' }), sp({ action: 'create', collection: MSG }), sp({ action: 'create', collection: 'net.example.other' }), sp({ skey: 'other', action: 'read' }), sp({ authority: 'did:web:other.example', action: 'read' }), sp({ spaceType: 'net.example.forum', action: 'read' }), sp({ manage: 'create' }))
ask(`atproto space:net.example.rooms?authority=${D}`, 'space', sp({ action: 'read' }), sp({ action: 'create', collection: MSG }))
ask('atproto space:*?authority=*&collection=*&manage=create', 'space', sp({ action: 'read' }), sp({ action: 'delete', collection: MSG }), sp({ manage: 'create' }), sp({ manage: 'delete' }))
ask(`atproto space:net.example.rooms?authority=${D}&action=read_self`, 'space', sp({ action: 'read' }), sp({ action: 'read_self' }))

// ── 4. permission sets ───────────────────────────────────────────────────────
const p = (o) => ({ type: 'permission', ...o })
const set = (...permissions) => ({ type: 'permission-set', permissions })
const includes = []
const expand = (note, include, permissionSet) => {
  const scope = IncludeScope.fromString(include)
  const r = attempt(() => [...scope.toScopes(permissionSet)])
  includes.push({ note, include, permissionSet, scopes: r.value ?? null, ...(r.throws ? { reference_throws: r.throws } : {}) })
}
const X = 'include:com.example.authBasic', XA = `${X}?aud=did:web:api.example.com%23svc`
expand('repo under the authority', X, set(p({ resource: 'repo', collection: ['com.example.post'] })))
expand('two collections, sorted', X, set(p({ resource: 'repo', collection: ['com.example.post', 'com.example.like'], action: ['delete', 'create'] })))
expand('deeper namespace is allowed', X, set(p({ resource: 'repo', collection: ['com.example.a.b.c'] })))
expand('sibling authority is dropped', X, set(p({ resource: 'repo', collection: ['com.examples.post'] })))
expand('foreign authority is dropped', X, set(p({ resource: 'repo', collection: ['app.bsky.feed.post'] })))
expand('one outsider drops the whole entry, not the others', X, set(p({ resource: 'repo', collection: ['com.example.post', 'app.bsky.feed.post'] }), p({ resource: 'repo', collection: ['com.example.like'] })))
expand('set deeper than the collection', 'include:com.example.feed.authBasic', set(p({ resource: 'repo', collection: ['com.example.post'] }), p({ resource: 'repo', collection: ['com.example.feed.post'] })))
expand('case matters', X, set(p({ resource: 'repo', collection: ['com.Example.post'] })))
expand('wildcard collection is dropped', X, set(p({ resource: 'repo', collection: ['*'] })))
expand('string where an array is needed', X, set(p({ resource: 'repo', collection: 'com.example.post' })))
expand('empty collection list', X, set(p({ resource: 'repo', collection: [] })))
expand('missing collection', X, set(p({ resource: 'repo' })))
expand('empty action list', X, set(p({ resource: 'repo', collection: ['com.example.post'], action: [] })))
expand('unknown action', X, set(p({ resource: 'repo', collection: ['com.example.post'], action: ['create', 'nuke'] })))
expand('unknown key drops the entry', X, set(p({ resource: 'repo', collection: ['com.example.post'], description: 'x' })))
expand('blob is ignored', X, set(p({ resource: 'blob', accept: ['image/*'] })))
expand('account is ignored', X, set(p({ resource: 'account', attr: 'email' })))
expand('identity is ignored', X, set(p({ resource: 'identity', attr: '*' })))
expand('unknown resource is ignored', X, set(p({ resource: 'future', thing: ['x'] }), p({ resource: 'repo', collection: ['com.example.post'] })))
expand('nested include is ignored', X, set(p({ resource: 'include', nsid: 'com.example.other' })))
expand('empty set', X, set())
expand('rpc aud *', X, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], aud: '*' })))
expand('rpc aud * with include aud', XA, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], aud: '*' })))
expand('rpc fixed aud is dropped', X, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], aud: 'did:web:api.example.com#svc' })))
expand('rpc fixed aud is dropped even when equal to include aud', XA, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], aud: 'did:web:api.example.com#svc' })))
expand('inheritAud with include aud', XA, set(p({ resource: 'rpc', lxm: ['com.example.getThing', 'com.example.aaa'], inheritAud: true })))
expand('inheritAud without include aud is dropped', X, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], inheritAud: true })))
expand('inheritAud false is dropped', XA, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], inheritAud: false })))
expand('inheritAud "true" string is dropped', XA, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], inheritAud: 'true' })))
expand('inheritAud and aud * is dropped', XA, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], inheritAud: true, aud: '*' })))
expand('inheritAud false with aud * is dropped', XA, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], inheritAud: false, aud: '*' })))
expand('rpc without aud or inheritAud is dropped', XA, set(p({ resource: 'rpc', lxm: ['com.example.getThing'] })))
expand('rpc lxm * is dropped', XA, set(p({ resource: 'rpc', lxm: ['*'], inheritAud: true })))
expand('rpc lxm * aud * is dropped', XA, set(p({ resource: 'rpc', lxm: ['*'], aud: '*' })))
expand('rpc foreign lxm is dropped', XA, set(p({ resource: 'rpc', lxm: ['com.example.getThing', 'app.bsky.feed.getTimeline'], inheritAud: true })))
expand('rpc empty lxm', XA, set(p({ resource: 'rpc', lxm: [], inheritAud: true })))
expand('include aud does not touch repo', XA, set(p({ resource: 'repo', collection: ['com.example.post'] })))
expand('order and duplicates are kept', XA, set(p({ resource: 'rpc', lxm: ['com.example.b'], inheritAud: true }), p({ resource: 'repo', collection: ['com.example.post'] }), p({ resource: 'repo', collection: ['com.example.post'] })))
expand('plc aud', `${X}?aud=${PLC}%23svc`, set(p({ resource: 'rpc', lxm: ['com.example.getThing'], inheritAud: true })))
expand('space with foreign collections', X, set(p({ resource: 'space', spaceType: 'com.example.rooms', collection: ['app.bsky.feed.post'] })))
expand('space of a foreign type is dropped', X, set(p({ resource: 'space', spaceType: 'net.other.rooms', collection: ['com.example.post'] })))
expand('space wildcard type is dropped', X, set(p({ resource: 'space', spaceType: '*' })))
expand('space with every key', X, set(p({ resource: 'space', spaceType: 'com.example.rooms', authority: '*', skey: 'self', action: ['read'], manage: ['create'] })))

// Expansion followed by questions, the way a token is issued and then used.
const setAsk = (include, permissionSet, resource, ...qs) => ask(['atproto', ...IncludeScope.fromString(include).toScopes(permissionSet)].join(' '), resource, ...qs)
const full = set(p({ resource: 'repo', collection: ['com.example.post'] }), p({ resource: 'repo', collection: ['app.bsky.feed.post'] }), p({ resource: 'rpc', lxm: ['com.example.getThing'], inheritAud: true }), p({ resource: 'rpc', lxm: ['com.example.anywhere'], aud: '*' }), p({ resource: 'account', attr: 'email', action: ['manage'] }), p({ resource: 'identity', attr: '*' }), p({ resource: 'blob', accept: ['*/*'] }))
setAsk(XA, full, 'repo', ...repo('com.example.post'), ...repo(POST, 'create'))
setAsk(XA, full, 'rpc', ...rpc('com.example.getThing', 'did:web:api.example.com#svc', 'did:web:api.example.com', 'did:web:other.example#svc'), ...rpc('com.example.anywhere', 'did:web:other.example#svc'), ...rpc('com.example.nope', 'did:web:api.example.com#svc'))
setAsk(XA, full, 'account', ...acct('email'))
setAsk(XA, full, 'identity', ...id('*'))
setAsk(XA, full, 'blob', ...mime('image/png'))
setAsk(X, full, 'rpc', ...rpc('com.example.getThing', 'did:web:api.example.com#svc'), ...rpc('com.example.anywhere', 'did:web:api.example.com#svc'))

const out = {
  about: 'Answers of the reference library. valid/normalized: isAtprotoOauthScope, normalizeAtprotoOauthScopeValue. allowed: ScopePermissionsTransition (what the reference PDS uses); allowed_without_transition: ScopePermissions. needed: scopeNeededFor(question), the scope named in ScopeMissingError. scopes "" means no scope at all. reference_throws marks a case where the library throws instead of answering; valid/allowed false is our reading of it.',
  library: { name: '@atproto/oauth-scopes', version },
  counts: { syntax: syntax.length, lists: lists.length, permissions: permissions.length, includes: includes.length },
  syntax, lists, permissions, includes
}
const rows = (a) => `[\n${a.map((r) => '    ' + JSON.stringify(r)).join(',\n')}\n  ]`
writeFileSync(`${VECTORS}scopes.json`, `{\n  "about": ${JSON.stringify(out.about)},\n  "library": ${JSON.stringify(out.library)},\n  "counts": ${JSON.stringify(out.counts)},\n  "syntax": ${rows(syntax)},\n  "lists": ${rows(lists)},\n  "permissions": ${rows(permissions)},\n  "includes": ${rows(includes)}\n}\n`)
console.log(out.counts, 'valid', syntax.filter((c) => c.valid).length, 'allowed', permissions.filter((c) => c.allowed).length)

// ── 5. permission sets as published ──────────────────────────────────────────
// Each with no aud, and with the one its own app would name, where one is known.
const SERVICE = { 'app.bsky': 'did:web:api.bsky.app#bsky_appview', 'chat.bsky': 'did:web:api.bsky.chat#bsky_chat', 'social.grain': 'did:web:grain.social#grain_appview' }
const cases = []
for (const file of readdirSync(`${VECTORS}permission-sets`).filter((f) => !f.startsWith('_')).sort()) {
  const { value } = JSON.parse(readFileSync(`${VECTORS}permission-sets/${file}`, 'utf8'))
  const { permissions } = value.defs.main
  const aud = SERVICE[value.id.split('.').slice(0, 2).join('.')]
  for (const query of aud ? ['', `?aud=${encodeURIComponent(aud)}`] : ['']) {
    const scope = `include:${value.id}${query}`
    const include = IncludeScope.fromString(scope)
    cases.push({ set: value.id, scope, normalized: include.toString(), permissionsInSet: permissions.length, scopes: include.toScopes({ permissions }) })
  }
}
const about = `IncludeScope.toScopes() of @atproto/oauth-scopes ${version} run on the real permission sets in this folder. Not from the spec text. Before issuing a token the provider also resolves authority=self to the DID and fills default space collections; that step is not applied here.`
writeFileSync(`${VECTORS}permission-sets/_expected-expansions.json`, `${JSON.stringify({ about, cases }, null, 1)}\n`)
console.log({ sets: cases.length })
