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
// The reference consumer drops an operation whose proof does not hold
// without saying so, and does not look at a commit with none. So this also
// counts the operations each commit claims against those the consumer
// handed over, checks every commit's signature itself, and checks that each
// commit follows the one before: its `since` is that commit's revision and
// its `prevData` that commit's tree. It pings once a day, and fails if
// nothing arrives for FIREHOSE_ORACLE_IDLE_MS (20 s) while commits are still
// to come, so a commit made while it is connected must reach it without
// being asked for.
//
// Identity is not looked up: the DID resolves to the key given here, and the
// handle, if given, to the DID. Nothing goes to the network but the
// firehose itself.

import { Firehose } from '@atproto/sync'
import { cborToLex, readCarWithRoot, verifyCommitSig } from '@atproto/repo'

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
let opsClaimed = 0
let lastSeq = 0
let lastRev = ''
let lastData = null
let done
const finished = new Promise((resolve) => (done = resolve))
const timeout = setTimeout(() => {
  errors.push(new Error(`gave up after ${kinds.commit} of ${expected} commits`))
  done()
}, Number(process.env.FIREHOSE_ORACLE_TIMEOUT_MS ?? 600_000))

// Nothing for this long, with commits still to come, means one written while
// connected was never sent.
const idleMs = Number(process.env.FIREHOSE_ORACLE_IDLE_MS ?? 20_000)
let idle
const heard = () => {
  clearTimeout(idle)
  idle = setTimeout(() => {
    errors.push(new Error(`nothing arrived for ${idleMs} ms, with ${expected - kinds.commit} commits to come`))
    done()
  }, idleMs)
}
heard()

const firehose = new Firehose({
  service,
  idResolver,
  getCursor: () => lastSeq,
  // Seldom, so that what is written while connected has to arrive unasked.
  heartbeatIntervalMs: 24 * 60 * 60 * 1000,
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
  heard()
  if (evt?.$type === 'com.atproto.sync.subscribeRepos#commit' || ('commit' in evt && 'ops' in evt)) {
    if (evt.repo === did) {
      if (lastRev && !(evt.rev > lastRev)) errors.push(new Error(`rev ${evt.rev} after ${lastRev}`))
      try {
        const { root, blocks } = await readCarWithRoot(evt.blocks)
        if (root.toString() !== evt.commit.toString()) {
          throw new Error(`seq ${evt.seq}: the blocks' root is not the commit`)
        }
        const commit = cborToLex(blocks.get(root))
        if (!(await verifyCommitSig(commit, didKey))) {
          throw new Error(`seq ${evt.seq}: the commit's signature does not verify`)
        }
        if (commit.rev !== evt.rev) throw new Error(`seq ${evt.seq}: the commit's rev is not the event's`)
        // The first commit replayed is the account's first, which follows
        // nothing.
        const since = evt.since ?? null
        const prevData = evt.prevData ? evt.prevData.toString() : null
        if (since !== (lastRev || null)) {
          throw new Error(`seq ${evt.seq}: since ${since}, and the commit before was ${lastRev}`)
        }
        if (prevData !== lastData) {
          throw new Error(`seq ${evt.seq}: prevData ${prevData}, and the tree before was ${lastData}`)
        }
        lastData = commit.data.toString()
      } catch (err) {
        errors.push(err)
      }
      lastRev = evt.rev
      opsClaimed += evt.ops.length
      kinds.commit += 1
      if (kinds.commit >= expected) setTimeout(done, 500)
    }
  }
  return original(evt)
}

firehose.start()
await finished
clearTimeout(timeout)
clearTimeout(idle)
await firehose.destroy()
if (ops !== opsClaimed) {
  errors.push(new Error(`the commits claimed ${opsClaimed} operations, and ${ops} were verified`))
}
if (errors.length > 0) {
  for (const err of errors.slice(0, 5)) console.error(err?.stack ?? err)
  process.exit(1)
}
console.log(
  `subscribeRepos: ${kinds.commit} commits with ${ops} operations, each checked by the reference ` +
    `against the lexicon and proofs signed with the account's key; ${kinds.identity} identity and ` +
    `${kinds.account} account events; last seq ${lastSeq}`,
)
