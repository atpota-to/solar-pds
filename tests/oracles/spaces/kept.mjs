// What Solar PDS answers otherwise than the reference PDS on purpose, and
// why. Test use only.
//
// An entry is for a step, by its title or by a pattern of titles, in one
// chapter. `where` is the place Solar PDS has to have for it, the `host` of
// the space or the `guest`, if one of the two is meant and not both alike.
// `alone` is for what holds only with the reference in the other.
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

// A scope the reference gives, in the words it was asked for: without the
// account's own DID, and without what a type says is in its spaces if the
// scope only reads.
const asAsked = (given) => {
  const asked = given.map((scope) => {
    const [what, said] = scope.split('?')
    if (!what.startsWith('space:')) return scope
    const reads = /action=read/.test(said) && !/action=(create|update|delete)/.test(said)
    const left = said.split('&').filter((one) => !/^authority=<(me|sam)>$/.test(one) && !(reads && one.startsWith('collection=')))
    return left.length ? `${what}?${left.join('&')}` : what
  })
  return asked.sort()
}

export const KEPT = [
  // ── What an app is given ──
  {
    chapter: 'what an app is given',
    step: /^an app given (everything of mine in notes|to read|to read only its own|to make notes|to change and take out notes|one space by its key|to manage|to make spaces|every type|another type|its own rooms, by what the type says is in them)$/,
    answer: asAsked,
    why: 'a scope is given in the words it was asked for. Whose account it is goes without saying. What a type says is in its spaces is asked for only where it changes what an app may do, which is where it writes: who may read a space may read all of it',
  },
  {
    chapter: 'what an app is given',
    step: 'an app given to read a type nobody has written down',
    answer: ['atproto', 'space:test.nowhere.room?action=read'],
    why: 'for a scope that only reads nothing has to be asked about the type, so that it is not to be had is no matter',
  },
  {
    chapter: 'simcluster.net',
    where: 'guest',
    step: /^signing in/,
    answer: asAsked,
    why: 'a scope is given in the words it was asked for, here in those of the set it comes from as well',
  },

  // ── Who may ask ──
  {
    chapter: 'who may ask',
    step: /^space\.(listWriters|notifyRepoUpdate|notifyCredentialsRevoked) by an? (privileged )?app password$/,
    answer: refusal(400, 'InvalidToken'),
    why: 'an app password is told by every method of spaces that it has no part in them, by these too, which take no session of any kind. On a 401 an app signed in with one takes its session to have ended, gets a new one, and asks the same again',
  },
  {
    chapter: 'who may ask',
    step: 'space.clearRecords by an app let in without a word of spaces',
    answer: (expected) => ({ ...expected, message: expected.message.replace('collection=test.solar.note', 'collection=*') }),
    why: 'one that may take nothing out is told so before anybody looks whether there is anything. The reference names the first collection there is something in, and says 200 where there is nothing, so that an app without a word of spaces learns in which of them somebody has written',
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

  // ── What a browser sees ──
  {
    chapter: 'what a browser sees',
    step: /^(a record|a commit with a MAC|an archive|a page of records|a refusal), for (a session|a credential|nobody)$/,
    answer: (expected) => ({ ...expected, sniff: 'nosniff' }),
    why: 'every answer says that its type is not to be guessed. The reference says it of blobs alone, which are what somebody else has made',
  },

  // ── Archives taken in, and what a host keeps ──
  {
    chapter: 'archives taken in',
    step: 'one of them, before it is sent',
    answer: refusal(400, 'BlobNotFound'),
    why: 'the lexicon has this name for a blob that is not there, and the reference gives it for every other. For one that a record names and nobody has sent yet it means to as well, and the name gets lost on the way',
  },
  {
    chapter: 'what a host keeps',
    step: 'a good one, in the place of what there is',
    answer: (expected) => ({
      ...expected,
      writers: [
        ...expected.writers,
        {
          $type: 'com.atproto.space.defs#repoWrite',
          data: { $bytes: 'a133aTQHOSfKoHMMgNgzSiqwSpk1j6HrlKnl/C8pHsc' },
          repo: '<me>',
          repoRev: '<tid 3>',
          spaceRev: '<tid 4>',
        },
      ],
    }),
    why: 'the archive does not have the authority among the writers, and her repo is here with a record in it. By the proposal an authority is always among them, and a reader who goes by the list would drop what she wrote. Solar PDS leaves her in it, and the reference has her out until she writes again',
  },
  {
    chapter: 'who may ask',
    step: 'space.exportSpaceMeta by an app that may',
    answer: (expected) => ({ ...expected, bytes: '358 of them' }),
    why: 'the archive also names who was taken off the list of writers, here nobody, so that they stay off it wherever the space goes. The field is this program\'s own, and whoever does not know it passes over it',
  },

  // ── Names that are not served ──
  {
    chapter: 'requests that are not',
    step: /, which is not served$/,
    answer: refusal(501, 'MethodNotImplemented'),
    why: 'a name under those of spaces is never handed on to the AppView, which has no part in them',
  },

  // ── Services that cannot be found ──
  {
    chapter: 'requests that are not',
    step: 'a method for a service of a DID of a kind nobody knows',
    answer: { ...refusal(400, 'InvalidRequest'), message: 'could not resolve proxy did' },
    why: 'whoever names it is at fault, as with one that nobody has. The reference fails at it',
  },
  {
    chapter: 'requests that are not',
    step: 'a method for a service whose server does not answer',
    answer: refusal(503, 'ServiceUnavailable'),
    why: 'nothing is known of it, and the same request may be good later. The reference fails at it, which an app may take for a fault of its own server',
  },

  // ── Requests that are not ──
  {
    chapter: 'requests that are not',
    step: 'a body that is no JSON',
    answer: refusal(400, 'InvalidRequest'),
    why: 'SyntaxError is what the language of the reference calls its own fault, and no lexicon has it. InvalidRequest is what every method may say',
  },
  {
    chapter: 'writing',
    step: 'a record past what a request may hold',
    answer: refusal(413, 'PayloadTooLarge'),
    why: 'the name the reference has here is again that of a fault inside it. This one is what the answer is called in HTTP, and what Solar PDS says of an archive that is too large',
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
    why: 'a DID that cannot be looked up just now may be found later. A reader throws a credential away after a 401, and this one may be good',
  },
  {
    chapter: 'credentials',
    step: /^(another with a letter changed, a moment later|one by a key the authority has since changed to, a moment after those)$/,
    answer: refusal(503, 'ServiceUnavailable'),
    why: 'a signature that is not made with the key known here has the document of whoever is to have made it read again, but once a minute for each of them, or anybody could have this server ask the directory, or somebody\'s own server, without end. Within that minute another such signature may be good by a newer key. So it is not refused: a reader throws a credential away after a 401, and may use it again after a 503. It takes a forged one just before the key changes for that to happen to a good one, and a minute for it to end',
  },
  {
    chapter: 'asking to be let in',
    where: 'host',
    step: 'one by a DID nobody has',
    answer: refusal(503, 'ServiceUnavailable'),
    why: 'a DID that cannot be looked up just now may be found later, and whoever asks may ask again after a 503',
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
    why: "that somebody had a personal space is nobody else's business, once it is gone as before",
  },

  // ── A night asleep ──
  {
    chapter: 'a night asleep',
    where: 'host',
    step: 'the host is awake, and hears of it soon',
    answer: 'it did',
    why: 'a server whose machine sleeps cannot leave it to the others to say everything again: the reference does not, after what a tunnel answers for a machine that is off',
  },
  {
    chapter: 'a night asleep',
    where: 'host',
    step: 'since it asked',
    answer: true,
    why: 'once it is awake it asks those it knows to have written where their repos are, and once more only whoever it cannot reach',
  },

  // ── Moving ──
  {
    chapter: 'moving',
    where: 'host',
    step: 'and her new server hears of it',
    answer: 'it did',
    why: 'the reference goes on taking the space to be its own, so that a member who stayed is not heard of at the new server. Solar PDS is the host of a space only while its authority is active there. It lets go of this one, and tells the new server',
  },
  {
    chapter: 'moving',
    where: 'guest',
    step: 'all there is after',
    answer: (expected) => {
      const { repo, kept } = expected
      const { repoRev } = kept.writers.find(({ did }) => did === repo.commit.repo)
      return { ...expected, repo: { ...repo, commit: { ...repo.commit, rev: repoRev } } }
    },
    why: 'her repo has a new revision at her new server, and there the list of writers says so from the start. A reader who goes by the list and looks finds what it was told. The reference has the revision of the old server there until she writes again',
  },
  {
    chapter: 'moving',
    where: 'host',
    step: 'the old server, asked for the repo of one who stayed',
    answer: refusal(401, 'BadJwtSignature'),
    why: 'the credential is signed with a key that is hers no more, and her old server knows that as soon as she has left. The reference knows it once it reads her document again, some time within the hour. A reader asks for a new credential after a 401 and gets it from her new server',
  },
  {
    chapter: 'moving',
    where: 'guest',
    alone: true,
    step: /^the old server, asked for (her repo|the repo of one who stayed)$/,
    answer: refusal(401, 'BadJwtSignature'),
    why: 'as soon as she is active at her new server, that asks the members who stayed what they wrote meanwhile, with a credential signed with her new key. By that the reference finds out that the old one is no longer good. A reader asks for a new credential after a 401 and gets it from her new server',
  },
]
