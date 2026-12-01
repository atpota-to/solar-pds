> **Kept as the reviewer wrote it, 1 December 2026.** An independent
> reviewer was given the code of the fixes to the step 3 review and that
> review's report, and not the author's notes, and asked whether the fixes
> held and what they broke. What was done about each finding is in
> [docs/server.md](../../../docs/server.md#what-a-review-of-those-fixes-found).
> The files in [`tests/`](tests) are copied into the crates, each as the part
> of its name after the crate.

# Review of the fixes to step 3 (c510837, 175c32d; reviewed at e4f6c39)

I read the earlier review (`research/reviews/2026-12-01-step3/README.md`) and then
the code: `crates/server/src/serve.rs` and the subscription parts of `respond.rs`
whole, `crates/store/src/blob.rs`, `lib.rs`, `write.rs` and `schema.rs` whole, and
`crates/cli/src/main.rs` whole, plus the changed tests, `tools/compare-firehose.sh`,
`tools/random-commits.py`, `tests/oracles/reference-ts/firehose-oracle.mjs` and
`tests/oracles/indigo-go/main.go`. I did not read `docs/`, `budgets.toml`, the other
folders under `research/`, or any commit message. For relay behaviour I read
indigo's `events/consumer.go` and `cmd/relay/stream/consumer.go` from the Go module
cache (the version `tests/oracles/indigo-go/go.mod` pins).

`cargo test --workspace` passes at e4f6c39. `tools/compare-firehose.sh 300 50` passes
in 8 s (`probes/compare_firehose.transcript.txt`). Every file in `tests/` fails at
e4f6c39 (`probes/review4_tests.transcript.txt`). Each is named `<crate dir>-<name>.rs`
and goes in that crate's `tests/` directory as `<name>.rs`.

## The eleven earlier findings

| # | Finding | Verdict | Evidence |
|---|---------|---------|----------|
| 1 | Eight silent clients keep every relay off the firehose | Partly fixed | Silent clients now lose their places after 60 s: `review3_idle_subscribers` passes, and `cap_lockout.py` with the default limits admits the relay at 60 s (`probes/rerun_earlier.transcript.txt`). Clients that send one ping a minute still hold every place for as long as they like: new finding 1. |
| 2 | A post can never use a new blob | Fixed | `review3_new_blob` passes; `solarpds blobs` keeps an unreferenced file for an hour as the MIME type given or named. Two small races remain: new findings 5 and 6. |
| 3 | The signing key is in a world-readable file | Fixed for every store made from now on | New stores are 0600 and SQLite gives `-wal`/`-shm` the same mode; `create_account` and `set_signing_key` refuse a store others can read (`review3_key_file_mode` passes). A store made before the fix keeps its mode, and `write` signs from it without a word (`probes/private_store.transcript.txt`). I did not count this as a new finding, since the key was already exposed there, but one call to `check_private` in `write` would tell the owner. |
| 4 | A new handle or DID document is not announced | Fixed | `set_identity` appends `#identity` in its transaction and pokes the server; `review3_identity_event` passes. |
| 5 | Writes reach subscribers only when some client speaks | Fixed, with fallbacks that are silent | A silent subscriber now gets each CLI write within 2.5 ms (`probes/live_delivery_stress.transcript.txt`: 964 writes from other processes, up to five at once, 4 silent subscribers, no lost wake-up). Where the socket cannot work (a path over 107 bytes, a second server on the store, or the server and the CLI naming the store by different paths, such as a symlink and its target, which I did not try) delivery falls back to the client's next frame. The server logs it at start, except when a second server takes its socket (new finding 7): `probes/poke_socket_edges.transcript.txt`. The socket also brings a new problem: new finding 2. |
| 6 | An update to the bytes already there emits an op relays call invalid | Fixed | `review3_same_value_update` passes. The earlier probe now makes 2 commits, not 3, and indigo reports 0 failures (`probes/earlier_probes_rerun.transcript.txt`; the oracle there "gives up after 2 of 3" because the probe still expects the third commit). |
| 7 | `signing-key` takes a key the DID document contradicts | Fixed | `signing-key` compares with the stored document's `#atproto` key, and `Store::write` refuses to sign with any other (`KeyNotInDocument`); `review3_signing_key_mismatch` passes. |
| 8 | Events trimmed by wall-clock stamp vanish from the middle of the log | Fixed for a clock that is behind | `review3_clock_trim` passes. The same change makes a clock that was once ahead stop trimming altogether: new finding 4. Trimming can also overtake a reader that is replaying, which predates the fix: new finding 3. |
| 9 | Opening the store breaks another process's blob upload | Fixed within one PID namespace | `review3_open_during_upload` passes, but only through the "this is my own file" branch (see "Tests that assert less than they seem", 3). Across PID namespaces the upload still fails: new finding 6. |
| 10 | Every client frame wakes every sender; a pinging subscriber slows HTTP 30-fold | Fixed | With 8 subscribers and one pinging as fast as it can, median `getLatestCommit` latency is 0.14 ms against 0.15 ms alone (it was 3.93 ms). The server used 4.92 s CPU and 170 context switches for 1.7 million pings, against 9.5 s and 724,000 before (`probes/floods.transcript.txt`, `probes/rerun_earlier.transcript.txt`). |
| 11 | Negative cursors refused | Fixed | `review3_negative_cursor` passes; `cursor=-1` replays from the start (`probes/rerun_earlier.transcript.txt`). It is clamped to 0, so after trimming it gets `OutdatedCursor`, much as the reference does for a cursor before its backfill window. |

The earlier list of tests that asserted less than they seemed is addressed for items
2 to 8 as far as I checked: `held_has` is gone, emptying the event table now proves
`AUTOINCREMENT`, the untyped record is exercised, the CLI test asserts "nothing was
committed", the hand-made `poke()` is gone and the firehose tests go through the real
socket, `random-commits.py` writes images and same-value updates, and the refusal
tests no longer race the 1 s stall timer. Item 1 (the oracle) is partly addressed:
see below.

## New findings, most serious first

### 1. High: clients that ping once a minute still hold every firehose place (finding 1, not fixed for them)

- **Where:** `crates/server/src/serve.rs:411-437` (`SubscriberPlace::take` displaces
  only a subscriber quiet for `Limits::quiet`), `:1137` (`held.heard()` on every
  client frame), `:91-92` (8 places, 60 s).
- **What happens:** any frame resets a subscriber's quiet time, so a client that sends
  one ping a minute is never displaceable. Eight such connections from anyone on the
  internet hold every place, and every relay gets `503 Too many firehose subscribers`
  for as long as the attacker likes, exactly as before. The attacker's cost went from
  nothing to one 6-byte frame a minute per connection, which any WebSocket client can
  send. The cap was not raised and there is no limit per client.
- **Proof:** `tests/server-review4_pinging_subscribers.rs`. With `max_subscribers: 2`
  and `quiet: 2 s`, two clients from one address (as `X-Forwarded-For` reports it)
  ping every 500 ms; a relay from another address is refused 21 times over 10.5 s,
  five times the quiet limit.
- **Can displacement be used to kick a relay?** I found no way. indigo's relay pings
  every 30 s (`cmd/relay/stream/consumer.go:123`), half the quiet limit, and
  `@atproto/sync` every 10 s. The one way a pinging client's frames go unread is a
  reader thread waiting on the writer lock behind a frame the client reads very
  slowly. Then no pong goes out either, and the relay's own deadline (a minute after
  the last pong it got) ends the connection at about the same moment, so
  displacement takes nothing the relay could still use.
- **Smallest fix:** limit places per client address, taken from the
  `X-Forwarded-For` the local proxy sets (the server listens on loopback, so it can
  trust it there): for example, when the places are full, displace the newest
  subscriber of the address that holds the most places, and refuse an address that
  already holds half of them. Raising the cap alone only raises the attacker's
  connection count.

### 2. Low to Medium: `solarpds write` hangs after its commit when nobody reads `<store>.poke`

- **Where:** `crates/store/src/lib.rs:188-193` (`announce`: a blocking `send_to` on an
  unbound `UnixDatagram`), called after every commit in `write.rs:619`, `:354` and
  `lib.rs:331`.
- **What happens:** Linux queues at most `net.unix.max_dgram_qlen` (10, so 11 in
  practice) datagrams for a receiver that is not reading, and a blocking sender then
  sleeps with no timeout. When the server is stopped (Ctrl-Z in the terminal it runs
  in, `kill -STOP`, a debugger, a frozen cgroup) or anything else of the owner's is
  bound at that path, the twelfth write blocks for ever. Its commit is already made,
  so an owner who gives up with Ctrl-C and runs a `create` again posts twice.
- **Proof:** `tests/cli-review4_poke_blocks_write.rs` (a socket bound at
  `s.db.poke` and never read: write 12 has not returned after 10 s, and the store
  holds its event). Live, with a real server under SIGSTOP:
  `probes/stopped_server.transcript.txt` (writes 1 to 11 return, 12 and 13 are still
  running after 10 s, all 13 committed).
- **Smallest fix:** `socket.set_nonblocking(true)` before `send_to` in `announce`. A
  full queue means the server already has a wake-up waiting, so dropping the byte
  loses nothing.

### 3. Low (not new): a reader replaying old events silently loses those trimmed ahead of it

- **Where:** `crates/server/src/serve.rs:1097-1120` (the sender asks for the events
  after its own `after`, a batch at a time) and `crates/store/src/write.rs:232-251,
  617` (each write trims up to 64 events older than three days from the front).
- **What happens:** `OutdatedCursor` is decided once, when the subscription begins.
  If writes then trim events between the sender's place and the front of the log
  while the reader is still on its way to them, the next batch starts later than
  `after + 1` and the sender carries on without a word. The relay notices only at
  the next `since`/`prevData` mismatch. Event numbers have no other gaps (they come
  from `AUTOINCREMENT` inside the transaction that commits the event), so a jump is
  always a loss. It needs a backlog older than three days (a burst, or a week with
  no writes) and a reader slower than the writes, so I expect it to be rare. It
  predates the fixes; front-only trimming did not change it.
- **Proof:** `tests/server-review4_trimmed_under_reader.rs`: 400 posts stamped four
  days ago, a subscriber from cursor 0 that reads the first event and then nothing
  for 500 ms, eight writes now, then everything read: "after event 64 came event
  404: events 65 to 403 were trimmed before this reader reached them, and it was not
  told".
- **Smallest fix:** in the sender, when a batch's first number is not `after + 1`,
  send `#info OutdatedCursor` (or end the stream with an error) before it.

### 4. Low: one event stamped while the clock was ahead stops trimming and stamps every later event the same

- **Where:** `crates/store/src/write.rs:210-216` (`append_event` stamps
  `max(now, newest event's time)`) with `:240` (`trim_events` stops at the first event
  young enough to keep).
- **What happens:** the converse of finding 8. After one event is stamped while the
  clock is ahead, by a year say, every later event carries that time, and none of them
  is old enough to trim until real time passes it by three days. The log grows by
  every event written meanwhile (the earlier review measured the log at 22 MB of a
  28 MB store after 6000 writes), and every frame's `time` reads a year ahead. A
  command that makes no commit is enough (`identity` writes `#identity`), so
  revisions are not affected and relays keep taking the commits; nothing shows the
  problem.
- **Proof:** `tests/store-review4_clock_ahead_stops_trimming.rs`: one `set_identity`
  with the clock a year ahead, then ten days of 50 writes a day with the clock right.
  All 501 events are kept where about 150 should be, and the newest, written on day
  10, is stamped `2028-01-15T08:00:00.000Z`.
- **Smallest fix:** carry the newest time forward only while it is less than a few
  minutes ahead of `now` (beyond that, stamp `now`), and in `trim_events` count an
  event stamped more than the keep period ahead of `now` as old. A cap on the number
  of events kept would bound both directions.

### 5. Low: taking a blob in again while another process clears it leaves the row and not the file

- **Where:** `crates/store/src/blob.rs:454-471` (`take_in` renames the file into place
  and then writes the row, outside any transaction) against `:520-545`
  (`clear_unused_blobs` commits its deletes and then removes the files by name).
- **What happens:** if a blob nobody refers to reaches its hour while the owner is
  taking the same bytes in again, another process's open (any CLI command, or the
  server starting) can delete the old row, then `take_in` renames its file into
  place, then the cleanup removes that file, then `take_in` writes a fresh row. The
  store then says the blob is here and it is not. The post that refers to it is
  accepted, and `getBlob` answers 500. The window is narrow; I needed strace to hold
  it open.
- **Proof:** `probes/blob_cleanup_race.transcript.txt` (strace delays the upload 4 s
  after its rename; `solarpds accounts` runs in that window; afterwards one row, no
  file, the post is written, `getBlob: HTTP 500`, "a blob's file cannot be read").
- **Smallest fix:** in `take_in`, take the write lock (`BEGIN IMMEDIATE`) before the
  rename and hold it until the row is in; in `clear_unused_blobs`, remove the files
  before `COMMIT` rather than after, so the two cannot interleave.

### 6. Low: finding 9 again, across PID namespaces

- **Where:** `crates/store/src/blob.rs:161-176` (`left_behind` asks `/proc/<pid>` of the
  opening process's own PID namespace).
- **What happens:** with the store on a volume shared by containers, an upload in one
  container (`docker run ... solarpds blobs`) names its scratch file with a PID that
  means nothing in another. Opening the store there removes the file and the upload
  fails as before. The converse also holds, unproven: a crashed upload whose PID
  exists in the other namespace (PID 1 always does) is never cleaned.
- **Proof:** `probes/pid_namespace_upload.transcript.txt` (an upload in a new PID
  namespace as PID 9, which does not exist outside; `solarpds accounts` outside
  removes `.incoming-9-0`; the upload says "No such file or directory").
- **Smallest fix:** hold an exclusive `flock` on the scratch file while taking in, and
  have `clear_stale` remove only files it can lock without waiting. That works across
  namespaces and PID reuse.

### 7. Low: a second server on the same store silently takes the first one's socket

- **Where:** `crates/server/src/serve.rs:526-529` removes any socket at the path as
  "one left by a server that has stopped".
- **What happens:** a second `solarpds serve` on the store (another port, a blue-green
  restart that overlaps) removes the live first server's socket and binds its own.
  The first keeps running with no wake-ups and logs nothing, so its subscribers get
  CLI writes only when their clients next ping (up to 30 s for a relay).
- **Proof:** `probes/poke_socket_edges.transcript.txt` ("first server's subscriber:
  nothing in 3 s", "second server's subscriber: got 951 bytes after 0.00 s").
- **Smallest fix:** before removing the socket, `connect` an unbound datagram socket
  to it; if that succeeds a server is listening, so log it and leave it.

## Tests that assert less than they seem

1. **`tests/oracles/reference-ts/firehose-oracle.mjs` and `tools/compare-firehose.sh`.**
   The oracle says "It pings once a minute, so a commit made while it is connected
   must reach it without being asked for". It does not check that. Its time limit is
   600 s, so commits that wait for the next ping arrive in time. With a plain file at
   `<store>.poke`, so that the server cannot listen, `compare-firehose.sh 300 50`
   still exits 0, in 65 s instead of 8 s
   (`probes/compare_firehose_no_poke.transcript.txt`; the script is
   `probes/compare_firehose_no_poke.sh`, the tool with the plain file added and the
   repository named by `REPO`). In CI a broken socket would cost a minute and pass.
   What does catch it is the in-process tests in `crates/server/tests/firehose.rs`,
   which write through a second connection and wait 10 s at most. Fix: make the
   heartbeat longer than the time limit, or time each live commit from write to arrival and fail past a few
   seconds. Separately, the oracle stops at the expected number of commits and never
   checks that no more came; `random-commits.py` and indigo cover the case that
   matters now (a same-value update that commits).
2. **`tests/oracles/indigo-go/main.go`, `ws` mode.** It passes when the stream ends
   before `n` frames arrive, and when the server answers with an error frame:
   asked for 100 frames, it got 8 and a closed connection, and exited 0; with a
   future cursor it got `FutureCursor` and exited 0
   (`probes/indigo_short_read.transcript.txt`). In `compare-firehose.sh` a server
   that cut the stream short would pass this step (the TS consumer before it
   reconnects on its own, so it would pass too). Fix: fail unless exactly `n` frames
   arrived and none was an error.
3. **`crates/store/tests/review3_open_during_upload.rs`.** Its "other process" is a
   second `Store::open` in the test's own process, so the scratch file carries the
   test's own PID and `left_behind` keeps it through `pid != std::process::id()`; the
   `/proc` check that fixes finding 9 is never reached. With `left_behind` changed to
   treat every other process's file as left behind (finding 9 as it was), every test
   in the store and CLI crates still passes
   (`probes/mutation_left_behind.transcript.txt`). Fix: run the upload in a child
   process (the CLI crate's tests can run `solarpds blobs` reading from a FIFO) and
   open the store in the test.

## Worth knowing, unproven or for later

- **The server's own commits will not wake its subscribers.** `PRAGMA data_version`
  does not change for commits made on the same connection, and `Shared::news`
  (`serve.rs:217`) wakes subscribers only when it changes. The server writes nothing
  today, so nothing is lost now. When it gets a write path through its own store
  connection, that path must call `events.poke()` itself; the `Store::data_version`
  comment says this ("another connection") but `Store::announce` will still send the
  server a byte it then ignores.
- **Blobs and the clock.** A blob taken in while the clock is behind (a Pi before it
  reaches a time server) is removed by the next open after the clock is put right,
  which is usually the `write` of the post itself. The comment at `blob.rs:29-33` says
  so. A long-lived process that writes (the server, later) runs the cleanup only when
  it opens the store.
- **Filesystems without Unix modes** (vfat or exFAT on a USB drive) report every file
  as readable by others, so `create-account` and `signing-key` would always refuse,
  and "chmod 600" will not help. I had no such filesystem to try.
- **`atproto_key`** (`crates/repo/src/keys.rs`) takes the first verification method
  whose id ends in `#atproto` and whose key it can read, including one named for
  another DID. The reference (`getVerificationMaterial` in `@atproto/common-web`)
  takes the first whose id is exactly `#atproto` or `<document id>#atproto`. Low.
- **Group members can poke.** Under umask 002 the socket is `srwxrwxr-x`, so the store
  owner's group can send to it. The server only takes a byte as a reason to look, so
  this costs at most one `PRAGMA` per datagram: a flood used one core and moved median
  latency from 0.12 ms to 0.20 ms (`probes/floods.transcript.txt`).
- **The CLI's byte follows a symlink** at `<store>.poke` (the server will not bind
  there and logs it): one `0x01` byte to whatever socket the link names
  (`probes/poke_socket_edges.transcript.txt`). Only someone who can write the store's
  directory can place the link.

## Checked and found sound

- **`data_version` gating (question 4).** Two readings of `PRAGMA data_version` on
  one connection differ if any other connection committed in between (SQLite's
  documented rule), and the value only goes forward. `seen` is updated only in
  `news()`, after which it pokes, so any commit since the previous `news()` produces
  a poke, whichever thread's read noticed it first. Two `news()` calls racing can
  only cause a spurious poke. The sender reads the count before it reads the store,
  and the CLI sends its byte after `COMMIT`, so a poke always follows a commit the
  next read can see. No transaction in the server stays open across a release of the
  app lock (`export_next` commits per piece, `snapshot` per request), so the pragma
  never reads a stale snapshot. The stress probe found no lost wake-up in 964 writes
  from up to five processes at once (`probes/live_delivery_stress.transcript.txt`).
- **Displacement races (question 2).** A displaced entry leaves the list before its
  socket is shut down; its threads see the socket end and stop (reader on EOF, sender
  on a failed write or the poke the reader sends); place ids never repeat, so its
  `Drop` cannot remove the newcomer's entry. A new subscriber is "heard" at
  subscription, so it cannot be displaced during its handshake.
- **No frame after Close.** `send_close` now holds the writer lock from setting `stop`
  through `shutdown(Write)`, so the sender's next frame fails instead of following the
  Close (the earlier review's unproven worry).
- **Idle cost.** 8 idle subscribers and the news thread: 0 context switches in 20 s
  (`probes/rerun_earlier.transcript.txt`).
- **The poke socket (question 3).** Under umask 022 it is `srwxr-xr-x`, so only the
  store's owner (and root) can send; `nobody` gets EACCES. A stale socket is removed
  and rebound; a regular file or a symlink at the path makes `bind` fail, which is
  logged and falls back to client frames; a path over 107 bytes does the same, as the
  CLI's help says (`probes/poke_socket_edges.transcript.txt`).
- **`create_private` and `check_private` (question 6).** A new store is 0600 and its
  `-wal`/`-shm` follow it. A store others can read is refused with a message that says
  what to do. A dangling symlink as the store path makes SQLite create the target 0644
  (O_EXCL fails on the link), and the key is then refused, which is safe
  (`probes/private_store.transcript.txt`). Two processes creating one store at once:
  one gets `AlreadyExists`, which is taken as fine (from the code; not tried).
- **Same-record updates (question 7).** Mixed batches keep the other writes and the
  op count matches; a duplicate path turns off the skipping, so the tree still refuses
  it; for canonical DRISL, equal CIDs mean equal bytes, so "different bytes, same CID"
  cannot happen short of a hash collision; when everything is skipped the
  transaction is rolled back, `seq` is `None`, the head is the current one, and the CLI
  says "nothing was committed" and exits 0. The earlier same-value probe now verifies
  in indigo.
- **A record written while a cleanup runs (question 5).** `write` checks the blob row
  inside its `BEGIN IMMEDIATE` transaction, and `clear_unused_blobs` re-checks "no
  reference and old" in its own `BEGIN IMMEDIATE` transaction, so one goes first: the
  record is refused with `BlobNotFound`, or the blob is kept. `add_blob` refuses a
  blob that is here only as an upload (`NotReferenced`); `upload_blob` of one a
  record refers to takes the record's MIME type and stores no time, and of one that
  is here unreferenced resets its hour and its MIME type. The type and size checks
  compare the record with the row; a legacy reference without a size skips the size.
- **The firehose oracle now catches the blind spot.** The earlier review's tampered
  op now fails it: "the commits claimed 6 operations, and 5 were verified"
  (`probes/earlier_probes_rerun.transcript.txt`). It checks every commit's signature,
  including the first with no ops, and the `since`/`prevData` chain.
- **Event stamping when the clock is behind** keeps the log in time order, and
  front-only trimming leaves no gap in the log itself.

## Files

- `tests/server-review4_pinging_subscribers.rs` (new finding 1, about 11 s)
- `tests/cli-review4_poke_blocks_write.rs` (new finding 2, about 10 s; Linux only)
- `tests/server-review4_trimmed_under_reader.rs` (new finding 3, about 2 s)
- `tests/store-review4_clock_ahead_stops_trimming.rs` (new finding 4, about 2 s)
- `probes/review4_tests.transcript.txt`: the four failing at e4f6c39.
- `probes/review3_tests.transcript.txt`: the earlier review's nine tests passing.
- `probes/stopped_server.sh` and transcript (finding 2 with a real server).
- `probes/blob_cleanup_race.sh` and transcript (finding 5; needs strace).
- `probes/pid_namespace_upload.sh` and transcript (finding 6; needs root for
  `unshare`).
- `probes/poke_socket_edges.sh` and transcript (finding 7, socket modes, symlink, long
  path; uses `setpriv`).
- `probes/compare_firehose.transcript.txt`, `probes/compare_firehose_no_poke.sh` and
  transcript (tests item 1).
- `probes/indigo_short_read.sh` and transcript (tests item 2).
- `probes/mutation_left_behind.transcript.txt` (tests item 3).
- `probes/live_delivery_stress.py` and transcript (question 4).
- `probes/floods.sh`, `probes/poke_flood_latency.py`, `probes/ping_flood_latency.py`
  (copied from the earlier review) and `probes/floods.transcript.txt` (finding 10).
- `probes/rerun_earlier.sh` and transcript (`cap_lockout.py`, `idle_wakeups.py`,
  `cursor_edges.py` from the earlier review, run in place).
- `probes/earlier_probes_rerun.transcript.txt` (`same_value_update.sh`,
  `oracle_blind_spot.sh` from the earlier review).
- `probes/private_store.sh` and transcript (question 6).
- `probes/wsprobe.py`: the earlier review's WebSocket client, which the Python probes
  import.
