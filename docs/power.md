# power

Step 6 of the [build plan](build-plan.md) is the solar part: the box runs
from a battery a panel charges, and goes through the five power states the
[feasibility study](feasibility.md#five-power-states-with-a-gap-between-sleeping-and-waking)
sets out. This page is the server's part of that. The supervisor
microcontroller that reads the battery, cuts the Pi's power and drives the
e-ink screen is not built, and nor is the front door's reply while the box
sleeps; both need hardware or an account this work has not had. What is
built is what the supervisor, or a script standing in for it, tells the
server, and what the server does about it.

## the states

| state | writes | what else |
| --- | --- | --- |
| awake | open | everything as it always was |
| thrifty | open | exports and videos, the answers that can hold a connection for a long time, one at a time instead of four |
| winding down | closed: 503 with `Retry-After` | the write-ahead log is moved into the database file, so that the file alone holds the store when the power goes |
| asleep | | nothing runs; the store keeps the state it was left in |
| waking | closed: 503 with `Retry-After` | until the wake checklist passes |

A store that has never been told is awake, so a server with no supervisor
behaves as it did before. The state is kept in the store (schema version
10), so the server and the command line, two processes, agree on it; the
server reads it as each write or long answer comes in, and nothing in it
wakes on a timer.

A write refused for want of power is turned away before anything of it is
read: no token checked, no body taken in. Writes are `createRecord`,
`putRecord`, `deleteRecord`, `applyWrites`, `uploadBlob` and
`putPreferences`. Signing in, refreshing and signing out are not refused,
so that the app stays signed in through a night; reading and the firehose
go on as long as the server runs. The refusal is `ServiceUnavailable` with
`Retry-After` set to what the supervisor gave, or an hour while winding
down and a minute while waking when it gave nothing.

The battery's charge is kept beside the state, as the supervisor last read
it. It is shown, and changes nothing by itself: the thresholds are the
supervisor's to hold, since only it sees the charge and the panel.

## the commands

```text
solarpds power <store> [awake|thrifty] [--battery <percent>]
solarpds wind-down <store> [--retry-after <seconds>]
solarpds wake <store> [--crawl <relay>]... [--hostname <name>]
solarpds serve <store> --hostname <name> --waking ...
```

`serve --waking` starts the server with writes closed, in the waking
state, until `wake` passes.

`power` shows the state, keeps a reading of the battery, and moves between
awake and thrifty, where writes are open. It does not open writes that are
closed: only `wake` does that.

`wind-down` closes writes, then checkpoints the write-ahead log, waiting
behind a write already under way, and asking again for up to ten seconds
while a reader, such as an export, keeps part of the log in use. It says
when the power can go. If the log cannot be emptied, writes stay closed and
what is in the log is safe in it; the store only takes longer to open.

`wake` is the wake checklist, from the feasibility study, as far as the
server's part goes:

1. Writes are closed (the state is waking) if they were not already.
2. The clock is no earlier than the newest commit in the store. Every
   commit's revision is its time, and revisions must only go up; a board
   with no battery-backed clock that has not yet been told the time is
   behind them. This catches a clock that is behind, not one that is wrong
   and ahead of the newest commit, so `wake` belongs after the system has
   the time from a real-time clock or NTP, for instance after
   `systemd-time-wait-sync`.
3. SQLite's quick check of the whole file finds nothing wrong. Opening the
   store has already replayed the write-ahead log.
4. Each relay given with `--crawl` is asked to read the server again,
   under `--hostname`, so that relays that marked it gone while it slept
   come back from their cursors. A relay that cannot be asked is said, and
   does not keep writes closed.
5. Writes open: the state is awake.

If the clock or the quick check fails, `wake` says why, writes stay
closed, and it can be run again.

## the status endpoint

`GET /xrpc/_status` answers anyone, for the front door, a status page or
the e-ink screen:

```json
{"state":"winding-down","writes":false,"battery":14,"since":"2027-01-15T08:00:00.000Z"}
```

`battery` is there once a reading has been given, and `since` once a state
has been set.

## how a supervisor would use it

A sketch, not tested on hardware. The supervisor, or a small program on
the Pi that talks to it, runs:

- every quarter of an hour: `solarpds power store.db --battery <percent>`,
  and `thrifty` below 35%, `awake` above;
- at 15%: `solarpds wind-down store.db --retry-after <seconds until it
  expects to wake>`, then halts the Pi and cuts its power;
- at boot, the server with `solarpds serve store.db --waking ...`, which
  closes writes before it listens: a battery that ran out without a wind
  down leaves the store saying awake;
- once the Pi has the time: `solarpds wake store.db --crawl bsky.network
  --hostname pds.example.com`.

## what is not done

- The supervisor, the e-ink screen and halting the Pi.
- The front door's "napping" reply while the Pi is off. With Cloudflare
  Tunnel in front, a sleeping box gives Cloudflare's own error; a reply of
  our own needs a Worker in front of the tunnel.
- What thrifty does outside the server: one CPU core at a low clock and
  Wi-Fi power saving are the operating system's to set. Backups, which it
  would defer, do not exist yet.
- Requests already under way when winding down begins are not waited for
  by the server; `wind-down`'s checkpoint waits for a write in progress.

## how it is checked

- [`crates/store/tests/power.rs`](../crates/store/tests/power.rs): the
  state and the battery kept apart and across opening the store again,
  the newest revision, the quick check and the checkpoint; the upgrade to
  version 10 is checked with the other upgrades.
- [`crates/server/tests/power.rs`](../crates/server/tests/power.rs):
  writes, uploads and preferences refused with 503 and `Retry-After` while
  winding down and waking, signing in and reading still answered, and
  `_status` in each state.
- `one_export_at_a_time_while_thrifty` in
  [`crates/server/tests/serve.rs`](../crates/server/tests/serve.rs): a
  second export refused while thrifty, taken when awake again.
- [`crates/cli/tests/power.rs`](../crates/cli/tests/power.rs): the
  commands, a clock an hour behind the newest commit keeping writes
  closed, and crawl requests to a relay on this machine and to one that is
  not there.
