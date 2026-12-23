// Three requests at once when the server's clock is put right. The first
// one's second try is held until the other two have refreshed as well. With
// the first mend for 61 the app threw its session away each time.
//   run.sh held <rounds>
import { box, clock, did } from './box.mjs'
const [, , bin, shim, rounds] = process.argv
const b = await box(bin, shim); b.pass(10 * 3600e3); await b.up()
let lost = 0
for (let i = 0; i < +rounds; i++) {
  clock.error = -7200e3; b.clocks()
  const kept = new Map(); let on = false, tokens = 0, held = false, let_go; const both = new Promise((r) => { let_go = r }), log = []
  const app = b.client(kept, { each: async (send, url) => {
    const hold = on && tokens > 0 && !held && url.pathname.endsWith('getSession'); if (hold) { held = true; await both }
    const r = await send(); const what = url.pathname.split('/').pop()
    if (on && (what === 'token' || what === 'com.atproto.server.getSession')) log.push(`${what === 'token' ? 'token' : hold ? 'the held try' : 'getSession'} ${r.status}`)
    if (on && what === 'token' && r.ok && ++tokens === 3) let_go(); return r } })
  await b.signIn(app); await b.use(app); clock.error = 0; b.clocks(); on = true
  const got = await Promise.all([1, 2, 3].map(() => b.use(app)))
  if (!kept.has(did)) lost++
  if (i === 0) console.log(log.join(', '), '->', got.join(' | '), kept.has(did) ? 'session kept' : 'session thrown away')
  b.pass(3600e3)
}
console.log(`signed out ${lost} of ${rounds}`); await b.end(); process.exit(0)
