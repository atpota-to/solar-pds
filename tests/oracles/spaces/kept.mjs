// What Solar PDS answers otherwise than the reference PDS on purpose, and
// why. Test use only.
//
// An entry is for a step, by its title or by a pattern of titles, in one
// chapter. `where` is the place Solar PDS has to have for it, the `host` of
// the space or the `guest`, if one of the two is meant and not both alike.
// `answer` is what Solar PDS is to say, or a function that makes it of what
// the reference says. It is held to that: something else again is a fault,
// and so is an entry for a step where the two say the same. What a refusal
// says to a person is looked at only if the entry has a `message`.
//
// Apart from these, a refusal with the same status and the same name may
// have other words: the name is what programs go by, and Solar PDS says it
// in a whole sentence. Where the words are part of the protocol they are
// held as well, in TO_THE_WORD: an app reads there which scope to ask for.
export const TO_THE_WORD = ['ScopeMissingError']

const refusal = (status, error) => ({ status, error })
const without = (...texts) => (given) => given.map((one) => texts.reduce((rest, text) => rest.replace(text, ''), one))
const ownAuthority = [/(?<=\?)authority=<me>&/, /\?authority=<me>$/]

export const KEPT = [
  // ── What an app is given ──
  {
    chapter: 'what an app is given',
    step: /^an app given (everything of mine in notes|to make notes|to change and take out notes|one space by its key|every type|another type|its own rooms, by what the type says is in them)$/,
    answer: without(...ownAuthority),
    why: 'the scope is given in the words it was asked for: whose account it is goes without saying, and is looked up when the scope is used',
  },
  {
    chapter: 'what an app is given',
    step: /^an app given (to read|to read only its own|to manage|to make spaces)$/,
    answer: without(...ownAuthority, /&collection=[^&]*/g, /(?<=\?)collection=[^&]*&/g),
    why: 'what a type says is in its spaces is asked for only where it changes what an app may do, which is where it writes: who may read a space may read all of it',
  },
  {
    chapter: 'what an app is given',
    step: 'an app given to read a type nobody has written down',
    answer: ['atproto', 'space:test.nowhere.room?action=read'],
    why: 'as above: nothing has to be asked about the type, so that it is not to be had is no matter',
  },

  // ── Tokens for others ──
  {
    chapter: 'tokens for others',
    step: /^a token for space\.notify/,
    answer: refusal(400, 'InvalidRequest'),
    why: 'what one server tells another of a space is said by the server alone: an app with such a token could tell a host of writes that never were',
  },
  {
    chapter: 'tokens for others',
    step: /^a token for (managedspace\.checkAccess|space\.getRecord), for an app password$/,
    answer: refusal(400, 'InvalidRequest'),
    why: 'an app password has no part in spaces, here as in every other method of theirs',
  },

  // ── Names that are not served ──
  {
    chapter: 'requests that are not',
    step: /, which is not served$/,
    answer: refusal(501, 'MethodNotImplemented'),
    why: 'a name under those of spaces is never handed on to the AppView, which has no part in them',
  },

  // ── Notices ──
  {
    chapter: 'notices taken',
    step: /^(by somebody who is no member|a personal space, by somebody|after she is taken off)$/,
    answer: refusal(400, 'SpaceNotFound'),
    why: 'a stranger who asks learns nothing of which spaces an account keeps. A sender gives up on either answer',
  },
  {
    chapter: 'notices taken',
    step: 'by a DID nobody has',
    answer: refusal(503, 'ServiceUnavailable'),
    why: 'a DID that cannot be looked up just now may be found later, and a sender asks again after a 503',
  },

  // ── Credentials and being let in ──
  {
    chapter: 'credentials',
    step: 'one by a DID nobody has',
    answer: refusal(503, 'ServiceUnavailable'),
    why: 'as for a notice: a reader throws a credential away after a 401, and this one may be good',
  },
  {
    chapter: 'asking to be let in',
    where: 'host',
    step: 'one by a DID nobody has',
    answer: refusal(503, 'ServiceUnavailable'),
    why: 'as for a notice',
  },
  {
    chapter: 'asking to be let in',
    where: 'host',
    step: /^one (from a time to come|that lasts a year)$/,
    answer: refusal(400, 'InvalidDelegationToken'),
    why: 'a token is good once, so it has to be remembered until it ends: one that lasts longer than ten minutes, or begins later, is not taken',
  },
  {
    chapter: 'asking to be let in',
    where: 'host',
    step: 'a personal space that is deleted, for nobody',
    answer: refusal(400, 'SpaceNotFound'),
    why: 'that somebody had a personal space is nobody else\'s business, once it is gone as before',
  },

  // ── Moving ──
  {
    chapter: 'moving',
    where: 'host',
    step: 'and her new server hears of it',
    answer: 'it did',
    why: 'the reference goes on taking the space to be its own, so that a member who stayed is not heard of at the new server. Solar PDS lets go of it, and tells the new one',
  },
]
