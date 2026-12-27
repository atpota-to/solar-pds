// Signs in to Solar PDS in a real browser, Chromium, with the reference's
// own OAuth client for browsers, and does what a web app does after that.
//
//   node browser-oracle.mjs <oauth-standin program> <store.db> <did> <handle> <account password> <folder with key.pem, cert.pem and doc.json> [<folder for pictures>]
//
// A second app asks for spaces, and does there what a web app does, with the
// reference's client for them. That one is taken from the packages of
// ../spaces.
//
// The browser believes in https://pds.test, https://app.example.com and
// https://plc.directory. All three are `front()` below, on this machine,
// under a certificate made for the test, which the browser is told of by its
// fingerprint: every other certificate is judged as ever. What is sent for
// pds.test goes on to the server as it came, so the browser's own rules
// about other sites, forms, frames and headers all apply. Test use only.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import crypto from 'node:crypto'
import fs from 'node:fs'
import http from 'node:http'
import https from 'node:https'
import { createRequire } from 'node:module'
import net from 'node:net'
import path from 'node:path'
import readline from 'node:readline'
import { fileURLToPath } from 'node:url'
import esbuild from 'esbuild'
import { chromium } from 'playwright-core'
import { ASKED, DIARY, LEXICONS, NOTE, PHOTO, ROOM, SET } from '../spaces/album.mjs'
import { World } from './world.mjs'

const [, , program, store, did, handle, password, certificate, pictures] = process.argv
if (!certificate) {
  console.error(
    'usage: node browser-oracle.mjs <oauth-standin> <store.db> <did> <handle> <account password> <certificate folder> [<pictures folder>]',
  )
  process.exit(2)
}
const here = path.dirname(fileURLToPath(import.meta.url))
const checked = []
const check = (what) => checked.push(what)

const built = await esbuild.build({
  entryPoints: [path.join(here, 'browser-app.mjs')],
  bundle: true,
  format: 'esm',
  write: false,
  logLevel: 'error',
})
const script = built.outputFiles[0].text

const world = new World()
const child = spawn(program, [store, 'pds.test', await world.listen()], { stdio: ['ignore', 'pipe', 'inherit'] })
process.on('exit', () => child.kill())
const base = await new Promise((resolve) => {
  readline.createInterface({ input: child.stdout }).once('line', (line) => resolve(new URL(`http://${line.split(' ').pop()}`)))
})

const APP = 'https://app.example.com'
const publishes = (id, client_name, redirect_uris, scope) =>
  world.json(id, {
    client_id: id,
    client_name,
    client_uri: APP,
    redirect_uris,
    scope,
    response_types: ['code'],
    grant_types: ['authorization_code', 'refresh_token'],
    application_type: 'web',
    token_endpoint_auth_method: 'none',
    dpop_bound_access_tokens: true,
  })
publishes(`${APP}/client-metadata.json`, 'Postcards', [`${APP}/`, `${APP}/?mode=query`], 'atproto repo:app.bsky.feed.post')
publishes(`${APP}/album/client-metadata.json`, 'Albums', [`${APP}/album`], ASKED)
await world.publishAll(LEXICONS)
world.json(`https://plc.directory/${did}`, {
  '@context': ['https://www.w3.org/ns/did/v1'],
  ...JSON.parse(fs.readFileSync(path.join(certificate, 'doc.json'), 'utf8')),
})

// What the server was sent and said, for the checks on what a browser does.
const seen = []
const page = '<!doctype html><meta charset="utf-8"><title>Postcards</title><script type="module" src="/app.js"></script>'
const front = (req, res) => {
  const host = req.headers.host
  if (host === 'pds.test') {
    const { pathname } = new URL(req.url, 'https://pds.test')
    const passed = http.request(
      { host: base.hostname, port: base.port, method: req.method, path: req.url, headers: req.headers },
      (answer) => {
        seen.push({ method: req.method, path: pathname, status: answer.statusCode, sent: req.headers, headers: answer.headers })
        res.writeHead(answer.statusCode, answer.headers)
        answer.pipe(res)
      },
    )
    passed.on('error', () => res.destroy())
    return req.pipe(passed)
  }
  const { pathname } = new URL(req.url, 'https://any')
  if (pathname === '/' || pathname === '/album') return res.writeHead(200, { 'content-type': 'text/html' }).end(page)
  if (pathname === '/app.js') return res.writeHead(200, { 'content-type': 'text/javascript' }).end(script)
  if (pathname === '/frame') {
    const { searchParams } = new URL(req.url, 'https://any')
    return res.writeHead(200, { 'content-type': 'text/html' }).end(`<iframe src="${searchParams.get('of').replaceAll('"', '')}"></iframe>`)
  }
  const found = world.at.get(`https://${host}${req.url}`) ?? world.at.get(`https://${host}${decodeURIComponent(req.url)}`)
  if (!found) return res.writeHead(404).end()
  res.writeHead(200, { 'content-type': found.type, 'access-control-allow-origin': '*' }).end(found.body)
}
const listen = (server) => new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve(server.address().port)))
const cert = fs.readFileSync(path.join(certificate, 'cert.pem'))
const secure = await listen(https.createServer({ key: fs.readFileSync(path.join(certificate, 'key.pem')), cert }, front))
const local = await listen(http.createServer(front))
const spki = new crypto.X509Certificate(cert).publicKey.export({ type: 'spki', format: 'der' })
const fingerprint = crypto.createHash('sha256').update(spki).digest('base64')

// The browser's way out: a proxy that knows the three names above, all of
// them this machine, and nothing else.
const names = ['pds.test:443', 'app.example.com:443', 'plc.directory:443']
const wayOut = http.createServer((_, answer) => answer.writeHead(502).end())
wayOut.on('connect', (request, client) => {
  client.on('error', () => client.destroy())
  if (!names.includes(request.url)) return void client.end('HTTP/1.1 502 Not here\r\n\r\n')
  const on = net.connect(secure, '127.0.0.1', () => {
    client.write('HTTP/1.1 200 OK\r\n\r\n')
    on.pipe(client).pipe(on)
  })
  on.on('error', () => client.destroy())
})
await new Promise((resolve) => wayOut.listen(0, '127.0.0.1', resolve))

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || undefined,
  proxy: { server: `http://127.0.0.1:${wayOut.address().port}`, bypass: '127.0.0.1' },
  args: [`--ignore-certificate-errors-spki-list=${fingerprint}`],
})
process.on('exit', () => browser.close().catch(() => {}))

const complaints = []
const open = async (options = {}) => {
  const context = await browser.newContext(options)
  context.on('page', (tab) => {
    tab.on('console', (message) => {
      if (/Content.Security.Policy|Refused to/i.test(message.text())) complaints.push(message.text())
    })
  })
  return context
}
const picture = async (tab, name) => {
  if (pictures) await tab.screenshot({ path: path.join(pictures, `${name}.png`), fullPage: true })
}
// The person at the server's page.
const agree = async (tab, button, typed = password) => {
  await tab.waitForURL('https://pds.test/oauth/authorize**')
  const field = tab.locator('input[name="handle"]')
  if ((await field.getAttribute('type')) !== 'hidden' && !(await field.inputValue())) await field.fill(handle)
  await tab.locator('input[name="password"]').fill(typed)
  await tab.getByRole('button', { name: button, exact: true }).click()
}
const app = (tab, name, ...args) => tab.evaluate(([name, args]) => window.app[name](...args), [name, args])
const loaded = async (tab, url) => {
  await tab.goto(url)
  await tab.waitForFunction(() => window.app)
}

// ── A web app, there and back, with the answer after the # and after the ? ──
for (const mode of ['fragment', 'query']) {
  const context = await open()
  const tab = await context.newPage()
  await loaded(tab, mode === 'query' ? `${APP}/?mode=query` : `${APP}/`)
  assert.equal(await app(tab, 'who'), null)
  await tab.evaluate((who) => void window.app.signIn(who), handle)
  await tab.waitForURL('https://pds.test/oauth/authorize**')
  await picture(tab, `sign-in-${mode}`)
  assert.match(await tab.locator('body').innerText(), /app\.example\.com/)
  await agree(tab, 'Allow')
  await tab.waitForURL(`${APP}/**`)
  await tab.waitForFunction(() => window.app)
  assert.equal(await app(tab, 'who'), did)
  check(`a web app signs in, answered in the ${mode}`)

  if (mode === 'fragment') {
    const uri = await app(tab, 'post', 'from a page')
    assert.match(uri, new RegExp(`^at://${did}/app\\.bsky\\.feed\\.post/`))
    assert.deepEqual(await app(tab, 'like', uri), { status: 403, error: 'ScopeMissingError' })
    assert.equal((await app(tab, 'account')).handle, handle)
    check('it posts, and is refused a like it did not ask for')

    // Signed in still after the page is loaded again, and in a second tab.
    await loaded(tab, `${APP}/`)
    assert.equal(await app(tab, 'who'), did)
    const second = await context.newPage()
    await loaded(second, `${APP}/`)
    assert.equal(await app(second, 'who'), did)
    const scopes = await Promise.all([app(tab, 'refresh'), app(second, 'refresh')])
    assert.deepEqual(scopes, ['atproto repo:app.bsky.feed.post', 'atproto repo:app.bsky.feed.post'])
    assert.equal((await app(tab, 'account')).did, did)
    assert.equal((await app(second, 'account')).did, did)
    assert.deepEqual(await app(tab, 'ended'), [])
    check('two tabs refresh at once, and both stay signed in')
  }
  await app(tab, 'signOut')
  await loaded(tab, `${APP}/`)
  assert.equal(await app(tab, 'who'), null)
  check(`signed out (${mode})`)
  await context.close()
}

// ── In a window of its own ──
{
  const context = await open()
  const tab = await context.newPage()
  await loaded(tab, `${APP}/`)
  await app(tab, 'who')
  const opening = context.waitForEvent('page')
  const signedIn = tab.evaluate((who) => window.app.signInPopup(who), handle)
  const popup = await opening
  await agree(popup, 'Allow')
  assert.equal(await signedIn, did)
  assert.match(await app(tab, 'post', 'from a page with a pop-up'), /^at:/)
  check('a web app signs in with a pop-up window')
  await context.close()
}

// ── Saying no, a wrong password, and pressing twice ──
{
  const context = await open({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, colorScheme: 'dark' })
  const tab = await context.newPage()
  await loaded(tab, `${APP}/`)
  await tab.evaluate((who) => void window.app.signIn(who), handle)
  await tab.waitForURL('https://pds.test/oauth/authorize**')
  await picture(tab, 'sign-in-phone-dark')
  await tab.getByRole('button', { name: 'Deny', exact: true }).click()
  await tab.waitForURL(`${APP}/**`)
  await tab.waitForFunction(() => window.app)
  assert.equal((await app(tab, 'failed')).error, 'access_denied')
  check('the person says no with no password typed, and the app is told')

  await loaded(tab, `${APP}/`)
  await tab.evaluate((who) => void window.app.signIn(who), handle)
  await agree(tab, 'Allow', 'aaaaa-bbbbb-ccccc-ddddd')
  await tab.waitForLoadState()
  assert.match(tab.url(), /^https:\/\/pds\.test\//)
  await picture(tab, 'wrong-password-phone-dark')
  await tab.locator('input[name="password"]').fill(password)
  await tab.getByRole('button', { name: 'Allow', exact: true }).dblclick()
  await tab.waitForURL(`${APP}/**`)
  await tab.waitForFunction(() => window.app)
  assert.equal(await app(tab, 'who'), did)
  check('a wrong password, then the right one, with Allow pressed twice')
  await context.close()
}

// ── A page under development on this machine ──
{
  const context = await open()
  const tab = await context.newPage()
  await loaded(tab, `http://127.0.0.1:${local}/`)
  await tab.evaluate((who) => void window.app.signIn(who), handle)
  await tab.waitForURL('https://pds.test/oauth/authorize**')
  await picture(tab, 'sign-in-development')
  await agree(tab, 'Allow')
  await tab.waitForURL(`http://127.0.0.1:${local}/**`)
  await tab.waitForFunction(() => window.app)
  assert.equal(await app(tab, 'who'), did)
  assert.match(await app(tab, 'post', 'from this machine'), /^at:/)
  check('a page under development signs in and posts')
  await context.close()
}

// ── An app that asks for spaces ──
{
  const context = await open()
  const tab = await context.newPage()
  await loaded(tab, `${APP}/album`)
  await tab.evaluate((who) => void window.app.signIn(who), handle)
  await tab.waitForURL('https://pds.test/oauth/authorize**')
  await picture(tab, 'sign-in-spaces')
  const mine = 'create, change and delete your own records there'
  const seen = 'see their settings and who is in them'
  assert.deepEqual(await tab.locator('li:visible').allInnerTexts(), [
    "Your handle and your account's permanent id, which are public",
    `Your own ${DIARY} spaces: read everything their members put there; ${mine} (${NOTE}); make new ones; ${seen}`,
    'Pictures',
    `Every ${ROOM} space you are in, and those you join later: read everything their members put there; ${mine} (${NOTE}, ${PHOTO}); for those you keep yourself, ${seen}`,
    `Your own ${ROOM} spaces: read everything their members put there; ${mine} (${NOTE}, ${PHOTO}); make new ones; see and change their settings and who is in them`,
  ])
  const said = await tab.locator('body').innerText()
  for (const sentence of [
    /A space is a place only its members can see into/,
    /A list of permissions kept by album\.example\.com\. They call it:\s+Shared albums\s/,
    /A type of space, with a list of what goes in it, kept by album\.example\.com\. They call it:\s+Album\s/,
    /A type of space, with a list of what goes in it, kept by app\.example\.com\. They call it:\s+Diary\s/,
  ]) {
    assert.match(said, sentence)
  }
  assert.doesNotMatch(said, /not switched on/)
  const exactly = tab.locator('details', { hasText: 'Exactly what it asked for' })
  await exactly.locator('summary').click()
  assert.deepEqual(await exactly.locator('li').allInnerTexts(), ASKED.split(' '))
  await tab.setViewportSize({ width: 360, height: 740 })
  await picture(tab, 'sign-in-spaces-phone')
  assert.ok((await tab.evaluate(() => document.documentElement.scrollWidth)) <= 360, 'the page is wider than a phone')
  check('the page says which spaces an app asks for, and what it could do in them')

  await agree(tab, 'Allow')
  await tab.waitForURL(`${APP}/**`)
  await tab.waitForFunction(() => window.app)
  assert.equal(await app(tab, 'who'), did)
  const rooms = `space:${ROOM}?`
  const both = `collection=${NOTE}&collection=${PHOTO}`
  assert.deepEqual((await app(tab, 'refresh')).split(' '), [
    'atproto',
    `${rooms}authority=*&${both}`,
    `${rooms}${both}&manage=create&manage=update`,
    `space:${DIARY}?collection=${NOTE}&manage=create`,
    'blob:image/*',
  ])
  check('it is given what the page said, written out')

  const album = (...args) => app(tab, 'album', ...args)
  const { uri, cid, ...made } = await album('make', 'summer')
  assert.equal(uri, `at:space/${did}/${ROOM}/summer`)
  const kept = [
    { collection: NOTE, rkey: 'one', valid: true },
    { collection: PHOTO, rkey: 'two', valid: true },
  ]
  const inOrder = (rows) => rows.toSorted((a, b) => (a.rkey < b.rkey ? -1 : 1))
  assert.deepEqual({ ...made, records: inOrder(made.records) }, { text: 'changed in a page', records: kept, picture: 'a picture' })
  check('it makes a space from its page, writes in it, and reads it back')

  const { heads, commit, ...read } = await album('read', uri, cid)
  assert.deepEqual(
    { ...read, whole: inOrder(read.whole) },
    { writers: [did], text: 'changed in a page', archive: [`${NOTE}/one`, `${PHOTO}/two`], whole: kept, picture: 'a picture' },
  )
  assert.match(commit, /^[2-7a-z]{13}$/)
  check('it reads it as anybody does, with a credential, and each answer proves whose it is')
  const proof = ['signature', 'signature-input']
  for (const [method, head] of [['getRecord', 'atproto-space-record'], ['getLatestCommit', 'atproto-space-commit'], ['getRepo', 'atproto-space-commit']]) {
    for (const name of [head, ...proof]) assert.ok(heads[method].includes(name), `${method}: a page cannot read ${name}`)
  }
  const told = await album('heads', uri)
  assert.equal(told.mine.status, 200)
  assert.ok(told.mine.heads.includes('dpop-nonce'), 'a page cannot read the nonce')
  assert.deepEqual([told.nobody.status, told.nobody.error], [401, 'AuthMissing'])
  assert.deepEqual([told.nowhere.status, told.nowhere.error], [400, 'SpaceNotFound'])
  check('a script can read the heads those proofs are in, the nonce, and what a refusal is called')

  assert.equal(await album('diary'), 'to myself')
  const { another, deleted } = await album('tooMuch', uri)
  for (const refused of [another, deleted]) assert.deepEqual([refused.status, refused.error], [403, 'ScopeMissingError'])
  check('it has a space of the other type too, and is refused what the page did not say')
  await app(tab, 'signOut')
  await context.close()
}

// ── What the browser was told about the page ──
{
  const context = await open()
  const tab = await context.newPage()
  await loaded(tab, `${APP}/`)
  await tab.evaluate((who) => void window.app.signIn(who), handle)
  await tab.waitForURL('https://pds.test/oauth/authorize**')
  const url = tab.url()
  await tab.goto(`${APP}/frame?of=${encodeURIComponent(url)}`)
  const framed = tab.frames().find((frame) => frame !== tab.mainFrame())
  assert.equal(await framed.locator('form').count(), 0)
  complaints.length = 0
  check('the page is not shown inside another')

  await tab.goto(url)
  const cookies = await context.cookies('https://pds.test')
  assert.deepEqual(cookies, [], 'the server leaves no cookies')
  assert.equal(await tab.evaluate(() => document.scripts.length), 0)
  check('no cookies and no scripts')
  await context.close()

  // The app chose the address and could choose the size of a pop-up too. A
  // page that opens at its password field does not say who asks for one.
  const small = await open({ viewport: { width: 420, height: 330 }, ignoreHTTPSErrors: true })
  const from = async (end, policy) => {
    const tab = await small.newPage()
    if (!policy) {
      await tab.route('https://pds.test/oauth/authorize**', async (route) => {
        const answer = await route.fetch()
        const headers = answer.headers()
        delete headers['document-policy']
        await route.fulfill({ response: answer, headers })
      })
    }
    await tab.goto(url + end)
    await tab.waitForTimeout(300)
    const down = await tab.evaluate(() => window.scrollY)
    await tab.close()
    return down
  }
  assert.ok((await from('#password', false)) > 100, 'without the policy it opens lower down')
  assert.equal(await from('#password', true), 0)
  assert.equal(await from('#:~:text=Account%20password', true), 0)
  check('the page opens at its top, whatever the address ends with')
  await small.close()
}
const posts = seen.filter((one) => one.method === 'POST' && one.path === '/oauth/authorize')
assert.ok(posts.length > 5)
for (const { sent } of posts) {
  assert.equal(sent.origin, 'https://pds.test')
  assert.equal(sent['sec-fetch-site'], 'same-origin')
  assert.ok((sent.referer ?? '').length < 200, `the page's long address was sent again: ${sent.referer?.length}`)
}
check('the form is sent with the origin the server looks for, and without the long address')
assert.deepEqual(complaints, [], 'the page breaks none of its own rules')
check('nothing on the page was blocked by its own rules')

console.log(`Chromium ${browser.version()} with the reference's OAuth client: ${checked.length} checks passed`)
for (const what of checked) console.log(`  ${what}`)
await browser.close()
process.exit(0)
