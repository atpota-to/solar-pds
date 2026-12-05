# Review of 7a68956: power states (build plan step 6, the server's part)

Reviewed at 7a68956 (detached), against docs/power.md, the "five power
states" and "wake checklist" sections of docs/feasibility.md, and the code:
crates/store/src/power.rs, schema 10 in crates/store/src/schema.rs,
`writes_closed`, `power_status` and `_status` in crates/server/src/respond.rs,
the gate in `run_procedure` and `long_places` in crates/server/src/serve.rs,
crates/cli/src/power.rs and `serve --waking` in crates/cli/src/main.rs. Every
finding has a test that fails at 7a68956 and a control that passes; all were
run (test-runs.txt). No hardware was used.

## Summary

Nothing here puts the store at risk. Every path that writes goes through a
SQLite transaction with write-ahead logging and `synchronous=FULL`, so a
power cut at any moment leaves a whole store, as long as the SD card honours
flushes (which only a board can show).

What does not hold is narrower. Winding down promises that once
`wind-down` says "the power can go", no more writes come and the database
file alone holds the store; there are three ways round that (findings 2
to 4), and when a reader is in the way wind-down takes six times as long to
give up as it says (5). In the wake checklist, crawl requests can keep
writes closed (6) and the clock check looks at less than the store knows
(7). The hour an unused upload is kept runs through the night (8). One
finding is medium: a server restarted in the afternoon with the documented
`serve --waking` comes back with writes closed, and the documented sketch
runs nothing that opens them until the next boot (1).

| # | severity | finding | sure | test |
| --- | --- | --- | --- | --- |
| 1 | medium | `serve --waking` closes writes on every restart; the sketch runs `wake` only at boot | sure of the behaviour; whether it bites depends on the supervisor, not yet built | cli-review17_restart_closes_writes.rs |
| 2 | low | a write whose body arrives after `wind-down` is taken after the checkpoint | sure | cli-review17_write_in_flight.rs |
| 3 | low | the command line's own writes ignore the power state | sure | cli-review17_cli_writes_closed.rs |
| 4 | low | `power awake/thrifty` and `wake` look, then set: a wind-down in between is overwritten | sure | cli-review17_check_then_set.rs |
| 5 | low | `wind-down` gives up after about 65 s, not "up to ten seconds", and stalls the server meanwhile | sure | cli-review17_wind_down_gives_up.rs |
| 6 | low | a relay that answers slowly keeps writes closed indefinitely | sure | cli-review17_slow_relay.rs |
| 7 | low | the clock check ignores event times later than the newest commit | sure | cli-review17_clock_floor.rs |
| 8 | low | an image uploaded just before winding down is removed when the box wakes | sure of the behaviour; fairly sure the official app re-uploads | cli-review17_blob_across_sleep.rs |

To check that each test asks for something reachable, I wrote rough fixes
for all eight (probes/prototype-fixes.diff, not meant to be applied as is),
and every review17 test passed with them; test-runs.txt has both runs. The
working tree was put back to 7a68956 afterwards.

## Findings

### 1. medium: `serve --waking` on a restart closes writes until a `wake` nothing runs

`serve --waking` sets the state to waking every time it starts, "however
the server last stopped" (the commit message). docs/power.md's supervisor
sketch starts the server that way "at boot" and runs `wake` once, "once
the Pi has the time". But a service manager that starts the server with
`--waking` at boot starts it the same way when it restarts it.

Scenario: systemd runs `solarpds serve store.db --waking ...` with
`Restart=on-failure`, and a oneshot unit runs `solarpds wake` after
`time-sync.target`. At 15:00 the server is killed (a panic, the
out-of-memory killer, an upgrade). systemd restarts it; it sets waking;
the oneshot does not run again. Every post gets 503 with `Retry-After: 60`
until the next boot, which on a sunny day may be the next morning or later.
`solarpds power awake` refuses ("run `solarpds wake`").

Within one boot nothing the checklist guards has changed: the clock was
trusted when `wake` passed, and SQLite recovers its own crash on open.

Test: `a_server_restarted_after_wake_this_boot_keeps_writes_open` runs
`wake`, then `serve --waking`, and finds writes closed. The control,
`control_a_store_left_awake_before_this_boot_is_closed`, has a store left
saying awake from before this boot (a battery that ran out), and
`serve --waking` closes it, as it should.

Fix: either `serve --waking` leaves writes open when they were opened during
this boot (the state's `since` against `btime` in /proc/stat, or a boot ID
that `wake` keeps), which is what the prototype does; or docs/power.md says
the supervisor must run `wake` after every start of the server, not only at
boot. The test asks for the first; with the second it would stay failing
and should be dropped.

### 2. low: a write under way when `wind-down` runs is taken after the checkpoint

The gate in `run_procedure` is looked at once, before the token and the
body. A write whose head arrived before `wind-down` set the state passes it,
waits for its body, and commits after the checkpoint. `wind-down` has by
then said "the store is checkpointed: the power can go". The checkpoint
waits only for a write that already holds SQLite's write lock, not for a
request still being read, signed or validated.

Scenario: an upload of a video, or any write over a slow link, is under way
at 15%. `wind-down` closes writes, checkpoints and says the power can go.
The body finishes, the record is committed (200 to the client), and the
write-ahead log holds it. If the supervisor halts the Pi straight away the
server is killed, and the request is cut short with nothing half written; if
it is a little slower the write lands in the log.

Test: `a_write_whose_body_comes_after_wind_down_is_not_taken_after_the_checkpoint`
starts `solarpds serve`, sends a createRecord head and all but ten bytes of
its body, runs `solarpds wind-down`, then sends the rest. At 7a68956 the
write is answered 200 and leaves 28,872 bytes in the log after wind-down
said the power can go. The assertion is fix-agnostic: either the write is
refused, or the log is empty when both are done (as it would be if
wind-down waited for writes under way). The control writes first, then
winds down (log empty), then is refused (503).

What it matters for: not the store's integrity (the log is synced on every
commit), but the claim that the file alone holds the store, and the
feasibility study's "requests in progress finish, SQLite checkpoints". The
docs admit half of it: "Requests already under way when winding down
begins are not waited for by the server; wind-down's checkpoint waits for a
write in progress." They do not say such a request is taken after the
checkpoint. Sign-ins and refreshes, which are allowed on purpose, also
write after the checkpoint, and so does a `power --battery` reading if the
supervisor keeps taking them; the docs do not say that either.

Fix: look at the state again inside the write's own transaction (in
`Store::write_expecting` after `BEGIN IMMEDIATE`, and in `finish_blob` and
`set_preferences`), and answer 503. `wind-down`'s `set_power` takes the same
write lock, so every write is then either before it, and checkpointed, or
refused. The prototype does this for record writes, which is enough for the
test; it also fixes finding 3.

### 3. low: the command line writes while writes are closed

`solarpds write`, `import`, `move-in`, `move-out`, `activate`, `deactivate`
and `app-password` open the store and write without looking at the state.

Scenarios: (a) during winding down, a write made from the command line
lands after the checkpoint. (b) While waking, `wake` refuses because the
clock is behind the newest commit, and `solarpds write` commits anyway with
that same clock, which is what the wake checklist is there to prevent.

Test: `the_command_line_does_not_write_while_winding_down` and
`the_command_line_does_not_write_with_a_clock_wake_refused` both see the
write succeed at 7a68956; the control writes while awake.

The docs list the server's procedures as the writes refused and say
nothing about the command line, so this is not claimed, but "writes closed"
in the table reads as the store's. The fix in finding 2, in the store, covers
it; the operator who means it could be given a flag.

### 4. low: `power` and `wake` look at the state, then set it separately

`power awake|thrifty` reads the state, refuses if writes are closed, then
calls `set_power` in another statement. `wake` sets awake at its end without
looking again. A `wind-down` that commits between the two is overwritten,
and writes are open after wind-down has said the power can go.

Scenario: the supervisor's quarter-hourly `power thrifty --battery 16` and
its `wind-down` at 15% run from separate timers and overlap, while the
server (or an import) holds the write lock for a moment. `power` has found
writes open and is waiting for the lock; `wind-down` gets it first, closes
writes and checkpoints; `power` then sets thrifty. Or `wake` is slow (a
quick check of a large store on an SD card, crawl requests) and a wind-down
comes in meanwhile; `wake` opens writes over it.

Test: `power_thrifty_does_not_reopen_writes_wind_down_closed` and
`wake_does_not_reopen_writes_wind_down_closed` hold the write lock from
another connection, start the command, then write what wind-down writes and
let go. The state ends thrifty or awake. The control does the same with no
wind-down and both commands do what they are asked. Repeated three times:
the same each time.

Fix: look and set under the write lock, or in one statement
(`UPDATE power SET ... WHERE state IN (...)`). The prototype adds
`Store::set_power_if`. The window needs two of the supervisor's commands at
once, which is why this is low.

### 5. low: `wind-down` waits about a minute, not ten seconds, and stalls the server meanwhile

docs/power.md: "asking again for up to ten seconds while a reader, such as
an export, keeps part of the log in use". Each `PRAGMA
wal_checkpoint(TRUNCATE)` already calls the busy handler for SQLite's
five-second busy timeout while it waits for readers, and the loop asks
eleven times with a second between: 65 s measured. It does give up
sensibly: an error, writes still closed, the log intact.

While it waits, a TRUNCATE checkpoint holds the write lock. The probe
probes/cli-probe17_checkpoint_holds_lock.rs shows a write from another
connection waiting 4.5 to 4.7 s, once every six seconds, for the whole
minute; none failed in that run, but both sides have five-second timeouts,
so one can. On the server that write is a sign-in or a refresh, taken while
winding down on purpose, and it waits holding the app lock, so every other
request (reads, `_status`, the firehose's reads) waits with it.

Test: `wind_down_gives_up_on_a_reader_in_about_ten_seconds` holds a read
transaction on another connection and times `wind-down`: 65.1 s at
7a68956. The control, with no reader, is quick and leaves the log empty.

Readers that hold a snapshot that long are rare on this server (exports
read a piece at a time), so this mostly matters for the docs and the
supervisor's timing. Fix: a short busy timeout for the checkpoint, or
fewer tries, or say a minute.

### 6. low: a slow relay keeps writes closed for as long as it likes

docs/power.md: a relay that cannot be asked "is said, and does not keep
writes closed". `wake` asks every relay before it opens writes, and the
outbound client bounds each read at 30 s but not the whole answer. A relay
that is down costs up to 10 s per address to connect plus 30 s per read;
one that answers a byte at a time holds `wake` for hours (a head may grow to
64 KiB).

Test: `a_relay_that_answers_slowly_does_not_keep_writes_closed` serves a
status line and then a header a byte every half second; after 15 s writes
are still closed. The control relay answers at once and writes open.

The relays are the operator's choice, so a hostile one is unlikely; a slow
or overloaded one is not. Fix: open writes first and ask the relays after
(nothing in the crawl request needs writes closed; the prototype does
this), or give the crawl requests one deadline.

### 7. low: the clock check ignores times in the store later than the newest commit

`wake` compares the clock with `max(rev)` from `account`. Events that are
not commits, an account deactivated or activated, a handle changed, are
stamped with the clock and leave every revision alone. A clock behind those
events but ahead of the newest commit passes, and the next event the server
makes is stamped earlier than the one before by more than the five minutes
`append_event` carries over: firehose times go backwards.

Test: `a_clock_behind_the_newest_event_keeps_writes_closed` makes a commit
two hours ago and a deactivate and activate an hour from now; `wake` opens
writes. The control (the hour in a commit) is caught, as before.

Fix: take the newest of the revisions and `max(time)` from `event`
(the prototype). The wind-down's own time would be another floor, but
`serve --waking` overwrites `since` with the boot clock before `wake` runs,
so it would have to be kept apart. See also the notes on the clock below,
which matter more than this.

### 8. low: an image uploaded before winding down is removed when the box wakes

A blob no record has taken up is kept an hour from when it came in, and
removed at the next opening of the store after that. Power states make the
hour run while the record cannot be written. The refusal while winding down
says `Retry-After: 3600` by default: exactly the hour. `wake` and
`serve --waking` open the store in the morning, and so does the supervisor's
quarter-hourly `power --battery`, and the blob goes. A client that comes
back as it was told, with the blob reference it was given, gets
BlobNotFound.

Test: `an_image_taken_in_before_winding_down_outlasts_the_night` uploads an
image, winds down 30 s later, and runs `wake` ten hours on; the file is
gone. The control (an image unused for two hours with writes open) is
removed, as designed.

The official app uploads images when the post is sent and, I believe,
uploads again when the user retries, so it would only lose the retry; a
client that keeps the reference would fail. Clearing runs with the clock
the checklist has not yet trusted, too: a clock far ahead at boot removes
every unused blob. Fix: do not clear while writes are closed (the
prototype), or start the hour again when writes open.

## Answers to the questions asked

Writes while closed. The server's six write procedures are all gated, and
nothing else in the server writes the repo: proxied requests write only to
the other service (proxy.rs only reads the store, for the account and its
signing key), and the firehose only reads. Writes that get through:
requests already past the gate (finding 2), the command line (3), a `power`
or `wake` racing a wind-down (4), and sign-ins, refreshes and sign-outs,
which are allowed on purpose. None of them can leave the store broken; all
of them can put frames in the log after "the power can go". The docs admit
that requests under way are not waited for and that sessions are taken;
they do not say that either writes after the checkpoint.

The checkpoint. `PRAGMA wal_checkpoint(TRUNCATE)` with `journal_mode=WAL`
and `synchronous=FULL` syncs the log, copies it into the database file,
syncs the file, and only then truncates the log; a truncation lost to a
power cut replays pages that are already in the file. With `busy=0` the file
alone is whole at that moment, whatever the server holds open: the server
keeps no read transaction across a wait on a client (exports and the
firehose read under the app lock a piece at a time), and an idle connection
holds nothing. It stays whole only until the next write (findings 2 to 4,
sessions). The retry loop gives up sensibly but slowly (finding 5).

The wake checklist. With no accounts the check passes, which is harmless:
there is nothing to write until an account is made. A revision far in the
future keeps writes closed until the clock reaches it, with no command to
open them (probes/future_revision.out), although the store makes every
revision after the last one whatever the clock says (`Tid::next`). The
events table is not looked at (finding 7). On every failure `wake` leaves
writes closed (and the state waking), except the overwrite in finding 4,
and a crawl request can hold it (finding 6). Nothing but `wake` opens them,
except that race. `serve --waking` on a newer store refuses to start and
changes nothing; on a store whose write lock another process holds, it
waits the five-second busy timeout and exits "database is locked" without
listening, state unchanged (probes/serve_waking_locked_newer.out).

The status endpoint. It gives the state, whether writes are taken, the
battery and `since`, nothing else (no Retry-After, no DID). The JSON is
right in all four states and with or without a battery reading (probe);
HEAD answers the head, POST is refused 400. `battery` and `since` are public
by design. While waking after `serve --waking`, `since` is the boot clock,
the one not yet trusted; on a board that booted at 1970 it says 1970.

Thrifty. `long_places` takes the app lock and releases it before
`take_stream` takes the places lock, and neither path holds the app lock or
a store transaction when it is called, so there is no deadlock and no new
nesting. An export already running when the state changes runs to its end;
only new ones are counted against one place.

Memory and wake-ups. No timer, thread or poll is added to the server. A
server started with `--waking`, asked for its status and left with a
keep-alive connection open, ran 0 times in 20 s (probe). Each procedure and
each long answer costs one cached `SELECT` of a one-row table under the app
lock. The supervisor's quarter-hourly `power --battery`, as sketched, costs a
process start, a store open (with its blob directory walk and unused-blob
query) and a synced write each time; that is outside the server's budget
and small, but it is a write to the SD card every 15 minutes whether or
not the reading changed.

Schema 10 and the test helper. The migration is one `CREATE TABLE`, the
helper's undo is `DROP TABLE power`, the version numbers and counts are
right, and the upgrade from version 1 reaches 10. `state` has no `CHECK`
on its four values and `battery` none on 0 to 100; an unknown state makes
`_status` answer 500 while `writes_closed` treats the same error as open.
Only code writes the row, so this is a nit.

## Checked and sound

- The gate refuses all six write procedures before the token or body is
  read, exempts the three session calls only, and sets Retry-After from the
  supervisor or 3600/60 (the commit's own tests pass, and I read
  `procedure()` for the full list).
- `PowerState::writes_open`, `parse`/`name` round trip, a store never told
  reads as awake, and `set_battery` keeps the state.
- `wind-down` closes writes before it checkpoints and keeps them closed on
  every failure; the checkpoint itself is correct (above).
- `wake` closes writes first, checks the clock, then the quick check, and
  stays closed if either fails; it can be run again.
- No deadlock or new lock nesting in `long_places` or `writes_closed`.
- No idle wake-ups (0 context switches in 20 s).
- `serve --waking` closes writes before it listens, and on a newer or
  locked store does not start.
- The old-versions helper and the upgrade path.

## Notes, not findings (no test)

- The clock on the board this is for. docs/power.md says "a board with no
  battery-backed clock that has not yet been told the time is behind" the
  newest commit. On Raspberry Pi OS, fake-hwclock restores at boot the time
  it saved at the last shutdown, and systemd-timesyncd likewise moves the
  clock forward to the time of its clock file. After a clean wind-down and
  halt, both put the clock after every commit, hours behind the real time,
  and the check passes. The docs' advice to run `wake` after
  `systemd-time-wait-sync` is what actually protects writes. Asking the
  kernel whether the clock is synchronised (`adjtimex`, `STA_UNSYNC`) would
  answer the checklist's real question. Only a board can confirm how its
  clock comes up.
- A revision far in the future (one wake with a clock that ran ahead leaves
  one) keeps writes closed until the clock catches up, and nothing opens
  them; the operator would have to edit the database. Since revisions go up
  whatever the clock says, an override, or the kernel's word that the clock
  is synchronised, would be safe. A design question rather than a bug.
- The feasibility checklist serves reads after the quick check; here the
  server serves reads from boot, before `wake` runs the check. SQLite
  reports corruption on read, so this is a note.
- `power <state> --battery N` writes the battery, then refuses the state
  change if writes are closed and exits non-zero: half done.
- Requests passed to the AppView or chat service are not gated. They do not
  touch the store, so they do not matter for the checkpoint. While waking
  with a wrong clock they fail anyway (TLS and service-token times).
- The budgets that need a static build (`aarch64_static_bytes`, the server
  memory figures) were not measured: Zig is not installed here.

## Only a board can tell

- Whether the SD card honours flushes, which is what makes the store whole
  after a power cut, checkpointed or not.
- How long `wake`'s quick check takes on a real store on the card, and so
  how wide the window in finding 4 is.
- How the clock comes up (fake-hwclock, timesyncd, an RTC), which decides
  whether the clock check ever fires.

## Files

- tests/: the eight test files, named `cli-review17_<name>.rs`; each goes in
  crates/cli/tests/ as `review17_<name>.rs`.
- probes/: `cli-probe17_status_and_idle.rs` (status JSON in each state, and
  idle context switches), `cli-probe17_checkpoint_holds_lock.rs` (writes
  during a waiting wind-down), with their output in `rust-probes.out`;
  `serve_waking_locked_newer.sh` and `future_revision.sh` (take the binary
  and an empty directory), with their `.out`; and `prototype-fixes.diff`.
  The probe `.rs` files go in crates/cli/tests/ to run.
- test-runs.txt: the review17 tests at 7a68956 (each finding fails, each
  control passes), and with the prototype fixes (all pass, and the whole
  store, server and cli suites pass with them: 112 test targets).
- The tests are rustfmt-clean and clippy-clean with the workspace lints. The
  slowest is `wind_down_gives_up` (65 s at 7a68956, 11 s once fixed); the
  slow-relay test takes 15 s.
