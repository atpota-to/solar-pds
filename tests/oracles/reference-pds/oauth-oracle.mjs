// Puts the same questions about OAuth to the reference PDS and to Solar PDS
// and compares what each says: the status, the error code and, where a
// client reads it, the header. Each case where the two differ is listed in
// `differs` with the reason, and it is a failure if one of those stops
// differing.
//
//   node oauth-oracle.mjs <oauth-standin program> <store.db> <did> <handle> <account password> <empty folder>
//
// Both believe they are https://pds.example.com. The client is one under
// development, so neither has anything to fetch. Test use only.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import crypto from 'node:crypto'
import http from 'node:http'
import path from 'node:path'
import readline from 'node:readline'
import { fileURLToPath } from 'node:url'

const [, , program, store, did, handle, password, folder] = process.argv
if (!folder) {
  console.error('usage: node oauth-oracle.mjs <oauth-standin> <store.db> <did> <handle> <account password> <empty folder>')
  process.exit(2)
}
const HOST = 'pds.example.com'
const ORIGIN = `https://${HOST}`
const here = path.dirname(fileURLToPath(import.meta.url))
const start = (command, args, env = {}) => {
  const child = spawn(command, args, { stdio: ['ignore', 'pipe', 'inherit'], env: { ...process.env, ...env } })
  process.on('exit', () => child.kill())
  return new Promise((resolve) => readline.createInterface({ input: child.stdout }).once('line', resolve))
}

// ── A client ──
const hash = (text) => crypto.createHash('sha256').update(text).digest('base64url')
const b64 = (value) => Buffer.from(JSON.stringify(value)).toString('base64url')
const form = (fields) => new URLSearchParams(fields).toString()
const makeKey = () => {
  const { publicKey, privateKey } = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' })
  const { x, y } = publicKey.export({ format: 'jwk' })
  return { privateKey, jwk: { kty: 'EC', crv: 'P-256', x, y } }
}
const thumbprint = ({ jwk }) => hash(JSON.stringify({ crv: jwk.crv, kty: jwk.kty, x: jwk.x, y: jwk.y }))
const SCOPE = 'atproto repo:app.bsky.feed.post?action=create blob:image/*'
const REDIRECT = 'http://127.0.0.1:8123/callback'
const CLIENT = `http://localhost?${form({ redirect_uri: 'http://127.0.0.1/callback', scope: SCOPE })}`
const VERIFIER = 'v'.repeat(43)

class Server {
  key = makeKey()
  other = makeKey()

  constructor(address) {
    this.address = new URL(address)
  }

  request(method, at, { headers = {}, body } = {}) {
    return new Promise((resolve, reject) => {
      const { hostname, port } = this.address
      const request = http.request({ hostname, port, method, path: at, headers: { host: HOST, ...headers } }, (answer) => {
        let text = ''
        answer.on('data', (piece) => (text += piece))
        answer.on('end', () => {
          if (answer.headers['dpop-nonce']) this.nonce = answer.headers['dpop-nonce']
          let json
          try {
            json = JSON.parse(text)
          } catch {}
          resolve({ status: answer.statusCode, headers: answer.headers, text, json })
        })
      })
      request.on('error', reject)
      request.end(body)
    })
  }

  // A proof for one request. Anything in `claims` or `header` goes in as it
  // is, and what is undefined is left out.
  proof(method, at, { key = this.key, claims = {}, header = {}, token } = {}) {
    const head = { typ: 'dpop+jwt', alg: 'ES256', jwk: key.jwk, ...header }
    const body = {
      jti: crypto.randomUUID(),
      htm: method,
      htu: ORIGIN + at,
      iat: Math.floor(Date.now() / 1000),
      nonce: this.nonce,
      ath: token && hash(token),
      ...claims,
    }
    const signed = `${b64(head)}.${b64(body)}`
    const signature = crypto.sign('sha256', Buffer.from(signed), { key: key.privateKey, dsaEncoding: 'ieee-p1363' })
    return `${signed}.${signature.toString('base64url')}`
  }

  post(at, fields, { proof, json, headers = {} } = {}) {
    const type = json ? 'application/json' : 'application/x-www-form-urlencoded'
    const dpop = proof === null ? {} : { dpop: typeof proof === 'string' ? proof : this.proof('POST', at, proof) }
    const body = typeof fields === 'string' ? fields : json ? JSON.stringify(fields) : form(fields)
    return this.request('POST', at, { headers: { 'content-type': type, ...dpop, ...headers }, body })
  }

  asking(more = {}) {
    const fields = {
      client_id: CLIENT,
      response_type: 'code',
      redirect_uri: REDIRECT,
      scope: SCOPE,
      state: 'st&1',
      code_challenge: hash(this.verifier ?? VERIFIER),
      code_challenge_method: 'S256',
      ...more,
    }
    for (const name of Object.keys(fields)) if (fields[name] === undefined) delete fields[name]
    return fields
  }

  push(more, options) {
    return this.post('/oauth/par', this.asking(more), options)
  }

  // A new request, approved: the code and what it is to be brought with.
  async code(more, options) {
    this.verifier = crypto.randomBytes(32).toString('base64url')
    const pushed = await this.push(more, options)
    assert.equal(pushed.status, 201, pushed.text)
    const to = await this.approve(pushed.json.request_uri)
    const answered = to.hash ? new URLSearchParams(to.hash.slice(1)) : to.searchParams
    return {
      to,
      fields: {
        client_id: CLIENT,
        grant_type: 'authorization_code',
        code: answered.get('code'),
        redirect_uri: REDIRECT,
        code_verifier: this.verifier,
      },
    }
  }

  async tokens(more) {
    const { fields } = await this.code(more)
    const answer = await this.post('/oauth/token', fields)
    assert.equal(answer.status, 200, answer.text)
    return answer.json
  }

  refresh(token, options) {
    return this.post('/oauth/token', { client_id: CLIENT, grant_type: 'refresh_token', refresh_token: token }, options)
  }

  use(token, { scheme = 'DPoP', method = 'GET', at = '/xrpc/com.atproto.server.getSession', proof, body, headers = {} } = {}) {
    const dpop = proof === null ? {} : { dpop: typeof proof === 'string' ? proof : this.proof(method, at.split('?')[0], { token, ...proof }) }
    return this.request(method, at, { headers: { authorization: `${scheme} ${token}`, ...dpop, ...headers }, body })
  }
}

// ── The reference, whose page is an app of its own that asks an API ──
class Reference extends Server {
  static async start() {
    const line = await start(process.execPath, [path.join(here, 'run.mjs'), folder], { ORACLE_HOSTNAME: HOST })
    const server = new Reference(line.split(' ').pop().replace('localhost', '127.0.0.1'))
    server.password = 'a long password'
    const made = await server.request('POST', '/xrpc/com.atproto.server.createAccount', {
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ handle: 'alice.test', email: 'alice@example.com', password: server.password }),
    })
    assert.equal(made.status, 200, made.text)
    server.did = made.json.did
    server.handle = made.json.handle
    return server
  }

  async approve(uri) {
    const page = `/oauth/authorize?${form({ client_id: CLIENT, request_uri: uri })}`
    const jar = {}
    const ask = async (method, at, headers, body) => {
      const cookie = Object.entries(jar).map(([name, value]) => `${name}=${value}`)
      const answer = await this.request(method, at, {
        headers: { 'user-agent': 'Mozilla/5.0', ...headers, ...(cookie.length ? { cookie: cookie.join('; ') } : {}) },
        body: body && JSON.stringify(body),
      })
      for (const one of answer.headers['set-cookie'] ?? []) {
        const [pair] = one.split(';')
        jar[pair.slice(0, pair.indexOf('='))] = pair.slice(pair.indexOf('=') + 1)
      }
      return answer
    }
    const opening = { 'sec-fetch-site': 'cross-site', 'sec-fetch-mode': 'navigate', 'sec-fetch-dest': 'document' }
    await ask('GET', page, opening)
    const api = async (name, body, more = {}) => {
      const answer = await ask(
        'POST',
        `/@atproto/oauth-provider/~api${name}`,
        {
          'content-type': 'application/json',
          'sec-fetch-site': 'same-origin',
          'sec-fetch-mode': 'same-origin',
          'sec-fetch-dest': 'empty',
          origin: ORIGIN,
          referer: ORIGIN + page,
          'x-csrf-token': jar['csrf-token'],
          ...more,
        },
        body,
      )
      assert.equal(answer.status, 200, answer.text)
      return answer.json
    }
    const signedIn = await api('/sign-in', { locale: 'en', identifier: this.handle, password: this.password, remember: false })
    const agreed = await api('/consent', { did: this.did }, { authorization: `Bearer ${signedIn.ephemeralToken}` })
    const on = new URL(agreed.url)
    const back = await ask('GET', on.pathname + on.search, { ...opening, 'sec-fetch-site': 'same-origin', referer: ORIGIN + page })
    return new URL(back.headers.location)
  }
}

// ── Ours, whose page is a form ──
class Solar extends Server {
  static async start() {
    const line = await start(program, [store, HOST, 'http://127.0.0.1:9'])
    const server = new Solar(`http://${line.split(' ').pop()}`)
    return Object.assign(server, { did, handle, password })
  }

  async approve(uri) {
    const page = await this.request('GET', `/oauth/authorize?${form({ client_id: CLIENT, request_uri: uri })}`)
    assert.equal(page.status, 200, page.text)
    const shown = /name="shown" value="([^"]*)"/.exec(page.text)?.[1]
    const back = await this.request('POST', '/oauth/authorize', {
      headers: { 'content-type': 'application/x-www-form-urlencoded', origin: ORIGIN, 'sec-fetch-site': 'same-origin' },
      body: form({ client_id: CLIENT, request_uri: uri, handle: this.handle, password: this.password, shown: shown ?? '', action: 'allow' }),
    })
    assert.equal(back.status, 303, back.text)
    return new URL(back.headers.location)
  }
}

// ── The questions ──
// Each gives back an answer, or a list of things to compare.
const questions = {
  // Pushing a request.
  'a good request': (s) => s.push(),
  'a good request as JSON': (s) => s.push({}, { json: true }),
  'a request with no proof': (s) => s.push({}, { proof: null }),
  'a proof with no nonce': (s) => s.push({}, { proof: { claims: { nonce: undefined } } }),
  'a proof with a made-up nonce': (s) => s.push({}, { proof: { claims: { nonce: 'x' } } }),
  'a proof for another method': (s) => s.push({}, { proof: { claims: { htm: 'GET' } } }),
  'a proof for another address': (s) => s.push({}, { proof: { claims: { htu: `${ORIGIN}/oauth/token` } } }),
  'a proof with no name': (s) => s.push({}, { proof: { claims: { jti: undefined } } }),
  'a proof of another type': (s) => s.push({}, { proof: { header: { typ: 'jwt' } } }),
  'a proof that names a token': (s) => s.push({}, { proof: { claims: { ath: hash('x') } } }),
  'a proof that is none': (s) => s.push({}, { proof: 'nonsense' }),
  'a proof signed by another key': (s) => s.push({}, { proof: { header: { jwk: s.other.jwk } } }),
  'the key named, and its proof': (s) => s.push({ dpop_jkt: thumbprint(s.key) }),
  'the key named, and the proof of another': (s) => s.push({ dpop_jkt: thumbprint(s.other) }),
  'no client': (s) => s.push({ client_id: undefined }),
  'a client that is none': (s) => s.push({ client_id: 'x' }),
  'another client under development, without a list': (s) => s.push({ client_id: 'http://localhost', redirect_uri: 'http://127.0.0.1/', scope: 'atproto' }),
  'no response type': (s) => s.push({ response_type: undefined }),
  'response type token': (s) => s.push({ response_type: 'token' }),
  'no challenge': (s) => s.push({ code_challenge: undefined, code_challenge_method: undefined }),
  'a plain challenge': (s) => s.push({ code_challenge_method: 'plain' }),
  'a short challenge': (s) => s.push({ code_challenge: 'abc' }),
  'no scope': (s) => s.push({ scope: undefined }),
  'a scope without atproto': (s) => s.push({ scope: 'blob:image/*' }),
  'a scope the client does not list': (s) => s.push({ scope: 'atproto transition:generic' }),
  'no redirect': (s) => s.push({ redirect_uri: undefined }),
  'another redirect': (s) => s.push({ redirect_uri: 'http://127.0.0.1:8123/elsewhere' }),
  'a redirect to a name': (s) => s.push({ redirect_uri: 'http://localhost:8123/callback' }),
  'no state': (s) => s.push({ state: undefined }),
  'a hint that is no name': (s) => s.push({ login_hint: '???' }),
  'prompt none': (s) => s.push({ prompt: 'none' }),
  'a prompt that is none': (s) => s.push({ prompt: 'sometimes' }),
  'a parameter nobody knows': (s) => s.push({ colour: 'blue' }),
  'a request inside a request': (s) => s.push({ request_uri: 'urn:ietf:params:oauth:request_uri:req-x' }),
  'a request object': (s) => s.push({ request: 'x.y.z' }),
  'a body of another type': (s) => s.post('/oauth/par', 'x', { headers: { 'content-type': 'text/plain' } }),
  'JSON that is none': (s) => s.post('/oauth/par', '{', { json: true }),

  // Codes.
  'a code': async (s) => {
    const { to, fields } = await s.code()
    const answer = await s.post('/oauth/token', fields)
    const { access_token, refresh_token, expires_in, sub, ...rest } = answer.json
    return [answer.status, rest, typeof access_token, typeof refresh_token, sub === s.did, to.searchParams.get('iss'), to.searchParams.get('state'), [...to.searchParams.keys()].sort()]
  },
  'the answer after the #': async (s) => {
    const { to } = await s.code({ response_mode: 'fragment' })
    return [to.search, [...new URLSearchParams(to.hash.slice(1)).keys()].sort()]
  },
  'nothing at all': (s) => s.post('/oauth/token', {}),
  'another grant': (s) => s.post('/oauth/token', { client_id: CLIENT, grant_type: 'password' }),
  'a code that is none': (s) => s.post('/oauth/token', { client_id: CLIENT, grant_type: 'authorization_code', code: 'x', redirect_uri: REDIRECT, code_verifier: VERIFIER }),
  'no proof with a code': async (s) => s.post('/oauth/token', (await s.code()).fields, { proof: null }),
  'no nonce with a code': async (s) => s.post('/oauth/token', (await s.code()).fields, { proof: { claims: { nonce: undefined } } }),
  'another key with a code': async (s) => s.post('/oauth/token', (await s.code()).fields, { proof: { key: s.other } }),
  'the key first seen with the code': async (s) => (await s.post('/oauth/token', (await s.code({}, { proof: null })).fields)).status,
  'another verifier': async (s) => s.post('/oauth/token', { ...(await s.code()).fields, code_verifier: VERIFIER }),
  'a verifier that is too short': async (s) => s.post('/oauth/token', { ...(await s.code()).fields, code_verifier: 'x' }),
  'no verifier': async (s) => {
    const { code_verifier, ...fields } = (await s.code()).fields
    return s.post('/oauth/token', fields)
  },
  'another redirect with a code': async (s) => s.post('/oauth/token', { ...(await s.code()).fields, redirect_uri: 'http://127.0.0.1:9/callback' }),
  'the right one after a wrong one': async (s) => {
    const { fields } = await s.code()
    await s.post('/oauth/token', { ...fields, code_verifier: VERIFIER })
    return s.post('/oauth/token', fields)
  },
  'a code twice': async (s) => {
    const { fields } = await s.code()
    const first = (await s.post('/oauth/token', fields)).json
    const again = await s.post('/oauth/token', fields)
    const after = await s.use(first.access_token)
    return [again.status, again.json.error, after.status, after.json.error]
  },

  // Refreshing.
  'a refresh': async (s) => {
    const { refresh_token } = await s.tokens()
    const { status, json } = await s.refresh(refresh_token)
    return [status, json.token_type, json.scope, json.sub === s.did, json.refresh_token !== refresh_token]
  },
  'a refresh token that is none': (s) => s.refresh('x'),
  'a refresh with no token': (s) => s.post('/oauth/token', { client_id: CLIENT, grant_type: 'refresh_token' }),
  'a refresh with another key': async (s) => {
    const { access_token, refresh_token } = await s.tokens()
    const answer = await s.refresh(refresh_token, { proof: { key: s.other } })
    return [answer.status, answer.json.error, (await s.use(access_token)).status]
  },
  'a refresh as another client': async (s) => {
    const { refresh_token } = await s.tokens()
    return s.post('/oauth/token', { client_id: 'http://localhost', grant_type: 'refresh_token', refresh_token })
  },
  // Nine behind is more than a request can be that was only late.
  'an old refresh token, long after': (s) => old(s, 9),
  'an old refresh token that two others went past': (s) => old(s, 2),
  'the same refresh token twice at once': async (s) => {
    const { refresh_token } = await s.tokens()
    const both = await Promise.all([s.refresh(refresh_token), s.refresh(refresh_token)])
    return both.map((one) => one.status).sort()
  },
  'the access token from before a refresh': async (s) => {
    const { access_token, refresh_token } = await s.tokens()
    await s.refresh(refresh_token)
    return s.use(access_token)
  },

  // Signing out.
  'signing out with the refresh token': async (s) => {
    const { access_token, refresh_token } = await s.tokens()
    const answer = await s.post('/oauth/revoke', { client_id: CLIENT, token: refresh_token })
    const after = await s.use(access_token)
    return [answer.status, answer.json, after.status, after.json.error, (await s.refresh(refresh_token)).json.error]
  },
  'signing out with the access token': async (s) => {
    const { access_token } = await s.tokens()
    const answer = await s.post('/oauth/revoke', { client_id: CLIENT, token: access_token })
    return [answer.status, (await s.use(access_token)).status]
  },
  'signing out with a token that is none': (s) => s.post('/oauth/revoke', { client_id: CLIENT, token: 'x' }),
  'signing out with no token': (s) => s.post('/oauth/revoke', { client_id: CLIENT }),
  'signing out with no proof': async (s) => {
    const { access_token, refresh_token } = await s.tokens()
    const answer = await s.post('/oauth/revoke', { client_id: CLIENT, token: refresh_token }, { proof: null })
    return [answer.status, (await s.use(access_token)).status]
  },

  // Using a token.
  'a call': async (s) => {
    const { access_token } = await s.tokens()
    const answer = await s.use(access_token)
    return [answer.status, answer.json.did === s.did, Object.keys(answer.json).includes('email')]
  },
  'a call with no nonce': async (s) => s.use((await s.tokens()).access_token, { proof: { claims: { nonce: undefined } } }),
  'a call with no proof': async (s) => s.use((await s.tokens()).access_token, { proof: null }),
  'a call with another key': async (s) => s.use((await s.tokens()).access_token, { proof: { key: s.other } }),
  'a call whose proof names no token': async (s) => s.use((await s.tokens()).access_token, { proof: { claims: { ath: undefined } } }),
  'a call whose proof names another': async (s) => s.use((await s.tokens()).access_token, { proof: { claims: { ath: hash('x') } } }),
  'a call with a proof used before': async (s) => {
    const { access_token } = await s.tokens()
    const proof = s.proof('GET', '/xrpc/com.atproto.server.getSession', { token: access_token })
    await s.use(access_token, { proof })
    return s.use(access_token, { proof })
  },
  'a call as Bearer': async (s) => s.use((await s.tokens()).access_token, { scheme: 'Bearer' }),
  'a call with a token that is none': (s) => s.use('x.y.z'),
  'a call with a spoiled token': async (s) => s.use(`${(await s.tokens()).access_token.slice(0, -4)}AAAA`),
  'a post': async (s) => write(s, 'createRecord', 'app.bsky.feed.post'),
  'a post into another collection': async (s) => write(s, 'createRecord', 'app.bsky.feed.like'),
  'a post put, which needs more': async (s) => write(s, 'putRecord', 'app.bsky.feed.post', { rkey: '3jzfcijpj2z2a' }),
  'a post taken away': async (s) => write(s, 'deleteRecord', 'app.bsky.feed.post', { rkey: '3jzfcijpj2z2a' }),
  'an image': async (s) => upload(s, 'image/png'),
  'a video': async (s) => upload(s, 'video/mp4'),
  'an app password': async (s) => call(s, 'com.atproto.server.createAppPassword', { name: 'more' }),
  'the app passwords': async (s) => s.use((await s.tokens()).access_token, { at: '/xrpc/com.atproto.server.listAppPasswords' }),
  'an app password taken away': async (s) => call(s, 'com.atproto.server.revokeAppPassword', { name: 'more' }),
  'a token for a service': async (s) => s.use((await s.tokens()).access_token, { at: '/xrpc/com.atproto.server.getServiceAuth?aud=did:web:example.com&lxm=com.example.x' }),
  'a list anyone may have': async (s) => {
    const answer = await s.use((await s.tokens()).access_token, { at: `/xrpc/com.atproto.repo.listRecords?repo=${s.did}&collection=app.bsky.feed.like` })
    return answer.status
  },
}
const old = async (s, behind) => {
  const first = await s.tokens()
  let last = first
  for (let n = 0; n < behind; n++) last = (await s.refresh(last.refresh_token)).json
  const again = await s.refresh(first.refresh_token)
  return [again.status, again.json.error, (await s.use(last.access_token)).status, (await s.refresh(last.refresh_token)).json.error]
}
const call = async (s, name, body) =>
  s.use((await s.tokens()).access_token, {
    method: 'POST',
    at: `/xrpc/${name}`,
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
const write = async (s, name, collection, more = {}) => {
  const record = { $type: collection, text: 'x', createdAt: new Date().toISOString() }
  const answer = await call(s, `com.atproto.repo.${name}`, { repo: s.did, collection, ...(name === 'deleteRecord' ? {} : { record }), ...more })
  return answer.status === 200 ? 200 : answer
}
const upload = async (s, type) => {
  const answer = await s.use((await s.tokens()).access_token, {
    method: 'POST',
    at: '/xrpc/com.atproto.repo.uploadBlob',
    headers: { 'content-type': type },
    body: 'not really one',
  })
  return answer.status === 200 ? 200 : answer
}

// What of an answer a client goes by.
const told = (answer) => {
  if (typeof answer !== 'object' || Array.isArray(answer)) return answer
  const authenticate = answer.headers['www-authenticate']
  return [
    answer.status,
    answer.json?.error ?? null,
    authenticate ? authenticate.replace(/algs="[^"]*"/, 'algs').replace(/, error_description="[^"]*"/, '') : null,
  ]
}

// ── Where they differ, and why ──
const differs = {
  'the key named, and the proof of another': 'no token is at fault, so it is not called one',
  'a short challenge': 'no verifier can have made it, so it is refused before the person is asked',
  'no redirect': 'the profile asks for it; the reference takes the only one the client has',
  'response type token':
    'the name RFC 6749 has for it; the reference looks first at what the client lists, and says only that the request is wrong',
  'a request inside a request': 'RFC 9126 says it must not be there; the reference passes over it',
  'a request object': 'refused, where the reference passes over it and what it says',
  // A client drops its session at an invalid_grant, so here that is said
  // only of a code or a token that is no good.
  'nothing at all': 'a parameter is missing',
  'another grant': 'the grant is not one of ours',
  'no verifier': 'a parameter is missing',
  'a refresh with no token': 'a parameter is missing',
  'a refresh with another key': 'whoever has only the token cannot end the session; the reference ends it',
  'an old refresh token that two others went past':
    'it may have been late on its way, so for a minute it is told to come later; the reference ends the session',
  'the same refresh token twice at once': 'both get the same answer; the reference fails at one of them',
  'the access token from before a refresh': 'good until it expires, or its session ends',
  'signing out with no proof': 'the token is enough to end the session; the reference says yes and does not',
  'an app password': 'made with a command here, whoever asks, and the answer says so; the reference says no to OAuth',
}

const reference = await Reference.start()
const solar = await Solar.start()
// A nonce to begin with, for both.
for (const one of [reference, solar]) await one.push({}, { proof: { claims: { nonce: undefined } } })

let same = 0
const problems = []
const first = process.env.ORACLE_ONLY
for (const [name, ask] of Object.entries(questions)) {
  if (first && !name.includes(first)) continue
  const answers = []
  for (const one of [reference, solar]) {
    answers.push(await ask(one).then(told, (err) => `failed: ${String(err.message).slice(0, 300)}`))
  }
  const [theirs, ours] = answers.map((one) => JSON.stringify(one))
  if (theirs === ours) {
    if (differs[name]) problems.push(`${name}: listed as different, and is not: ${ours}`)
    same++
  } else if (!differs[name]) {
    problems.push(`${name}:\n    reference ${theirs}\n    ours      ${ours}`)
  }
}
for (const name of Object.keys(differs)) if (!questions[name]) problems.push(`${name}: listed as different, and never asked`)
if (problems.length) {
  console.error(problems.join('\n'))
  process.exit(1)
}
console.log(`OAuth beside the reference PDS: ${same} answers of ${Object.keys(questions).length} the same, and ${Object.keys(differs).length} different as listed`)
process.exit(0)
