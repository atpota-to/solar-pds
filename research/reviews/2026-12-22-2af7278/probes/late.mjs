// Several requests at once when the server's clock is put right by two hours,
// with one answer in seven late. An app that is told twice that its token has
// run out throws its session away.
//   run.sh late <rounds> <at once> <ms>
import { box, clock, did, sleep } from './box.mjs'
const [, , bin, shim, rounds, many, late, show] = process.argv
const b = await box(bin, shim); b.pass(10 * 3600e3); await b.up()
let lost = 0, retries = 0
for (let i = 0; i < +rounds; i++) {
  clock.error = -7200e3; b.clocks()
  const kept = new Map(), t0 = performance.now(), log = []
  const gen = new Map()
  const app = b.client(kept, { each: async (send, url, body) => { const d = Math.random() < 0.15 ? +late : 20 + 20 * Math.random(); const at = performance.now() - t0; await sleep(d); const r = await send(); const w = (r.headers.get('www-authenticate') ?? ''); log.push(`${at.toFixed(0)}-${(performance.now() - t0).toFixed(0)} ${url.pathname.split('/').pop()} ${r.status} ${/error="([^"]*)"/.exec(w)?.[1] ?? ''}`); return r } })
  await b.signIn(app); await b.use(app); clock.error = 0; b.clocks(); log.push('--- put right')
  const got = await Promise.all(Array.from({ length: +many }, () => b.use(app)))
  const bad = got.filter((g) => g !== '200').length; retries += bad
  if (!kept.has(did)) lost++
  if (show && (bad || i === 0)) console.log(`round ${i}\n` + log.join('\n'))
  b.pass(3600e3)
}
console.log(`${many} at once, one answer in seven ${late} ms late: signed out ${lost} of ${rounds}, ${retries} refused twice`)
await b.end(); process.exit(0)
