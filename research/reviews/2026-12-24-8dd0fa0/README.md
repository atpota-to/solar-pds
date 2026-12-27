# Review of two mends in moving, made on 8dd0fa0

Two things were mended after 8dd0fa0, and this is what was found wrong with the
mends before they went in:

- **A.** `move-out` put the public posts and the preferences from here in the
  place of those at the other server, and asked nobody. Now it looks first, and
  there is `bring-posts`.
- **B.** Somebody who was taken off the list of those who write in a space could
  be on it again after a move. Now the copy of a space names them, and `move-in`
  asks the old server for its list.

Every reviewer was an AI agent, as the authors were. No person has read this code
yet. Four read the first state of both, each with a worktree of their own: the
commands, the store under A, the store and the server under B, and both against
the reference PDS. What they reported was judged by the author, with their tests to
go by. Then three others read what had been changed for it, and three more what had
been changed for them.

## What came of the first reading

A was built again. At first the store kept the revision that the repo here had when
both servers last had the same, and went by the revision of each record. That is
wrong as soon as something is written here that came from there: whatever
`bring-posts` fetched looked as if it had been written here. Six of the findings
below come from that. Now it keeps a mark of eight bytes for each record that both
had, and no revision here says anything.

B was mended in six places. The way it was built stayed.

| # | of | severity | finding |
| --- | --- | --- | --- |
| 1 | A | high | a post that `bring-posts` fetched and its owner deleted here is public again after the next one |
| 2 | A | high | `bring-posts` puts older words over newer ones if the other server was put back to a copy |
| 3 | A | high | a record that was moved to another key there is lost once its owner deletes the first one here, as they are told to |
| 4 | A | medium | what was fetched, and then deleted there, is public there again after the move, and nothing is said |
| 5 | A | medium | whoever goes between two servers of this kind with `move-out` each way, and writes only where they are, is asked each time |
| 6 | A | medium | after one repo that did not arrive, the next move asks about what was settled |
| 7 | A | medium | `--leave-preferences` replaces those there if only those here were changed |
| 8 | A | medium | `bring-posts` does not say what may have been deleted there, and then nothing says it any more |
| 9 | A | medium | a commit of somebody else in the same store, at the wrong moment, stops a move with "database is locked" |
| 10 | A | low | one 503 to the question what is new has the server count as one that nothing is known of |
| 11 | A | low | a server that gives everything as new is not seen through if both have nothing in common any more |
| 12 | A | low | preferences that were seen to be the same are not noted, and the next question says something that is not so |
| 13 | A | low | whoever deleted everything there has it all public there again, and is not told |
| 14 | A | low | a small file whose records have long names takes forty times its size beside the store |
| 15 | A | low | if the disk is full while the tables for looking are made, nothing more can be done over that connection |
| 16 | A | low | whoever follows a repo by `since` is not given all they lack after it was taken in here again |
| 17 | B | medium | somebody who was taken off is back by being asked, for something they wrote before |
| 18 | B | medium | whoever was taken off here is on the list again when the keeper comes home, if the space had stayed here |
| 19 | B | low | `spaces renew` forgets what somebody wrote after they were taken off, if the space's app had not judged it yet |
| 20 | B | low | `spaces renew` does not tell another host of a repo whose writer was once taken off here |
| 21 | B | low | who was taken off between the old server's list and its copy is kept as out, but nobody who follows the space hears of it |
| 22 | B | low | one passing failure of the old server's list counts as "it will not say" |
| 23 | B | low | whoever was taken off, and then moves house, is on the list again |

23 is written down as it is in docs/spaces.md: the reference gives a repo a new
revision too when it takes it in, and lets in whoever has a later one. Of 16 the
half that was new with the change is gone. The other half was there before, and is
under "not done" in docs/identity.md: after `move-in --replace-posts` has put an older repo in the
place of a newer one, whoever follows by `since` has to read all of it once.

Every one but 16 and 23 has a test that failed before, or that was written with
the mend. They are in `crates/cli/tests/review36_*.rs`,
`crates/cli/tests/space_move_taken_out.rs`, `crates/store/tests/elsewhere.rs`,
`crates/store/tests/review36_*.rs` and
`crates/server/src/space/notifier/asking_tests.rs`.

## What came of the second reading

Three read the code as it was after that: one the public posts and preferences, one
the spaces, and one both against the reference PDS. Between them they found 16 more
things, some of which had come in with the mends of the first reading. All but 29 were
shown by a test or a script that ran.

| # | of | severity | finding |
| --- | --- | --- | --- |
| 24 | B | medium | word that comes late of something written before somebody was taken off puts them back, though being asked for it does not |
| 25 | B | medium | an old server whose list keeps failing stops `move-in` for good |
| 26 | B | medium | `move-out --leave-space` does not name who was taken off here |
| 27 | B | medium | whoever was taken off at home is back at the reference after the second move there, though they wrote nothing |
| 28 | B | low | a rate limit or a passing 503 is taken for a refusal, and the move goes on without the list |
| 29 | B | low | the documents say that only an account here can be put back, and a member who lives elsewhere can too |
| 30 | B | low | that no list came is not said if anybody else is known to be off |
| 31 | B | low | `move-in` says of a copy that names nobody that it does not say whether anybody was taken off |
| 32 | A | medium | preferences that were changed at the old server between the two runs of `move-in` are lost |
| 33 | A | medium | what was deleted at the other server is public there again, unsaid, if the last way home was not noted |
| 34 | A | medium | after a way home that was not noted, preferences are asked about for a reason that is not so, or the later ones are lost |
| 35 | A | low | `move-in` puts the repo from there in the place of posts that were only ever here, if something was written there later |
| 36 | A | low | what is advised about records that are only here cannot be done once the move is made |
| 37 | A | low | a profile that was put back to an older text there is replaced and nothing is said |
| 38 | A | low | preferences that were emptied there are filled again from here |
| 39 | A | low | `bring-posts` says "write 0: input ends early" of a record whose content the other server lacks, and `move-out` sends the owner back to it |

One of them also found that the test which holds the comparison to a model did not
compile at the commit they were given, so that nothing had run it on the code as it
was rebuilt. It does now, and it was run at length.

All 16 are mended, and each but 29, which is a matter of words, has a test. The random
histories had come upon none of them, since they lacked what it takes. So they were
given it: word that comes late, a server that forgets who was taken off, and a way
home that is not noted. With the old code each of the three fails.

## What came of the third reading

Again three read the code as it was by then, with the same three parts: the public
posts and preferences, who was taken out, and both against the reference PDS. They
found 18 more things between them, two of which two of them came upon. All were
shown by a test or a script that ran.

| # | of | severity | finding |
| --- | --- | --- | --- |
| 40 | A | medium | one 503 to the question what preferences there are, of an account that was only just made there, and they never go: after the next way home they are gone here too |
| 41 | A | medium | after one such 503 `move-out` does not ask which preferences are to stay, and leaves the newer ones behind with a reason that is not so |
| 42 | A | low | the second run of `move-in` passes over newer preferences there without a word, if the first could not copy them or that server does not say again which one it is |
| 43 | A | low | a move that is finished with the address of an earlier server puts the older preferences of that one in the place of the newer |
| 44 | A | low | preferences that an app set here between the two runs of `move-in` give way to the older ones from there |
| 45 | A | low | to a server that adds a preference of its own none go on a first move, and the reason given is not so |
| 46 | A | low | what was deleted at a server after the account had gone on from there by another program is public there again after the next move to it, unsaid |
| 47 | A | low | when a first move is made again whose repo had not arrived, every record is named as one that may have been deleted there |
| 48 | A | low | `move-in` says of records that they were only ever here, where it cannot know that: after a copy was put back their owner may have deleted them there |
| 49 | A | low | what was only ever here is lost unsaid if what was last known of the other server is that it had nothing |
| 50 | B | medium | one 429 or 503 to the first of the three requests that the list takes is not asked again, and somebody who was taken off is back |
| 51 | B | medium | three test programs of the store did not compile at the commit that was read, and one of the rules failed; that hid two older tests that say something else than the new rule |
| 52 | B | low | what somebody was refused here by the rule is not told to a server that has the space by a rule of its own, with `--leave-space` or `--without-spaces` |
| 53 | B | low | whoever writes again soon after they were taken off stays off for as long as the two clocks differ, and the documents do not say so |
| 54 | B | low | a page in the place of the old server's list stops `move-in` each time, and it does not say how to go on |
| 55 | B | low | `move-out --leave-space` names three of those to be taken off there, and "2 more" |
| 56 | B | low | it speaks of the list at the new server also where that has no such space |
| 57 | B | low | whoever was taken off here is back after a way to the reference and home, though its list came, if this server still owed it something; nothing is said |

46 and 53 are written down as they are, in docs/identity.md and docs/spaces.md. This
server never hears what it would take to know of 46, and to do otherwise with 53 would
let somebody back in by an old word. The others are mended. Each that
is no matter of words has a test that failed before, in
`crates/cli/tests/review38_moves.rs`, `crates/cli/tests/space_move_taken_out.rs`,
`crates/store/tests/elsewhere.rs` and `crates/store/tests/space_meta.rs`.

51 is the author's fault and not the program's. The mends of the second reading were
given to the reviewers before the tests around them had been brought up to them. The
model in `crates/store/tests/elsewhere.rs` was then written again for the rule as it
is, and found two more faults by itself: what had been sent and never answered counted
as having been at the other server, and a record that was changed at both was forgotten
once it had been looked at. The mend of the first of these made a way home stop for
nothing, which the histories of whole moves found.

The histories of spaces were given a server that nothing gets through to for a while.
With the old code they find 57. Run at length they found three more that no reviewer
had seen, all low and all mended:

- Somebody writes once more while the space is on its way, so that its new host never
  hears of it, and is taken off there in the moment between its list and its archive.
  The next host took them for taken off when they had come onto the list, which was
  before that write, and let them back in by it. It goes by when it asked for the list
  now. The first mend of this did so too for whoever had been taken off only at the
  host that the space came home to, and then took no word of what they had written
  since. The histories found that as well.
- Whoever was taken off only there stayed off, but nobody who had followed the space at
  the old server was told so.
- The copy gave the revision with which it was last said that somebody is off, and the
  next server took the time of that for when they were taken off. What they had written
  in between then counted as older. The copy says when it was, where that differs.

## How it stood at the end

2,844 tests pass, none fails, and 15 are left out as before, on x86-64. The histories
of spaces were run for 672 seeds in each of their nine ways, and those with a server
that forgets for as many again. The last of these to go wrong showed what cannot be
known: somebody is taken off at one server, the space goes through the reference, and a
third server lets them in. That is in docs/spaces.md. Whole moves with public posts were
run for 140 histories, and the comparison alone for 1,200. The comparisons with the
reference find nothing wrong. The programs for ARM were built, and take a repo in and
give it out under emulation. The tests were not run as ARM again.

## What nobody has tried

- A real server on the internet, the entryway of Bluesky, or a PDS that is neither
  this one nor the reference.
- More than 400 people who were taken off, two of these commands at once, or a disk
  that fills up while a comparison is made.
- A fourth reading, of what was changed for the third and after it. The tests of each
  mend and the random histories were run, and the comparison with the reference.
