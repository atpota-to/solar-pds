# Audit of the whole server, made on fac7338

Six areas were attacked at the same time, each by a reader with a worktree of their
own who was told to think as somebody who wants something:

- **EDGE**: the way in. Sockets, HTTP, places for connections, the firehose.
- **AUTH**: who is let in, and to what. App passwords, OAuth, service tokens.
- **SPACES**: what is private, in spaces.
- **OUT**: what the server and the commands ask of others, and what others answer.
- **HOST**: keys, files, the disk, the clock, the machine that the guide sets up.
- **PARSE**: bytes from strangers, and what the program is made of.

Every reader was an AI agent, as the authors were. **No person has read this code
yet, and an audit like this one does not stand in for that.** Three others then took
the findings, ran the tests again, tried to refute them and tried the mends that were
proposed. Three built the mends side by side, each was read by somebody new, and was
mended again.

Everything was done in closed networks and on one x86-64 machine. Nothing was asked
of the internet, no board was used, and no real account.

## What held

Nobody found a way for a stranger to take an account over, to write to one, or to read
what is private in a space. What was tried and refused fills most of the six reports:
tokens made for something else, keys and proofs used twice, names that lead back into
the home network, answers that never end, records and archives made to break a parser,
apps that ask for more than they were given.

## What was found

What the finding says is what the program did at fac7338. The severity is the one that
the second reader gave. What is marked "with the moves" lay in commands that were
being rebuilt at the time, so that an account can go every way from one server to
another, and was mended there. Before this was filed somebody who had built none of it
ran the audit's own tests for those rows again, each with a variation. Three of them
were less mended than they had been said to be. OUT-2 was then, and for HOST-4 and
HOST-8 the last column says what is left.

| # | severity | finding | now |
| --- | --- | --- | --- |
| PARSE-1 | high | one post with a language tag of 2 MB holds up the whole server for more than two minutes. It takes an account or an app that may post | time grows with the length: 0.1 s |
| HOST-1 | medium | Caddy as the guide sets it up takes orders from every user of the machine, who can read passwords that way | the guide turns that off |
| HOST-2 | medium | whoever on the machine takes port 2583 first is the server for everybody who signs in | port 583, which nobody who merely has a login there can open. 2583 is still what a server takes that is started by hand |
| HOST-3 | medium | an app that may post fills the disk in minutes, and then nobody can sign it out | writes are counted, the log is bounded by its bytes, and room is kept for ending things |
| HOST-4 | medium | after a copy of the store has got into other hands there is no way to change its keys | `plc change --new-keys` gives every `did:plc` new keys and the server new secrets, with the moves. A `did:web` is left as it is by it, and docs/moving.md says how one of those gets another signing key |
| HOST-5 | medium | a clock that was ahead once silences the account until that time has come | no writes while the clock is known to be ahead, and `renew` as the way back |
| EDGE-1 | medium | readers who take nothing hold every place, where no proxy is in front | they give way after two seconds |
| AUTH-1 | medium | the apps of one account keep everybody else's OAuth apps out | the table gives way, oldest of the fullest first |
| SPACES-4 | medium | in a space that anybody may read, a question of 1 KB has a whole repo written to the disk | one file for all who read it, none for a `HEAD`, and a bound for each network |
| OUT-1 | medium | in a move out, a hostile new server gets its key above the owner's recovery key | it takes the place of the old server's, below the owner's, with the moves |
| OUT-2 | low | text from another server reaches the terminal with its control characters | written out, or refused where it was to be signed, with the moves |
| OUT-3 | low | `move-in` goes on with another account than the one asked for | it says first whom the other server signed in, and refuses another DID than the one given, with the moves |
| OUT-4 | low | a server that answers a byte at a time holds up a move, or what is passed on, for ever | a least pace for what is passed on, and for every answer to a command with the moves. Taking in what is sent has none |
| OUT-7 | low | the identity becomes whatever the new server recommends, and nothing says so | all that is new is named before it is signed, with the moves. It is said and not asked |
| OUT-12, SPACES-10 | low | in a move in, the old server can fill the disk, and no command takes it away again | 16 MB are held free for the others, and `delete-account` takes it away, with the moves |
| EDGE-2 | low | a subscriber's frames have the store asked as often as they come | four times a second at most |
| EDGE-3 | low | answers that hold a token do not say that they may not be kept | they do |
| AUTH-2 | low | an app password without chat gets a token for the chat service if it names no method. So it does at the reference | refused |
| AUTH-3 | low | a token for an upload can be used again until it ends, as at the reference | in the docs |
| AUTH-4 | low | `clearRecords` tells an app that may do nothing whether there is anything | one answer |
| AUTH-5 | low | whoever sees a sign-in request can use it up for the person it is for | it is used up for each account alone |
| SPACES-1 | low | a stranger who is refused takes an app's place as a listener away from its members | only their own |
| SPACES-3 | low | a space that is deleted and made again under its key opens what others wrote in the old one | in the docs: take another key |
| SPACES-9 | low | slow strangers hold up what the apps of members are told | they are told beside each other |
| HOST-7 | low | what was deleted, old keys too, is still in the file | written over, with what is left in the docs |
| HOST-8 | low | the commands show how to give a password where others on the machine see it | what is printed for an account's password has `--password -`, with the moves. One that is typed on the line is still taken without a word, and `let-in` prints lines with the pass of its door on them |
| HOST-9 | low | opening a store deletes files beside it that are not its own | only the two names that it makes itself |
| HOST-10 | low | a pipe among the pictures holds up every command | passed over, or named |

Beside these there were eighteen places where nothing was wrong yet but one more
wall would do good. Twelve got it: headers against guessing a type, random bytes by the
system's call, settings of the service, who owns the folder of a store, serde_json in
the tests, the order in which writers are asked after a sleep, and sentences that said
too much. Three came with the moves: a
password is not sent without TLS unless a flag says so, a token is not made out for a
server that says it is another than was asked, and whoever can still undo a move is
named with the time that they have. SPACES-2 and SPACES-5 are in the docs as
what they are. PARSE-2 was wrong: the static programs do get a random address.

Left as they are, and why:

- **OUT-8.** Some sixty networks together can keep new apps from being signed in to
  for as long as they go on. Somebody who is signed in does not notice. docs/oauth.md
  had it already.
- **OUT-9.** This machine's own public address can be asked by name. On a rented
  machine an app that people sign in to may well be there.
- **SPACES-8.** An app that was given every method of a service can ask it who may read
  a space. It was given that.
- **EDGE-4.** `/xrpc/_status` told anyone how full the battery was, and so roughly when
  the sun goes down where the box stands. It does not any more. The state is still there,
  and since when it holds. Where a supervisor goes by the battery that tells a little of
  the same, and whether it should go on is for whoever owns the box to say.
- **PARSE-3.** crypto-bigint 0.5.5, under the curves, has the weakness of
  RUSTSEC-2026-0387: how long some of its arithmetic takes may tell something of a
  secret, if the compiler makes a branch of it. The mended releases (k256 and p256
  0.14 and what they need) were tried. They work after 29 changed lines, but bring the
  server from 48 crates to 54, where 48 is the ceiling, and pass three other ceilings.
  The arithmetic in question is on the path of signing. In the program for 64-bit ARM
  as it is built now no branch on a secret was found in it, by a script and by reading,
  not by timing. So the versions stay, and the question comes back with the next look
  at the budgets, or if there is a mended 0.5. What the curves sign and refuse is kept
  as fixed examples now (`crates/repo/tests/curves.rs`), so that such a change can be
  judged when it is made.

## What was found in the mends

Somebody new read each of the three lanes, ran the first reader's tests against it and
tried to break it again. They found 21 things. All were right, and all were mended or
put into words.

| # | severity | finding |
| --- | --- | --- |
| 1 | medium | the new count of what an account writes could be used up by an app that may write nothing, and then the owner could not post |
| 2 | medium | the table that gives way knew an owner by 32 bits, so that a stranger could make a name that counts as somebody else's |
| 3 | medium | a clock wrongly held to be ahead closed writes, and with nobody to ask nothing opened them again |
| 4 | medium | the room kept for a full disk was good for one command, and two apps can fill a disk |
| 5 | medium | a stranger who came first through an app made all its people count as strangers |
| 6 | low | readers at up to 120 KiB a second were cut off, where 64 was promised |
| 7 | low | more memory at the peak of several large writes, and nothing said so |
| 8 | low | a command that used up the kept room and then failed did not say that it was gone |
| 9 | low | uploads can take part of the kept room |
| 10 | low | `renew` left times in the future behind, which `wake` then refused |
| 11 | low | a pipe under two other names still held up the commands |
| 12 | low | members of a space who had never written were asked last after a sleep |
| 13 | low | an app that may do nothing could still learn from `putRecord` whether a record is there |
| 14 | low | somebody with a drop-in for the service was led to a server that does not answer |
| 15 | low | OAuth said 500 on a full disk, where the docs said 503 |
| 16 | low | a copy with the same keys, left by the guide's way back, was not closed to the server |

The other five were a test bound to time, tests that fail without root in the place of
being passed over, and three sentences that promised too much.

Then the lanes were merged, and one more reader looked only for what they make
*together*. Ten things, two of them medium: there is no way back for what was written in
a space while the clock was ahead, which one page said there was; and an app that may
write everything in a space can bring in archives of 128 MiB uncounted. The first is said
now, at the start of the server too. The second is written down and not mended, since a
real move uses the same call and nothing tells the two apart. The same goes for an app of
the account's own that only reads: it may have large repos of spaces written to a scratch
file as often as it likes.

## A fault that was older than all of this

A test that plays a thief with random luck failed once in some thirty runs, before the
mends too. It was no fault of the test. An app asks for new tokens now and then. If such
a request is held up on its way while two later ones go past, the server took the late one
for a stolen token and ended the session, and the person was signed out for nothing. A
token that others overtook less than a minute ago is now told to come later and gets
nothing; after that minute, or if it is eight or more behind, the session ends as before.
A thief gains some minutes at most before the session ends, and in 59,999 random tries
never anything else. The reference ends the session in both cases.

Another test failed now and then because a relay that had been turned away found its own
old place in its way when it came back at once. The place goes back first now.

## What was not looked at

No person has read any of this. Nobody tried a board, an SD card that is wearing out, a
real relay, a real app or an attack over a real network. How long the server takes for
what it does with a secret was not measured.

What came after fac7338 was not seen by this audit and has reviews of its own: the
[pages, the power figures and the battery helper](../2026-12-26-b891ea7), and the
[moves](../2026-12-27-4102ca8).
