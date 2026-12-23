// Archives made here, with the reference's own writer. Test use only.
import { TID } from '@atproto/common-web'
import { RepoCommit, serializeRecord, writeRepoStar, writeSpaceMetaStar } from '@atproto/space'
import { clock } from './scene.mjs'

const whole = async (pieces) => {
  const all = []
  for await (const piece of pieces) all.push(piece)
  return Buffer.concat(all)
}

// A rev some seconds from now, or before it.
export const revAt = (seconds = 0) => TID.fromTime((clock.seconds() + seconds) * 1_000_000 + Math.floor(Math.random() * 1000), 7).toString()

// The archive of a repo: its records by path. `commit` changes what its
// commit says of it.
export const archiveOf = async (space, repo, records, commit = {}) => {
  const rows = []
  for (const path of Object.keys(records).sort()) {
    const [collection, rkey] = path.split('/')
    rows.push(await serializeRecord(collection, rkey, records[path]))
  }
  const made = RepoCommit.fromRecords(rows).toCommit({ space, repo, rev: revAt() })
  return whole(writeRepoStar({ ...made, ...commit }, rows))
}

// The archive of what a space's host keeps.
export const metaOf = (space, policy, { state = [], writers = [] } = {}) =>
  whole(writeSpaceMetaStar({ space, policy, policyState: state, writers }))
