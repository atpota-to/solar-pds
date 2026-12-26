// The two servers that are asked, each of them the reference PDS or Solar
// PDS, and the ways into them. Test use only.
import assert from 'node:assert/strict'
import { execFile, spawn } from 'node:child_process'
import http from 'node:http'
import readline from 'node:readline'
import { promisify } from 'node:util'
import { PATIENCE, sleep, world } from './scene.mjs'
import { NodeOAuthClient } from '@atproto/oauth-client-node'

const run = promisify(execFile)

// An answer, however it was asked for.
const told = (status, headers, bytes) => {
  const text = bytes.toString('utf8')
  let json
  try {
    json = JSON.parse(text)
  } catch {}
  return { status, headers, bytes, text, json }
}

const path = (nsid, query = {}) => {
  const search = new URLSearchParams()
  for (const [name, value] of Object.entries(query)) {
    for (const one of Array.isArray(value) ? value : [value]) if (one !== undefined) search.append(name, String(one))
  }
  return `/xrpc/${nsid}${search.size ? `?${search}` : ''}`
}

const packed = ({ json, body, type }) => {
  if (json !== undefined) return [Buffer.from(JSON.stringify(json)), { 'content-type': 'application/json' }]
  return [body, body === undefined ? {} : { 'content-type': type ?? 'application/octet-stream' }]
}

// A scope for spaces with what it says in the order the reference writes it,
// which means nothing.
const SAYS = ['authority', 'skey', 'collection', 'action', 'manage']
const inOrder = (scope) => {
  const [what, said] = scope.split('?')
  if (!what.startsWith('space:') || !said) return scope
  const place = (one) => SAYS.indexOf(one.split('=')[0])
  return `${what}?${said.split('&').sort((x, y) => place(x) - place(y)).join('&')}`
}

// The network whoever asks is in, as a proxy in front would name it. A server
// may allow each only so many look-ups in five minutes, and a run is many
// people's work done from one machine, so every chapter has one of its own.
let network = 0
export const elsewhere = () => {
  network += 1
}

class Server {
  constructor(name, hostname) {
    Object.assign(this, { name, hostname, origin: `https://${hostname}` })
  }

  // Where its name leads, from the moment it runs there.
  goesBy(address) {
    Object.assign(this, { address: new URL(address), began: performance.now() })
    world.names.set(this.hostname, address)
  }

  // Waits until it has run for so many seconds, which it counts itself by a
  // stopwatch that the test does not move.
  async hasRunFor(seconds) {
    await sleep(Math.max(0, this.began + seconds * 1000 - performance.now()))
  }

  // One request as it is written here, with headers a client library would
  // not send, or not send twice.
  request(method, at, { headers = {}, body } = {}) {
    return new Promise((resolve, reject) => {
      const { hostname, port } = this.address
      const sent = { host: this.hostname, 'x-forwarded-for': `2001:db8:${network.toString(16)}::1`, ...headers }
      if (body !== undefined) sent['content-length'] = Buffer.byteLength(body)
      const request = http.request({ hostname, port, method, path: at, headers: sent, agent: false }, (answer) => {
        const pieces = []
        answer.on('data', (piece) => pieces.push(piece))
        answer.on('error', reject)
        answer.on('end', () => resolve(told(answer.statusCode, answer.headers, Buffer.concat(pieces))))
      })
      request.setTimeout(PATIENCE, () => request.destroy(new Error(`${this.name} gave no answer`)))
      request.on('error', reject)
      request.end(body)
    })
  }

  // A method, asked with nothing but the headers given.
  ask(method, nsid, { query, headers = {}, ...more } = {}) {
    const [body, typed] = packed(more)
    return this.request(method, path(nsid, query), { headers: { ...typed, ...headers }, body })
  }

  // While `work` runs, whoever asks for this server by its name gets what
  // `answer` says: a server that is away, or one that has lost its way.
  async away(answer, work) {
    world.names.set(this.hostname, answer)
    try {
      return await work()
    } finally {
      world.names.set(this.hostname, this.address.origin)
    }
  }

  // While `work` runs its machine is off: the program ends, and what stands
  // in front of it says so, as the tunnel of a machine at home does. Then it
  // starts again on what it kept.
  async asleep(work) {
    await this.windsDown?.()
    await this.stop()
    try {
      return await this.away(() => new Response('', { status: 530 }), work)
    } finally {
      this.goesBy(await this.begin())
      await this.wakes?.()
    }
  }

  // A session of any kind, as the reference's clients take one.
  sessionOf(person, kind, fetchHandler) {
    const session = {
      did: person.did,
      kind,
      server: this,
      fetchHandler,
      async ask(method, nsid, { query, headers = {}, ...more } = {}) {
        const [body, typed] = packed(more)
        const answer = await fetchHandler(path(nsid, query), { method, headers: { ...typed, ...headers }, body })
        return told(answer.status, Object.fromEntries(answer.headers), Buffer.from(await answer.arrayBuffer()))
      },
      get: (nsid, query, headers) => session.ask('GET', nsid, { query, headers }),
      post: (nsid, json, headers) => session.ask('POST', nsid, { json, headers }),
    }
    return session
  }

  bearer(person, kind, token) {
    return this.sessionOf(person, kind, (at, init = {}) => {
      const headers = new Headers(init.headers)
      headers.set('authorization', `Bearer ${token}`)
      return world.fetch(new URL(at, this.origin), { ...init, headers })
    })
  }

  // Nobody: the same shape as a session, with nothing to say who asks.
  nobody() {
    return this.sessionOf({}, 'none', (at, init) => world.fetch(new URL(at, this.origin), init))
  }

  async signIn(person, password, kind) {
    const answer = await this.ask('POST', 'com.atproto.server.createSession', {
      json: { identifier: person.did, password },
    })
    assert.equal(answer.status, 200, `${this.name}: signing in: ${answer.text}`)
    return this.bearer(person, kind, answer.json.accessJwt)
  }

  // Lets an app in, through the page: `client` says what it is. With
  // nothing but a scope it is one under development, whose name says all
  // there is to say of it.
  async letIn(person, scope, metadata, more = {}) {
    const redirect = metadata?.redirect_uris[0] ?? 'http://127.0.0.1:8123/callback'
    metadata ??= {
      client_id: `http://localhost?${new URLSearchParams({ redirect_uri: redirect, scope })}`,
      redirect_uris: [redirect],
      scope,
      response_types: ['code'],
      grant_types: ['authorization_code', 'refresh_token'],
      application_type: 'native',
      token_endpoint_auth_method: 'none',
      dpop_bound_access_tokens: true,
    }
    const kept = () => {
      const all = new Map()
      return {
        get: async (key) => all.get(key),
        set: async (key, value) => void all.set(key, value),
        del: async (key) => void all.delete(key),
      }
    }
    const client = new NodeOAuthClient({
      clientMetadata: metadata,
      fetch: world.fetch,
      safeFetch: world.fetch,
      handleResolver: { resolve: async () => null },
      requestLock: async (_, work) => work(),
      stateStore: kept(),
      sessionStore: kept(),
      ...more,
    })
    // Whether an app is refused where it asks, or by the page, which sends
    // it back with the reason, is one to it.
    let session
    try {
      const asking = new URL(await client.authorize(person.did, { scope }))
      const back = await this.approve(person, metadata.client_id, asking.searchParams.get('request_uri'))
      ;({ session } = await client.callback(back.hash ? new URLSearchParams(back.hash.slice(1)) : back.searchParams))
    } catch (error) {
      const name = error.error ?? error.params?.get('error')
      throw name ? Object.assign(new Error(error.errorDescription ?? error.params?.get('error_description') ?? error.message), { name: 'Refused', error: name }) : error
    }
    const made = this.sessionOf(person, 'OAuth', (at, init) => session.fetchHandler(at, init))
    made.granted = async () => (await session.getTokenInfo(false)).scope.split(' ').map(inOrder).sort()
    made.client = client
    return made
  }
}

// ── The reference PDS, which runs inside this program ──
class Reference extends Server {
  kind = 'reference'

  static async start(name, { folder, directory }) {
    const hostname = `pds.${name}.test`
    const server = Object.assign(new Reference(name, hostname), { folder: `${folder}/${name}`, directory })
    server.goesBy(await server.begin())
    return server
  }

  async begin() {
    const { startPds } = await import('../reference-pds/pds.mjs')
    const { hostname, name, folder, directory, secrets } = this
    const { address, ...started } = await startPds({ hostname, domain: `.${name}.test`, folder, directory, secrets })
    Object.assign(this, started)
    return address
  }

  async account(name) {
    const password = `the password of ${name}`
    const answer = await this.ask('POST', 'com.atproto.server.createAccount', {
      json: { handle: `${name}.${this.name}.test`, email: `${name}@example.com`, password },
    })
    assert.equal(answer.status, 200, answer.text)
    const { did, handle, accessJwt } = answer.json
    const person = { name, did, handle, password, server: this }
    person.whole = this.bearer(person, 'password', accessJwt)
    return person
  }

  async appPassword(person, name, privileged = false) {
    const answer = await person.whole.post('com.atproto.server.createAppPassword', { name, privileged })
    assert.equal(answer.status, 200, answer.text)
    return answer.json.password
  }

  async deactivate(person) {
    const answer = await person.whole.post('com.atproto.server.deactivateAccount', {})
    assert.equal(answer.status, 200, answer.text)
  }

  async activate(person) {
    const answer = await person.whole.post('com.atproto.server.activateAccount')
    assert.equal(answer.status, 200, answer.text)
  }

  // Its page is an app of its own, which asks an API.
  async approve(person, client, uri) {
    const page = `/oauth/authorize?${new URLSearchParams({ client_id: client, request_uri: uri })}`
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
    const first = await ask('GET', page, opening)
    if (first.headers.location) return new URL(first.headers.location)
    const api = async (name, body, more = {}) => {
      const answer = await ask(
        'POST',
        `/@atproto/oauth-provider/~api${name}`,
        {
          'content-type': 'application/json',
          'sec-fetch-site': 'same-origin',
          'sec-fetch-mode': 'same-origin',
          'sec-fetch-dest': 'empty',
          origin: this.origin,
          referer: this.origin + page,
          'x-csrf-token': jar['csrf-token'],
          ...more,
        },
        body,
      )
      assert.equal(answer.status, 200, `${name}: ${answer.text}`)
      return answer.json
    }
    const signedIn = await api('/sign-in', { locale: 'en', identifier: person.handle, password: person.password, remember: false })
    const agreed = await api('/consent', { did: person.did }, { authorization: `Bearer ${signedIn.ephemeralToken}` })
    const on = new URL(agreed.url)
    const back = await ask('GET', on.pathname + on.search, { ...opening, 'sec-fetch-site': 'same-origin', referer: this.origin + page })
    return new URL(back.headers.location)
  }

  async stop() {
    await this.pds.destroy()
  }
}

// ── Solar PDS, a program of its own ──
class Solar extends Server {
  kind = 'solar'

  // `programs` has the command line, the server (the example that asks a
  // stand-in for the internet) and the library that moves the clock.
  static async start(name, { folder, directory, standin, programs }) {
    const store = `${folder}/${name}.db`
    const hostname = `pds.${name}.test`
    // The store is made by the first account.
    await run(programs.solarpds, ['create-account', store, '--handle', `first.${name}.test`, '--hostname', hostname, '--plc', directory])
    const server = Object.assign(new Solar(name, hostname), { store, directory, standin, programs, clock: `${folder}/clock` })
    server.goesBy(await server.begin())
    return server
  }

  async begin() {
    const { name, store, hostname, standin, programs } = this
    const child = spawn(programs.server, [store, hostname, standin], {
      stdio: ['ignore', 'pipe', process.env.ORACLE_LOG ? 'inherit' : 'ignore'],
      env: { ...process.env, LD_PRELOAD: programs.clock, ORACLE_CLOCK: this.clock },
    })
    process.on('exit', () => child.kill())
    const line = await new Promise((resolve, reject) => {
      readline.createInterface({ input: child.stdout }).once('line', resolve)
      child.once('exit', (code) => reject(new Error(`${name}: the server ended with ${code} before it listened`)))
    })
    this.child = child
    return `http://${line.split(' ').pop()}`
  }

  // A token that is good once and was made in the second a server started in,
  // or before, it takes to be used, since it forgets what was. Clients come
  // by far more rarely than that; a run would begin with one.
  get settled() {
    return this.hasRunFor(2)
  }

  // What is said to it by whatever watches the battery, before the power goes
  // and once it is back.
  windsDown() {
    return this.command('wind-down', this.store)
  }

  async wakes() {
    await this.command('wake', this.store)
    await this.settled
  }

  // The command line, as the owner runs it, with the same time of day.
  async command(...args) {
    const env = { ...process.env, LD_PRELOAD: this.programs.clock, ORACLE_CLOCK: this.clock }
    const { stdout } = await run(this.programs.solarpds, args, { env, timeout: 6 * PATIENCE })
    return stdout
  }

  async account(name) {
    const handle = `${name}.${this.name}.test`
    const said = await this.command('create-account', this.store, '--handle', handle, '--hostname', this.hostname, '--plc', this.directory)
    const did = /did:plc:[a-z2-7]{24}/.exec(said)[0]
    const person = { name, did, handle, server: this }
    person.password = /^account password\b.*: (\S+)$/m.exec(await this.command('password', this.store, did))[1]
    return person
  }

  async appPassword(person, name, privileged = false) {
    const said = await this.command('app-password', this.store, person.did, 'create', name, ...(privileged ? ['--privileged'] : []))
    return /^(?:privileged )?app password\b.*: (\S+)$/m.exec(said)[1]
  }

  deactivate(person) {
    return this.command('deactivate', this.store, person.did)
  }

  activate(person) {
    return this.command('activate', this.store, person.did, '--plc', this.directory)
  }

  // Its page is a form.
  async approve(person, client, uri) {
    const asked = { client_id: client, request_uri: uri }
    const page = await this.request('GET', `/oauth/authorize?${new URLSearchParams(asked)}`)
    if (page.headers.location) return new URL(page.headers.location)
    assert.equal(page.status, 200, page.text)
    const plain = (text) =>
      text.replace(/&(amp|lt|gt|quot|#39|#x27);/g, (_, name) => ({ amp: '&', lt: '<', gt: '>', quot: '"' })[name] ?? "'")
    const form = new URLSearchParams(asked)
    for (const [tag] of page.text.matchAll(/<input\b[^>]*>/g)) {
      const name = /\bname="([^"]*)"/.exec(tag)?.[1]
      if (name) form.set(name, plain(/\bvalue="([^"]*)"/.exec(tag)?.[1] ?? ''))
    }
    for (const [name, value] of Object.entries({ handle: person.handle, password: person.password, action: 'allow' })) form.set(name, value)
    const back = await this.request('POST', '/oauth/authorize', {
      headers: { 'content-type': 'application/x-www-form-urlencoded', origin: this.origin, 'sec-fetch-site': 'same-origin' },
      body: form.toString(),
    })
    assert.equal(back.status, 303, back.text)
    return new URL(back.headers.location)
  }

  // The power goes, which is no farewell to the program.
  async stop() {
    const gone = new Promise((resolve) => this.child.once('exit', resolve))
    this.child.kill('SIGKILL')
    await gone
  }
}

export const KINDS = { reference: Reference, solar: Solar }
