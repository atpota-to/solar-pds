# Review of 18c0c55: the fixes from the review of 57ac6fc

Reviewed at 18c0c55 (detached), against docs/power.md and the diff:
`wind_down`, `checkpoint`, `changed` and `wake` in crates/cli/src/power.rs,
`create_plc_account` in crates/cli/src/main.rs, `keep_published_account`,
`create_account_as` and `set_identity_as` in crates/store/src/write.rs and
lib.rs, `set_power` in crates/store/src/power.rs, `clear_unused` in
crates/store/src/blob.rs, and the server's asleep refusal. The one finding
has a test that fails at 18c0c55 and a control that passes, both run
(test-runs.txt). Nothing outside this machine was contacted. No hardware
was used. The store, server and cli suites pass at 18c0c55 (335 passed, 1
ignored; full-suite.txt).

## Summary

Three of the four fixes hold on every path I could find, and one is only
partly there.

- `keep_published_account` (finding 3 of the last review) does what it
  says, and lets nothing else in: it is the only caller of the two ungated
  functions, and only `create-account --handle` calls it, after the
  directory has the DID.
- The NULL-boot rule (finding 4) neither clears nor keeps uploads wrongly
  on any path I traced: no row, a row from `power --battery` or `power
  awake|thrifty`, a row `wake` stamped, a reboot, and a machine with no
  boot id.
- The `before` read in `wake` (finding 1) refuses and opens correctly in
  each case asked about: a `serve --waking` restart, a second `wake`, no
  boot id, and `power --battery` meanwhile.
- The look after `wind-down`'s second checkpoint (finding 2) catches a
  `wake` only if that `wake` also finishes before the checkpoint does. A
  `wake` that begins during the second checkpoint reads asleep as it
  begins, so the new `before` rule lets it open from that asleep. If it
  finishes after `wind-down`'s last look, `wind-down` says the power can
  go and `wake` then opens writes. Its quick check makes that the usual
  order. That is finding 1 below, low, for the same reason the last
  review's finding 2 was low.

| # | severity | finding | sure | test |
| --- | --- | --- | --- | --- |
| 1 | low | a `wake` that begins during `wind-down`'s second checkpoint and finishes after it opens writes after "the power can go"; the window is the whole checkpoint (up to ten seconds) plus `wake`'s quick check, not just the moment after the last look | sure of the behaviour: failed on the first attempt in each of three runs here; how often the two overlap on a board, only a board can tell | cli-review20_wake_begun_during_last_checkpoint.rs |

Nothing medium or worse.

## Finding

### 1. low: a `wake` begun during the second checkpoint opens writes after "the power can go"

`wind-down` sets asleep at `slept`, checkpoints again (up to ten seconds
while a reader holds part of the log), then reads the state and says the
power can go if it is still asleep at `slept`
(crates/cli/src/power.rs:127 to 154). `wake` reads `before` as it begins,
and opens from asleep if `before` was asleep with the same `since`
(power.rs:213 and 252 to 258). So a `wake` that begins after asleep is set,
during the second checkpoint, has `before` equal to that asleep, and is
allowed to open from it. Whether `wind-down` notices depends only on which
finishes first:

- `wake` opens before the checkpoint finishes: `wind-down`'s last look
  sees awake and fails. This is what review19_wake_during_last_checkpoint
  tests. Its reader holds the log until `wake` has exited, so that is the
  only order it can produce.
- The checkpoint finishes first: `wind-down` sees its asleep and prints
  "the store is checkpointed: the power can go" (or the not-emptied line,
  which also ends "the power can go"). `wake` then finishes its quick
  check and opens writes.

The second order is the likely one. `wake`'s quick check reads the whole
file, which takes far longer than what is left of the checkpoint once the
reader lets go: a fifth of a second at most between tries. In the test,
`wind-down` said "the store is checkpointed" while `wake`'s quick check
was still running. `wake`'s read began once every frame in the log had
been copied back, so it read from the database file alone and did not hold
the checkpoint up. Where a reader that began before asleep was set still
holds the log, `wake`'s read can hold the checkpoint up too. When the quick
check ends, the outcome is then the race the last review's finding 1
described: whichever of `wake` and the checkpoint's current try gets the
write lock first.

So the window is not only "the moment after its last look", which is what
docs/power.md ("Between its last look and the power going, only the
supervisor can keep `wake` from running") and the new section of
docs/server.md ("A moment is left between that look and the power going")
say. A `wake` can begin at any point in the second checkpoint and open
writes as long after the message as its quick check takes: on a Pi Zero
reading a large store off its SD card, seconds. The look added for the
last review's finding 2 catches the case where `wake` begins and finishes
inside the checkpoint, which a long quick check makes unlikely.

Scenario: as in the last review's findings 2 and 3. The supervisor runs
`wind-down` at 15% while a relay is reading the firehose or someone is
exporting a repo, so the second checkpoint keeps trying. The operator, or
a second supervisor script, runs `wake` then. `wind-down` says the power
can go, the supervisor halts the Pi and cuts the power, and `wake` has
opened writes in between, so the server takes a post that is cut off.

Why low: as before, every commit is synced (`synchronous = FULL` under
write-ahead logging), so the power going with writes open loses only a
write in flight, and the client is not told whether it was kept. The store
is whole. It needs two of the supervisor's commands at once, or the
operator's `wake` while the supervisor winds down.

Test: `a_wake_begun_during_the_last_checkpoint_does_not_open_after_the_power_can_go`
(crates/cli/tests/review20_wake_begun_during_last_checkpoint.rs). The
store has an account and 2 GiB of other pages, so that `wake`'s quick check
takes about half a second here. The test reader from review19 holds the
log from the moment it sees asleep. Once `wind-down` is still trying 400
ms later, `wake` is started, and the reader lets go when `wake` prints its
clock line, which is just before its quick check. `wind-down` says "the
store is checkpointed: the power can go", `wake` says "writes are open",
and the state is awake. It failed on the first attempt in each of three
runs (test-runs.txt). The test retries up to ten times if `wake` happens
to finish first.

Control: `control_wake_finished_before_the_checkpoint`, the same with the
reader let go only after `wake` has exited. At 18c0c55, `wake` opens and
`wind-down` sees it and fails, so writes being open and "the power can go"
do not happen together. It passes both at 18c0c55 and with the rough fix
below.

Fix: `wake` has to tell an asleep that a running `wind-down` has set from
one a finished `wind-down` left. Two ways:

- `wind-down` holds an advisory lock on a file beside the store
  (`<store>.wind-down`) for its whole run. After reading `before`,
  `wake` tries the lock, and does not open from asleep while it is held.
  The kernel drops the lock when the process ends, so a killed `wind-down`
  leaves nothing behind. A rough version is in prototype-fix.diff (not
  meant to be applied as is). With it, the review20 test and control pass,
  as do review19_wake_during_last_checkpoint, review19_wind_down_during_wake,
  review18_wake_during_wind_down, review17_check_then_set and cli power.rs.
  The working tree was put back to 18c0c55 afterwards.
- Or `wind-down`, after its last look, marks the asleep as finished in the
  row (a column, or a second asleep with a new `since` that `wake` can
  tell apart), and `wake` opens only from a finished asleep it read as it
  began. That leaves only the moment between the mark and the message.

Either way, the two docs sentences quoted above should give the real
window until it is closed.

## The questions

**Can the `before` read in `wake` refuse or open wrongly?** Apart from
finding 1, no:

- `serve --waking` restart. With asleep, the restart sets waking (asleep
  is not open, so `serve` does not keep it). `wake` opens from waking
  whatever `before` was, as it should after a boot.
- A second `wake`. Two `wake`s that both read the same asleep: the first
  opens. The second finds awake and fails with "the state changed to awake
  while waking: writes stay closed", which is wrong about the writes. That
  message came from 57ac6fc, not this diff, and it does no harm. A `wake`
  begun after another has opened closes writes to waking and opens them
  again, as before.
- No boot id. `before` does not depend on the boot. On such a machine
  `wake` still opens from a winding down set in this boot
  (`!set_this_boot` is always true). If it does so while a `wind-down` is
  in its first checkpoint, the `wind-down` cannot set asleep (its `since`
  is gone) and fails, so the power is not said to go. That is unchanged.
- `power --battery` meanwhile. `set_battery` changes only `battery`, not
  `since`, so neither `wake`'s comparison nor `wind-down`'s last look sees
  it. A `power --battery` that makes the first row while `wake` runs makes
  it awake, and `wake` then sets waking and opens from that, as before.
- A wind-down that begins while `wake` runs: it ends asleep with its own
  `since`, or in a winding down set in this boot, and `wake` refuses both.
  review19_wind_down_during_wake passes.

**Can `wind-down` say "the power can go" with writes open, other than in
the moment after its last look?** Yes, finding 1. Its last look can be
raced by a `wind-down` begun after it set asleep (the state is then
winding down, and it fails, which is safe), a `serve --waking` restart (it
fails, safe), or `power --battery` (ignored, right). `power awake|thrifty`
cannot open writes from asleep. The one other change that can land after
the message is `keep_published_account`, by design, and it is synced.

**Does skipping the gate in `keep_published_account` let anything else
in, or leave the store or the firehose inconsistent?** Nothing else gets
in: `create_account_as(.., false)` and `set_identity_as(.., false)` are
called only from `keep_published_account`, and that only from
`create_plc_account` after the directory gave the operation back. Every
other path still gates, including plain `create-account <did>` and
`identity`. The events are the same as with the gate: `#identity` with no
handle, `#account` active, the first `#commit`, then `#identity` with the
handle, all at one time. They go on the firehose while writes are closed,
which is fine, as reading and the firehose go on while asleep. Two things
were already there before this diff:

- `keep_published_account` is two transactions, not one. A handle taken
  between `handle_free` and the second (now possible only through another
  `create-account` in the same window, since every other way to take a
  handle is gated) fails the second. So does a process killed between
  the two: the halt that follows "the power can go" sends SIGTERM to a
  `create-account` still running. Either way the account and its key are
  kept, with no handle and no DID document, and `solarpds identity` can
  give them once writes are open. At 57ac6fc `create_account` and
  `set_identity` were the same two transactions. Doing both in one
  transaction would be tidier, and the doc comment's "like every commit,
  it is synced" would then describe one commit. Not a finding.
- The error for a handle taken there does not name the DID that was made.
  `solarpds accounts` shows it.

**Does the NULL-boot rule leave uploads cleared or kept wrongly?** No.
Traced paths:

- No power row: cleared at opening, as for a server with no supervisor.
- `power --battery`, or `power awake|thrifty`, on a store never told:
  boot NULL, kept through moves between awake and thrifty. Never cleared
  at opening. `serve --waking` closes writes and `wake` stamps this boot.
- After `wake` in boot B: cleared at opening while the boot is B (a
  restart after a crash), not after a reboot (B is not this boot), and not
  in winding down, waking or asleep.
- No boot id: `?3` is NULL, so `boot IS NULL OR boot IS NOT NULL` holds for
  any row, and only a store with no row is cleared at opening, as the doc
  comment says.

Kept uploads are cleared later by the server: `begin_upload`, at most once
an hour, the first time an hour after the server started. Each account can
hold at most 1 GiB of unused uploads. So "the hourly clearing makes up for
it" holds, a little later than the phrase suggests. The comment on
`App::cleared` (crates/server/src/respond.rs:42, "Opening the store does
it") is now true only for a store whose state was set in this boot or that
has no state. Wording only.

**Anything the diff broke elsewhere?** Nothing I found. The full store,
server and cli suites pass at 18c0c55 (full-suite.txt). The new refusal
wordings ("writes are closed for want of power", "Writes are closed while
the server sleeps") are matched by the server test that was added. The
`checkpoint` helper behaves as the two loops did: `Busy` is retried for ten
seconds, and anything else is returned. A failed second checkpoint now
prints one line ending "the power can go", and only after the last look.

## Files

- README.md: this.
- tests/cli-review20_wake_begun_during_last_checkpoint.rs: the test and
  its control, as run from crates/cli/tests/.
- test-runs.txt: the runs at 18c0c55, and with the rough fix.
- full-suite.txt: the store, server and cli suites at 18c0c55.
- prototype-fix.diff: the rough fix used to check that the test asks for
  something reachable.

The worktree's target directory was deleted afterwards, and the test file
removed from the worktree, which is back at 18c0c55 with nothing changed.
