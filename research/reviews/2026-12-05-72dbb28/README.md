# Review of 72dbb28: closing writes in the store, and the other power fixes

Reviewed at 9ce6f7d (detached), which is 72dbb28 plus the filing of the
previous review, against docs/power.md and the code: crates/store/src/power.rs,
the `open_for_writes` calls in the store, `boot` in schema 10, the 503
mapping in crates/server/src/respond.rs and respond/procedure.rs, and
crates/cli/src/power.rs and `serve --waking` in crates/cli/src/main.rs. The
clearing of unused uploads is reviewed as c56aafa has it (the power check
moved into `clear_unused_blobs`'s own query), as asked. Every finding has a
test that fails at 9ce6f7d and a control that passes; the one about clearing
fails at c56aafa too. All were run (test-runs.txt). No hardware was used,
and nothing outside this machine was contacted: the PLC directory and the
servers in the tests are stand-ins on the loopback.

## Summary

The gate in the store is sound where it is: every store function that
changes a repo or what goes with it checks the state inside its own
`BEGIN IMMEDIATE`, after it holds the write lock, so a change is either
before a `wind-down` (and checkpointed by it) or refused. None of the paths
that must stay open (sessions, app passwords, the power table, clearing,
the event trim, firehose reads, export) is gated, `open_for_writes` cannot
deadlock, and the rest of the suite passes (477 tests, 0 failed).

What does not hold is around the edges of the gate. The new refusals land
in three commands after a step that cannot be taken back: `create-account
--handle` publishes a DID first, `move-in --token` sends the operation that
names this server first, and `move-out`, if a wind-down comes while the repo
is on its way, leaves the account active nowhere with no command that
brings it back (finding 1, medium). The boot stamp that lets `serve
--waking` keep writes open after a restart is also put on by `power
awake|thrifty`, so a store left awake by a battery that ran out can skip the
wake checklist (2, medium). The other four are low: `wake` still opens over
a wind-down that is still checkpointing (3), the store's own refusal has no
`Retry-After` (4), a battery that ran out still loses the last upload at
boot (5), and `wake --trust-clock` cannot open from the winding down a
halted box left when its time ran ahead (6).

| # | severity | finding | sure | test |
| --- | --- | --- | --- | --- |
| 1 | medium | `create-account --handle`, `move-in --token` and `move-out` reach the new refusal after an irreversible step; `move-out` leaves the account active nowhere | sure (two commands run, `move-in` by reading) | cli-review18_published_then_refused.rs, cli-review18_move_out_wind_down.rs |
| 2 | medium | `power awake\|thrifty` stamps this boot on a state left from an earlier one, and `serve --waking` then skips the checklist | sure of the behaviour; how likely depends on the supervisor's timing | cli-review18_power_marks_boot.rs |
| 3 | low | `wake` opens over a `wind-down` set just before it that is still checkpointing, and `wind-down` then says the power can go | sure | cli-review18_wake_during_wind_down.rs |
| 4 | low | the 503 for a write the store refuses has no `Retry-After` | sure | cli-review18_late_refusal_retry_after.rs |
| 5 | low | after a battery that ran out, `serve --waking` clears unused uploads before it closes writes, on the boot clock | sure (at 9ce6f7d and c56aafa) | cli-review18_power_loss_clears_upload.rs |
| 6 | low | `wake --trust-clock` refuses a winding down from an earlier boot whose time is ahead of the clock, saying the state changed | sure | cli-review18_trust_clock_winding_down.rs |

To check that each test asks for something reachable I wrote rough fixes
(probes/prototype-fixes.diff, not meant to be applied as is); all seven
review18 tests pass with them, and so do the store, server and cli suites.
The working tree was put back to 9ce6f7d afterwards.

## Findings

### 1. medium: the new refusals come after steps that cannot be taken back

72dbb28 gates `create_account`, `set_identity`, `activate` and the rest in
the store. Three commands call them after they have changed something
outside this machine for good:

- `create-account --handle` (main.rs, `create_plc_account`) submits the new
  DID's genesis operation to the PLC directory, reads it back, and only
  then calls `create_account`. While the box is waking or winding down the
  account is refused: the DID is published, names this server, and has a
  signing key that existed only in the command's memory. Each try publishes
  another DID. This is the order review 11 found for a handle already taken
  here; it was fixed then by looking before anything is sent
  (`moving::handle_free`), and the same look is needed for the power state.
- `move-in --token` (`MoveIn::finish`) reads only, until the old server has
  signed the operation and the directory has taken it; then
  `finish_after` calls `keep_identity` and `activate`, both refused while
  closed. The directory names this server and the account here stays
  deactivated, while the old server's account is still active (its
  `deactivateAccount` is never sent). Running the same command again after
  `wake` does finish it (the "names this server already" path), but the
  message says only "writes are closed ... `solarpds wake` opens them".
  By reading; not run.
- `move-out` deactivates the account here, sends the repo and the blobs to
  the new server, sends the operation, and then calls `keep_identity`
  before it asks the new server to `activateAccount`. A `wind-down` while
  the repo is on its way (a long move on a Pi Zero, the battery reaching
  15%) makes that local bookkeeping fail after the directory has taken the
  operation. The account is then deactivated here, deactivated at the new
  server, and the directory names the new one: active nowhere. Run again
  after `wake`, `move-out` refuses ("rotation keys do not include this
  store's", since the operation it sent left this store's key out:
  probes/probe18_move_out_again.out), and `move-out`'s own advice (run
  `solarpds activate` "and the PLC directory still name this server") does
  not apply. The way back is to sign in at the new server and call
  `activateAccount` by hand. If the account was already deactivated when
  `move-out` began, the deactivate step is skipped and the same happens
  with writes closed from the start.

Before 72dbb28 all three finished whatever the state. Scenario for the
worst: an operator moves an account off the box in the evening; the
battery reaches 15% while the repo uploads; the supervisor runs
`wind-down` and halts the Pi. The PLC directory names the new server, which
has the repo and an inactive account; the person's posts do not show
anywhere until someone works out what happened.

Tests: `an_account_refused_for_writes_closed_publishes_no_did` (waking and
winding down: one DID published each time, then "writes are closed") with
the control `control_awake_one_did_one_account`; and
`a_wind_down_during_a_move_out_does_not_leave_the_account_active_nowhere`,
which runs `solarpds wind-down` from the stand-in new server's `importRepo`
handler, with the control
`control_a_move_out_with_writes_open_activates_at_the_new_server`.

Fix: look at the power state before the first irreversible step
(`create_plc_account` before `submit`, `finish` before
`signPlcOperation`, as `handle_free` does), and in `move-out` ask the new
server to activate before keeping the document here, or let a refused
`keep_identity` after the operation is taken be said and not stop the move
(the prototype does the last two). A look before is not enough for
`move-out`, whose window is the whole transfer.

### 2. medium: `power awake|thrifty` makes an earlier boot's state look like this boot's

`serve --waking` leaves writes open when `state.writes_open() &&
set_this_boot`. `set_this_boot` is true when the state's `boot` column is
this boot's id, and every `set_power` writes this boot's id, including the
one `power awake|thrifty` makes through `set_power_when` (allowed, since
writes are open). So "set in this boot" means "touched in this boot", not
"opened by `wake` in this boot".

Scenario: the battery runs out without a wind-down (the case `--waking`
exists for: "a battery that ran out without a wind down leaves the store
saying awake"). At the next boot the supervisor's quarter-hourly `solarpds
power store.db thrifty --battery 30` runs before `serve --waking` does: a
systemd timer with `Persistent=true` fires at boot for the run it missed,
or the server fails its first start and is started again after the
reading. The reading finds writes open, sets thrifty, and stamps this boot.
`serve --waking` then leaves writes open. No clock check and no quick check
run before the first write, after the one kind of stop (an unclean power
cut) that the quick check is for.

Test: `a_battery_reading_before_the_server_starts_does_not_skip_the_wake_checklist`
leaves the store awake with `boot = 'an earlier boot'`, runs `power s.db
thrifty --battery 30`, then `serve --waking`: writes stay open (thrifty).
The control, `control_with_no_reading_serve_waking_closes_writes`, runs
`power s.db --battery 30` (no state, which keeps the boot) and `serve
--waking` closes writes.

Fix: keep the boot when `power` moves between the two open states, so that
only `wake` (and the states that close writes) stamp it; the prototype does
this in `set_power`'s upsert. A separate column for "the boot `wake` opened
writes in" would say the same more plainly.

### 3. low: `wake` opens over a `wind-down` that is still checkpointing

`wake` opens from winding down when its `since` is earlier than `wake`'s
start, taken to be "the winding down a halted box was left in". review17's
test covers a `wind-down` that begins after `wake`. The other order does
not hold: `wind-down` sets its state, then tries to checkpoint for up to ten
seconds while a reader holds part of the log; a `wake` started in that time
sees a winding down from before it began and opens writes; the reader
finishes, the checkpoint succeeds, and `wind-down`, which never looks at the
state again, prints "the store is checkpointed: the power can go". The
supervisor cuts the power with writes open, and whatever the server takes
in between lands in the log.

The state already carries the boot: a winding down set in this boot is not
one a halted box was left in, and only `wind-down` itself knows whether it
is still its own state at the end.

Test: `wind_down_does_not_say_the_power_can_go_after_wake_opened_writes`
holds a reader, starts `wind-down`, runs `wake` 1.5 s later, then lets the
reader go: `wake` says "writes are open", `wind-down` says "the power can
go", and the state is awake. The control, the same with no `wake`, ends
winding down. Like finding 4 of the last review, it needs two of the
supervisor's commands at once, which is why it is low.

Fix: `wind-down` reads the state again after the checkpoint and fails if it
is no longer the winding down it set (the prototype; still a small window,
which doing the look under the checkpoint's own lock would close), and/or
`wake` treats a winding down set in this boot as one given, not one left.

### 4. low: the store's refusal has no `Retry-After`

A write that passed the gate before `wind-down` and reached the store after
is answered 503 through `impl From<solarpds_store::Error> for Failure`.
`Failure` carries no headers, so the answer has no `Retry-After`.
`finish_upload` goes through `writes_closed` and has one; createRecord,
putRecord, deleteRecord, applyWrites and putPreferences do not. docs/power.md:
"The refusal is `ServiceUnavailable` with `Retry-After` set to what the
supervisor gave".

Test: `a_write_refused_by_the_store_says_when_to_come_back` (wind-down with
`--retry-after 5400` while a createRecord body is under way: 503, no
`retry-after` header). The control, a write begun after the wind-down, is
refused at the gate with `retry-after: 5400`.

Fix: answer a 503 from the store through `writes_closed` (the prototype does
it in `answer_json`). How much a client makes of `Retry-After` on a 503 is
the client's; this is mostly about doing what the docs say.

### 5. low: a battery that ran out still loses the last upload at boot

With 72dbb28 and c56aafa, unused uploads are not cleared while writes are
closed, and `wake` renews the ones waiting. That covers a box that wound
down. After a battery that ran out without a wind-down the store says
awake, and `serve --waking` opens the store, which clears unused uploads,
before it sets waking. An image taken in shortly before the power went has
had its hour run out during the night and is removed at boot, with the
clock the checklist has not yet trusted (a clock far ahead at boot removes
every unused upload); `wake` then has nothing to renew. A client that posts
again with the blob it was given gets BlobNotFound: finding 8 of the last
review by another road.

Test: `an_image_taken_in_before_the_battery_ran_out_outlasts_the_boot`
(awake, from an earlier boot, image ten hours old: gone at `serve --waking`).
The control, the same image with a wind-down before the power went, is kept
through `serve --waking` and `wake`. Fails at 9ce6f7d and at c56aafa.

Fix: do not clear at opening when the state was set in an earlier boot (the
prototype, at 9ce6f7d's opening; at c56aafa it would go in the query), or
have `serve --waking` decide and set waking before anything clears. Low:
it needs a power loss without a wind-down, which the supervisor is there to
prevent, and a client that keeps the blob reference across the outage.

### 6. low: `wake --trust-clock` cannot open from the winding down a halted box left, when its time is ahead

`wake` opens from winding down only when `since < now`, and
`--trust-clock` does not reach that test. A box whose clock ran a day
ahead stamped its commits and its wind-down a day ahead; at the next boot
with the true clock, `wake --trust-clock` passes the clock check as asked,
then refuses: "the state changed to winding-down while waking: writes stay
closed". Nothing changed, and nothing but the clock passing the wind-down's
time opens writes. A plain `wake` with any clock between the newest commit
and the wind-down's time does the same, and the message misleads there too.

This is the path where `wake` meets the state the halt left: the server
started after `wake`, or without `--waking`. In the documented order
`serve --waking` first sets waking, and `wake` opens from that (the
control). So it is low, but `--trust-clock` was added as the way out and
is not one on this path.

Test: `wake_trust_clock_opens_from_the_winding_down_the_last_halt_left`.
The control, `control_from_waking_trust_clock_opens`, has the same store in
waking: plain `wake` refuses on the clock, `--trust-clock` opens.

Fix: open from a winding down set in an earlier boot whatever its time
(`!p.set_this_boot || p.since_micros < now`, the prototype), which also
reads better than the time for "left by a halted box".

## Answers to the questions asked

Store write paths. Gated, each inside its own `BEGIN IMMEDIATE` after the
lock is held: `write_expecting` (and `write`), `create_account`,
`set_signing_key`, `set_identity`, `set_preferences`, `activate`,
`deactivate`, `finish_blob` (so `add_blob` and `upload_blob`), and `import`
(so `import_repo` and `replace_repo`). I listed every statement in
crates/store/src that inserts, updates or deletes; the ones left ungated
are `secret` (the session secret and rotation key), app passwords, refresh
tokens, the power table (`set_power`, `set_battery`), `clear_unused_blobs`,
and `renew_unused_uploads`. The event trim runs only inside
`write_expecting`. Nothing that changes a repo is left ungated. Nothing
that must stay open is gated: sign-in, refresh and sign-out, app passwords,
battery readings, clearing, firehose reads and the CLI's export do not touch
a gated function, and `App::new` only calls `secret`. What is gated that
hurts is finding 1. An import refused for writes closed does all its
staging (a scratch database next to the store) before it is refused at the
last step; the scratch file is removed, so this is wasted work, not harm.

`open_for_writes` on a busy or read-only store. It reads one row inside a
transaction that already holds the write lock, so it cannot wait on anyone
and cannot deadlock. The waiting is `BEGIN IMMEDIATE`'s, up to the
five-second busy timeout, as before. On a file the process cannot write,
`BEGIN IMMEDIATE` fails as the old single-statement writes did. Two
functions gained a transaction (`set_preferences`, `set_signing_key`); none
of their callers (procedure.rs 721, moving.rs 585 and 597, main.rs 873) is
inside another transaction, so "cannot start a transaction within a
transaction" does not arise. `set_power_when` looks and sets inside one
immediate transaction and rolls back when the predicate says no.

The boot id. A missing `/proc/sys/kernel/random/boot_id` stores NULL and
`set_this_boot` is false, so every start closes writes, as documented. A
store moved to another machine has another machine's id and is closed. In
a container the file is the host's (it is not namespaced), which is the
right answer: the container restarting without the host does not reset
the clock. A backup restored in the same boot it was taken in keeps its
"awake, this boot" and is not checked; one from an earlier boot is closed;
I would not call the first a finding. What is wrong is who stamps it
(finding 2). Separately: `power()` now reads the boot id file on every call,
which the server makes on every write request, every long answer and every
`_status`; it never changes while the process runs and could be read once.

`wake` against a concurrent `wind-down`, and in the normal boot path. A
`wind-down` that commits while `wake` runs stands (review17's test passes).
One that set its state just before `wake` began and is still checkpointing
does not (finding 3). In the documented boot path `serve --waking` has set
waking, and `wake` opens from that whatever the clock did. Where `wake`
meets the winding down the halt left (no `--waking`, or `wake` first), a
clock set forward since opens; one set back behind the wind-down's time
refuses with a message that blames a change that did not happen, and
`--trust-clock` does not help (finding 6).

Renewing unused uploads. Uploads cannot be made while waking: the gate
refuses `uploadBlob` before `begin_upload`, and `finish_blob` refuses in the
store, with its scratch file removed. The server's hourly clearing runs
only past the gate, and with c56aafa skips itself while closed. Two notes,
not findings: the renewal runs after writes open, as a separate statement,
so a clearing in between (another process opening the store, or the
server's hourly one) could still take an expired upload in that moment; and
if the renewal fails (busy for five seconds), `wake` exits non-zero with
writes already open and the relays not asked. Renewing in the transaction
that opens writes would close both. The renewal also gives a fresh hour to
blobs left behind by deleted records, which are cleared an hour later;
harmless. The gap that matters is finding 5.

The 100 ms checkpoint timeout. Only `wind-down` calls `checkpoint` (and one
store test). The busy timeout is put back to five seconds on every path,
error included, and nothing else sets a timeout or a busy handler, so later
work on the connection is unaffected. A sign-in now waits at most about
100 ms behind a waiting checkpoint. The one behaviour change: a writer that
holds the lock longer than ten seconds (an import that began before the
wind-down, on a Pi Zero) now makes `wind-down` give up after about ten
seconds instead of about 65; it gives up safely either way, writes closed
and the log intact.

The rest of the suite and the budgets. The whole workspace suite passes at
9ce6f7d: 477 tests in 159 test binaries and doc-test runs, 0 failed, 2
ignored by design (full-suite.log). Zig is not installed, so the static
builds the budgets are set on could not be made, and
`aarch64_static_bytes` was not measured.
I ran tools/measure-server.py on glibc release builds instead, 7a68956
against c56aafa, two rounds each, alternating (server-measure.txt). The
figures are higher than the budgets' (glibc's allocator), so only the
comparison means anything: the server's own memory was 516 and 508 KiB
settled, 4,796 and 4,792 KiB with 16 connections held, the same in both
rounds; idle context switches 0 in all four runs; the same threads; export
growth -12 to 56 KiB, noise of the same size for both. The totals
(`settled_kib`) were 84 to 100 KiB higher at c56aafa, with the server's
own memory unchanged, so that is pages of the program file (8,064 bytes
larger in this build), not allocation. I did not measure 9ce6f7d's opening
read, which c56aafa removed, as asked.

## Checked and sound

- `open_for_writes` in every repo-changing store function, inside the
  transaction, after the lock; a change begun before `wind-down` is
  finished and checkpointed by it, one begun after is refused (review17's
  write-in-flight and command-line tests pass).
- The server's three write paths (record writes through `write_failure`,
  preferences through `?`, uploads in `finish_upload`) answer 503, not 500.
- `set_power_when` for `power` and for both ends of `wake`.
- `newest_revision_micros` as the later of the newest revision and the
  newest event time.
- `wind-down`'s retry loop: at most ten seconds of 100 ms tries, writes
  closed and the log intact when it gives up.
- Relays are asked after writes open; a slow one keeps nothing closed.
- `serve --waking` after `wake` in the same boot leaves writes open, and on
  a store from an earlier boot (untouched since) closes them.
- No new thread, timer or poll in the server; the server's added work is
  one cached `SELECT` of the one-row power table per write transaction.

## Notes, not findings (no test)

- docs/power.md says "once `wind-down` has closed writes, nothing more goes
  into the store". Sign-ins, refreshes and sign-outs (by design), app
  passwords from the command line and battery readings still write after
  the checkpoint. None of them changes a repo; the sentence should say
  "nothing more goes into a repo".
- `wake` that finds the state already awake at its end (another `wake` ran
  at the same time) says "the state changed to awake while waking: writes
  stay closed" and exits non-zero, with writes open.
- `serve --waking` reads the state and sets waking in two statements: a
  `wind-down` in between is turned into waking, with the default
  `Retry-After` of a minute instead of the supervisor's.
- A store made by 7a68956 has version 10 without the `boot` column, and
  72dbb28 opens it without complaint; then every `power()` fails, so one
  left winding down cannot be woken and refuses every write
  (probes/old_schema.out). Only development stores can have it, since
  version 10 was not released; `ALTER TABLE power ADD COLUMN boot TEXT`
  by hand is the way out.
- The test for finding 2 can only fail where the kernel names its boots;
  elsewhere every start closes writes, and it passes.
- `review17_restart_closes_writes`'s main test assumes the kernel names its
  boots; on a system without `/proc/sys/kernel/random/boot_id` (a macOS
  development machine) it fails, as the docs say that system behaves.
- docs/power.md's command list leaves out `--trust-clock`. With it, new
  revisions follow on from the newest, as said, but event times do not:
  `append_event` carries a later time forward by five minutes at most, so
  firehose times go back by however far the store's time had run ahead.

## Only a board can tell

- How the supervisor's timers and the server's start are ordered at boot,
  which decides how likely finding 2 is.
- How long a `move-out` of a real account takes on a Pi Zero over Wi-Fi,
  which is the window for finding 1.
- Whether the SD card honours flushes, and how the clock comes up, as the
  last review said.

## Files

- tests/: the seven test files, named `cli-review18_<name>.rs`; each goes
  in crates/cli/tests/ as `review18_<name>.rs`. rustfmt-clean and
  clippy-clean with the workspace lints.
- probes/: `prototype-fixes.diff` (against 9ce6f7d);
  `cli-probe18_move_out_again.rs` and its output
  `probe18_move_out_again.out` (`move-out` run again after `wake`, after
  finding 1's failure; it goes in crates/cli/tests/ to run);
  `old_schema.py` and `old_schema.out` (a 7a68956 store opened by 72dbb28).
- server-measure.txt: tools/measure-server.py on glibc release builds of
  7a68956 and c56aafa.
- test-runs.txt: the review18 tests at 9ce6f7d (each finding fails, each
  control passes), at c56aafa (the same), and with the prototype fixes (all
  pass, and the store, server and cli suites with them).
- full-suite.log: the whole workspace suite at 9ce6f7d.
