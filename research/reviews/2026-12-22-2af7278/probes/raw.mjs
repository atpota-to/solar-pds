// A small app of its own, speaking to the server directly.
import crypto from 'node:crypto'
export const ORIGIN = 'https://pds.test'
const b64 = (x) => Buffer.from(x).toString('base64url')
export const sha = (t) => crypto.createHash('sha256').update(t).digest('base64url')
export class App {
  constructor(from) {
    Object.assign(this, from ?? {})
    this.key ??= crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' })
    this.redirect = 'http://127.0.0.1:8080/callback'
    this.scope = 'atproto repo:app.bsky.feed.post'
    this.id = `http://localhost?${new URLSearchParams({ scope: this.scope, redirect_uri: this.redirect })}`
    this.nonce = undefined
  }
  proof(method, url, access) {
    const { crv, kty, x, y } = this.key.publicKey.export({ format: 'jwk' })
    const claims = { jti: crypto.randomUUID(), htm: method, htu: url.split('?')[0], iat: Math.floor(Date.now() / 1000), nonce: this.nonce, ...(access ? { ath: sha(access) } : {}) }
    const text = `${b64(JSON.stringify({ typ: 'dpop+jwt', alg: 'ES256', jwk: { crv, kty, x, y } }))}.${b64(JSON.stringify(claims))}`
    return `${text}.${crypto.sign('sha256', Buffer.from(text), { key: this.key.privateKey, dsaEncoding: 'ieee-p1363' }).toString('base64url')}`
  }
  async ask(base, method, path, { fields, json, access } = {}) {
    for (let again = false; ; again = true) {
      const headers = { dpop: this.proof(method, ORIGIN + path, access) }
      if (access) headers.authorization = `DPoP ${access}`
      if (fields) headers['content-type'] = 'application/x-www-form-urlencoded'
      if (json) headers['content-type'] = 'application/json'
      const a = await fetch(base + path, { method, headers, redirect: 'manual', body: fields ? new URLSearchParams({ client_id: this.id, ...fields }) : json ? JSON.stringify(json) : undefined })
      this.nonce = a.headers.get('dpop-nonce') ?? this.nonce
      const body = await a.json().catch(() => ({}))
      if (body.error === 'use_dpop_nonce' && !again) continue
      return { status: a.status, body }
    }
  }
  async push(base) {
    this.verifier = crypto.randomBytes(32).toString('base64url')
    return this.ask(base, 'POST', '/oauth/par', { fields: { response_type: 'code', redirect_uri: this.redirect, scope: this.scope, state: 's', code_challenge: sha(this.verifier), code_challenge_method: 'S256' } })
  }
  async page(base, requestUri) {
    const html = await (await fetch(`${base}/oauth/authorize?${new URLSearchParams({ client_id: this.id, request_uri: requestUri })}`)).text()
    const form = new URLSearchParams()
    for (const [tag] of html.matchAll(/<input\b[^>]*>/g)) {
      const name = /\bname="([^"]*)"/.exec(tag)?.[1]
      if (name) form.set(name, (/\bvalue="([^"]*)"/.exec(tag)?.[1] ?? '').replaceAll('&amp;', '&').replaceAll('&quot;', '"'))
    }
    return form
  }
  async allow(base, form, handle, password) {
    form.set('handle', handle); form.set('password', password); form.set('action', 'allow')
    const a = await fetch(`${base}/oauth/authorize`, { method: 'POST', redirect: 'manual', headers: { origin: ORIGIN, 'sec-fetch-site': 'same-origin' }, body: form })
    const to = a.headers.get('location')
    return { status: a.status, code: to && new URL(to).searchParams.get('code'), text: await a.text() }
  }
  exchange(base, code) {
    return this.ask(base, 'POST', '/oauth/token', { fields: { grant_type: 'authorization_code', code, redirect_uri: this.redirect, code_verifier: this.verifier } })
  }
  refresh(base, token) { return this.ask(base, 'POST', '/oauth/token', { fields: { grant_type: 'refresh_token', refresh_token: token } }) }
  revoke(base, token) { return this.ask(base, 'POST', '/oauth/revoke', { fields: { token } }) }
}
