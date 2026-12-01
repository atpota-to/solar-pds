// Uploads 60 x 64 KiB, a piece every 25 ms, with an expired token, through
// Node's fetch (undici) and through node:http, with and without 65 idle
// connections opened 300 ms in. Prints what each client ends with.
import http from 'node:http'
import net from 'node:net'

const [addr, token, crowd] = process.argv.slice(2)
const [host, port] = [addr.slice(0, addr.lastIndexOf(':')), Number(addr.slice(addr.lastIndexOf(':') + 1))]
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const piece = Buffer.alloc(64 * 1024, 0x55)
const held = []
function flood() {
  if (crowd !== 'crowd') return
  setTimeout(() => {
    for (let i = 0; i < 65; i++) held.push(net.connect(port, host).on('error', () => {}))
  }, 300)
}

async function viaFetch() {
  flood()
  const began = Date.now()
  const body = new ReadableStream({
    async start(controller) {
      for (let i = 0; i < 60; i++) {
        await sleep(25)
        controller.enqueue(new Uint8Array(piece))
      }
      controller.close()
    },
  })
  try {
    const res = await fetch(`http://${addr}/xrpc/com.atproto.repo.uploadBlob`, {
      method: 'POST',
      body,
      duplex: 'half',
      headers: { authorization: `Bearer ${token}`, 'content-type': 'image/jpeg' },
    })
    console.log(`fetch crowd=${crowd}: ${res.status} ${await res.text()} after ${Date.now() - began} ms`)
  } catch (e) {
    console.log(`fetch crowd=${crowd}: error after ${Date.now() - began} ms: ${e} ${e.cause ?? ''}`)
  }
  held.splice(0).forEach((s) => s.destroy())
}

async function viaHttp() {
  flood()
  const began = Date.now()
  await new Promise((resolve) => {
    const req = http.request(
      {
        host,
        port,
        method: 'POST',
        path: '/xrpc/com.atproto.repo.uploadBlob',
        headers: {
          authorization: `Bearer ${token}`,
          'content-type': 'image/jpeg',
          'content-length': 60 * 64 * 1024,
        },
      },
      (res) => {
        let text = ''
        res.on('data', (d) => (text += d))
        res.on('end', () => {
          console.log(`node:http crowd=${crowd}: ${res.statusCode} ${text} after ${Date.now() - began} ms`)
          resolve()
        })
      },
    )
    req.on('error', (e) => {
      console.log(`node:http crowd=${crowd}: error after ${Date.now() - began} ms: ${e}`)
      resolve()
    })
    ;(async () => {
      for (let i = 0; i < 60; i++) {
        await sleep(25)
        if (req.destroyed) return
        req.write(piece)
      }
      req.end()
    })()
  })
  held.splice(0).forEach((s) => s.destroy())
}

await viaFetch()
await sleep(2500)
await viaHttp()
