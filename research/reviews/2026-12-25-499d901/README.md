# Review of five mends for the first real run, made on 499d901

Five things stood between this server and a first person who runs it, and were
mended after 499d901. This is what was found wrong with the mends before they went
in:

- **A. Numbers.** After a store was lost or a copy put back, a relay stood at a
  number that was still to come, and read nothing. Now events are numbered by the
  clock, and there is `number-past`.
- **B. Asking.** A relay that had given the server up was asked three times and then
  never again. Now it is asked when something has been written, and until it says yes.
- **C. Accounts.** `create-account` published a DID before its keys were on the disk.
  Now they are kept first, and the same command goes on where it was cut short.
- **D. Details.** A declared age was lost when an app saved the preferences, and calls
  with a password in them were passed on to the AppView. Now the age is worked out as
  it is asked, there is `birth-date`, and such calls stay here.
- **E. The guide.** The steps of docs/trying-it.md were in an order that could not
  work, and nothing kept the server running. Now they are in the order that was
  tried, with a systemd service.

Every reviewer was an AI agent, as the authors were. No person has read this code
yet. The five were built side by side and merged. Then six read the merged tree, each
with a worktree of their own: the numbers, the asking, both of these with Bluesky's
own relay code, the accounts, the details, and the guide, which one of them followed
word for word on a fresh Ubuntu. What they reported was judged by the author, and
mended by five others side by side. Four more read the tree after that, and three
closed what those had found. Two looked at what those three had changed, and one at
the last small changes.

The relay is the package from Bluesky's `indigo` repository, run behind a small
program of our own in a closed network, with the reference's PLC directory beside it.
Whether `bsky.network` runs the same code is not known. Nothing was asked of the
internet. A reviewer's script was once started outside the closed network by mistake,
and the machine's proxy refused all nine of its connections.

## What held

- With 499d901, a store that was thrown away and made again under the same name got
  none of four posts to the relay, and nothing said so. With the mend all of them got
  there.
- Random histories with the relay's code, the clock right throughout: two runs of the
  first reading (1,825 posts, 136 times killed, up to 55 copies put back, 59 cuts of
  the line, 60 restarts of the relay) and five of the second (1,730 posts, the relay's
  data thrown away 78 times). No post was missing behind the relay and none came
  twice. After the relay itself was killed, once, it had lost six commits that it had
  taken but not passed on.
- An outage in real time: the relay gave up 334 seconds after the line was cut, was
  asked again 20 minutes after the last ask, and then had both posts.
- `create-account` stopped, raced and given up at every step, against nine kinds of
  directory: 3,953 runs of the real program. No DID was public without its keys but
  for one given up with `--forget`, or whose row was damaged by hand.
- 383 names of methods, asked of the reference and of this server side by side, and
  15,000 random requests: nothing of an account's went to another service but what
  finding 17 names.

## What came of the first reading

The two that A and B share were found by two or three readers each.

| # | of | severity | finding |
| --- | --- | --- | --- |
| 1 | A | medium | a relay that read while the clock was far ahead is turned away until that time has come, and never gets what is written until then |
| 2 | B | medium | the post that has a new relay asked is itself never relayed: the relay comes without a cursor, and begins after it |
| 3 | B | low | a yes from a relay that is about to give the server up is taken as done |
| 4 | B | low | one failed look at the store ends the tries |
| 5 | A, B | low | a relay that is turned away is brought back by every ask, and has the same long line written each time |
| 6 | B | low | a relay that says no is asked once a minute while people write |
| 7 | A | low | the notes on how many events there are, once lost in a damaged file, are never made again |
| 8 | C | medium | a plain `create-account` or `import` takes a DID that is begun, and going on then publishes it with a key its account does not sign with |
| 9 | C | medium | a handle whose page cannot be reached counts as nobody's, without a word |
| 10 | C | low | the keys of a DID are thrown away after a refusal, though it may have been taken |
| 11 | C | low | a run says that the store has the keys after `--forget` has deleted them |
| 12 | C | low | one entry that does not read stops every `create-account` and `--forget` |
| 13 | C | low | `--forget` says that the keys are gone without looking whether anything was deleted |
| 14 | C | low | `move-in` and `move-out` ask the directory once whether it has the operation, and stop if it is a moment late |
| 15 | C | low | nothing is printed for up to a minute and a half |
| 16 | D | low | a birth date given here is taken out when `move-in` is run again |
| 17 | D | low | an email address, a birth date and a telephone number still went to the AppView, under `com.atproto.temp.` |
| 18 | D | low | an app that uses OAuth is told that OAuth is in the way, and not what to do |
| 19 | E | medium | a store that cannot be opened for any reason is blamed on its owner |
| 20 | E | low | `serve --waking` can close writes after `wake` has opened them, for the whole boot |
| 21 | E | low | a store in a folder that is not there does not name the folder |

Beside these, some twenty sentences in the documents and messages were not true, or
left out what somebody would have needed.

Of 1 the rule stays. The specification of event streams has a cursor from the future
answered with an error, and one of the readers had shown that taking it would get the
posts to Bluesky's relay all the same. What the specification advises instead is to
begin again well above the old numbers, and that is what `number-past` does. The log
names it. 2 is an exception to the same specification, which docs/server.md names as
one: for a minute after a relay was asked, a reader without a cursor is told of what
is kept and not only of what comes. Two more things are written down as they are. A
redirect of a handle's page is not followed. And with a copy put back, a relay passes
over what an account posts until the clock is past the last revision that it had of
that account, which takes minutes where the clock had been minutes ahead. That was so
before too.

## What came of the second reading

Four read the tree after the mends: the relays, again with Bluesky's code; the
accounts and the moves; the store, birth dates and what is passed on; and the guide,
followed once more from first to last.

| # | of | severity | finding |
| --- | --- | --- | --- |
| 22 | B | medium | a relay that says yes and cannot read, as behind a proxy that passes no WebSocket on, counts as told, and never gets the first posts |
| 23 | B | low | a relay without a cursor that is back before the first ask is told only of what comes |
| 24 | A | low | two readers with the same number from the future get one line, and only the first is named |
| 25 | C | medium | two DIDs begun for one handle, as after `--forget` during a run: the command goes on with either of them, and can publish a second |
| 26 | C | low | a DID that may be public is not kept again after `--forget` during a run if writes are closed by then |
| 27 | C | low | a run of which nothing went out waits all the same, and keeps again what was given up |
| 28 | C | low | a run says that a key is still here after it was given up, and an account made by hand |
| 29 | C | low | `move-in` and `move-out` stop where they went through before, if the directory takes more than ten seconds to answer |
| 30 | C | low | `move-out` offers to make the account active here while the directory is only late |
| 31 | C | low | `move-out` believes a refusal at once, though the operation may have been taken |
| 32 | C | low | a handle counts as nobody's though not every address of its page was tried |
| 33 | D | low | a birth date that was taken out here comes back with `move-in`, and nothing says so |
| 34 | D | low | after a first run repeated with an app password, a later `move-out` asks about preferences for no reason |
| 35 | E | low | a store behind a link that cannot be opened because of a file beside it gets no path and no reason |
| 36 | E | low | `serve` runs with a store that it can only read, and everybody who signs in or posts gets an error |

22, 25 and 26 came in with the mends of the first reading, and so did 24, 27, 29 and
35. The first was closed by taking something away: how often a relay had said yes was
kept so as to tell it no more than it needed, and now one that has read nothing is
told of all that is kept. 34 is written down as it is, in docs/identity.md. The
others are mended.

Every fault in both tables but 6 has a test that failed before. They are the files
named `review40_*` and `review41_*` in `crates/cli/tests`, `crates/server/tests`,
`crates/server/src/crawl` and `crates/store/tests`. Beside them are those that held
and were worth keeping, above all the random histories.

## What came of the third reading

Two looked at the last mends only. One asked `move-in`, `move-out` and `create-account`
again, with the program of 499d901 and that of the second reading beside them: 346
cases of a move, three runs each, and the 3,953 of an account. The other followed the
guide with the program that came of it, once as it is built for that machine and once
as the single static file.

| # | of | severity | finding |
| --- | --- | --- | --- |
| 37 | C | low | `move-in` does not say how to go on where the DID was changed right after its operation was taken |
| 38 | C | words | a directory that is only late is called a DID that was changed since, if the DID has only its first operation in the old form, or the directory lacks two |
| 39 | E | low | `serve` runs if it may write in the store, and only read the `-wal` or `-shm` file beside it |
| 40 | | low | a picture that a full disk has no room for gets no answer, and the log says nothing |

37 and 38 came in with the mends of the second reading. 39 and 40 were there before any
of this. All four are mended, and each has a test that failed before. Six sentences in
the documents were put right as well. No ending of a move or of a new account was worse
than with 499d901 but one, which is meant: if the directory refuses the operation of a
`move-out` and cannot be asked after that, the account stays deactivated here until its
owner has looked. Before, it was made active again, though the directory might have
taken the operation.

Then one more read what had been changed for these four, and nothing else:

| # | of | severity | finding |
| --- | --- | --- | --- |
| 41 | C | low | an account goes back to a server where it was before, the directory refuses, and then answers from a copy that lacks an operation: the move is taken for made, though the DID still names the old server |
| 42 | C | words | a copy of the directory from before a recovery is called a DID that was changed since |

41 was there before, and is mended. 42 cannot be told from a change, since the directory
leaves out what a recovery has made void, so the words name both now. What was changed
for these two was tested by the author and read by nobody else.

`tools/budget.py` found one more, which no reader had seen: opening a store took 170 KB
more memory than before, for one question about the event log. That matters only to a
machine with hardly any memory, and is mended.

The tests of this reading are the files named `review42_*`, in `crates/cli/tests` and
`crates/store/tests`.

## How it stood at the end

Of the tests, 3,087 pass, none fail and 16 are left out unless they are asked for. The
nine comparisons with the reference and Bluesky's own code find nothing wrong: of the
answers about spaces 1,590 are the same, 322 are refused in other words, and 106 are
different on purpose. The programs for ARM were built, and take a repo in and give it
out under emulation. The tests were not run as ARM.

The program for 64-bit ARM is 3,320,904 bytes, 61,824 more than at 499d901. What the
server itself allocates at rest grew by some 8 KiB, measured side by side.

## What nobody has tried

- `bsky.network`, `plc.directory`, Let's Encrypt, a real name server or a home line: all
  of these were stand-ins or programs of their makers in a closed network.
- The Bluesky app or a phone. What an app asks for was asked with `curl`, and the
  reference's OAuth client signed in by way of Chromium.
- A Pi, an SD card, or a clock that is wrong in the way of a real board. A power cut was
  tried by ending every program at once, which loses less than a real one can.
- A relay that turns the server away for asking too often, or bans it.
- `number-past` with a relay on the internet, and whether an AppView takes down a post
  that was lost with a copy in the way docs/store.md describes.
