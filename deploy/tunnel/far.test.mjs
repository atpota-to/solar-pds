// Tries far.js in `workerd`, the program that runs Workers at Cloudflare,
// with a stand-in for the board and a small server of its own behind it.
// `node --test` in this folder runs it. It needs Linux and workerd:
//
//   npm install --no-save --no-package-lock workerd@1.20261229.1
//
// or a path to the program in WORKERD. Everything runs in a network of its
// own with nothing in it, so nothing here can reach the internet. What only
// Cloudflare itself can show is not shown by this: its front, its limits, and
// the steps in README.md.
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import { createRequire } from 'node:module'
import net from 'node:net'
import { networkInterfaces, tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test as tried } from 'node:test'
import { fileURLToPath } from 'node:url'

const here = (name) => fileURLToPath(new URL(name, import.meta.url))
const fail = (words) => {
  console.error(words)
  process.exit(1)
}

function workerd() {
  if (process.env.WORKERD) return process.env.WORKERD
  const kind = { x64: 'linux-64', arm64: 'linux-arm64' }[process.arch]
  try {
    return createRequire(import.meta.url).resolve(`@cloudflare/workerd-${kind}/bin/workerd`)
  } catch {
    return ''
  }
}
if (process.platform !== 'linux') fail('These tests need Linux, for a network of their own.')
if (!existsSync(workerd())) {
  fail(`workerd is not there${process.env.WORKERD ? `: ${process.env.WORKERD}` : ''}. Get it with\n\n` +
    '  npm install --no-save --no-package-lock workerd@1.20261229.1\n\n' +
    'in deploy/tunnel, or set WORKERD to where it is. Nothing was tested.')
}
// The file starts itself again inside a network that has only the loopback in it.
if (!process.env.FAR_ALONE) {
  const up = 'mount -t sysfs none /sys && echo 9 > /sys/class/net/lo/flags && exec "$@"'
  const done = spawnSync('unshare', ['-rnm', 'sh', '-c', up, 'sh', process.execPath, ...process.execArgv,
    ...process.argv.slice(1)], { stdio: 'inherit', env: { ...process.env, FAR_ALONE: '1' } })
  if (done.error) fail(`no network of its own could be made: ${done.error.message}`)
  process.exit(done.status ?? 1)
}
assert.deepEqual(Object.keys(networkInterfaces()), ['lo'], 'this is not a network of its own')

// ---------------------------------------------------------------------------
// What the tests are made of.

const DATE = /"compatibility_date": "(.*)"/.exec(readFileSync(here('wrangler.jsonc'), 'utf8'))[1]
const FLAGS = /"compatibility_flags": \[(.*)\]/.exec(readFileSync(here('wrangler.jsonc'), 'utf8'))[1]
const NEWS = '/xrpc/com.atproto.sync.subscribeRepos'
const KEY = 'a-key-for-tests-0123456789-abcdefghij', OTHER = 'another-key-for-tests-9876543210-zyx'
const OPEN = 2, DATA = 3, END = 4, RESET = 5, CREDIT = 6
const wait = (ms) => new Promise((done) => setTimeout(done, ms))
/** A test, which fails if something that it waits for never comes. */
const test = (name, run) => tried(name, { timeout: 30_000 }, (t) => {
  // All of its programs and connections are ended, also if one of these finds fault with something.
  const ends = []
  t.after(() => {
    let fault = null
    for (const end of ends) {
      try {
        end()
      } catch (error) {
        fault ??= error
      }
    }
    if (fault) throw fault
  })
  return run({ signal: t.signal, diagnostic: (words) => t.diagnostic(words), after: (end) => ends.push(end) })
})
const sum = (bytes) => createHash('sha256').update(bytes).digest('hex')
const folder = mkdtempSync(join(tmpdir(), 'far-'))
const running = new Set()
let port = 20_000
after(() => {
  for (const one of running) one.kill('SIGKILL')
  rmSync(folder, { recursive: true, force: true })
})
process.on('exit', () => { for (const one of running) one.kill('SIGKILL') })

/** Waits until something is so. */
async function until(so, what, ms = 5_000) {
  for (const end = Date.now() + ms; ; await wait(10)) {
    const value = await so()
    if (value) return value
    if (Date.now() > end) assert.fail(`not in time: ${what}`)
  }
}

/**
 * far.js in workerd. `changes` are constants of it with other values, for
 * tests that would take minutes, and `source` is what else is different in it.
 *
 * The same object is behind several doors. While a changed key spreads at
 * Cloudflare some places still run an older version of the Worker and others
 * the newest. Here `key` is the one that the object itself was started as,
 * `old` and `bare` are older, and `other` and after it `none` are newer.
 */
async function far(t, changes = {}, source = []) {
  let code = readFileSync(here('far.js'), 'utf8')
  const put = (from, to) => {
    assert.equal(code.split(from).length, 2, `far.js has no single ${from}`)
    code = code.replace(from, () => to)
  }
  for (const [name, value] of Object.entries(changes)) {
    if (name === 'next') put('next: 1,', `next: ${value},`)
    else put(new RegExp(`(?<=\\b${name} = )[^,;\\n/]+(?=,|\\n| //)`), String(value))
  }
  put('super(ctx, env)\n', "super(ctx, env)\n    console.log('an object was made')\n")
  for (const [from, to] of source) put(from, to)
  const doors = { key: [KEY, 2], old: [OTHER, 1], bare: ['', 1], other: [OTHER, 3], none: [' short ', 4] }
  const name = `far-${port}`, ports = Object.fromEntries(Object.keys(doors).map((door) => [door, port++]))
  writeFileSync(join(folder, `${name}.js`), code)
  const worker = (door, [key, made]) => `(
    modules = [(name = "far.js", esModule = embed "${name}.js")],
    compatibilityDate = "${DATE}", compatibilityFlags = [${FLAGS}],
    globalOutbound = "nothing",
    bindings = [${key ? `(name = "TUNNEL_KEY", text = "${key}"),` : ''}
      (name = "VERSION", json = "{\\"timestamp\\":\\"2027-01-0${made}T00:00:00Z\\"}"),
      (name = "BOARD", durableObjectNamespace = (className = "Board", serviceName = "key"))],
    ${door === 'key' ? `durableObjectNamespaces = [(className = "Board", uniqueKey = "board", enableSql = true)],
    durableObjectStorage = (inMemory = void)` : ''})`
  writeFileSync(join(folder, `${name}.capnp`), `using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [(name = "nothing", network = (allow = [])),
    ${Object.entries(doors).map(([door, has]) => `(name = "${door}", worker = ${worker(door, has)})`).join(',\n    ')}],
  sockets = [${Object.entries(ports).map(([service, at]) => `(name = "${service}", address = "127.0.0.1:${at}",
    http = (forwardedProtoHeader = "x-proto"), service = "${service}")`).join(', ')}]);\n`)
  const program = spawn(workerd(), ['serve', join(folder, `${name}.capnp`)], { env: {}, stdio: ['ignore', 'pipe', 'pipe'] })
  running.add(program)
  const one = { ports, program, log: '', expected: /^$/ }
  // What workerd writes when an answer is broken off on purpose.
  one.cuts = () => { one.expected = /Uncaught exception: .*(the answer was cut off|a chunk without its end|the board |closed|not taken)|^details: / }
  for (const from of [program.stdout, program.stderr]) from.on('data', (some) => { one.log += some })
  one.made = () => one.log.split('an object was made').length - 1
  const open = (at) => new Promise((done) => {
    const socket = net.connect(at, '127.0.0.1', () => done(socket.destroy()))
    socket.on('error', () => done(null))
  })
  await until(() => open(ports.none), `workerd takes requests. It said: ${one.log}`, 20_000)
  t.after(() => {
    program.kill('SIGKILL')
    running.delete(program)
    const said = one.log.split('\n').filter((line) => line && !/an object was made|^Listening on/.test(line))
    // Nothing of what goes through is in the log, the keys least of all.
    for (const secret of [KEY, OTHER, 'a-password', 'a-token']) assert.ok(!one.log.includes(secret), one.log)
    if (!t.signal.aborted) assert.deepEqual(said.filter((line) => !one.expected.test(line)), [], 'workerd complained')
  })
  return one
}

/** A server for the board to ask. `answer` is given each request, and the socket to do with as it likes. */
async function server(t, answer) {
  const all = new Set(), one = { port: port++, asked: [] }
  const listener = net.createServer({ allowHalfOpen: false }, (socket) => {
    all.add(socket)
    let came = Buffer.alloc(0), request = null
    socket.on('close', () => all.delete(socket))
    socket.on('error', () => {})
    socket.on('data', (some) => {
      if (request) return request.more(some)
      came = Buffer.concat([came, some])
      const end = came.indexOf('\r\n\r\n')
      if (end < 0) return
      const head = came.subarray(0, end).toString('utf8'), [line, ...lines] = head.split('\r\n')
      const [method, path] = line.split(' ')
      const headers = Object.fromEntries(lines.map((each) => [each.slice(0, each.indexOf(':')), each.slice(each.indexOf(':') + 2)]))
      request = { socket, head, method, path, headers, rest: came.subarray(end + 4), heard: () => {} }
      request.more = (some) => {
        request.rest = Buffer.concat([request.rest, some])
        request.heard()
      }
      one.asked.push(request)
      answer(request)
    })
  })
  await new Promise((done) => listener.listen(one.port, '127.0.0.1', done))
  t.after(() => {
    for (const socket of all) socket.destroy()
    listener.close()
  })
  return one
}
const answered = ({ socket }, body = 'ok', more = '') =>
  socket.end(Buffer.concat([Buffer.from(`HTTP/1.1 200 OK\r\ncontent-length: ${body.length}\r\n${more}\r\n`), Buffer.from(body)]))
/** The body of a request to the server above, once it is whole. */
const whole = (request) => new Promise((done) => {
  request.heard = () => {
    const length = request.headers['content-length']
    if (length !== undefined) return request.rest.length >= Number(length) && done(request.rest)
    const all = []
    for (let at = 0; ;) {
      const end = request.rest.indexOf('\r\n', at)
      if (end < 0) return
      const size = parseInt(request.rest.subarray(at, end).toString(), 16)
      if (request.rest.length < end + size + 4) return
      if (!size) return done(Buffer.concat(all))
      all.push(request.rest.subarray(end + 2, end + 2 + size))
      at = end + size + 4
    }
  }
  request.heard()
})

/** A message as a client writes it. The mask is four zeros, which change nothing. */
function masked(words, kind = typeof words === 'string' ? 1 : 2) {
  const body = Buffer.from(words), head = Buffer.alloc(body.length < 126 ? 6 : 8)
  head[0] = 0x80 | kind
  head[1] = 0x80 | (body.length < 126 ? body.length : 126)
  if (head.length === 8) head.writeUInt16BE(body.length, 2)
  return Buffer.concat([head, body])
}
/** Reads what the far end writes into a WebSocket: gives each frame's first byte and payload to `each`. */
function frames(each) {
  let parts = [], held = 0, need = 2
  return (some) => {
    parts.push(some)
    held += some.length
    while (held >= need) {
      const all = parts.length === 1 ? parts[0] : Buffer.concat(parts)
      parts = [all]
      const short = all[1], at = short < 126 ? 2 : short === 126 ? 4 : 10
      if (held < at) {
        need = at
        break
      }
      const size = short < 126 ? short : short === 126 ? all.readUInt16BE(2) : Number(all.readBigUInt64BE(2))
      if (held < at + size) {
        need = at + size
        break
      }
      parts = held > at + size ? [all.subarray(at + size)] : []
      held -= at + size
      need = 2
      each(all[0], all.subarray(at, at + size))
    }
  }
}
/** Opens a WebSocket by hand. It is over when a Close comes: workerd leaves the connection open for some seconds more. */
function dial(at, path, headers, each) {
  const socket = net.connect(at, '127.0.0.1'), one = { socket, head: '' }
  socket.setNoDelay(true)
  one.send = (words) => socket.write(masked(words))
  one.close = () => socket.end(masked(Buffer.from([1000 >> 8, 1000 & 255]), 8))
  one.closed = new Promise((done) => {
    socket.on('close', () => done([1006, '']))
    one.take = frames((kind, payload) => {
      if (kind !== 0x88) return each(kind, payload)
      socket.end(masked(payload, 8))
      done([payload.readUInt16BE(0), payload.subarray(2).toString()])
    })
  })
  one.opened = new Promise((done, refused) => {
    let rest = Buffer.alloc(0)
    const head = (some) => {
      rest = Buffer.concat([rest, some])
      const end = rest.indexOf('\r\n\r\n')
      if (end < 0) return
      one.head = rest.subarray(0, end).toString('latin1')
      if (!one.head.startsWith('HTTP/1.1 101 ')) return refused(new Error(one.head.split('\r\n')[0]))
      socket.off('data', head).on('data', one.take)
      done(one)
      if (rest.length > end + 4) one.take(rest.subarray(end + 4))
    }
    socket.on('data', head)
    socket.on('error', refused)
  })
  one.opened.catch(() => {})
  const all = { Host: 'pds.example.com', 'x-proto': 'https', Connection: 'Upgrade', Upgrade: 'websocket', 'Sec-WebSocket-Version': 13,
    'Sec-WebSocket-Key': 'dGhlIHNhbXBsZSBub25jZQ==', ...headers }
  socket.write(`GET ${path} HTTP/1.1\r\n${Object.entries(all).map(([name, value]) => `${name}: ${value}\r\n`).join('')}\r\n`)
  return one
}

/**
 * Stands in for the board: the frames as README.md has them, with one
 * connection to the server for each stream. It notes whatever the far end does
 * against the rules. With no server the test plays the board itself.
 */
function board(t, far, to, { key = KEY, door = 'key', streams = 6, readers = 5, window = 16_384, headers = {} } = {}) {
  const ws = dial(far.ports[door], '/.tunnel/1', { Authorization: `Bearer ${key}`, 'User-Agent': 'solarpds', 'x-tunnel-streams': streams,
    'x-tunnel-readers': readers, 'x-tunnel-window': window, ...headers }, (kind, bytes) => one.hears(kind, bytes))
  const all = new Map(), one = { ws, all, wrong: [], frames: [], words: [], most: 0, held: 0, counts: {} }
  const wrong = (words) => one.wrong.push(words)
  one.send = (type, flag, id, payload = Buffer.alloc(0)) => {
    one.counts[type] = (one.counts[type] ?? 0) + 1
    if (type === DATA && all.has(id)) all.get(id).room -= payload.length
    ws.send(Buffer.concat([Buffer.from([type, flag, id >> 8, id & 255]), payload]))
  }
  one.credit = (id, count) => {
    const four = Buffer.alloc(4)
    four.writeUInt32BE(count)
    one.send(CREDIT, 0, id, four)
  }
  const open = (id, flag, payload) => {
    if (all.has(id)) return wrong(`stream ${id} is opened twice`)
    if (payload.length > 16_384 || !payload.toString('latin1').endsWith('\r\n\r\n')) wrong('an OPEN without a whole head')
    const same = [...all.values()].filter((other) => other.flag === flag).length
    if (same >= (flag ? readers : streams)) wrong(`more than ${same} streams of a kind`)
    const stream = { flag, room: 65_536, held: payload.length, owed: 0, over: false }
    all.set(id, stream)
    one.most = Math.max(one.most, all.size)
    if (!to) return
    const socket = (stream.socket = net.connect(to.port, '127.0.0.1'))
    socket.setNoDelay(true)
    const over = (type, reason) => {
      if (all.get(id) !== stream) return
      all.delete(id)
      one.send(type, reason, id)
      socket.destroy()
    }
    stream.pump = () => {
      while (stream.room > 0 && all.get(id) === stream) {
        const some = socket.read(Math.min(8_192, stream.room, socket.readableLength || 1))
        if (!some) break
        one.send(DATA, 0, id, some)
      }
    }
    stream.write = (some) => socket.write(some, () => {
      stream.held -= some.length
      stream.owed += some.length
      if (stream.owed < window / 4 || all.get(id) !== stream) return
      one.credit(id, stream.owed)
      stream.owed = 0
    })
    socket.on('readable', stream.pump)
    socket.on('end', () => {
      // The last of it may still wait for room.
      if (!socket.readableLength) over(END, 0)
    })
    socket.on('error', (error) => over(RESET, error.code === 'ECONNREFUSED' ? 1 : 2))
    stream.write(payload)
  }
  one.hears = (kind, bytes) => {
    if (kind === 0x81) return one.words.push(bytes.toString())
    if (kind !== 0x82) return wrong(`a message that begins with ${kind}`)
    const [type, flag] = bytes, id = bytes.readUInt16BE(2), payload = bytes.subarray(4)
    one.frames.push({ type, flag, id, payload })
    if (bytes.length > 16_388 || !id) return wrong(`a frame of ${bytes.length} bytes for stream ${id}`)
    const stream = all.get(id)
    if (type === OPEN) return open(id, flag, payload)
    if (type === END || ![DATA, RESET, CREDIT].includes(type)) return wrong(`a frame of type ${type}`)
    if (!stream) return
    if (type === DATA) {
      if (!payload.length) wrong('a DATA with nothing in it')
      stream.held += payload.length
      one.held = Math.max(one.held, stream.held)
      if (to && stream.held > window) wrong(`${stream.held} bytes held, of ${window}`)
      stream.write?.(payload)
    } else if (type === CREDIT) {
      stream.room += payload.readUInt32BE(0)
      if (stream.room > 65_536) wrong(`room for ${stream.room} bytes`)
      stream.pump?.()
    } else {
      all.delete(id)
      stream.socket?.destroy()
    }
  }
  one.opened = ws.opened.then(() => one)
  one.opened.catch(() => {})
  one.closed = ws.closed.then((how) => {
    clearInterval(ping)
    for (const stream of all.values()) stream.socket?.destroy()
    all.clear()
    return how
  })
  const ping = headers.quiet ? null : setInterval(() => ws.send('ping'), 500)
  t.after(() => {
    clearInterval(ping)
    ws.socket.destroy()
    assert.deepEqual(one.wrong, [], 'the far end went against the rules')
  })
  return one
}

/**
 * The time that the thread with far.js in it had on a processor, in milliseconds. That is more than
 * what Cloudflare counts, since the same thread reads and writes the connections here. It leaves out
 * the threads that clear the memory meanwhile.
 */
const spent = ({ program: { pid } }) => Number(readFileSync(`/proc/${pid}/task/${pid}/schedstat`, 'utf8').split(' ')[0]) / 1e6

let clients = 0
/** Asks the far end as a client would, by way of Cloudflare's front. `cut` says that the answer was not whole. */
function ask(far, path = '/', { method = 'GET', headers = {}, body, door = 'key', from = `10.0.${clients++ % 250}.1`, each } = {}) {
  let request
  const answer = new Promise((done) => {
    request = http.request({ host: '127.0.0.1', port: far.ports[door], path, method, agent: false,
      headers: { host: 'pds.example.com', 'x-proto': 'https', ...(from ? { 'cf-connecting-ip': from } : {}), ...headers } })
    const began = Date.now()
    request.on('error', (error) => done({ status: 0, cut: true, error: error.code, after: Date.now() - began }))
    request.on('response', (response) => {
      const all = []
      const end = (cut) => done({ status: response.statusCode, headers: response.headers, cut, body: Buffer.concat(all),
        after: Date.now() - began, get json() { return JSON.parse(this.body) } })
      response.on('data', each ?? ((some) => all.push(some)))
      response.on('end', () => end(!response.complete))
      response.on('error', () => end(true))
      request.answer = response
    })
    if (typeof body === 'function') body(request)
    else request.end(body)
  })
  return Object.assign(answer, { request })
}

/** Follows the server's events by WebSocket, and keeps every byte that comes. */
async function reader(far, { from = `10.1.${clients++ % 250}.1`, path = NEWS } = {}) {
  const one = dial(far.ports.key, path, { 'cf-connecting-ip': from }, (kind, payload) => one.messages.push([kind, payload]))
  one.messages = []
  one.over = null
  one.closed.then((how) => { one.over = how })
  await one.opened.catch(() => {})
  return one
}
const WELCOME = 'HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: upgrade\r\nsec-websocket-accept: x\r\n\r\n'
/** A WebSocket frame as the server writes it. */
function event(payload, kind = 2) {
  const body = Buffer.from(payload), head = Buffer.alloc(body.length < 126 ? 2 : body.length < 65_536 ? 4 : 10)
  head[0] = 0x80 | kind
  head[1] = body.length < 126 ? body.length : body.length < 65_536 ? 126 : 127
  if (head.length === 4) head.writeUInt16BE(body.length, 2)
  if (head.length === 10) head.writeBigUInt64BE(BigInt(body.length), 2)
  return Buffer.concat([head, body])
}
/** Gives each connection this much room in the kernel, in the network that this runs in and in no other. */
function buffers(t, size) {
  const files = ['/proc/sys/net/ipv4/tcp_rmem', '/proc/sys/net/ipv4/tcp_wmem'], were = files.map((file) => readFileSync(file, 'utf8'))
  for (const file of files) writeFileSync(file, `4096 ${size} ${size}`)
  t.after(() => files.forEach((file, n) => writeFileSync(file, were[n])))
}
/** Waits until a socket takes more, or is gone. */
const drained = (socket) => new Promise((go) => {
  const on = () => {
    socket.off('drain', on).off('close', on)
    go()
  }
  socket.on('drain', on).on('close', on)
})
/** Writes bytes in pieces that fit nowhere. */
async function inPieces(socket, bytes, most) {
  for (let at = 0; at < bytes.length && !socket.destroyed; ) {
    const size = 1 + Math.floor(Math.random() * most)
    if (!socket.write(bytes.subarray(at, at + size))) await drained(socket)
    at += size
  }
}
function inChunks(bytes, most) {
  const all = []
  for (let at = 0; at < bytes.length; ) {
    const some = bytes.subarray(at, at + 1 + Math.floor(Math.random() * most))
    all.push(Buffer.from(`${some.length.toString(16)}\r\n`), some, Buffer.from('\r\n'))
    at += some.length
  }
  return Buffer.concat([...all, Buffer.from('0\r\n\r\n')])
}

// ---------------------------------------------------------------------------
// Requests and answers.

test('answers arrive whole, by length and by chunks, however they were cut up on the way', async (t) => {
  const end = await far(t), big = randomBytes(3_000_000)
  const behind = await server(t, async ({ path, socket }) => {
    const size = Number(path.slice(2)), body = big.subarray(0, size)
    if (path[1] === 'l') {
      await inPieces(socket, Buffer.from(`HTTP/1.1 200 OK\r\ncontent-length: ${size}\r\n\r\n`), 9)
      await inPieces(socket, body, 40_000)
    } else {
      await inPieces(socket, Buffer.from('HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n'), 9)
      await inPieces(socket, inChunks(body, path[1] === 's' ? 900 : 70_000), 40_000)
    }
    socket.end()
  })
  await board(t, end, behind).opened
  for (const size of [0, 1, 8_192, 65_536, 65_537, big.length]) {
    for (const kind of ['l', 'c', 's']) {
      const got = await ask(end, `/${kind}${size}`)
      assert.deepEqual([got.status, got.cut, got.body.length, sum(got.body)], [200, false, size, sum(big.subarray(0, size))], `${kind}${size}`)
      assert.equal(got.headers['content-length'], kind === 'l' ? String(size) : undefined)
    }
  }
})

test('the headers of an answer arrive as they were', async (t) => {
  const end = await far(t), packed = randomBytes(500)
  const behind = await server(t, (request) => answered(request, packed, 'content-encoding: gzip\r\nset-cookie: a=1; Path=/\r\n' +
    'set-cookie: b=2\r\nx-words: caf\u00e9\r\nlink: <a>, <b>\r\nconnection: close\r\nkeep-alive: timeout=5\r\n'))
  await board(t, end, behind).opened
  const got = await ask(end)
  assert.equal(sum(got.body), sum(packed))
  assert.deepEqual(got.headers['set-cookie'], ['a=1; Path=/', 'b=2'])
  assert.equal(got.headers['content-encoding'], 'gzip')
  assert.equal(got.headers.link, '<a>, <b>')
  assert.equal(Buffer.from(got.headers['x-words'], 'latin1').toString(), 'caf\u00e9')
  assert.equal(got.headers['keep-alive'], undefined)
})

test('an answer that was cut never looks whole', async (t) => {
  const end = await far(t), half = randomBytes(100_000)
  const heads = {
    length: 'content-length: 200000',
    chunk: 'transfer-encoding: chunked',
    last: 'transfer-encoding: chunked',
    garbled: 'transfer-encoding: chunked',
  }
  const behind = await server(t, ({ path, socket }) => {
    const [, kind, how] = path.split('/')
    socket.write(`HTTP/1.1 200 OK\r\n${heads[kind]}\r\n\r\n`)
    if (kind === 'length') socket.write(half)
    if (kind === 'chunk') socket.write(Buffer.concat([Buffer.from('30d40\r\n'), half]))
    if (kind === 'last') socket.write(Buffer.concat([Buffer.from('186a0\r\n'), half, Buffer.from('\r\n')]))
    if (kind === 'garbled') socket.write(Buffer.concat([Buffer.from('186a0\r\n'), half, Buffer.from('xx')]))
    setTimeout(() => (how === 'fin' ? socket.end() : socket.resetAndDestroy()), 100)
  })
  await board(t, end, behind).opened
  end.cuts()
  for (const kind of Object.keys(heads)) {
    for (const how of ['fin', 'rst']) {
      const got = await ask(end, `/${kind}/${how}`)
      assert.deepEqual([got.status, got.cut], [200, true], `${kind}, ${how}`)
    }
  }
})

test('an answer without a head, without an end or in no HTTP is a 502', async (t) => {
  const end = await far(t)
  const said = {
    '/nothing': '',
    '/half': 'HTTP/1.1 200 OK\r\ncontent-le',
    '/endless': 'HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\n\r\nall of it, or not',
    '/two': 'HTTP/1.1 200 OK\r\ncontent-length: 2\r\ncontent-length: 3\r\n\r\nabc',
    '/both': 'HTTP/1.1 200 OK\r\ncontent-length: 2\r\ntransfer-encoding: chunked\r\n\r\nabc',
    '/minus': 'HTTP/1.1 200 OK\r\ncontent-length: -2\r\n\r\nabc',
    '/other': 'SSH-2.0-OpenSSH_9.9\r\n\r\n',
    '/status': 'HTTP/1.1 999 No\r\ncontent-length: 0\r\n\r\n',
    '/switch': 'HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\n\r\n',
    '/header': 'HTTP/1.1 200 OK\r\nbad header: 1\r\ncontent-length: 0\r\n\r\n',
    '/long': `HTTP/1.1 200 OK\r\nx: ${'x'.repeat(40_000)}\r\ncontent-length: 0\r\n\r\n`,
  }
  const one = await board(t, end, await server(t, ({ path, socket }) => socket.end(said[path]))).opened
  for (const path of Object.keys(said)) {
    const got = await ask(end, path)
    assert.deepEqual([path, got.status, got.json.error], [path, 502, 'UpstreamFailure'])
    assert.equal(got.headers['access-control-allow-origin'], '*')
  }
  assert.equal(one.all.size, 0)
})

test('an answer that is longer than it says is passed on no further than that', async (t) => {
  const end = await far(t), body = randomBytes(100_000)
  await board(t, end, await server(t, ({ path, socket }) => {
    socket.end(Buffer.concat([Buffer.from(`HTTP/1.1 200 OK\r\ncontent-length: ${path.slice(1)}\r\n\r\n`), body]))
  })).opened
  for (const size of [5, 90_000]) {
    const got = await ask(end, `/${size}`)
    assert.deepEqual([got.status, got.cut, got.body.length, sum(got.body)], [200, false, size, sum(body.subarray(0, size))])
  }
})

test('HEAD, and answers that never have a body', async (t) => {
  const end = await far(t)
  const one = await board(t, end, await server(t, ({ path, method, socket }) => {
    const status = path.slice(1)
    socket.write(`HTTP/1.1 ${status} X\r\netag: "a"\r\n${status === '200' ? 'content-length: 12345\r\n' : ''}\r\n`)
    assert.equal(method, status === '200' ? 'HEAD' : 'GET')
  })).opened
  const head = await ask(end, '/200', { method: 'HEAD' })
  assert.deepEqual([head.status, head.headers['content-length'], head.headers.etag], [200, '12345', '"a"'])
  for (const status of [204, 304]) {
    const got = await ask(end, `/${status}`)
    assert.deepEqual([got.status, got.body.length, got.cut, got.headers.etag], [status, 0, false, '"a"'])
  }
  // The server keeps these connections open, so their places came back from here.
  await until(() => one.all.size === 0, 'the places are free')
})

test('bodies arrive whole at the server, with a length, in chunks, and refused halfway', async (t) => {
  const end = await far(t), big = randomBytes(3_000_000)
  const behind = await server(t, async (request) => {
    if (request.path === '/refused') return answered(request, 'no')
    const body = await whole(request)
    answered(request, `${body.length} ${sum(body)}`)
  })
  const one = await board(t, end, behind).opened
  for (const size of [1, 32_768, 32_769, big.length]) {
    for (const chunked of [false, true]) {
      const body = big.subarray(0, size)
      const got = await ask(end, '/', { method: 'POST', headers: { 'content-type': 'image/png', ...(chunked ? {} : { 'content-length': size }) },
        body: (request) => { inPieces(request, body, 50_000).then(() => request.end()) } })
      assert.deepEqual([got.status, got.body.toString()], [200, `${size} ${sum(body)}`], `${size}, ${chunked}`)
      const { headers } = behind.asked.at(-1)
      assert.deepEqual([headers['content-length'], headers['transfer-encoding']], chunked && size > 32_768 ? [undefined, 'chunked'] : [String(size), undefined])
    }
  }
  for (const headers of [{}, { 'transfer-encoding': 'chunked' }]) {
    assert.equal((await ask(end, '/', { method: 'POST', headers })).body.toString(), `0 ${sum('')}`)
    assert.equal(behind.asked.at(-1).headers['content-length'], '0')
  }
  // The answer comes long before the body is over, and is not lost for that.
  const early = await ask(end, '/refused', { method: 'POST', headers: { 'content-length': 50_000_000 },
    body: (request) => inPieces(request, Buffer.alloc(5_000_000), 50_000) })
  assert.deepEqual([early.status, early.body.toString()], [200, 'no'])
  await until(() => one.all.size === 0, 'the places are free')
  assert.equal(one.held, 16_384, 'the window was used, and kept to')
})

test('a client cannot say who it is, nor speak for the far end', async (t) => {
  const end = await far(t), behind = await server(t, (request) => answered(request))
  await board(t, end, behind).opened
  await ask(end, '/a/../b?c=%20d&e', { from: '203.0.113.9', headers: {
    host: 'alice.example.com', authorization: 'DPoP a-token', dpop: 'proof', cookie: 'a=1; b=2', 'atproto-proxy': 'did:web:a#b',
    'x-forwarded-for': '1.1.1.1', 'X-Forwarded-Host': 'evil.example', 'x-forwarded-proto': 'http', forwarded: 'for=2.2.2.2', 'x-real-ip': '3.3.3.3',
    'true-client-ip': '4.4.4.4', 'cf-ray': 'r', 'cf-worker': 'evil.example', 'cf-connecting-ipv6': '::1', 'cdn-loop': 'x', 'x-tunnel-who': 'me',
    'X-Tunnel-Mark': 'mine', 'x-tunnel-window': '1', 'x-tunnel-yield': '1', 'accept-encoding': 'br', te: 'trailers', expect: 'nothing',
    connection: 'close, x-forwarded-for', 'keep-alive': '5', 'proxy-connection': 'x', 'sec-websocket-key': 'x', 'sec-websocket-protocol': 'y' } })
  assert.deepEqual(behind.asked[0].head.split('\r\n').sort(), [
    'GET /b?c=%20d&e HTTP/1.1', 'atproto-proxy: did:web:a#b', 'authorization: DPoP a-token', 'connection: close', 'cookie: a=1; b=2', 'dpop: proof',
    'host: alice.example.com', 'x-forwarded-for: 203.0.113.9'])
  // Nobody behind Cloudflare's front is without an address. If one were, it could not give itself one.
  await ask(end, '/', { from: '', headers: { 'x-forwarded-for': '127.0.0.1' } })
  assert.ok(!behind.asked[1].head.includes('127.0.0.1'), behind.asked[1].head)
  // A GET has no body here, so it may not promise one, nor bring a second request in it.
  await ask(end, '/', { headers: { 'content-length': '24' }, body: 'GET /hidden HTTP/1.1\r\n\r\n' })
  assert.ok(!/content-length|hidden/.test(behind.asked[2].head + behind.asked[2].rest), behind.asked[2].head)
  assert.equal(behind.asked.length, 3)
  await ask(end, '/', { headers: { 'x-words': 'caf\u00c3\u00a9' } }) // the two bytes of one letter
  assert.ok(behind.asked[3].head.includes('x-words: caf\u00e9'), behind.asked[3].head)
  const long = await ask(end, '/', { headers: { 'x-long': 'x'.repeat(16_384) } })
  assert.deepEqual([long.status, long.json.error, behind.asked.length], [431, 'InvalidRequest', 4])
})

test('http is sent to https, and a name of the board is for a board only', async (t) => {
  const end = await far(t)
  const plain = await ask(end, '/xrpc/_health?a=b', { headers: { 'x-proto': 'http' } })
  assert.deepEqual([plain.status, plain.headers.location, plain.body.length], [308, 'https://pds.example.com/xrpc/_health?a=b', 0])
  const own = await ask(end, '/', { headers: { host: 'tunnel.example.com' } })
  assert.deepEqual([own.status, own.json.message], [404, 'Only a board is answered here'])
  const keyless = await ask(end, '/.tunnel/1')
  assert.deepEqual([keyless.status, keyless.json.error], [403, 'WrongKey'])
  assert.equal(end.made(), 0, 'nobody of these got as far as the object')
  const none = await ask(end)
  assert.deepEqual([none.status, none.headers['retry-after'], none.json.error], [503, '30', 'ServiceUnavailable'])
})

test('a web app gets to read why it cannot be served', async (t) => {
  const end = await far(t), behind = await server(t, (request) => answered(request, '', 'access-control-max-age: 86400\r\n'))
  const headers = { origin: 'https://app.example', 'access-control-request-method': 'POST', 'access-control-request-headers': 'authorization,dpop' }
  for (const door of ['key', 'none']) {
    const first = await ask(end, '/', { door, method: 'OPTIONS', headers })
    assert.deepEqual([first.status, first.headers['access-control-allow-origin'], first.headers['access-control-allow-headers'],
      first.headers['access-control-max-age']], [204, '*', 'authorization,dpop', undefined])
    assert.match(first.headers['access-control-allow-methods'], /POST/)
    const then = await ask(end, '/', { door, method: 'POST', body: '{}' })
    assert.deepEqual([then.status, then.headers['access-control-allow-origin'], then.headers['access-control-expose-headers']], [503, '*', 'retry-after'])
  }
  assert.equal((await ask(end, '/', { method: 'OPTIONS' })).status, 503, 'nobody asks that for a page')
})

test('if the object cannot run, that is said, and not that the server went away', async (t) => {
  const end = await far(t, {}, [['  async fetch(request) {\n', "  async fetch(request) {\n    throw new Error('used up')\n"]])
  end.expected = /used up|^details: |^stack: /
  for (const method of ['GET', 'POST']) {
    const got = await ask(end, '/', { method })
    assert.deepEqual([got.status, got.headers['retry-after'], got.json.error], [503, '60', 'ServiceUnavailable'])
    assert.match(got.json.message, /free requests of the day/)
  }
  await assert.rejects(board(t, end, null).opened, /503/)
})

// ---------------------------------------------------------------------------
// The board's side: the key, which board it is, and the rules of the frames.

test('only the key opens the tunnel, and a changed key shuts out whoever had the old one', async (t) => {
  const end = await far(t)
  const knock = (headers, path = '/.tunnel/1', door = 'key') => ask(end, path, { door, headers }).then((got) => [got.status, got.json.error])
  const upgrade = { connection: 'upgrade', upgrade: 'websocket', 'sec-websocket-version': '13', 'sec-websocket-key': 'dGhlIHNhbXBsZSBub25jZQ==' }
  assert.deepEqual(await knock(upgrade), [403, 'WrongKey'])
  for (const key of ['', KEY.slice(1), `${KEY}x`, OTHER]) assert.deepEqual(await knock({ ...upgrade, authorization: `Bearer ${key}` }), [403, 'WrongKey'])
  assert.deepEqual(await knock({ authorization: `Bearer ${KEY}` }), [426, 'NoUpgrade'])
  assert.deepEqual(await knock({ ...upgrade, authorization: `Bearer ${KEY}` }, '/.tunnel/2'), [404, 'NotFound'])
  assert.equal(end.made(), 0, 'nobody of these got as far as the object')
  assert.deepEqual(await knock({ ...upgrade, authorization: 'Bearer short' }, '/.tunnel/1', 'none'), [503, 'NoKey'])
  assert.deepEqual(await knock({}, '/', 'none'), [503, 'NoKey'])
})

test('the newest key counts, whoever still has the old one, and none at all ends everything', async (t) => {
  const end = await far(t)
  const behind = await server(t, (request) => (request.path === NEWS ? request.socket.write(WELCOME) : answered(request)))
  const through = (door) => ask(end, '/', { door }).then(({ status, json }) => [status, json?.error]).catch(() => [200])
  const first = await board(t, end, behind).opened, follows = await reader(end)
  // Places that have not heard of the change yet do no harm to the board.
  assert.deepEqual(await through('old'), [503, 'ServiceUnavailable'])
  assert.deepEqual(await through('bare'), [503, 'NoKey'])
  await assert.rejects(board(t, end, behind, { key: OTHER, door: 'old' }).opened, /403/)
  assert.equal((await ask(end)).status, 200)
  assert.deepEqual([first.all.size, follows.over], [1, null])
  // The first request by way of a newer one throws out the board with the old key, and its readers.
  assert.deepEqual(await through('other'), [503, 'ServiceUnavailable'])
  assert.deepEqual(await first.closed, [4003, 'another key'])
  await until(() => follows.over, 'the reader is closed')
  const second = await board(t, end, behind, { key: OTHER, door: 'other' }).opened
  await assert.rejects(board(t, end, behind).opened, /403/)
  assert.deepEqual(await through('key'), [503, 'ServiceUnavailable'])
  assert.equal((await ask(end, '/', { door: 'other' })).status, 200)
  // And so does one that finds no key at all.
  assert.deepEqual(await through('none'), [503, 'NoKey'])
  assert.deepEqual(await second.closed, [4003, 'another key'])
  await assert.rejects(board(t, end, behind, { key: OTHER, door: 'other' }).opened, /503/)
  assert.equal(behind.asked.length, 3)
})

test('the newest board has the name, and a polite one waits', async (t) => {
  const end = await far(t, { ALIVE: 1_500, TICK: 200 })
  const polite = { 'x-tunnel-yield': '1' }
  const slow = await server(t, () => {}), quick = await server(t, (request) => answered(request))
  const first = await board(t, end, slow, { headers: polite }).opened
  const hanging = ask(end)
  await until(() => slow.asked.length, 'it is asked')
  await assert.rejects(board(t, end, quick, { headers: polite }).opened)
  const second = await board(t, end, quick).opened
  assert.deepEqual(await first.closed, [4001, 'replaced'])
  assert.equal((await hanging).status, 502, 'what the first was asked is not asked again')
  assert.equal((await ask(end)).status, 200)
  second.ws.close()
  await second.closed
  assert.equal((await ask(end)).status, 503)
  // A board that says nothing for too long is gone, also for a request that is under way.
  const silent = await board(t, end, slow, { headers: { quiet: '1' } }).opened
  assert.equal((await ask(end)).status, 502)
  assert.deepEqual(await silent.closed, [1001, 'silent'])
  await board(t, end, quick, { headers: polite }).opened
  assert.equal((await ask(end)).status, 200)
})

test('a board that only pings is not taken for gone', async (t) => {
  const end = await far(t, { ALIVE: 1_200 }), behind = await server(t, (request) => answered(request))
  await board(t, end, behind).opened
  await wait(2_000)
  assert.equal((await ask(end)).status, 200)
})

test('words: a ping is answered, and so is the question for the time', async (t) => {
  const end = await far(t), head = await ask(end, '/.tunnel/1', { headers: { authorization: `Bearer ${KEY}` } })
  assert.equal(head.status, 426)
  const one = await board(t, end, null, { headers: { quiet: '1' } }).opened
  one.ws.send('ping')
  one.ws.send('time')
  one.ws.send('something else')
  await until(() => one.words.length === 2, 'both are answered')
  assert.equal(one.words[0], 'pong')
  assert.ok(Math.abs(Number(/^time (\d+)$/.exec(one.words[1])[1]) - Date.now()) < 2_000, one.words[1])
})

test('the upgrade says what the frames need', async (t) => {
  const end = await far(t)
  const one = await board(t, end, null, { headers: { 'Sec-WebSocket-Extensions': 'permessage-deflate' } }).opened
  const head = `${one.ws.head.toLowerCase()}\r\n`
  assert.ok(head.includes('\r\nsec-websocket-accept: s3pplmbitxaq9kygzzhzrbk+xoo=\r\n'), head)
  assert.ok(head.includes('\r\nx-tunnel-window: 65536\r\n'), head)
  assert.ok(Math.abs(Number(/\r\nx-tunnel-time: (\d+)\r\n/.exec(head)[1]) - Date.now()) < 2_000, head)
  assert.ok(!head.includes('sec-websocket-extensions'), 'nothing is to be unpacked on the board')
})

test('a frame against the rules ends the session with 1002', async (t) => {
  const end = await far(t), nothing = Buffer.alloc(0)
  const frames = {
    'nothing at all': nothing,
    'three bytes': Buffer.from([DATA, 0, 0]),
    'one byte too many': Buffer.concat([Buffer.from([DATA, 0, 0, 1]), Buffer.alloc(16_385)]),
    'stream 0': Buffer.from([DATA, 0, 0, 0, 1]),
    'an OPEN': Buffer.from([OPEN, 0, 0, 1, 65]),
    'type 0': Buffer.from([0, 0, 0, 1]),
    'type 1': Buffer.from([1, 0, 0, 1]),
    'type 7': Buffer.from([7, 0, 0, 99]),
    'a CREDIT of three bytes': Buffer.from([CREDIT, 0, 0, 1, 0, 0, 1]),
    'a CREDIT of five bytes': Buffer.from([CREDIT, 0, 0, 99, 0, 0, 0, 0, 1]),
  }
  for (const [name, frame] of Object.entries(frames)) {
    const one = await board(t, end, null).opened, asked = ask(end)
    await until(() => one.frames.length, 'a stream is open')
    one.ws.send(frame)
    assert.equal((await one.closed)[0], 1002, name)
    assert.equal((await asked).status, 502, name)
  }
})

test('a stream against the rules ends alone', async (t) => {
  const end = await far(t, { next: 65_534 }), one = await board(t, end, null).opened
  const opened = async () => {
    const before = one.frames.length, request = ask(end)
    await until(() => one.frames.slice(before).some(({ type }) => type === OPEN), 'a stream is open')
    return { request, id: one.frames.slice(before).find(({ type }) => type === OPEN).id }
  }
  const reset = (id) => until(() => one.frames.find((frame) => frame.type === RESET && frame.id === id), `stream ${id} is reset`)
  const long = Buffer.from('HTTP/1.1 200 OK\r\ncontent-length: 1000000\r\n\r\n')

  // All the room there is may be used, in the largest frames there are.
  const full = await opened()
  one.send(DATA, 0, full.id, long)
  for (let left = 1_000_000; left; ) {
    const some = Math.min(left, 16_384, await until(() => one.all.get(full.id).room, 'room is given back'))
    one.send(DATA, 0, full.id, Buffer.alloc(some, 1))
    left -= some
  }
  const got = await full.request
  assert.deepEqual([got.status, got.cut, got.body.length], [200, false, 1_000_000])
  assert.equal((await reset(full.id)).flag, 0)

  const greedy = await opened()
  assert.deepEqual([full.id, greedy.id], [65_534, 65_535])
  for (let n = 0; n < 2; n++) one.credit(greedy.id, 2 ** 31 - 1)
  assert.equal((await reset(greedy.id)).flag, 3, 'too much room')
  assert.equal((await greedy.request).status, 502)
  const most = await opened()
  assert.equal(most.id, 1, 'after 65,535 comes 1')
  one.credit(most.id, 2 ** 31 - 1 - 16_384)
  const refused = await opened()
  one.send(RESET, 1, refused.id)
  one.all.delete(refused.id)
  const busy = await refused.request
  assert.deepEqual([busy.status, busy.headers['retry-after'], busy.json.message], [503, '5', 'The server is busy'])
  one.send(RESET, 2, most.id)
  one.all.delete(most.id)
  assert.equal((await most.request).status, 502)

  // For a stream that is not there only DATA is answered: the others cross on the way.
  one.send(END, 0, 99)
  one.send(RESET, 0, 99)
  one.credit(99, 5)
  one.send(DATA, 0, 98, Buffer.from('A'))
  assert.equal((await reset(98)).flag, 0)
  assert.ok(!one.frames.some(({ id }) => id === 99))
  // Nothing in a DATA is no harm, and the session still stands.
  const last = await opened()
  one.send(DATA, 0, last.id)
  one.send(DATA, 0, last.id, Buffer.from('HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\no'))
  one.send(DATA, 0, last.id)
  one.send(DATA, 0, last.id, Buffer.from('k'))
  assert.equal((await last.request).body.toString(), 'ok')
})

test('DATA beyond the window is refused with RESET 3', async (t) => {
  const end = await far(t), one = await board(t, end, null).opened, request = ask(end, '/', { each: () => {} })
  request.request.on('response', (response) => response.pause())
  await until(() => one.frames.length, 'a stream is open')
  const { id } = one.frames[0]
  one.send(DATA, 0, id, Buffer.from('HTTP/1.1 200 OK\r\ncontent-length: 1000000000\r\n\r\n'))
  // Far more than the client's and workerd's own sockets hold, all at once.
  for (let n = 0; n < 200; n++) one.send(DATA, 0, id, Buffer.alloc(16_384, 1))
  end.cuts()
  const reset = await until(() => one.frames.find((frame) => frame.type === RESET), 'it is reset')
  assert.equal(reset.flag, 3)
  request.request.answer?.resume()
  assert.equal((await request).cut, true)
})

// ---------------------------------------------------------------------------
// Places.

test('one address has four of the six places, and everybody gets a turn', async (t) => {
  const end = await far(t), held = []
  const behind = await server(t, (request) => (request.path === '/hold' ? held.push(request) : setTimeout(answered, 20, request)))
  const one = await board(t, end, behind).opened
  const all = await Promise.all(Array.from({ length: 30 }, () => ask(end, '/', { from: '203.0.113.9' })))
  assert.ok(all.every(({ status }) => status === 200))
  assert.equal(one.most, 4)
  // An IPv6 network counts as one, whatever the address in it.
  const many = Array.from({ length: 8 }, (_, n) => ask(end, '/hold', { from: `2001:db8:0:1::${n + 1}` }))
  await until(() => held.length === 4, 'four are asked')
  for (const from of ['2001:db8:0:2::1', '198.51.100.1']) assert.equal((await ask(end, '/', { from })).status, 200)
  assert.equal(held.length, 4)
  while (held.length) {
    answered(held.shift())
    await wait(30)
  }
  assert.ok((await Promise.all(many)).every(({ status }) => status === 200))
  // Requests of Workers come from one address, and are told apart by the site.
  const worker = (site) => ask(end, '/hold', { from: '2a06:98c0:3600::103', headers: { 'cf-worker': site } })
  const sites = [...Array.from({ length: 5 }, () => worker('one.example')), worker('two.example')]
  await until(() => held.length === 5, 'four of the one and one of the other')
  await wait(100)
  assert.equal(held.length, 5)
  while (held.length) {
    answered(held.shift())
    await wait(30)
  }
  await Promise.all(sites)
})

test('who waits in vain is told so and takes nobody else\'s place', async (t) => {
  const end = await far(t, { PATIENCE: 800 }), held = []
  const behind = await server(t, (request) => (request.path === '/hold' ? held.push(request) : answered(request)))
  const one = await board(t, end, behind).opened
  const first = Array.from({ length: 6 }, () => ask(end, '/hold'))
  await until(() => held.length === 6, 'all places are taken')
  const vain = await Promise.all(Array.from({ length: 200 }, () => ask(end, '/vain', { method: 'POST', body: 'x' })))
  assert.ok(vain.every(({ status, headers }) => status === 503 && headers['retry-after'] === '5'))
  assert.ok(vain.filter(({ after }) => after < 700).length >= 72, 'no more than 128 may wait')
  // Whoever leaves while waiting has nothing done.
  const left = ask(end, '/left', { method: 'POST', body: 'x' })
  left.request.on('socket', (socket) => setTimeout(() => socket.resetAndDestroy(), 200))
  await left
  await wait(100)
  const next = Array.from({ length: 10 }, () => ask(end, '/next'))
  await wait(50)
  for (const request of held.splice(0)) answered(request)
  assert.ok((await Promise.all([...first, ...next])).every(({ status }) => status === 200))
  assert.deepEqual([...new Set(behind.asked.map(({ path }) => path))], ['/hold', '/next'])
  await until(() => one.all.size === 0, 'the places are free')
})

test('who gets the next place', async (t) => {
  const end = await far(t, { STALL: 300, SAVED: 1, PATIENCE: 4_000, AGAIN: 20 }), held = []
  const behind = await server(t, (request) => (request.path.startsWith('/hold') ? held.push(request) : request.path.startsWith('/up') || answered(request)))
  const one = await board(t, end, behind).opened
  const hold = (from) => ask(end, '/hold', { from })
  const stalls = (from) => ask(end, '/up', { from, method: 'POST', headers: { 'content-length': 40_000 }, body: (request) => request.write('x') })
  const free = () => answered(held.shift())
  const now = (path) => until(() => behind.asked.at(-1).path === path, `${path} is asked`)
  const A = '203.0.113.1', B = '203.0.113.2', C = '203.0.113.3'

  // Of two that are slow, the one that is later loses its place. It is known as slow from then on.
  const late = stalls(A)
  await until(() => one.all.size === 1, 'the first is there')
  await wait(200)
  const later = stalls(B)
  for (const from of [C, C, C]) hold(from)
  hold('203.0.113.4')
  await until(() => one.all.size === 6, 'all places are taken')
  assert.equal((await ask(end)).status, 200)
  assert.equal((await late).status, 502)
  assert.equal(later.request.destroyed, false)
  hold('203.0.113.4')
  await until(() => one.all.size === 6 || held.length === 5, 'all places are taken again')
  await until(() => held.length === 5, 'all places are taken again')

  // B is late as well by now, but not so late that A, who was slow, may have its place.
  const began = Date.now(), slow = ask(end, '/slow', { from: A })
  assert.equal((await later).status, 502)
  assert.equal((await slow).status, 200)
  const waited = Date.now() - began
  hold('203.0.113.5')
  await until(() => held.length === 6, 'all places are taken by clients that are not late')

  // Who was slow goes last, though it came first. Before that, who holds least goes first.
  const order = []
  const queue = async (path, from) => {
    order.push(ask(end, path, { from }))
    await wait(30)
  }
  await queue('/was-slow', A)
  await queue('/with-two', C)
  await queue('/with-none', '203.0.113.6')
  free() // one of C's, which has two then
  await now('/was-slow')
  const paths = behind.asked.map(({ path }) => path)
  assert.deepEqual(paths.slice(-3), ['/with-none', '/with-two', '/was-slow'])
  assert.ok((await Promise.all(order)).every(({ status }) => status === 200))
  assert.ok(waited > 400, `who was slow waited ${waited} ms for the place of a slow one`)
  while (held.length) free()
})

test('one address cannot fill the queue', async (t) => {
  const end = await far(t, { PATIENCE: 1_500 }), held = []
  const behind = await server(t, (request) => (request.path === '/hold' ? held.push(request) : answered(request)))
  await board(t, end, behind).opened
  const holds = Array.from({ length: 6 }, () => ask(end, '/hold'))
  await until(() => held.length === 6, 'all places are taken')
  const many = Array.from({ length: 40 }, () => ask(end, '/', { from: '203.0.113.9' }))
  const quick = (await Promise.all(many)).filter(({ status, after }) => status === 503 && after < 1_000)
  assert.equal(quick.length, 8, '32 of one address may wait')
  while (held.length) answered(held.shift())
  await Promise.all(holds)
})

test('a client that leaves gives its place back, before the answer and in the middle of it', async (t) => {
  const end = await far(t)
  const behind = await server(t, ({ path, socket }) => path === '/half' && socket.write('HTTP/1.1 200 OK\r\ncontent-length: 100000\r\n\r\nabc'))
  const one = await board(t, end, behind).opened
  for (const path of ['/never', '/half']) {
    const before = behind.asked.length, gone = ask(end, path, { each: () => gone.request.socket.resetAndDestroy() })
    await until(() => behind.asked.length > before, 'it has a place')
    if (path === '/never') gone.request.socket.resetAndDestroy()
    await gone
    await until(() => one.all.size === 0, `${path}: its place is free`)
  }
})

test('a body that drips takes no place from anybody, whether its length is known or not', async (t) => {
  const end = await far(t, { STALL: 400, SLOW: 1_500 }), behind = await server(t, (request) => request.path === '/up' || answered(request))
  const one = await board(t, end, behind).opened
  const drips = (headers) => Array.from({ length: 6 }, () => ask(end, '/up', { method: 'POST', headers, body: (request) => {
    const drop = setInterval(() => request.write('x'), 100) // each pause is far shorter than STALL
    request.on('close', () => clearInterval(drop)).on('error', () => clearInterval(drop))
  } }))
  const known = drips({ 'content-length': 40_000 })
  await until(() => one.all.size === 6, 'all places are taken')
  await wait(500)
  const honest = await Promise.all(Array.from({ length: 6 }, () => ask(end)))
  assert.ok(honest.every(({ status, after }) => status === 200 && after < 1_000), honest.map(({ status, after }) => `${status} ${after}`).join())
  for (const { request } of known) request.destroy()
  await until(() => one.all.size === 0, 'the places are free')
  const asked = behind.asked.length, unknown = await Promise.all(drips({}))
  assert.deepEqual([...new Set(unknown.map(({ status }) => status)), behind.asked.length], [408, asked])
})

test('an upload that goes on keeps its place, however long it takes', async (t) => {
  buffers(t, 65_536) // since a board has no megabytes of it in hand either
  const end = await far(t, { STALL: 300, SILENT: 1_500 }), size = 3_000_000, from = '203.0.113.9'
  const behind = await server(t, (request) => {
    if (request.path !== '/up') return answered(request)
    // A server that is slow to take it: it stops after each bit, and the far end has to wait for room.
    let got = request.rest.length, due = 100_000
    request.more = (some) => {
      got += some.length
      if (got >= due) {
        due += 100_000
        request.socket.pause()
        setTimeout(() => request.socket.resume(), 100)
      }
      if (got === size) answered(request, String(got))
    }
  })
  await board(t, end, behind).opened
  // One phone sends something large and asks for small things meanwhile, more at once than it has places.
  let done = false
  const up = ask(end, '/up', { from, method: 'POST', headers: { 'content-length': size }, body: Buffer.alloc(size) }).finally(() => { done = true })
  while (!done) {
    for (const { status } of await Promise.all(Array.from({ length: 6 }, () => ask(end, '/', { from })))) assert.equal(status, 200)
    await wait(20)
  }
  const sent = await up
  assert.deepEqual([sent.status, sent.body.toString()], [200, String(size)])
  assert.ok(sent.after > 2_500, `it took ${sent.after} ms, which is too short to show anything`)
})

test('a download that goes on keeps its place, with pauses as a buffer makes them', async (t) => {
  const end = await far(t, { STALL: 300, PATIENCE: 600, AGAIN: 20 }), body = Buffer.alloc(12_000_000)
  const one = await board(t, end, await server(t, (request) => answered(request, request.path === '/long' ? body : 'ok'))).opened
  // Six take a megabyte at a time and then nothing for a while. Others ask in vain.
  const reads = Array.from({ length: 6 }, () => {
    let got = 0, due = 1_000_000
    const one = ask(end, '/long', { each: (some) => {
      got += some.length
      if (got < due) return
      due += 1_000_000
      one.request.answer.pause()
      setTimeout(() => one.request.answer.resume(), 400)
    } })
    return one
  })
  await until(() => one.all.size === 6, 'all places are taken')
  await wait(500)
  const vain = await Promise.all(Array.from({ length: 3 }, () => ask(end)))
  assert.deepEqual(vain.map(({ status }) => status), [503, 503, 503], 'there were too few to need a place')
  assert.deepEqual((await Promise.all(reads)).map(({ status, cut }) => [status, cut]), Array(6).fill([200, false]))
})

test('an answer that begins before the upload is over is not taken for a slow one', async (t) => {
  const end = await far(t, { STALL: 300, SAVED: 1 }), held = []
  const behind = await server(t, async (request) => {
    if (request.path === '/hold') return held.push(request)
    if (request.path !== '/early') return answered(request)
    request.socket.write('HTTP/1.1 200 OK\r\ncontent-length: 400000\r\n\r\n')
    for (let n = 0; n < 40; n++) {
      request.socket.write(Buffer.alloc(10_000))
      await wait(30)
    }
  })
  await board(t, end, behind).opened
  const early = ask(end, '/early', { method: 'POST', headers: { 'content-length': 10_000_000 }, body: async (request) => {
    request.on('error', () => {})
    for (let n = 0; n < 40; n++) {
      request.write(Buffer.alloc(10_000))
      await wait(30)
    }
  } })
  const holds = Array.from({ length: 5 }, () => ask(end, '/hold'))
  await until(() => held.length === 5, 'all places are taken')
  const next = ask(end), got = await early
  assert.deepEqual([got.status, got.cut, got.body.length], [200, false, 400_000])
  assert.equal((await next).status, 200)
  early.request.destroy()
  while (held.length) answered(held.shift())
  await Promise.all(holds)
})

test('answers whose place was given back do not pile up', async (t) => {
  buffers(t, 8_192) // so that what a client does not read stays in the object
  const reads = async (changes, hold) => {
    const end = await far(t, { TICK: 200, ...changes })
    end.cuts()
    const one = await board(t, end, await server(t, (request) => answered(request, Buffer.alloc(100_000)))).opened, all = []
    for (let n = 0; n < 12; n++) {
      // A client that takes nothing at all, and then everything. workerd itself keeps some 60 KB for it.
      const socket = net.connect({ port: end.ports.key, host: '127.0.0.1', highWaterMark: 1 }).pause().on('error', () => {})
      socket.write(`GET / HTTP/1.1\r\nhost: pds.example.com\r\nx-proto: https\r\ncf-connecting-ip: 10.2.0.${n}\r\nconnection: close\r\n\r\n`)
      all.push(socket)
      await until(() => one.counts[END] === n + 1, 'its place is free')
    }
    await wait(hold)
    const sizes = await Promise.all(all.map((socket) => new Promise((done) => {
      let got = 0
      socket.on('data', (some) => { got += some.length }).on('close', () => done(got)).resume()
    })))
    return sizes.filter((got) => got > 100_000).length
  }
  const whole = await reads({ LEFT: 300_000 }, 100)
  assert.ok(whole >= 3 && whole <= 9, `${whole} of 12 were kept`)
  assert.equal(await reads({ GONE: 700, SAVED: 1 }, 1_500), 0, 'who takes nothing is not waited for')
  assert.equal(await reads({}, 1_500), 12, 'and nobody is cut without need')
})

test('a slow client costs a place only until somebody needs it', async (t) => {
  const end = await far(t, { STALL: 300, SAVED: 300, SILENT: 1_500, SLOW: 600 }), held = []
  const behind = await server(t, ({ path, socket }) => {
    if (path === '/hold') return held.push(socket)
    if (path === '/long') {
      socket.write('HTTP/1.1 200 OK\r\ncontent-length: 1000000000\r\n\r\n')
      const go = () => { while (!socket.destroyed && socket.write(Buffer.alloc(65_536))) { /* on */ } }
      socket.on('drain', go)
      return go()
    }
    answered({ socket })
  })
  const one = await board(t, end, behind).opened
  // A small body that does not come never gets as far as the board.
  const part = await ask(end, '/signin', { method: 'POST', headers: { 'content-length': 100 }, body: (request) => request.write('{"password":"a-password"') })
  assert.deepEqual([part.status, part.json.error, behind.asked.length], [408, 'RequestTimeout', 0])
  // Six that do not read take all places, each from an address of its own.
  const stuck = Array.from({ length: 6 }, () => {
    const request = ask(end, '/long', { each: () => {} })
    request.request.on('response', (response) => response.pause())
    return request
  })
  await until(() => one.all.size === 6, 'all places are taken')
  await wait(900)
  const honest = await Promise.all(Array.from({ length: 5 }, () => ask(end)))
  assert.deepEqual(honest.map(({ status }) => status), [200, 200, 200, 200, 200])
  for (const { request } of stuck) request.answer?.resume()
  for (const { request } of stuck) request.destroy()
  await until(() => one.all.size === 0, 'whoever left has no place')
  // Six with a large body that stops halfway.
  const half = Array.from({ length: 6 }, () => ask(end, '/hold', { method: 'POST', headers: { 'content-length': 60_000 },
    body: (request) => request.write(Buffer.alloc(100)) }))
  await until(() => one.all.size === 6, 'all places are taken')
  assert.equal((await ask(end)).status, 200)
  for (const { request } of half) request.destroy()
  await until(() => one.all.size === 0, 'whoever left has no place')
  // And six that the server never answers: their clients may have left.
  const silent = Array.from({ length: 6 }, () => ask(end, '/hold'))
  await until(() => one.all.size === 6, 'all places are taken')
  const late = await ask(end)
  assert.equal(late.status, 200)
  assert.ok(late.after > 1_000, `${late.after} ms`)
  for (const { request } of silent) request.destroy()
})

// ---------------------------------------------------------------------------
// Readers.

test('a reader gets every message whole and in order, however the frames were cut', async (t) => {
  const end = await far(t)
  const sent = [0, 1, 125, 126, 8_180, 8_192, 20_000, 65_535, 65_536, 300_000].map((size) => randomBytes(size))
  let socket
  const behind = await server(t, async (request) => {
    socket = request.socket
    const all = Buffer.concat([Buffer.from(WELCOME), event('first', 1), ...sent.map((each) => event(each)), event('', 9), event('caf\u00e9', 1)])
    socket.write(all.subarray(0, WELCOME.length + 30)) // the first news in one piece with the head
    await inPieces(socket, all.subarray(WELCOME.length + 30), 3_000)
    for (const byte of Buffer.concat(sent.slice(0, 4).map((each) => event(each)))) {
      socket.write(Buffer.from([byte]))
      await wait(1)
    }
  })
  const one = await board(t, end, behind).opened, got = await reader(end, { from: '203.0.113.9' })
  await until(() => got.messages.length === 16, 'all messages', 10_000)
  const want = [[0x81, Buffer.from('first')], ...sent.map((each) => [0x82, each]), [0x81, Buffer.from('caf\u00e9')], ...sent.slice(0, 4).map((each) => [0x82, each])]
  for (const [n, [kind, payload]] of want.entries()) assert.deepEqual([got.messages[n][0], sum(got.messages[n][1])], [kind, sum(payload)], `message ${n}`)
  const { head } = behind.asked[0]
  for (const line of ['connection: upgrade', 'upgrade: websocket', 'sec-websocket-version: 13', 'x-forwarded-for: 203.0.113.9']) assert.ok(head.includes(`\r\n${line}`), head)
  assert.equal(one.frames[0].flag, 1)
  // The server's goodbye goes on as it is.
  socket.write(event(Buffer.concat([Buffer.from([1013 >> 8, 1013 & 255]), Buffer.from('later')]), 8))
  await until(() => got.over, 'it is closed')
  assert.deepEqual(got.over, [1013, 'later'])
  await until(() => one.all.size === 0, 'its place is free')
})

test('only who follows the events has a place for readers', async (t) => {
  const end = await far(t, { STALL: 300, SAVED: 1, SILENT: 900 })
  const behind = await server(t, async (request) => {
    if (request.method !== 'GET') return answered(request, `${request.method} ${await whole(request)}`)
    if (request.path === '/big') return answered(request, Buffer.alloc(20_000_000))
    if (request.path === NEWS) request.socket.write(WELCOME) // and any other is never answered
  })
  const one = await board(t, end, behind).opened
  const headers = { connection: 'upgrade', upgrade: 'websocket', 'sec-websocket-version': '13', 'sec-websocket-key': 'dGhlIHNhbXBsZSBub25jZQ==' }
  for (const method of ['POST', 'PUT', 'OPTIONS', 'DELETE']) {
    for (const path of ['/', NEWS]) {
      const got = await ask(end, path, { method, headers: { ...headers, 'content-length': 5 }, body: 'abcde' })
      assert.deepEqual([got.status, got.body.toString()], [200, `${method} abcde`])
    }
  }
  const big = Array.from({ length: 5 }, () => {
    const each = ask(end, '/big', { from: '203.0.113.9', headers })
    each.request.on('response', (response) => response.pause())
    return each
  })
  await until(() => one.all.size === 4, 'one address has its four places')
  const first = await reader(end)
  assert.ok(first.head.startsWith('HTTP/1.1 101'), first.head)
  assert.deepEqual(one.frames.filter(({ type }) => type === OPEN).map(({ flag }) => flag), [...Array(12).fill(0), 1])
  for (const { request } of big) request.destroy()
  // A place is not for keeps before the server has said 101.
  first.socket.destroy()
  await until(() => one.all.size === 0, 'the places are free')
  for (let n = 0; n < 5; n++) reader(end, { path: `${NEWS}?silent` })
  await until(() => one.all.size === 5, 'all places for readers are taken')
  assert.ok((await reader(end)).head.startsWith('HTTP/1.1 101'))
})

test('if all places for readers are taken, the one that was there longest makes room', async (t) => {
  const end = await far(t, { STAY: 1_000, AGAIN: 20 }), behind = await server(t, ({ socket }) => socket.write(WELCOME))
  const one = await board(t, end, behind).opened, all = []
  for (let n = 0; n < 5; n++) {
    all.push(await reader(end))
    await wait(50)
  }
  const began = Date.now(), next = await reader(end)
  assert.ok(next.head.startsWith('HTTP/1.1 101'), next.head)
  assert.ok(Date.now() - began > 500, 'nobody goes before their time')
  await until(() => all[0].over, 'the first is closed')
  assert.deepEqual(all.map(({ over }) => over), [[1001, 'come back with your cursor'], null, null, null, null])
  assert.equal(one.all.size, 5)
})

test('an event that is larger than any can be is not waited for', async (t) => {
  const end = await far(t), head = Buffer.from([0x82, 127, 0, 0, 0, 0, 0, 0x80, 0, 1]) // 8 MB and a byte
  const one = await board(t, end, await server(t, ({ socket }) => socket.write(Buffer.concat([Buffer.from(WELCOME), head])))).opened
  const got = await reader(end)
  await until(() => got.over, 'it is closed')
  assert.equal(one.frames.find(({ type }) => type === RESET)?.flag, 3)
})

test('a reader that is refused gets the answer, and one that leaves or loses the board is ended', async (t) => {
  const end = await far(t), sockets = []
  const behind = await server(t, (request) => {
    if (request.path.endsWith('refused')) return request.socket.end('HTTP/1.1 400 Bad Request\r\ncontent-length: 2\r\n\r\nno')
    request.socket.write(WELCOME)
    sockets.push(request.socket)
  })
  const one = await board(t, end, behind).opened
  assert.ok((await reader(end, { path: `${NEWS}?refused` })).head.startsWith('HTTP/1.1 400'))
  const leaves = await reader(end), stays = await reader(end), cut = await reader(end), odd = await reader(end)
  assert.equal(one.all.size, 4)
  leaves.socket.destroy()
  await until(() => one.all.size === 3, 'the one that left has no place')
  sockets[2].destroy()
  await until(() => cut.over, 'the one the server let go is told')
  assert.deepEqual(cut.over, [1001, 'come back with your cursor'])
  sockets[3].write(Buffer.from([0x02, 1, 65])) // a part of a message, which this server never sends
  await until(() => odd.over, 'a stream that is no WebSocket is ended')
  assert.equal(one.frames.filter(({ type }) => type === RESET).at(-1).flag, 3)
  one.ws.close()
  await until(() => stays.over, 'the rest are told that the board is gone')
  assert.deepEqual(stays.over, [1001, 'come back with your cursor'])
})

test('a reader only listens, and one that does not read is given no more than its share', async (t) => {
  const end = await far(t, { GIVEN: 1_000_000, UNREAD: 3_000_000, LEAVING: 1_500 })
  end.expected = /readers that do not read|aborted|abort/i
  let most = 0
  const behind = await server(t, async ({ path, socket }) => {
    if (!path.startsWith(NEWS)) return answered({ socket })
    socket.write(WELCOME)
    let given = 0
    while (path.endsWith('much') && !socket.destroyed && given < 20_000_000) {
      given += 50_000
      if (!socket.write(event(Buffer.alloc(50_000)))) await drained(socket)
    }
    most = Math.max(most, given)
  })
  const one = await board(t, end, behind).opened, talks = await reader(end)
  talks.send('hello')
  await until(() => talks.over, 'it is closed')
  assert.deepEqual(talks.over, [1008, 'a reader only listens'])
  await until(() => one.all.size === 0, 'its place is free')
  assert.ok(!behind.asked[0].rest.length, 'the server heard nothing of it')
  talks.socket.destroy()

  // Each is given a million bytes, and takes none of them.
  const mute = []
  for (let n = 0; n < 4; n++) {
    const each = await reader(end, { path: `${NEWS}?much` })
    each.socket.pause()
    mute.push(each)
    await until(() => one.all.size === 0, 'it was given its share', 10_000)
  }
  const late = await reader(end)
  assert.ok(late.head.startsWith('HTTP/1.1 503') && /retry-after: 60/i.test(late.head), late.head)
  assert.equal((await ask(end)).status, 200, 'others are served all the same')
  // They were told to go and did not, so the object starts anew and the board comes back.
  await wait(1_600)
  await reader(end)
  assert.equal((await one.closed)[0], 1006)
  for (const { socket } of mute) socket.destroy()
  await board(t, end, behind).opened
  assert.ok((await reader(end)).head.startsWith('HTTP/1.1 101'))
  assert.ok(most < 12_000_000, `the server gave ${most} bytes, where nobody read`)
  assert.equal(end.made(), 2)
})

test('the object sleeps, and wakes as what it was, or as what the key says by then', async (t) => {
  // workerd lets an object sleep after ten seconds, so all of these sleep side by side. (It does not
  // while pings come. Cloudflare's documentation says that there they are answered without waking it.)
  // `env` is what the object finds when it wakes: after a change of the key it may be newer code.
  const scene = async (env, source = []) => {
    const end = await far(t, {}, [['super(ctx, env)\n', `super(ctx, env = globalThis.slept ? { ...env, ${env} } : env)\n    globalThis.slept = true\n`], ...source]), sockets = []
    const behind = await server(t, (request) => {
      if (request.path !== NEWS) return answered(request)
      request.socket.write(WELCOME)
      sockets.push(request.socket)
    })
    const one = await board(t, end, behind, { headers: { quiet: '1' } }).opened, got = await reader(end), other = await reader(end)
    sockets[0].write(event('before'))
    await until(() => got.messages.length === 1, 'it has the first')
    assert.equal((await ask(end)).status, 200)
    return { end, one, got, other, sockets, words: () => got.messages.map(([, words]) => words.toString()) }
  }
  const same = await scene(''), taken = await scene("TUNNEL_KEY: '', VERSION: { timestamp: '2027-01-05' }")
  const changed = await scene(`TUNNEL_KEY: '${OTHER}', VERSION: { timestamp: '2027-01-05' }`)
  const older = await scene(`TUNNEL_KEY: '${OTHER}', VERSION: { timestamp: '2027-01-01' }`)
  // Cloudflare may also end an object in the middle of a message, which workerd does only if nothing keeps it awake.
  const middle = await scene('', [[' || stream.part)', ')'], ['    if (is.mid) this.tick()\n    else this.rest()', '    this.rest()']])
  middle.sockets[0].write(event('half').subarray(0, 4))
  await wait(11_000)
  for (const { end } of [same, taken, changed, older, middle]) assert.equal(end.made(), 1)

  const before = spent(same.end)
  same.sockets[0].write(Buffer.concat([event('after'), event('and more').subarray(0, 4)]))
  await until(() => same.got.messages.length === 2, 'it has the next')
  assert.equal(same.end.made(), 2, 'the object slept')
  const cost = spent(same.end) - before
  t.diagnostic(`the message that woke it: ${cost.toFixed(2)} ms`)
  assert.ok(cost < 10, `${cost} ms`)
  same.sockets[0].write(event('and more').subarray(4))
  await until(() => same.got.messages.length === 3, 'it has the last')
  assert.deepEqual(same.words(), ['before', 'after', 'and more'])
  assert.equal((await ask(same.end)).status, 200)
  assert.deepEqual(same.one.frames.filter(({ type }) => type === OPEN).map(({ id }) => id), [1, 2, 3, 4], 'the ids go on')
  same.one.ws.close()
  await until(() => same.got.over && same.other.over, 'both are told that the board is gone')

  // With the key gone or changed, not even the event that woke it gets out.
  for (const { one, got, other, sockets, words } of [taken, changed]) {
    sockets[0].write(event('from a stranger'))
    assert.deepEqual(await one.closed, [4003, 'another key'])
    await until(() => got.over && other.over, 'the readers are closed')
    assert.deepEqual(words(), ['before'])
  }
  // But an older version that wakes does not throw out a board that came by way of the newer one.
  older.sockets[0].write(event('after'))
  await until(() => older.got.messages.length === 2, 'it has the next')
  assert.equal(older.end.made(), 2)
  assert.equal((await ask(older.end)).status, 200)

  middle.sockets[0].write(event('half').subarray(4))
  await until(() => middle.got.over, 'the reader is closed, since the first half is gone')
  assert.equal(middle.end.made(), 2)
  assert.deepEqual([middle.words(), middle.other.over], [['before'], null])
})

// ---------------------------------------------------------------------------
// What it costs. Cloudflare may stop an object that computes for more than 10 ms
// after one message, and a Worker that does so for one request.

test('no single message costs near to ten milliseconds', async (t) => {
  const end = await far(t), held = [], sockets = []
  end.cuts()
  const behind = await server(t, async (request) => {
    if (request.path === '/hold') return held.push(request)
    if (request.path !== NEWS) return answered(request, request.method === 'POST' ? String((await whole(request)).length) : 'ok')
    request.socket.write(WELCOME)
    sockets.push(request.socket)
  })
  const one = await board(t, end, behind, { headers: { quiet: '1' } }).opened
  const settled = async () => {
    for (let was = -1, now = spent(end); was !== now; now = spent(end)) {
      was = now
      await wait(4)
    }
    return spent(end)
  }
  /** Does one thing at a time, and waits after each until workerd rests. The dearest of them counts. */
  const cost = async (name, count, what, first = () => {}) => {
    const all = []
    for (let n = 0; n < count; n++) {
      await first(n)
      const before = await settled()
      await what(n)
      all.push(await settled() - before)
    }
    all.sort((a, b) => a - b)
    t.diagnostic(`${name}: ${all[count >> 1].toFixed(2)} ms, at most ${all.at(-1).toFixed(2)} ms`)
    return all.at(-1)
  }
  const dear = {}
  const small = async () => assert.equal((await ask(end)).status, 200)
  for (let n = 0; n < 200; n++) await small() // so that what is measured is warm
  dear.small = await cost('a small request, all of its messages', 60, small)
  dear.post = await cost('a post of 30,000 bytes, all of its messages', 30, async () => {
    assert.equal((await ask(end, '/', { method: 'POST', body: Buffer.alloc(30_000) })).status, 200)
  })

  let follows = null
  const got = await reader(end), other = await reader(end)
  const tells = async (n, size) => {
    const due = got.messages.length + 1
    sockets[0].write(event(Buffer.alloc(size, n)))
    await until(() => got.messages.length === due, 'the event is there')
  }
  dear.event = await cost('an event of 5,000 bytes', 60, (n) => tells(n, 5_000))

  // One frame for a stream whose client waits for it, with and without a full queue.
  const long = ask(end, '/hold', { from: '203.0.113.1', each: (some) => { came += some.length } })
  let came = 0
  await until(() => held.length === 1, 'it is asked')
  held[0].socket.write('HTTP/1.1 200 OK\r\ncontent-length: 100000000\r\n\r\n')
  const piece = async () => {
    const due = came + 8_192
    held[0].socket.write(Buffer.alloc(8_192))
    await until(() => came >= due, 'the piece is there')
  }
  dear.piece = await cost('8 KiB of an answer', 60, piece)
  const holds = Array.from({ length: 5 }, (_, n) => ask(end, '/hold', { from: `203.0.113.${n + 2}` }))
  await until(() => held.length === 6, 'all places are taken')
  const queue = Array.from({ length: 128 }, (_, n) => ask(end, '/', { from: `198.51.100.${n}` }))
  await wait(300)
  dear.crowd = await cost('8 KiB of an answer while 128 wait, and a look at all of them', 20, piece)
  long.request.destroy()
  while (held.length) answered(held.pop())
  await Promise.all([...holds, ...queue])

  // The last frame of a large event has all of it passed on at once. A commit has 2 MB at most.
  const large = event(Buffer.alloc(2_000_000)), last = large.length - 8_192
  dear.large = await cost('the last 8 KiB of an event of 2 MB', 6, async () => {
    const due = follows.messages.length + 1
    sockets.at(-1).write(large.subarray(last))
    await until(() => follows.messages.length === due, 'the event is there')
  }, async (n) => {
    if (n % 3 === 0) follows = await reader(end) // one is given 8 MB and no more
    const due = one.counts[DATA] + last / 8_192
    sockets.at(-1).write(large.subarray(0, last))
    await until(() => one.counts[DATA] >= due, 'all but the last is there')
  })

  dear.words = await cost('what a reader says, of 60,000 bytes', 1, async () => {
    other.socket.write(masked(Buffer.alloc(60_000)))
    await until(() => other.over, 'it is closed')
  })
  for (const [name, most] of Object.entries(dear)) assert.ok(most < 10, `${name}: ${most} ms`)
})
