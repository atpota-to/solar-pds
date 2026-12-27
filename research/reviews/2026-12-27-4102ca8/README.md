# Review of the moves, made on 4102ca8

An account can come here from another server, go from one Solar PDS to another, leave
again, and be had back after a board has died or a key was stolen. All of that was
built after the audit of fac7338, together with doors through which a tool may move one
account, a way to delete an account, and a daily look at what each DID says.
docs/moving.md is what people are told of it. This is what was found wrong with it
before it went in, and it ends the audit, which had left the commands for moving open.

Every reader was an AI agent, as the authors were. **No person has read this code
yet.** The design was attacked by five critics and put through a model before anything
was built. Then the foundation was laid by one, five built side by side on it, and one
joined them. Five fresh readers attacked what came of it, each with a worktree of their
own:

- **R1**, a thief at the doors.
- **R2**, who audited what is signed, with a model of the PLC directory's rules written
  from the specification.
- **R3**, who killed everything at random.
- **R4**, the person, who followed docs/moving.md word for word.
- **R5**, who looked at the whole, with the pages and the power figures joined to it.

Two mended what they found, side by side. Three more then doubted the mends, and one
closed what those had found. Three times after that, two who had built none of it went over
what had changed last, until what they found was small.

Everything ran as real processes in closed networks on one x86-64 machine: Solar PDSs,
the reference's PDS and its PLC directory, and goat 0.2.9. **Nothing was asked of the
internet, no board was used, and no real account.**

## What held

- **Solar to Solar, 520 random runs** with up to five faults each: either machine or
  both killed, the command stopped or run twice at once, the directory cut off or late,
  a full disk, wrong clocks, a wind-down, while apps went on posting. No post and no
  picture was lost, and the account was active at one place each time.
- **From the reference, 256 random runs**, and each of the 19 calls to it lost before,
  lost after, or answered with an error: all was kept. **To the reference, 257 of 260.**
  The other three stuck because the reference was killed inside its own `createAccount`
  and would not go on; the account stayed active here.
- **A wind-down or a kill at each request** of a move between two Solar PDSs, 240 times,
  and of a tool's steps through a door, 84 times: every move was whole when the same
  command was run again.
- **480 random histories of an identity**, with owners, thieves, tools, two stores and
  copies put back. The model of the rules agreed with the reference's own code in 1,446
  judgements out of 1,446. Two histories showed SIG-2 below. In all others the owner
  had a key that could act at each step.
- **`recover` after 101 thefts**: the thief could do nothing more in any of them.
- **`delete-account`, 330 runs**, most of them killed half way: nothing was left of the
  account but its number, its DID and the word that it was deleted, and nothing of a
  neighbour's was touched.
- **153 methods asked with a door's session**, by six HTTP methods and with three kinds
  of proxying: it got what the door is for and nothing else. Half of what a tool needs,
  the pass without the code or the code without the pass, got nothing signed.
- **At dawn, before the router is up**: the server answers 0.01 s after its start and
  takes writes after 10 s, with 30 accounts and a name server that says nothing.
- The ten comparisons with the reference and Bluesky's own code found nothing wrong.

## What was found

| # | severity | finding | what became of it |
| --- | --- | --- | --- |
| SIG-1 | high | a stolen recovery key that was exchanged as the page says could still undo the exchange for 72 hours, if the server's own key had signed anything in the days before. The account could be lost for good | mended |
| SIG-2 | high | once the daily look had seen a thief's change of the keys, `recover` said that there was nothing to recover, while the 72 hours ran out | mended |
| SIG-3 | high | an operation that the directory takes and this program could not read shut the owner out of every command for those 72 hours | mended, and held against each odd kind of operation that the reference's own directory takes |
| R4-1 | high | an account with a did:web could not go from one Solar PDS to another at all, against what the page said. Nothing was lost | mended: `move-out` prints the document, and the same line after it is published ends the move |
| R1-1 | medium | an account that had come in and was then deactivated by hand could be changed and activated again by whoever still had the pass | mended: `deactivate` closes the door |
| R1-2 | medium | whoever had a pass could have the server read hundreds of megabytes of names into memory, and wait for it | mended: 684,000 names, and others waited 41 ms at the most |
| R1-3 | medium | whoever had a pass could have this server ask the PLC directory some 200 times a second | mended: no more than thirty times a minute |
| R1-4 | medium | one repo that was sent slowly kept every other out, also after its door was closed | mended |
| SIG-4 | medium | `recover` could give a thief's copy of the store its power back, where the thief had gone about it in two steps | mended, and not whole: findings 1 and 28 below |
| SIG-5 | medium | a change could take the place of one that was still on its way and could undo it | mended, and the refusal was too wide: 4 and 9 below |
| R4-2 | medium | `move-out --close` after the move had landed left the account active at neither server, and said nothing of it | mended: it says that it is too late, and what brings the move to its end |
| R4-3 | medium | taking back a `move-in` that had landed left it active at both | mended in the same way |
| R4-4 | medium | a slip in `--hostname` was not noticed until the account was at an address where nobody finds it | mended: the address is shown, tried and asked about |
| R4-5 | medium | leaving without a recovery key cannot be undone, and nothing said so | mended: it says so and asks |
| R4-6 | medium | an app password in the place of the main one was refused only after everything had been copied, and not by that name | mended |
| R4-7 | medium | after a copy was put back, the page named a command that could not work, and its refusal alarmed for nothing | mended |
| R4-8 | medium | three kinds of printed lines could not be pasted as they were | mended |
| R4-9 | medium | the page started a service that was not there yet, and one that would not start again after a power cut | mended in the page |
| R4-10 | medium | `accounts` gave two opposite next steps while a move was on its way | mended |
| R3-1 | medium | a new server that was put back to an older copy was made active with the older repo, and `delete-account` then took the only copy of the rest | mended, and not whole: 2 below |
| R3-2 | medium | settings that the new server did not take at once were left behind with one line in the middle | mended: the move stops there and says how to go on |
| R3-3 | medium | goat stopped at the wrong moment left the account active at both, and nothing said what was still to do | said in four places, since nobody but goat can end it |
| R3-4 | medium | a lost answer and a new post in the same space, and the command never ended | mended |
| R3-5 | medium | a move that was gone on with hours or a day later could not end, and did not say why | mended |
| R5-1 | medium | two different programs called their store version 15, and the older would have opened the newer one's | mended: this is version 16, and the older one refuses it |
| R1-5 | low | `--most` did not count what was cut off, nor that a small file takes 4 KiB | mended for repos. A file that is cut off still counts nothing, which docs/server.md says |
| R1-6 | low | the old server could put a service and a key of its own into the DID, and nobody was told | mended for the call of this server. What an old server sends to the directory itself is shown: 15 below |
| R1-7 | low | a tool could write to the log without a bound | mended |
| R1-8 | low | signing out at a door ended nothing | said: only closing the door ends it |
| SIG-6 | low | the log named `recover` where only `plc change --new-keys` helps | mended |
| SIG-7 | low | an age that the directory did not give was taken for too old | mended |
| SIG-8 | low | `recover` took out the owner's second key without asking | mended: it names the key and asks |
| SIG-9 | low | a directory that sent a byte a second held a command up for ever | mended: 30 seconds |
| SIG-10 | low | there is no command that gives a did:web another signing key in its place | words, and the first ones were wrong: 7 below |
| SIG-11 | low | `recover` did not say which door was in its way | mended |
| R4-11 to R4-20 | low | ten things about words, questions and files: a move that was begun was invisible, a second run said nothing of what was left, a wrong flag printed 88 lines, a handle was not understood, a password showed on the screen, and things that cannot be taken back went without a question | mended, or said where only words could help. Two were not whole: 12 and 13 below |
| R3-6 | low | an app was told that settings were saved after the account had left | mended |
| R3-7 | low | settings that changed while a stopped command slept passed for sent | mended |
| R3-8 | low | whoever came home was stopped for posts that they had deleted while away | mended, and too freely: 3 below |
| R3-9 | low | a command that was done already said that the key was wrong | mended |
| R3-10 | low | the page did not say that posts made while a tool works stay behind | said, in the page and by `let-in` |
| R3-11 | low | a wrong clock was said in the words of a token | mended |
| R5-2 | low | the pages said of an account that had left that it had no password yet | mended |
| R5-3 | low | a false alarm at dawn after new keys | mended |
| R5-4 | low | what is to be done after new keys was said by one run only | mended |
| R5-5 | low | a tool was told that it had failed when the move was whole | mended |
| R5-6 | low | the figure for memory at rest is that of a server that never looks at identities | said beside the figure |

## What was found in the mends

Two mended side by side, in 32 commits. Then three who had built none of it ran the first
readers' tests again and tried to break the mends. Of the 56, six were not whole, and
nearly all of the 27 new things had come in with the mends. Three were as bad as the
worst of the first round.

| # | severity | finding | what became of it |
| --- | --- | --- | --- |
| 1 | high | `recover` took a thief's added key for one of an owner's who has two, and did not say that the store had been copied | mended, and not whole: 28 |
| 2 | high | a `move-out` that finishes a move, stopped once or only asked something, said "has moved" the next time with posts, pictures or settings missing at a server that had been put back to a copy | mended: it holds what is there against what is here until the account is active there |
| 3 | high | whoever came home by a tool could have the last copy of their posts replaced, without a word, by a repo that had less | mended: only what the server that the DID names is known to have had counts |
| 4 | medium | a lost change of keys and a theft after it sent the owner in a circle | mended |
| 5 | medium | one failed request and the old key could undo its own end | mended: then nothing is sent |
| 6 | medium | a key that the owner put in with another tool was warned of for good, in the words of a theft | mended: `plc change` with it settles that |
| 7 | medium | the advice for a did:web whose key is known to others did not give it another key | words that are right |
| 8 | medium | `--new-keys --no-copy` went on top of a thief's change without asking | mended |
| 9 | medium | a change that was lost and could not be gone on with was taken back together with what the owner had done since | mended |
| 10 | medium | the lines for a goat that stopped half way could switch the account off at the new server | mended |
| 11 | medium | after a copy was put back, the log advised the one thing that the page warns of | mended |
| 12 | medium | the same `recover --repo` once more printed three lines that would have deleted what was posted since | mended |
| 13 | medium | a `recover` that was cut off took its own operation for somebody else's. Two mends fought, and a test was red | mended |
| 14 | low | a change of a DID could wipe out the sign that somebody has a copy of the store | mended: it asks |
| 15 | low | an old server can put a service or a name into the DID through the directory, and nobody was told | shown by `let-in` and `plc look` |
| 16 | low | a key that is out may get more time by a later change | left: any other place for that change gives another key longer, and the run says it |
| 17 | low | keys that waited in a copy were taken into use by `recover` | mended, and not whole: 31 |
| 18 | low | "the old keys can do nothing any more" stood below a list that said otherwise | mended |
| 19 | low | a file that is cut off counts nothing at a door | left: only who has the pass can do it, and docs/server.md says it |
| 20 | low | the page's own line for leaving could not be answered | said beside it |
| 21 | low | the lines for a copy failed where the folder was missing, and ended well | mended |
| 22 | low | flags that do not go together were answered without a reason | mended |
| 23 | low | `delete-account` never knew that all had been sent | mended, and said too much: 34 |
| 24 | low | a birth date made two servers' settings differ, and the owner was asked | mended |
| 25 | low | a page promised that a wind-down cannot leave an account active nowhere | words that are right |
| 26 | low | the page and the program said opposite things about an account that came home | mended |
| 27 | low | four sentences that were not so | mended |

These were mended in ten commits, and two more went over just those, with the scripts
that had shown each finding and some 950 random histories: about 510 of identities,
with and without a thief, and 440 of moves with either machine killed, the directory
failing or the new server put back. After "has moved" no public post, no public picture
and no setting was missing in any of them, and in the 150 where that was watched the
account was never active at both. They found eleven things.

| # | severity | finding | what became of it |
| --- | --- | --- | --- |
| 28 | high | a thief with the store's own key who only takes a key out or moves one was still not told of as a copy | mended: where it is known which keys the DID is to have, only an operation with exactly those, in that order, passes for the owner's. Of 276 thefts with one, two and three keys of the owner's none went on in silence. What it costs is 41 below |
| 29 | medium | once the daily look had seen it, an address that a thief had given was told of as a mere other address | mended: what somebody else did is said first. One way round it was left: 39 |
| 30 | low | taking a change back signed anew what somebody else had done since, and did not say so | mended: it says what is new, that it stays, and what to run if that was not the owner |
| 31 | low | keys that waited in a stolen copy were still given to other accounts | mended: every key that waits is let go of, but for those that an operation on its way names |
| 32 | low | what a thief did while a question stood open was covered | mended: the command stops, and the next run asks. It stopped for the owner's own work too: 40 |
| 33 | medium | `move-out` took a stranger's key along, and the new server held it for right | mended: `move-out` and `let-out` ask first, and name the keys that go along |
| 34 | medium | `delete-account` said that all had been sent where it once had, and no longer to look there first | mended: it says to look there first |
| 35 | medium | the way home after a copy was put back stopped with a refusal for whoever had deleted something while away | mended: 14 stops in 60 random rounds where there had been 47, and none in 104 plain ones. A way past it was left: 43 |
| 36 | medium | notes and pictures in a space of one's own were left behind when the new server had been put back, and the words said the reverse | mended, but for a picture in such a space if the new server's copy was made between the note and the picture. docs/identity.md says so |
| 37 | low | where the account was made active by hand, `move-out` names only posts that are missing, and nothing else | mended for records that were changed; spaces and settings are not looked at there, which the pages say |
| 38 | medium | `move-in` could still replace the last copy of somebody's posts, and said how many were gone afterwards | mended: it asks by the same rule as the door, before anything is replaced |

Two mended these side by side, and somebody new went over each half. All eleven mends
held. Of 276 thefts in which the store's own key changed the keys of a DID, none went on
in silence. In 544 random moves, with a server killed or put back to a copy, what went
missing was notes in a space of the account's own, each time named with the way to export
them, and in one a deleted post was back, which is 45 below. The two found seven more
things. Five had come in with these mends, and none was of high weight.

| # | severity | finding | what became of it |
| --- | --- | --- | --- |
| 39 | medium | where a change was lost and a thief came after it, `--close` and the same `move-out` once more took the thief's change as known without a word. Older than the mends | mended: `--close` says it and keeps the word, and `move-out` asks |
| 40 | low | an owner's own `plc change` in another terminal stopped a move in the words of a theft | mended |
| 41 | low | `recover` tells an honest owner of a copy if the keys were changed since the copy that was put back | left, as the store cannot tell the two apart. docs/power.md says which command settles it |
| 42 | medium | the page's way to another key for a did:web did not say that everything has to be signed out first | words that are right, and tried: with them done nothing in the copy opens the server |
| 43 | low | a tool that a door has refused, and that sends the operation to the directory itself, gets a smaller repo past the next door | left: the store cannot tell it from a move whose owner was asked. docs/identity.md says so, and what to do in its place |
| 44 | low | a plain way there and back was stopped once if the old server was asked at another address than its DID names | mended |
| 45 | low | a post that its owner had deleted was public again after a round over three servers and a copy put back. Older than the mends | mended: it is sent once more, and asks where it cannot tell |

Two more menders and two more readers went over those. All of it held: 200 random
histories of something lost and a thief after it left no deed of theirs untold, where the
program from before had left five, and in 300 where the DID was changed while a move ran
none went through with a thief's change that no command of the owner's had asked about. In
200 without a thief the owner met no new false word. The two readers found four more small
things.

| # | severity | finding | what became of it |
| --- | --- | --- | --- |
| 46 | low | a key that a thief put in while a move ran went along unasked if the owner ran `spaces on` just then, which asks nothing. Brought in by the mend of 40 | mended for keys. A service that was put in in the same way still goes along |
| 47 | low | a lost move, and then a thief who takes the whole account: `--close` did not name `recover`, for which there are 72 hours. Older than the mends | mended: `--close`, the same command again and the log name it. `accounts` still does not |
| 48 | low | the same `move-out` with `--replace-posts` in it, given once more after a copy was put back, replaced what had been posted at the new server since, if the account was not active there. Brought in by the mend of 45 | docs/power.md says to leave the flag out then |
| 49 | low | who comes home by `move-in` from a server that was itself put back to a copy and written to since loses what that server had lost | said in docs/identity.md, with the export that keeps it |

46 and 47 were mended by whoever directed all this, each with a test and with the scripts
that had shown it. Nobody new has read those two.

The last version is 9aa36f4. The whole suite passes there: 3,796 tests, none failed, 24
that are run only when somebody asks for them. So do the comparisons with the reference's
PLC directory, of moving and of leaving. The other seven were run on 46bf525, two small
commits before. The comparison with the PLC directory failed once on the way, by a fault
of its own script, which typed an answer into a command that had ended. The program for
64-bit ARM is 3,712,584 bytes. All of the moves with what these reviews had changed added
335,104 of that.

## What is left open

- **A thief who signs with the store's key and leaves the rotation keys as they are** is
  not told of as a copy by `recover`. The run begins with the word that somebody else
  changed the DID, and names `plc change --new-keys`, which is what helps.
- **What an old server puts into a DID by the directory** is shown when the account comes
  and by `plc look`. Nothing asks about it, and `plc change` cannot take a service, a
  method or a name out.
- **An account with a did:web that comes home** has its old keys again, unless it was
  deleted here in between. docs/moving.md says so.
- **A space of one's own that the new server does not have at all**, after it was put
  back to a copy, is not sent once more. The run names it, and `spaces export` has it.
- **An owner who changes a handle in another terminal while a move copies** ends with the
  handle that the move had. Nothing says so.
- 16, 19, 41 and 43 above.

## What was not looked at

No person has read any of this. Nobody tried plc.directory, a real relay, a real app, a
board, a slow line or a slow card. A did:web was moved once each way and never had
back after a theft. How long a move takes was measured on one fast machine: 100,000
records and 1,000 pictures in 9.6 s, with writes refused for 3.4 s of it.
