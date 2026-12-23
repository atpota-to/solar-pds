// The chapters of a run, in the order they are told. Each has the roles
// there are in it: one server by itself, or the host of a space and the
// server of a guest in it.
import * as asking from './asking.mjs'
import { asleep } from './asleep.mjs'
import * as doors from './doors.mjs'
import * as hosting from './hosting.mjs'
import * as listening from './listening.mjs'
import * as moving from './moving.mjs'
import * as records from './records.mjs'
import { simcluster } from './simcluster.mjs'
import * as together from './together.mjs'
import { cannot } from '../moves.mjs'

const alone = (title, tell) => ({ title, roles: ['server'], tell: ({ server }) => tell(server) })
// `not` says why a chapter cannot be told of two servers, if it cannot.
const between = (title, tell, not) => ({ title, roles: ['host', 'guest'], tell: ({ host, guest }) => tell(host, guest), not: not && (({ host, guest }) => not(host, guest)) })

export const CHAPTERS = [
  alone('who may ask', asking.whoMayAsk),
  alone('requests that are not', asking.wrongWords),
  alone('tokens for others', asking.tokensForOthers),
  alone('what a browser sees', asking.forBrowsers),
  alone('writing', records.writing),
  alone('reading', records.reading),
  alone('writes at once', records.atOnce),
  alone('archives taken in', records.takingIn),
  alone('spaces', hosting.spaces),
  alone('members', hosting.members),
  alone('what is published', hosting.published),
  alone('what a host keeps', hosting.hostArchives),
  alone('what an app is given', hosting.grants),
  alone('an account asleep', hosting.inactive),
  alone('credentials', doors.credentials),
  alone('credentials taken back', doors.takenBack),
  alone('notices taken', doors.notices),
  alone('notices sent', doors.sending),
  between('a personal space', together.personal),
  between('asking to be let in', doors.lettingIn),
  between('who wrote', doors.whoWrote),
  between('a space of members, with lex-space 0.2.0', together.withClient('0.2.0')),
  between('a space of members, with lex-space 0.1.3', together.withClient('0.1.3')),
  between('a syncer', listening.listening),
  between('a managed space', listening.managedSpaces),
  between('away and back', listening.away),
  between('a night asleep', asleep),
  between('moving', moving.moving, cannot),
  between('simcluster.net', simcluster),
]
