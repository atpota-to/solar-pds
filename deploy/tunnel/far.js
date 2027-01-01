// The far end of a board's tunnel: one Cloudflare Worker and one Durable
// Object, in the account of whoever owns the board.
//
// The board stands on a home network and dials out to here, with a key that
// both ends know, over one WebSocket that stays open. Whatever is asked of the
// server's public name comes to the Worker. The object turns each request into
// a stream of plain HTTP/1.1, sends it to the board in frames, and turns what
// comes back into the answer. README.md beside this file has the steps for an
// owner, the frames, and what Cloudflare can read on the way, which is all of it.
//
// Nothing here writes to a log. What is refused is said to whoever asked.
import { DurableObject } from 'cloudflare:workers'

// The frames: one byte of type, one for a flag or a reason, two of the stream's
// number, and what they carry.
const OPEN = 2, DATA = 3, END = 4, RESET = 5, CREDIT = 6
const DONE = 0, REFUSED = 1, BROKEN = 3
const PATH = '/.tunnel/1'

// Sizes, in bytes.
const HEAD = 16_384 // the head of a request or of an answer
const PIECE = 16_384 // what one frame carries at most
const WINDOW = 65_536 // what this end holds of one answer
const LEAST = 4_096 // below this much room an upload waits for more, so that frames are not tiny
const MOST = 2 ** 31 - 1 // the room that the board may give in all
const SMALL = 32_768 // a body up to this size is collected before the board hears of it
const EVENT = 8 << 20 // the largest message for a reader
const GIVEN = 8 << 20 // what a reader is given in one connection
const UNREAD = 64 << 20 // what all readers together may have been given and not read

// Times, in milliseconds.
const ALIVE = 75_000 // a board that says nothing for this long is gone
const TICK = 10_000 // how often that is looked at while something is under way
const SLOW = 30_000 // how long a small body may take
const PATIENCE = 10_000 // how long a request waits for a place on the board
const AGAIN = 250 // how often those who wait are looked at
const STALL = 2_000 // a client that keeps its stream waiting this long may lose its place
const SILENT = 100_000 // and so may one whose answer has not begun by then
const REMEMBER = 60_000 // how long a slow client goes after the others
const LEAVING = 60_000 // how long readers that were closed may take to go

// Numbers.
const SHARE = 4 // places that one address may have
const QUEUE = 128 // requests that may wait, a quarter of them from one address
const SAID = 20 // messages a reader may send, which has nothing to say

// The address that Cloudflare gives for a request from anybody's Worker.
const WORKERS = '2a06:98c0:3600::103'

const text = new TextEncoder()
const read = new TextDecoder('utf-8', { ignoreBOM: true })

const say = (status, error, message, more = {}) =>
  new Response(JSON.stringify({ error, message }), {
    status,
    headers: {
      'content-type': 'application/json',
      'cache-control': 'no-store',
      'access-control-allow-origin': '*',
      ...more,
    },
  })
const away = () =>
  say(503, 'ServiceUnavailable', 'This server is not connected at the moment', { 'retry-after': '30' })
const lost = () =>
  say(502, 'UpstreamFailure', 'The server went away before it had answered. What was asked may have been done')

// ---------------------------------------------------------------------------
// The Worker: who may come in, and with which headers.

const hash = (words) => crypto.subtle.digest('SHA-256', text.encode(words))

/** Whether a board brought the key. Both are hashed, so the time taken tells nothing of either. */
async function knows(request, key) {
  const given = (request.headers.get('authorization') ?? '').replace(/^Bearer /i, '').trim()
  const [one, other] = await Promise.all([hash(given), hash(key)])
  return crypto.subtle.timingSafeEqual(one, other)
}

/** Which key it is, in a form that gives nothing of it away. */
const marks = new Map()
async function mark(key) {
  if (!marks.has(key)) {
    const bytes = new Uint8Array(await hash(`solarpds tunnel ${key}`), 0, 16)
    marks.set(key, [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join(''))
  }
  return marks.get(key)
}

/** Whom a request counts for: an address, an IPv6 network of 64 bits, or the site a Worker belongs to. */
function counts(address, site) {
  if (address === WORKERS) return `worker ${site}`
  if (!address.includes(':')) return address
  const [front, back] = address.split('::').map((part) => (part ? part.split(':') : []))
  const gap = back ? Array(Math.max(0, 8 - front.length - back.length)).fill('0') : []
  const all = [...front, ...gap, ...(back ?? [])]
  return all.slice(0, 4).map((part) => parseInt(part, 16).toString(16)).join(':')
}

/** A small body, or null if it did not come whole in time. */
async function collected(request, size) {
  let timer
  const late = new Promise((done) => { timer = setTimeout(done, SLOW, null) })
  try {
    const body = await Promise.race([request.arrayBuffer(), late])
    return body?.byteLength === size ? body : null
  } catch {
    return null
  } finally {
    clearTimeout(timer)
  }
}

// What is between the client and Cloudflare only, and what nobody but this
// file may say: who is asking, and by which way.
const DROPPED = new Set(['connection', 'keep-alive', 'proxy-connection', 'te', 'trailer', 'upgrade',
  'transfer-encoding', 'expect', 'forwarded', 'x-real-ip', 'true-client-ip', 'cdn-loop', 'accept-encoding'])
const OURS = /^(cf-|x-forwarded-|x-tunnel-|sec-websocket-)/

export default {
  async fetch(request, env) {
    const key = (env.TUNNEL_KEY ?? '').trim()
    if (key.length < 32) return say(503, 'NoKey', 'TUNNEL_KEY is missing or shorter than 32 characters')
    const url = new URL(request.url)
    const headers = new Headers()
    const more = { headers, redirect: 'manual', signal: request.signal }

    if (url.pathname.startsWith('/.tunnel/')) {
      if (url.pathname !== PATH) return say(404, 'NotFound', 'This far end speaks version 1')
      if (!(await knows(request, key))) return say(403, 'WrongKey', 'That is not the key')
      if (request.headers.get('upgrade')?.toLowerCase() !== 'websocket') {
        return say(426, 'NoUpgrade', 'A board comes by WebSocket', { upgrade: 'websocket' })
      }
      // The key stays here. The object is told which one it was.
      for (const [name, value] of request.headers) if (name.startsWith('x-tunnel-')) headers.set(name, value)
      headers.set('upgrade', 'websocket')
      headers.set('x-tunnel-mark', await mark(key))
      return ask(env, new Request(request.url, more))
    }
    if (url.protocol === 'http:') {
      url.protocol = 'https:'
      return new Response(null, { status: 308, headers: { location: url.href } })
    }
    // A name of the board's own. Whoever asks there first would settle where
    // the object lives, so nobody else gets as far as the object.
    if (url.hostname.startsWith('tunnel.')) return say(404, 'NotFound', 'Only a board is answered here')

    for (const [name, value] of request.headers) {
      if (!DROPPED.has(name) && !OURS.test(name)) headers.append(name, value)
    }
    const from = request.headers.get('cf-connecting-ip') ?? ''
    if (from) headers.set('x-forwarded-for', from)
    headers.set('x-tunnel-who', counts(from, request.headers.get('cf-worker')))
    headers.set('x-tunnel-mark', await mark(key))
    // Cloudflare writes its own list over the client's, and keeps that here.
    const takes = request.cf?.clientAcceptEncoding
    if (takes) headers.set('accept-encoding', takes)
    if (request.headers.get('upgrade')?.toLowerCase() === 'websocket') headers.set('upgrade', 'websocket')

    if (request.method === 'GET' || request.method === 'HEAD') {
      // Neither has a body, so a length would promise what never comes.
      headers.delete('content-length')
      return ask(env, new Request(request.url, { ...more, method: request.method }))
    }
    // A sign-in or a post is collected first. A client that is slow with it
    // then takes no place on the board.
    const size = Number(request.headers.get('content-length') ?? NaN)
    if (request.body && size > 0 && size <= SMALL) {
      const body = await collected(request, size)
      if (!body) return say(408, 'RequestTimeout', 'The request did not come whole')
      return ask(env, new Request(request.url, { ...more, method: request.method, body }))
    }
    return ask(env, new Request(request, more))
  },
}

/** Asks the object. If it breaks down, its error is not for the client. */
async function ask(env, request) {
  try {
    return await env.BOARD.getByName('board').fetch(request)
  } catch {
    return lost()
  }
}

// ---------------------------------------------------------------------------
// The object: streams over the board's socket.

/** One request on its way, as this end sees it. */
class Stream {
  constructor(id, room, who, upgrade) {
    this.id = id
    this.who = who
    this.upgrade = upgrade // it asked for a WebSocket
    this.room = room // what may still be sent to the board
    this.window = WINDOW // what the board may still send
    this.queue = [] // what came and was not read
    this.ended = false // the answer has come whole
    this.broken = null // or it never will, and why
    this.came = null // wakes whoever waits for more of the answer
    this.gave = null // wakes whoever waits for room
    this.asked = Date.now()
    this.begun = false // the head of the answer is here
    this.slow = 0 // since when it has waited for its client, or 0
    this.reader = null // the socket of a reader, once it has one
  }

  /** Waits for the client, and notes since when. */
  async client(what) {
    this.slow = Date.now()
    try {
      return await what
    } finally {
      this.slow = 0
    }
  }

  /** How early its turn is to give its place to somebody who waits. Infinity if it may keep it. */
  turn(now, stall) {
    if (this.slow) return now - this.slow >= stall ? this.slow : Infinity
    // The client of one that has no answer for so long may have left.
    return !this.begun && now - this.asked >= SILENT ? now : Infinity
  }

  put(some) {
    this.queue.push(some)
    this.wake()
  }

  end(why) {
    if (why) this.broken ??= why
    else this.ended = true
    this.wake()
  }

  wake() {
    this.came?.()
    this.gave?.()
  }

  /** The next bytes of the answer, or null after the last. */
  async next() {
    while (!this.queue.length) {
      if (this.broken) throw this.broken
      if (this.ended) return null
      await new Promise((go) => { this.came = go })
    }
    return this.queue.shift()
  }

  /** Waits until a frame that is worth sending may go, and says how much it may carry. */
  async space() {
    for (;;) {
      if (this.broken || this.ended) throw this.broken ?? new Error('it was answered')
      // The board gives room back before it owes more than three quarters
      // of its window, so there is always more than this to come.
      if (this.room >= LEAST) return Math.min(this.room, PIECE)
      await new Promise((go) => { this.gave = go })
    }
  }
}

/** The answer of the server, read from a stream. */
class Answer {
  constructor(stream, give) {
    this.stream = stream
    this.give = give // gives the board room for what was passed on
    this.rest = new Uint8Array(0) // what came and was not used
    this.held = 0 // for how much of it the board has no room yet
  }

  /** Gets more. What is left of the last piece is put in front, which is a part of a line at most. */
  async more() {
    // Room is given in quarters of the window, to save frames.
    const used = this.held - this.rest.length
    if (used >= WINDOW / 4 && !this.stream.broken && !this.stream.ended) {
      this.give(used)
      this.held -= used
    }
    const some = await this.stream.next()
    if (!some) throw new Error('the answer was cut off')
    this.held += some.length
    if (!this.rest.length) {
      this.rest = some
      return
    }
    const all = new Uint8Array(this.rest.length + some.length)
    all.set(this.rest)
    all.set(some, this.rest.length)
    this.rest = all
  }

  take(count) {
    const some = this.rest.subarray(0, count)
    this.rest = this.rest.subarray(count)
    return some
  }

  /** The status and the headers. */
  async head() {
    let end = -1
    for (let at = 0; end < 0; ) {
      const line = this.rest.indexOf(10, at)
      if (line >= 0 && line + 2 < this.rest.length) {
        if (this.rest[line + 1] === 13 && this.rest[line + 2] === 10) end = line + 3
        at = line + 1
      } else {
        if (this.rest.length > HEAD) throw new Error('a head that is too long')
        at = line < 0 ? this.rest.length : line
        await this.more()
      }
    }
    const [first, ...lines] = read.decode(this.take(end)).split('\r\n')
    const status = Number(/^HTTP\/1\.1 (\d{3})(?: |$)/.exec(first)?.[1])
    if (!(status === 101 || (status >= 200 && status <= 599))) throw new Error('no answer in HTTP')
    const headers = new Headers()
    let length = null, chunked = false
    for (const line of lines.slice(0, -2)) {
      const colon = line.indexOf(':')
      const name = line.slice(0, colon).toLowerCase(), value = line.slice(colon + 1).trim()
      if (name === 'content-length') {
        if (length !== null || !/^\d{1,15}$/.test(value)) throw new Error('no length')
        length = Number(value)
      } else if (name === 'transfer-encoding') {
        if (chunked || value.toLowerCase() !== 'chunked') throw new Error('no encoding that is known')
        chunked = true
      } else if (!['connection', 'keep-alive', 'upgrade'].includes(name)) {
        headers.append(name, value) // which throws if it is no header
      }
    }
    if (chunked && length !== null) throw new Error('a length and chunks')
    return { status, headers, length, chunked }
  }

  /** A short line between chunks, without its end. */
  async line(most) {
    for (;;) {
      const at = this.rest.indexOf(10)
      if (at >= 0) return read.decode(this.take(at + 1)).replace(/\r?\n$/, '')
      if (this.rest.length > most) throw new Error('a line that is too long')
      await this.more()
    }
  }

  /** Passes `count` bytes on as they come. The board is given room only for what the client took. */
  async pass(count, writer) {
    while (count) {
      if (!this.rest.length) await this.more()
      const some = this.take(Math.min(count, this.rest.length))
      await this.stream.client(writer.write(some))
      count -= some.length
    }
  }

  /** The body, by its length or by its chunks. Anything else throws, since it may have been cut. */
  async body(length, writer) {
    if (length !== null) return this.pass(length, writer)
    for (;;) {
      const size = /^([0-9a-f]{1,8})(?:;.*)?$/i.exec(await this.line(1_024))?.[1]
      if (!size) throw new Error('no chunk')
      const count = parseInt(size, 16)
      if (!count) break
      await this.pass(count, writer)
      if (await this.line(2)) throw new Error('a chunk without its end')
    }
    while (await this.line(HEAD)) { /* what may follow the last chunk is not passed on */ }
  }
}

/** Where a WebSocket frame's payload begins and how long it is, or null if more is needed to tell. */
function opened(bytes) {
  if (bytes.length < 2) return null
  const short = bytes[1], view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length)
  // Whole messages only, without reserved bits, and the server masks nothing.
  if ((bytes[0] & 0xf0) !== 0x80 || short > 127) return { at: 0, size: Infinity }
  if (short < 126) return { at: 2, size: short }
  if (short === 126) return bytes.length < 4 ? null : { at: 4, size: view.getUint16(2) }
  return bytes.length < 10 ? null : { at: 10, size: Number(view.getBigUint64(2)) }
}

export class Board extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env)
    this.streams = new Map()
    this.waiting = []
    this.slow = new Map() // who lost a place for being slow, and when
    this.heard = 0
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('ping', 'pong'))
    // The object may have slept. Its sockets are still there, and each
    // has with it what has to be known of it.
    const boards = ctx.getWebSockets('board').map((socket) => [socket, socket.deserializeAttachment()])
      .filter(([, is]) => is).sort(([, one], [, other]) => other.since - one.since)
    ;[this.board, this.is] = boards[0] ?? [null, null]
    for (const socket of ctx.getWebSockets('reader')) {
      const is = socket.deserializeAttachment()
      if (is.over) continue
      const stream = new Stream(is.id, 0, is.who, true)
      Object.assign(stream, { reader: socket, is, part: null, begun: true })
      this.streams.set(is.id, stream)
      // The first part of a message was in the memory that is gone.
      if (is.mid || !this.board) this.close(stream)
    }
  }

  // The board's socket.

  alive() {
    if (!this.board) return false
    const ping = this.ctx.getWebSocketAutoResponseTimestamp(this.board)?.getTime() ?? 0
    return Date.now() - Math.max(ping, this.heard, this.is.since) < ALIVE
  }

  /** Sends a frame, whose first four bytes were left free. */
  send(type, flag, id, frame) {
    frame[0] = type
    frame[1] = flag
    frame[2] = id >> 8
    frame[3] = id & 255
    try {
      this.board?.send(frame)
    } catch { /* its close comes as an event */ }
  }

  reset(id, reason) {
    this.send(RESET, reason, id, new Uint8Array(4))
  }

  /** Gives the board room for more of an answer. */
  credit(stream, count) {
    stream.window += count
    const frame = new Uint8Array(8)
    new DataView(frame.buffer).setUint32(4, count)
    this.send(CREDIT, 0, stream.id, frame)
  }

  /** While something is under way, this keeps the object awake and finds a board that is gone. */
  tick() {
    this.timer ??= setTimeout(() => {
      this.timer = null
      if (this.board && !this.alive()) this.lose('silent', 1001)
      if (this.busy()) this.tick()
    }, TICK)
  }

  /** Lets the object sleep as soon as nothing is under way. */
  rest() {
    if (!this.timer || this.busy()) return
    clearTimeout(this.timer)
    this.timer = null
  }

  busy() {
    return this.waiting.length > 0 || [...this.streams.values()].some((stream) => !stream.reader || stream.part)
  }

  /** The board is gone, or has to go. */
  lose(why, code) {
    const socket = this.board
    this.board = null
    socket?.serializeAttachment(null)
    try {
      socket?.close(code, why)
    } catch { /* gone */ }
    for (const stream of [...this.streams.values()]) this.over(stream, new Error(`the board is gone: ${why}`))
    this.turns()
  }

  /** Takes a stream off the list, with the reason if its answer is not whole. */
  over(stream, why) {
    if (this.streams.get(stream.id) !== stream) return false
    this.streams.delete(stream.id)
    stream.end(why)
    if (stream.reader) this.leave(stream, 1001, 'come back with your cursor')
    this.turns()
    this.rest()
    return true
  }

  /** Ends a stream from here. */
  close(stream, reason = DONE) {
    if (this.streams.get(stream.id) !== stream) return
    this.reset(stream.id, reason)
    this.over(stream, new Error('closed'))
  }

  // Places. The board carries only a few requests at once, so the others wait.

  /** A stream for a request once there is a place for it, or null. */
  place(frame, upgrade, who, signal) {
    return new Promise((done) => {
      const one = { frame, upgrade, who }
      one.done = (stream) => {
        clearTimeout(timer)
        const at = this.waiting.indexOf(one)
        if (at >= 0) this.waiting.splice(at, 1)
        done(stream)
      }
      const timer = setTimeout(() => one.done(null), PATIENCE)
      const same = this.waiting.reduce((sum, other) => sum + (other.who === who), 0)
      if (signal.aborted || this.waiting.length >= QUEUE || same >= QUEUE / 4) return one.done(null)
      // Whoever leaves while waiting is taken off, and nothing is asked of the server.
      signal.addEventListener('abort', () => one.done(null))
      this.waiting.push(one)
      this.turns()
    })
  }

  /** Gives places to those who wait. If there is none, a client that is slow loses its own. */
  turns() {
    if (!this.waiting.length) return
    if (!this.board) {
      for (const one of [...this.waiting]) one.done(null)
      return
    }
    const now = Date.now()
    for (const [who, since] of this.slow) if (now - since > REMEMBER) this.slow.delete(who)
    const taken = (upgrade) => [...this.streams.values()].filter((stream) => stream.upgrade === upgrade)
    // Whoever was slow lately goes last, whoever holds least goes first,
    // and after that it goes by who came first.
    const order = this.waiting.map((one) => {
      const holds = taken(one.upgrade).reduce((sum, stream) => sum + (stream.who === one.who), 0)
      return [holds + (this.slow.has(one.who) ? 1_000 : 0), one]
    }).sort(([a], [b]) => a - b)
    for (const [, one] of order) {
      const all = taken(one.upgrade), own = all.filter((stream) => stream.who === one.who)
      const most = one.upgrade ? this.is.readers : this.is.streams
      const full = !one.upgrade && own.length >= Math.min(SHARE, most) ? own : all.length >= most ? all : null
      if (!full) {
        one.done(this.begin(one))
        continue
      }
      if (one.upgrade) continue // the server itself decides which reader goes
      const stall = this.slow.has(one.who) ? 4 * STALL : STALL
      const [turn, first] = full.map((stream) => [stream.turn(now, stall), stream]).sort(([a], [b]) => a - b)[0]
      if (turn < Infinity) {
        this.slow.set(first.who, now)
        return this.close(first) // which comes back here
      }
    }
    if (this.waiting.length) {
      this.again ??= setTimeout(() => {
        this.again = null
        this.turns()
      }, AGAIN)
    }
  }

  begin({ frame, upgrade, who }) {
    let id = this.is.next
    while (this.streams.has(id)) id = (id % 65_535) + 1
    this.is.next = (id % 65_535) + 1
    this.board.serializeAttachment(this.is)
    const stream = new Stream(id, this.is.window - (frame.length - 4), who, upgrade)
    this.streams.set(id, stream)
    this.send(OPEN, upgrade ? 1 : 0, id, frame)
    this.tick()
    return stream
  }

  // Requests.

  async fetch(request) {
    const url = new URL(request.url), given = request.headers
    if (url.pathname === PATH) return this.welcome(given)
    if (this.board && this.is.mark !== given.get('x-tunnel-mark')) this.lose('another key', 4003)
    if (this.board && !this.alive()) this.lose('silent', 1001)
    if (!this.board) return away()
    const upgrade = given.get('upgrade') === 'websocket'
    if (upgrade && !this.bears()) {
      return say(503, 'ServiceUnavailable', 'Readers have not read what they were given', { 'retry-after': '60' })
    }

    const length = given.get('content-length'), counted = /^\d+$/.test(length ?? '')
    const lines = [`${request.method} ${url.pathname}${url.search} HTTP/1.1`, `host: ${url.host}`]
    for (const [name, value] of given) {
      if (!['host', 'upgrade', 'content-length', 'transfer-encoding'].includes(name) && !name.startsWith('x-tunnel-')) {
        lines.push(`${name}: ${value}`)
      }
    }
    if (upgrade) {
      const key = btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(16))))
      lines.push('connection: upgrade', 'upgrade: websocket', 'sec-websocket-version: 13', `sec-websocket-key: ${key}`)
    } else {
      lines.push('connection: close')
      if (request.body) lines.push(counted ? `content-length: ${length}` : 'transfer-encoding: chunked')
      else if (!['GET', 'HEAD', 'OPTIONS'].includes(request.method)) lines.push('content-length: 0')
    }
    const frame = text.encode(`    ${lines.join('\r\n')}\r\n\r\n`) // four bytes for the frame's own head
    if (frame.length - 4 > HEAD) return say(431, 'InvalidRequest', "The request's headers are too large")

    const stream = await this.place(frame, upgrade, given.get('x-tunnel-who'), request.signal)
    if (!stream) {
      if (!this.board) return away()
      return say(503, 'ServiceUnavailable', 'Too many requests at once', { 'retry-after': '5' })
    }
    request.signal.addEventListener('abort', () => this.close(stream))
    if (request.body && !upgrade) this.upload(stream, request.body, !counted)
    const answer = new Answer(stream, (count) => this.credit(stream, count))
    try {
      const head = await answer.head()
      stream.begun = true
      if (head.status === 101) {
        if (!upgrade) throw new Error('nobody asked for that')
        return this.subscribe(stream, answer)
      }
      return this.answer(request.method, stream, answer, head)
    } catch {
      this.close(stream)
      if (!stream.refused) return lost()
      return say(503, 'ServiceUnavailable', 'The server is busy', { 'retry-after': '5' })
    }
  }

  /** Sends a body on to the board, as fast as the board gives room for it. */
  async upload(stream, body, chunked) {
    // What is read lies where it is sent from: after the frame's head and,
    // if its length is not known, between the two lines of a chunk.
    const front = chunked ? 10 : 4, back = chunked ? 2 : 0
    const send = (frame) => {
      stream.room -= frame.length - 4
      this.send(DATA, 0, stream.id, frame)
    }
    const reader = body.getReader({ mode: 'byob' })
    try {
      for (;;) {
        const all = new Uint8Array(4 + (await stream.space()))
        const { value, done } = await stream.client(reader.read(all.subarray(front, all.length - back)))
        await stream.space() // it may have been answered meanwhile
        if (done) break
        const frame = new Uint8Array(value.buffer, 0, front + value.length + back)
        if (chunked) {
          text.encodeInto(`${value.length.toString(16).padStart(4, '0')}\r\n`, frame.subarray(4))
          text.encodeInto('\r\n', frame.subarray(front + value.length))
        }
        send(frame)
      }
      if (chunked) send(text.encode('    0\r\n\r\n'))
      stream.asked = Date.now()
    } catch {
      // Either the stream is over, which the answer shows, or the client has gone.
      if (!stream.broken && !stream.ended) this.close(stream)
      reader.cancel().catch(() => {})
    }
  }

  /** The answer for the client. Throws if it has no end that could be told from a cut. */
  answer(method, stream, answer, { status, headers, length, chunked }) {
    const how = { status, headers, encodeBody: 'manual' }
    if (method === 'HEAD' || [204, 205, 304].includes(status)) {
      if (method === 'HEAD' && length !== null) headers.set('content-length', String(length))
      this.close(stream)
      return new Response(null, how)
    }
    if (length === null && !chunked) throw new Error('neither a length nor chunks')
    if (length !== null && answer.rest.length >= length) {
      // It is all here, as most answers are.
      this.close(stream)
      return new Response(answer.take(length), how)
    }
    const { readable, writable } = length === null ? new IdentityTransformStream() : new FixedLengthStream(length)
    const writer = writable.getWriter()
    writer.closed.catch(() => this.close(stream)) // the client has gone
    // One that was cut is broken off, so that the client sees that it is not whole.
    this.ctx.waitUntil(answer.body(length, writer)
      .then(() => writer.close(), (why) => writer.abort(why))
      .catch(() => {})
      .finally(() => this.close(stream)))
    return new Response(readable, how)
  }

  /** A board has come, with the key. */
  welcome(given) {
    const mark = given.get('x-tunnel-mark')
    if (given.get('x-tunnel-yield') === '1' && this.is?.mark === mark && this.alive()) {
      return say(409, 'Taken', 'Another board is connected')
    }
    const within = (name, least, most, usual) =>
      Math.min(most, Math.max(least, Math.floor(Number(given.get(name))) || usual))
    if (this.board) this.lose('replaced', 4001)
    const [client, server] = Object.values(new WebSocketPair())
    this.ctx.acceptWebSocket(server, ['board'])
    this.board = server
    this.is = {
      since: Date.now(),
      next: 1,
      mark,
      streams: within('x-tunnel-streams', 1, 64, 6),
      readers: within('x-tunnel-readers', 1, 64, 5),
      window: within('x-tunnel-window', HEAD, 1 << 20, HEAD),
    }
    server.serializeAttachment(this.is)
    return new Response(null, {
      status: 101,
      webSocket: client,
      headers: { 'x-tunnel-window': String(WINDOW), 'x-tunnel-time': String(Date.now()) },
    })
  }

  // Readers: those who follow the server's events by WebSocket.

  /** Whether another reader can be taken in. What the others were given may all still lie here. */
  bears() {
    const all = this.ctx.getWebSockets('reader').map((socket) => socket.deserializeAttachment())
    if (all.reduce((sum, is) => sum + is.sent, 0) < UNREAD) return true
    // Nothing else frees the memory of one that was closed and does not go.
    if (all.some((is) => is.over && Date.now() - is.over > LEAVING)) {
      setTimeout(() => this.ctx.abort('readers that do not read'), 0)
    }
    return false
  }

  subscribe(stream, answer) {
    const [client, server] = Object.values(new WebSocketPair())
    this.ctx.acceptWebSocket(server, ['reader'])
    stream.reader = server
    stream.part = null
    stream.is = { id: stream.id, who: stream.who, sent: 0, said: 0, mid: false, over: 0 }
    server.serializeAttachment(stream.is)
    // What came behind the head is the first of its news.
    this.credit(stream, answer.held)
    this.news(stream, answer.rest)
    for (const some of stream.queue.splice(0)) {
      this.credit(stream, some.length)
      this.news(stream, some)
    }
    if (stream.ended || stream.broken) this.leave(stream, 1001, 'come back with your cursor')
    return new Response(null, { status: 101, webSocket: client })
  }

  /** What the server wrote to a reader. Each of its WebSocket frames goes on as a message. */
  news(stream, some) {
    const { is } = stream
    const before = is.sent, mid = is.mid
    for (let at = 0; at < some.length; ) {
      if (stream.part?.all) {
        // The next piece of a message that came in several.
        const { first, all, have } = stream.part
        const now = some.subarray(at, at + all.length - have)
        all.set(now, have)
        at += now.length
        stream.part.have += now.length
        if (stream.part.have < all.length) break
        stream.part = null
        if (!this.tell(stream, first, all)) return
        continue
      }
      let head = some.subarray(at), had = 0
      if (stream.part) {
        // Even the few bytes of a frame's head may be cut.
        had = stream.part.head.length
        head = new Uint8Array([...stream.part.head, ...some.subarray(at, at + 10)])
      }
      const start = opened(head)
      if (!start) {
        stream.part = { head: head.slice() }
        break
      }
      if (start.size > EVENT) return this.close(stream, BROKEN)
      stream.part = null
      at += start.at - had
      if (some.length - at >= start.size) {
        if (!this.tell(stream, head[0], some.subarray(at, at + start.size))) return
        at += start.size
      } else {
        stream.part = { first: head[0], all: new Uint8Array(start.size), have: 0 }
      }
    }
    is.mid = stream.part !== null
    if (is.sent !== before || is.mid !== mid) stream.reader.serializeAttachment(is)
    if (is.mid) this.tick()
    else this.rest()
  }

  /** Hands one message to a reader, and says whether it may have more. */
  tell(stream, first, payload) {
    const kind = first & 15
    if (kind === 8) {
      const code = payload.length >= 2 ? (payload[0] << 8) | payload[1] : 1000
      this.leave(stream, code, read.decode(payload.subarray(2)))
      this.close(stream)
      return false
    }
    // The server's pings are not answered. It has a rule of its own for
    // readers that are silent, and would be misled.
    if (kind !== 1 && kind !== 2) return true
    try {
      stream.reader.send(kind === 2 ? payload : read.decode(payload))
    } catch { /* its close comes as an event */ }
    stream.is.sent += payload.length
    if (stream.is.sent <= GIVEN) return true
    this.close(stream)
    return false
  }

  /** Closes a reader's socket. What it was given still counts until its client has gone too. */
  leave(stream, code, why) {
    if (stream.is.over) return
    stream.is.over = Date.now()
    stream.reader.serializeAttachment(stream.is)
    try {
      stream.reader.close(code, why)
    } catch {
      try {
        stream.reader.close(1001)
      } catch { /* gone */ }
    }
  }

  // What the sockets say.

  webSocketMessage(socket, message) {
    if (socket === this.board) return this.frame(message)
    // A reader has nothing to say that the server needs, and each message costs the owner.
    const stream = this.readerOf(socket)
    if (!stream) return
    if (++stream.is.said <= SAID) return socket.serializeAttachment(stream.is)
    this.leave(stream, 1008, 'a reader only listens')
    this.close(stream)
  }

  readerOf(socket) {
    for (const stream of this.streams.values()) if (stream.reader === socket) return stream
  }

  /** One message from the board. This is run for every 8 KiB of an answer. */
  frame(message) {
    this.heard = Date.now()
    if (typeof message === 'string') {
      if (message === 'time') this.board.send(`time ${this.heard}`)
      return
    }
    const size = message.byteLength
    if (size < 4 || size > 4 + PIECE) return this.lose('a frame of a wrong size', 1002)
    const all = new Uint8Array(message), type = all[0], id = (all[2] << 8) | all[3]
    if (!id || type < DATA || type > CREDIT || (type === CREDIT && size !== 8)) {
      return this.lose('a frame that is none', 1002)
    }
    const stream = this.streams.get(id)
    if (!stream) {
      // It is over here, and the rest crossed on the way.
      if (type === DATA) this.reset(id, DONE)
      return
    }
    if (type === DATA) {
      stream.window -= size - 4
      if (stream.window < 0) return this.close(stream, BROKEN)
      const some = all.subarray(4)
      if (!stream.reader) return some.length ? stream.put(some) : undefined
      // A reader's news are passed on at once. What it does not read is bounded by GIVEN.
      if (some.length) this.credit(stream, some.length)
      this.news(stream, some)
    } else if (type === CREDIT) {
      stream.room += new DataView(message).getUint32(4)
      if (stream.room > MOST) return this.close(stream, BROKEN)
      stream.wake()
    } else if (type === END) {
      this.over(stream)
    } else {
      stream.refused = all[1] === REFUSED
      this.over(stream, new Error('the board gave it up'))
    }
  }

  webSocketClose(socket) {
    if (socket === this.board) return this.lose('closed', 1000)
    const stream = this.readerOf(socket)
    if (stream) this.close(stream)
  }

  webSocketError(socket) {
    this.webSocketClose(socket)
  }
}
