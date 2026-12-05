# Review of c56aafa and 57ac6fc: the asleep state, and the fixes from the review of 72dbb28

Reviewed at 4976d56 (detached), which is 57ac6fc plus the filing of the
review of 72dbb28, against docs/power.md and the code: the clearing query in
crates/store/src/blob.rs (c56aafa, and `clear_unused_at_opening` from
57ac6fc), `set_power`, `open_for_writes` and `PowerState` in
crates/store/src/power.rs, `wind_down`, `wake` and `power` in
crates/cli/src/power.rs, `serve --waking` and `create_plc_account` in
crates/cli/src/main.rs, `writes_open`, `MoveIn::finish` and `move_out` in
crates/cli/src/moving.rs, and `writes_closed` and `answer_json` in the
server. Every finding has a test that fails at 4976d56 and a control that
passes, all run (test-runs.txt). Nothing outside this machine was
contacted: the PLC directory in the tests is a stand-in on the loopback.
No hardware was used.

## Summary

Most of what the two commits set out to do holds. c56aafa does bring the
server's settled memory back under its budget (measured: 416 KiB before,
348 to 352 after, on the static build the budget is set on). The fixes for
findings 2, 4, 5 and 6 of the last review do what they say on the paths
the tests take, `create-account`, `move-in --token` and `move-out` now
look before they send anything, and `move-out`'s new order cannot leave
the account active nowhere. `wind-down`'s check that the state is still
the winding down it set (by `since`) is sound: a second wind-down, or a
`serve --waking` restart (with a `wake` after it or not), before asleep is
set makes it say the power should not go. The rest of the suite passes
(491 tests).

What does not hold is the handshake at the end of `wind-down`. `wake` opens
from asleep whenever it finds it, so a `wind-down` that is still emptying
the log after setting asleep (finding 2), or that began while `wake` was
running and finished first (finding 1), says "the power can go" while
`wake` has opened writes. The second is a regression: at 72dbb28 `wake`
compared a winding down's time with its own start, and a wind-down given
while it ran stood. Two smaller ones: the look `create-account` now takes
can still be raced by a wind-down while the PLC directory answers, and the
DID's key is then lost (3); and the first row of the power table, made on
a store never told, does not say what the boot column now means (4).

| # | severity | finding | sure | test |
| --- | --- | --- | --- | --- |
| 1 | low | a `wind-down` that begins while `wake` runs (during its quick check) and finishes first leaves asleep, and `wake` opens over it after "the power can go"; regression from 72dbb28 | sure: caught within two tries in every run here, passes against the 9ce6f7d program | cli-review19_wind_down_during_wake.rs |
| 2 | low | a `wake` during `wind-down`'s second checkpoint opens from asleep, and `wind-down` then says the power can go | sure | cli-review19_wake_during_last_checkpoint.rs |
| 3 | low | a `wind-down` while the PLC directory answers `create-account --handle` leaves the DID published and its signing key nowhere | sure of the behaviour; the window is two round trips | cli-review19_wind_down_while_publishing.rs |
| 4 | low | `power thrifty` on a store never told stamps this boot and `serve --waking` skips the checklist; a row with no boot is cleared at opening as this boot's | sure of the behaviour; narrow | cli-review19_first_power_row.rs |

All four are low because none can leave the store broken: every commit is
synced (`synchronous = FULL` under write-ahead logging), so the power going
with writes open loses only a write in flight, and the client is not told
whether it was kept. That is what winding down exists to avoid, and the SD
card's honesty about flushes, which only a board can show, is what the
rest rests on. To check that each test asks for something reachable I
wrote rough fixes (probes/prototype-fixes.diff, not meant to be applied as
is); the four test files pass with them, and so do the store, server and
cli suites. The working tree was put back to 4976d56 afterwards.

## Findings

### 1. low: a wind-down given while `wake` runs no longer stands

At 72dbb28 `wake` opened writes from a winding down only if its `since`
was earlier than `wake`'s own start, so a `wind-down` given while `wake`
ran kept writes closed (review17's finding 4, and the docs then: "never
over a `wind-down` given while `wake` ran"). 57ac6fc has `wind-down` end in
asleep, and `wake` opens from asleep with no condition
(crates/cli/src/power.rs:241, `PowerState::Waking | PowerState::Asleep =>
true`). So if a `wind-down` begins after `wake` has started and finishes
before `wake`'s last step, `wind-down` prints "the store is checkpointed:
the power can go", and then `wake` opens writes.

This needs no unlucky timing. `wake` runs SQLite's quick check of the whole
file, and that read keeps `wind-down`'s checkpoint from finishing. When the
quick check ends, `wake` asks for the write lock; if `wind-down` is in one
of its checkpoint tries at that moment it holds the writer lock, finishes,
sets asleep and checkpoints again before `wake`'s busy handler gets in.
Only if `wind-down` is sleeping between tries does `wake` get in first, find
a winding down set in this boot, and refuse. On this machine the quick
check of a 384 MiB store takes about 100 ms and usually ends inside
`wind-down`'s first checkpoint try: of the seven runs of the test in
test-runs.txt, six caught the race on their first attempt and one on its
second. On a Pi Zero the quick check takes as long as reading the store
off the SD card, and how often its end lands inside a try depends on that;
only a board can tell.

Scenario: the Pi boots with the battery near the bottom of its range, and
`wake` runs once the clock is set; while it checks a large store, the
supervisor reads 15% (the boot's own draw, or a reading that sags under
load) and runs `wind-down`, which says the power can go; `wake` then opens
writes, and the supervisor halts the Pi and cuts the power with the server
taking posts. Under the documented thresholds (wake at 45% and charging,
wind down at 15%) the two rarely meet, which is why this is low; the
operator running `wake` by hand is the other way.

Test: `a_wind_down_given_while_wake_runs_stands` starts `wake` on a store in
waking (as `serve --waking` leaves it) with 384 MiB of other pages, starts
`wind-down` once `wake` has printed its clock line (so after it read the
clock), and fails if `wind-down` said the power can go and writes are open
at the end; it tries up to twenty times. Run with the 9ce6f7d program
(through `SOLARPDS_TEST_RUNNER`), all twenty runs end closed. The control,
`control_with_no_wind_down_wake_opens`, has `wake` open the same store.

Fix: open from asleep, as from winding down, only when it was set before
this `wake` began or in an earlier boot (`!p.set_this_boot ||
p.since_micros < now`, the prototype). docs/power.md's step 4 should say
so again.

### 2. low: a `wake` during `wind-down`'s second checkpoint opens writes, and `wind-down` says the power can go

`wind-down` now sets asleep (if the state is still its winding down) and
then checkpoints again, for up to ten seconds, to empty the log of that
write. Nothing looks at the state after asleep is set
(crates/cli/src/power.rs:140 to 171). A `wake` in that window finds asleep,
opens writes, and `wind-down` prints "the power can go" when its checkpoint
finishes. This is finding 3 of the last review, moved from the first
checkpoint to the second: the window is shorter when nothing reads (the
log holds a frame or two), and as long as ten seconds when a reader holds
part of the log, as the server's own reads do for a moment each.

Scenario: as in the last review's finding 3, two of the supervisor's
commands at once, or the operator's `wake` while the supervisor winds down.

Test: `wind_down_does_not_say_the_power_can_go_after_wake_opened_writes_from_asleep`
polls the state from a reader on its own connection, a short read at a
time, and stays in its read once it sees asleep, which keeps the second
checkpoint from finishing; `wake` is run then, and the reader lets go.
`wake` says "writes are open", `wind-down` says "the power can go", and the
state is awake. The reader catches the window on the first try every time
here (ten runs); the test retries up to thirty. The control,
`control_with_no_wake_wind_down_ends_asleep`, is the same with no `wake`:
asleep, and the power can go.

Fix: after the second checkpoint, look again, and fail as the first look
does if the state is not the asleep this run set (the prototype keeps
asleep's `since` and compares). A moment remains between that look and the
message; the supervisor is the only one who can close it, by not running
`wake` while a `wind-down` it started is running.

### 3. low: `create-account --handle`'s look can be raced while the directory answers

57ac6fc has `create_plc_account` call `moving::writes_open` before it
signs and sends the genesis operation (main.rs:608). The account is made
after two round trips to the PLC directory, the operation sent and read
back (main.rs:624 to 635). A `wind-down` between the look and
`create_account`, the supervisor's at 15% whatever the operator is doing,
closes writes: the DID is published, names this server and a signing key
held only in the command's memory, and the store refuses the account with
"writes are closed while the server winds down or wakes". Running the
command again publishes another DID. The DID can only be put right with an
operation signed by the store's rotation key, which no command makes.

`move-in --token` has the same shape (look, then `signPlcOperation`, send,
read back, then `keep_identity` and `activate`), but what it leaves can be
finished: run again after `wake`, the "names this server already" path
completes the move. Meanwhile the directory names this server, where the
account is deactivated, and it is still active at the old server. Said
from reading; not run. `move-out` is covered by its new order (below).

Scenario: an operator creates an account on the box in the evening; the
battery reaches 15% while the directory answers. Unlikely, which is why it
is low, but what it leaves is permanent.

Test: `a_wind_down_while_the_directory_answers_leaves_no_did_without_its_account`
uses a stand-in directory that runs `solarpds wind-down s.db` when the
operation arrives, before it answers. One DID is published, the store is
asleep, and no account holds its key. The control,
`control_with_no_wind_down_one_did_and_its_account`, has the same directory
without the wind-down: one DID, and its account here.

Fix: once the DID is published, keep the account and its key whatever the
power state (the prototype adds a `keep_published_account` that skips the
store's look, a few bytes into a synced log after the checkpoint); or make
the account before sending and take it away if the directory refuses.
Writing the key to a file and saying how to finish would be weaker; the
test does not accept it.

### 4. low: the first row of the power table does not say what `boot` now means

For awake and thrifty, `boot` now means "the boot `wake` opened writes in",
kept when `power` moves between the two (`set_power`'s upsert,
crates/store/src/power.rs:161). The first row made on a store never told
does not follow that:

- `power <store> thrifty` (or `awake`) with no `--battery` inserts the row
  with this boot, as if `wake` had opened writes in it, and `serve
  --waking` then leaves writes open with no checklist. With `--battery`,
  `set_battery` makes the row first with no boot, and `serve --waking`
  closes writes. Whether the checklist runs depends on whether the
  supervisor's script passes the reading in the same command. docs/power.md
  says `power` "keeps the boot writes were opened in, so that moving to
  thrifty does not make a state left from an earlier boot look new"; a store
  never told is such a state.
- A row with no boot, as `power --battery` makes on a store never told and
  57ac6fc now keeps through `power thrifty|awake`, is taken by `serve
  --waking` as one from an earlier boot (writes close), but by the clearing
  at opening as this boot's (`boot IS NOT NULL AND boot IS NOT ?3`,
  blob.rs:723): uploads waiting for their post are removed at boot, on the
  clock the checklist has not yet trusted. That is finding 5 of the last
  review, still open on a store whose readings began before any
  `wind-down`, `wake` or `serve --waking`.

Scenario: a box that ran without the power states (a store from before
them, or no supervisor yet) gets them; at the first boot after, the
supervisor's first command runs before the server starts. Narrow, and
after the first `serve --waking`, `wind-down` or `wake` the row has a boot
and both paths behave.

Tests: `a_state_set_on_a_store_never_told_does_not_skip_the_wake_checklist`
(`power s.db thrifty`, then `serve --waking`: thrifty, writes open) with
the control `control_with_a_reading_serve_waking_closes_writes` (`--battery
30` in the same command: waking); and
`a_row_with_no_boot_keeps_the_waiting_uploads_at_boot` (readings made the
row, an image ten hours old, `serve --waking`: the state is waking and the
image is gone) with the control
`control_a_row_from_an_earlier_boot_keeps_the_waiting_uploads` (the same
row with an earlier boot in it: kept).

Fix: make the first awake or thrifty row with no boot, and treat a row with
no boot as an earlier boot's at opening too (`?2 AND boot IS NOT ?3`, the
prototype). On a machine with no boot id that clears nothing at opening,
which the server's hourly clearing makes up for once writes are open.

## Answers to the questions asked

**Is asleep handled everywhere a state is matched or listed?** In the code,
yes: `PowerState` and its name and parse, `writes_open`, the store's gate
(`open_for_writes`), both clearing queries, the server's refusal
(`writes_closed`: 503, `Retry-After` from `wind-down`'s value or an hour)
and `_status` (`{"state":"asleep","writes":false,...}`, run by hand),
`long_places` (only thrifty is treated apart), the `power` command (shows
"asleep: writes closed"; `power s.db asleep` is refused), `serve --waking`
(asleep becomes waking), `wake` (opens from it) and
`moving::writes_open`. The words lag in places (notes): the store's module
comment and the schema's comment still list four states, the store's
`WritesClosed` message says "while the server winds down or wakes", the
server's message says "about to sleep" also to a server started without
`--waking` on a store that has slept, and docs/power.md's refusal sentence
gives the defaults for winding down and waking only. No server test covers
asleep.

**Can `wind-down` print "the power can go" while writes are open?** Yes,
two ways, both through `wake` opening from asleep: findings 1 and 2. Not
through `power` (it only moves between open states), and not through
`serve --waking` (it sets waking, which is closed). Before asleep is set,
the `since` check catches every change: a second `wind-down`, `serve
--waking` turning winding down into waking, a `wake` opening after that.

**Can it leave a state `wake` cannot open in this boot without a reboot?**
Not for good. A `wind-down` killed part way, or whose first checkpoint
gives up, leaves winding down with this boot; `wake` refuses with "run
wind-down again, then wake", and a `wind-down` that finishes makes asleep,
which `wake` opens (probes/two_wind_downs.out). A `serve --waking` restart
also turns it into waking. The server's reads do not hold the log for long
(an export keeps a position, not a transaction), so a checkpoint that can
never finish needs another process holding a read open, or an I/O error on
every try; then only a server restart or a reboot gets out. Two
`wind-down`s at once: the later one's `since` wins, it finishes asleep, and
the earlier one fails with "the state changed to winding-down while winding
down: the power should not go", which is safe but reads as if something
were wrong.

**Is the boot logic right in every path?** probes/boot_paths.py runs each
state, left by an earlier boot and set in this one, through `serve
--waking` then `wake`, `wake` alone, and `power thrifty` first
(boot_paths.out). A battery that died while awake, thrifty, winding down,
asleep or waking: `serve --waking` closes writes, the image waiting for its
post survives the opening, and `wake` opens and renews it. A restart in the
same boot after `wake`: writes stay open, before and after `power thrifty`.
`power thrifty` before `serve --waking` keeps the earlier boot, and after it
is refused while waking. What is not right is the first row (finding 4).
On a machine with no boot id, every row has no boot: `serve --waking`
always closes, `wake` opens from any winding down (including one still
running, which then fails its own `since` check), and the clearing at
opening always runs, so finding 5 of the last review stays open there. The
kernel names its boots on the board, so this is for development machines.

**Does the clearing condition do what `clear_unused_at_opening`'s comment
says?** With no power row, it clears, as for a store never told; that is
the old behaviour and matches "a server with no supervisor behaves as it
did before". With a row from an earlier boot, or a closed state, it clears
nothing. With a row with no boot, it clears, where the comment's reason
(a state that may be left from an earlier boot, with the clock not yet
trusted) applies (finding 4). The hourly clearing passes no boot, so `?2`
is 0 and only the state counts: it runs while writes are open, as before.
The state is looked at in the `SELECT` only; the `DELETE` under the write
lock looks again at the time and the records, not the state, so a
`wind-down` between them lets one expired upload go after writes closed.
That removal was due before the wind-down, and it lands in the synced log.

**Can the pre-checks in the move commands still be raced in a way that
matters, and does `move-out`'s new order leave anything worse?** The looks
are taken once, before network round trips, so yes: finding 3 for
`create-account` (permanent), `move-in --token` recoverable by running it
again. `move-out` is now safe against a wind-down during the transfer: the
account is active at the new server before the document is kept here, and
a refused `keep_identity` is printed (review18's test passes). It is never
active in two places: it was deactivated here before the transfer. What is
left: the document and handle kept here stay the old ones, and no
`#identity` event goes out from here, until the `identity` command is run
(the account is deactivated here, so little reads them); and if
`activateAccount` at the new server fails, the command stops with that error, the account active
nowhere, the document here now also old, and nothing said about the
directory already naming the new server, as at 72dbb28.

**Is the second checkpoint after asleep safe with a server running?** For
the store, yes: it waits a tenth of a second at most per try, as the first
does, and whatever it cannot empty is in a synced log. The store still takes
writes after the first checkpoint (the server's sign-ins and refreshes,
the command line's app passwords and battery readings), so the comment
"nothing can have been written since but that" is not quite so; the second checkpoint takes those too. When it gives
up, `wind-down` prints "the log was not emptied after the last write" and
then "the store is checkpointed: the power can go", and exits 0;
docs/power.md describes only the first checkpoint failing. The race it opens is
finding 2.

**Memory and idle wake-ups.** Zig is not installed here, so I installed
ziglang 0.17.1 from PyPI into a virtual environment in the scratchpad (the
project's own `tools/zig-cc` finds it as `zig`) and built the static x86-64
program the server budgets are set on, at 9ce6f7d, c56aafa and 4976d56.
tools/measure-server.py, three rounds, alternating (server-measure.txt):

| | settled, own KiB (budget 400) | settled, total (3,750) | 16 held, own (3,100) | 16 held, total (6,300) | peak (6,450) | growth (128) | idle switches (0) |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 9ce6f7d | 416, 412, 416 | 3,332, 3,328, 3,332 | 2,948, 2,944, 2,948 | 5,864, 5,860, 5,864 | 5,860, 5,988, 5,988 | 0, 0, 0 | 0, 0, 0 |
| c56aafa | 348, 352, 352 | 3,264, 3,268, 3,268 | 2,888, 2,892, 2,892 | 5,804, 5,808, 5,808 | 5,860, 5,860, 5,860 | 4, 4, 4 | 0, 0, 0 |
| 4976d56 | 352, 348, 348 | 3,212, 3,208, 3,208 | 2,892, 2,888, 2,888 | 5,812, 5,808, 5,808 | 5,804, 5,804, 5,804 | 4, 4, 4 | 0, 0, 0 |

c56aafa's figure is confirmed (416 to 348), and 57ac6fc's reading of the
boot id at opening changes nothing measurable. No new thread, timer or
poll: idle context switches stay at none, threads at 18 with 16
connections and 2 after. The x86-64 static program grew 2,432 bytes with
57ac6fc (3,585,064 to 3,587,496). `tools/budget.py` at 4976d56, with the
same Zig for the aarch64 build, passes every budget (exit 0;
budget-4976d56.txt). The figures closest to their limits: the
aarch64 static program is 3,138,048 bytes of 3,140,000, so 1,952 bytes
are left; the server crates are 48 of 48; settled anonymous memory is 352
KiB of 400; `small_memory.read_bytes` is 203,400 of 215,000. The next
change that adds code to the program will likely need the size budget
raised or something taken out.

## Checked and sound

- c56aafa's query: the power state in the clearing `SELECT`, the store
  opened with no separate read, and the memory back under budget.
- `open_for_writes` gates asleep as it gates winding down and waking; the
  server's gate and `_status` and the CLI's `power` handle it.
- `set_power` keeps the boot only when both the old and the new state are
  awake or thrifty (`state` in the upsert's `SET` is the old row's), so
  every closed state and `wake` stamp the boot; review18's finding 2 test
  passes.
- `wind-down`'s `since` check before asleep, against a second `wind-down`,
  `serve --waking`, or a `wake` that opens after `serve --waking`.
- `wake`'s refusal of a winding down set in this boot, and its opening of
  an earlier boot's whatever the time (review18's findings 3 and 6).
- The store's 503 with `Retry-After` through `writes_closed` in
  `answer_json`; a 503 from the store when the state is open again by then
  falls back to the plain refusal.
- `writes_open` in `create-account --handle`, `move-in --token` (before the
  "names this server already" path, which the store would refuse anyway)
  and `move-out` (before an account is made at the new server).
- `move-out` asks the new server to activate before `keep_identity`.
- The review18 tests are as the reviewer wrote them, apart from the one
  that expected winding down after a finished wind-down and now expects
  asleep; review17_blob_across_sleep now names the earlier boot it means,
  which is right under the new rule for winding down.
- The whole workspace suite at 4976d56: 491 passed, 0 failed, 2 ignored by
  design, apart from the five review19 tests that fail on purpose
  (full-suite.log).

## Notes, not findings (no test)

- The store's module comment (crates/store/src/power.rs:5: "Asleep, nothing
  runs, so the store keeps the other four") and the comment in schema
  version 10 still list four states. There is no `CHECK` on `state`, so
  'asleep' is taken.
- `Error::WritesClosed` says "writes are closed while the server winds down
  or wakes": also what an asleep store says (finding 3's output).
- The server's refusal while asleep says "the server is about to sleep";
  a server started without `--waking` on a store that has slept says it
  after waking, with `wind-down`'s `Retry-After` (the night's length) where
  waking would give a minute.
- docs/power.md: "an hour while winding down and a minute while waking when
  it gave nothing" leaves out asleep; "how it is checked" does not list the
  review18 tests; "once `wind-down` has closed writes, nothing more goes
  into the store" is still about repos, not the store (sign-ins write).
  README.md's table line says writes are closed "while winding down and
  waking".
- `power s.db asleep` says asleep is set by `wind-down` and `wake`; only
  `wind-down` sets it.
- `serve --waking` turns a winding down set in this boot into waking, so a
  server restart lets `wake` open after a stopped wind-down without running
  `wind-down` again. Safe: a `wind-down` still running then fails its
  `since` check.
- After a failed second checkpoint, `wind-down` prints that the log was not
  emptied and then that the store is checkpointed.
- Two `wind-down`s at once: the earlier fails with "the power should not
  go" though the later finishes asleep.
- `wake` still renews unused uploads in a statement after opening writes,
  and still says "the state changed to awake while waking: writes stay
  closed" when another `wake` opened them first (both from the last
  review).

## Only a board can tell

- How long `wake`'s quick check takes on a Pi Zero 2 W with a real store on
  its SD card, which sets how wide finding 1's window is and how often its
  end lands inside one of `wind-down`'s tries.
- How the supervisor orders `wake`, `wind-down` and the server at boot and
  near the thresholds, which decides how likely findings 1, 2 and 4 are.
- How long the PLC directory takes to answer from the box (finding 3).
- Whether the SD card honours flushes, on which "low" for all four rests.

## Files

- tests/: the four test files, named `cli-review19_<name>.rs`; each goes in
  crates/cli/tests/ as `review19_<name>.rs`. rustfmt-clean and clippy-clean
  with the workspace lints.
- probes/prototype-fixes.diff: rough fixes against 4976d56 with which the
  four tests and the store, server and cli suites pass.
- probes/boot_paths.py and boot_paths.out: each state from an earlier boot
  and from this one, through `serve --waking`, `wake` and `power thrifty`.
- probes/two_wind_downs.py and two_wind_downs.out: two `wind-down`s at
  once, and one killed part way, then `wake`, `wind-down`, `wake`.
- server-measure.txt: tools/measure-server.py on the static x86-64 builds
  of 9ce6f7d, c56aafa and 4976d56, three rounds.
- budget-4976d56.txt: tools/budget.py at 4976d56.
- test-runs.txt: the review19 tests at 4976d56 (each finding fails, each
  control passes), repeated runs of findings 1 and 2, finding 1 against the
  9ce6f7d program (passes), and the prototype (all pass, and the suites).
- full-suite.log: the whole workspace suite at 4976d56.
- prototype-suite.log: the store, server and cli suites with the prototype
  fixes applied.
