// The lexicons there are in the world of a run: the type of the rooms the
// chapters are about, and what simcluster.net asks for, whose permission
// set is one of the vectors for OAuth. Test use only.
import fs from 'node:fs'
import { NOTE, PHOTO, ROOM } from './people.mjs'

const VECTORS = new URL('../../vectors/oauth/', import.meta.url)
const set = (nsid) => JSON.parse(fs.readFileSync(new URL(`permission-sets/${nsid}.json`, VECTORS), 'utf8')).value
const type = (id, title, collections, key = 'any') => ({ lexicon: 1, id, defs: { main: { type: 'space', key, title, collections } } })

export const LEXICONS = [
  type(ROOM, 'Room', [NOTE, PHOTO]),
  set('org.atgrp.authParticipate'),
  set('org.atgrp.authModerate'),
  type('org.atgrp.meta', 'About a group', ['org.atgrp.group']),
  type('org.atgrp.members', 'Members', ['org.atgrp.confirmation']),
  type('org.atgrp.inbox', 'Inbox', ['org.atgrp.invite']),
]
