// Runs a script of tree operations through the reference TypeScript
// implementation and prints its root at each checkpoint.
//
// Test use only. The script format is described in
// tools/repocheck/src/script.rs.

import { readFileSync } from 'node:fs'
import { MST, MemoryBlockstore } from '@atproto/repo'
import { CID } from 'multiformats/cid'

const [, , opsPath] = process.argv
if (!opsPath) {
  console.error('usage: node mst-oracle.mjs <ops.txt>')
  process.exit(2)
}

let tree = await MST.create(new MemoryBlockstore())
const out = []
for (const line of readFileSync(opsPath, 'utf8').split('\n')) {
  if (line === '') continue
  const [op, key, cid] = line.split(' ')
  if (op === 'A') tree = await tree.add(key, CID.parse(cid))
  else if (op === 'U') tree = await tree.update(key, CID.parse(cid))
  else if (op === 'D') tree = await tree.delete(key)
  else if (op === 'R') out.push((await tree.getPointer()).toString())
  else throw new Error(`unknown operation: ${line}`)
}
process.stdout.write(out.join('\n') + '\n')
