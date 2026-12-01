// Reads a running Solar PDS's firehose with the reference's own consumer,
// which checks every message against the lexicon and every commit's
// operations against proofs signed with the account's key.
//
//   node firehose-oracle.mjs <ws:// base URL> <did> <did:key> <commits expected> [handle]
//
// Test use only. Starts from cursor 0, so everything the server keeps is
// replayed. Succeeds once it has seen the expected number of commits for the
// account, every one of them verified, the sequence numbers rising, and each
// commit's revision later than the one before; fails on any error.
//
// Identity is not looked up: the DID resolves to the key given here, and the
// handle, if given, to the DID. Nothing goes to the network but the
// firehose itself.

import { Firehose } from '@atproto/sync'

const [, , service, did, didKey, expectedArg, handle] = process.argv
if (!service || !did || !didKey || !expectedArg) {
  console.error('usage: node firehose-oracle.mjs <ws:// base> <did> <did:key> <commits> [handle]')
  process.exit(2)
}
const expected = Number(expectedArg)

const didDoc = {
  id: did,
  alsoKnownAs: handle ? [`at://${handle}`] : [],
  verificationMethod: [
    {
      id: `${did}#atproto`,
      type: 'Multikey',
      controller: did,
      publicKeyMultibase: didKey.replace(/^did:key:/, ''),
    },
  ],
  service: [{ id: '#atproto_pds', type: 'AtprotoPersonalDataServer', serviceEndpoint: 'https://pds.test' }],
}
const idResolver = {
  did: {
    resolve: async (asked) => (asked === did ? didDoc : null),
    resolveAtprotoKey: async (asked) => {
      if (asked !== did) throw new Error(`asked for the key of ${asked}`)
      return didKey
    },
    resolveAtprotoData: async (asked) => ({ did: asked, signingKey: didKey, handle, pds: 'https://pds.test' }),
  },
  handle: { resolve: async (asked) => (asked === handle ? did : undefined) },
}

const errors = []
const kinds = { commit: 0, identity: 0, account: 0, sync: 0 }
let ops = 0
let lastSeq = 0
let lastRev = ''
let done
const finished = new Promise((resolve) => (done = resolve))
const timeout = setTimeout(() => {
  errors.push(new Error(`gave up after ${kinds.commit} of ${expected} commits`))
  done()
}, Number(process.env.FIREHOSE_ORACLE_TIMEOUT_MS ?? 600_000))

const firehose = new Firehose({
  service,
  idResolver,
  getCursor: () => lastSeq,
  // Writes from another process reach a subscriber when it next says
  // something, so say something often.
  heartbeatIntervalMs: 1000,
  handleEvent: async (evt) => {
    if (evt.seq < lastSeq) errors.push(new Error(`seq ${evt.seq} after ${lastSeq}`))
    lastSeq = Math.max(lastSeq, evt.seq)
    kinds[evt.event] = (kinds[evt.event] ?? 0) + 1
    if (evt.event === 'create' || evt.event === 'update' || evt.event === 'delete') {
      ops += 1
      return
    }
  },
  onError: (err) => {
    errors.push(err)
    done()
  },
})

// The consumer hands over each operation of a commit as its own event, so
// commits are counted from the messages themselves: one per distinct
// revision, in order.
const original = firehose.processEvt?.bind(firehose)
firehose.processEvt = async (evt) => {
  if (evt?.$type === 'com.atproto.sync.subscribeRepos#commit' || ('commit' in evt && 'ops' in evt)) {
    if (evt.repo === did) {
      if (lastRev && !(evt.rev > lastRev)) errors.push(new Error(`rev ${evt.rev} after ${lastRev}`))
      lastRev = evt.rev
      kinds.commit += 1
      if (kinds.commit >= expected) setTimeout(done, 200)
    }
  }
  return original(evt)
}

firehose.start()
await finished
clearTimeout(timeout)
await firehose.destroy()
if (errors.length > 0) {
  for (const err of errors.slice(0, 5)) console.error(err?.stack ?? err)
  process.exit(1)
}
console.log(
  `subscribeRepos: ${kinds.commit} commits with ${ops} operations, each checked by the reference ` +
    `against the lexicon and proofs signed with the account's key; ${kinds.identity} identity and ` +
    `${kinds.account} account events; last seq ${lastSeq}`,
)
