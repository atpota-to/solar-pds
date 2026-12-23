// The clock is put right in two steps, nine minutes after a sign-in. From then
// on the answers to the app's refreshes are lost, and it asks again every 45
// seconds. After so many minutes they arrive again, and the app asks for three
// things at once. The first one's second try is held until the other two have
// refreshed as well. At b963b42 the app threw its session away each time
// after 17 minutes (67). With more than 24 the app refreshes once and not
// three times, and this waits for ever.
//   run.sh lost <rounds> <minutes of lost answers>
import { box, clock, did } from './box.mjs'
const [, , bin, shim, rounds, minutes] = process.argv
const b = await box(bin, shim); b.pass(10 * 3600e3); await b.up()
let out = 0
for (let i = 0; i < +rounds; i++) {
  clock.error = -7200e3; b.clocks()
  const kept = new Map(); let lose = false, lostAnswers = 0, on = false, tokens = 0, held = false, let_go; const both = new Promise((r) => { let_go = r }), log = []
  const app = b.client(kept, { each: async (send, url) => {
    const hold = on && tokens > 0 && !held && url.pathname.endsWith('getSession'); if (hold) { held = true; await both }
    const r = await send(); const what = url.pathname.split('/').pop()
    if (lose && what === 'token' && r.ok) { lostAnswers++; await r.arrayBuffer(); throw new TypeError('fetch failed') }
    if (on && (what === 'token' || what === 'com.atproto.server.getSession')) log.push(`${what === 'token' ? 'token' : hold ? 'the held try' : 'getSession'} ${r.status}`)
    if (on && what === 'token' && r.ok && ++tokens === 3) let_go(); return r } })
  await b.signIn(app); const first = await b.use(app); b.pass(9 * 60e3)
  clock.error = -3600e3; b.clocks(); const second = await b.use(app)
  clock.error = 0; b.clocks(); lose = true
  for (let t = 0; t < +minutes * 60; t += 45) { await b.use(app); if (!kept.has(did)) throw new Error('lost before it was time'); b.pass(45e3) }
  lose = false; on = true
  const got = await Promise.all([1, 2, 3].map(() => b.use(app)))
  if (!kept.has(did)) out++
  if (i === 0) console.log(`${first}, ${second}, ${lostAnswers} answers lost; ` + log.join(', '), '->', got.join(' | '), kept.has(did) ? 'session kept' : 'session thrown away')
  b.pass(3600e3)
}
console.log(`${minutes} minutes of lost answers: signed out ${out} of ${rounds}`); await b.end(); process.exit(0)
