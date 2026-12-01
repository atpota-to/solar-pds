> **Kept as the reviewer wrote it, 1 December 2026.** An independent
> reviewer was given the code for writes and the firehose, and not the
> author's notes, and asked to find what was wrong and prove it. What was
> done about each finding is in
> [docs/server.md](../../../docs/server.md#what-a-review-of-writes-and-the-firehose-found).
> The files in [`tests/`](tests) are copied into the crates, each as the part
> of its name after the crate. The checker in [`probes/invert-go`](probes/invert-go)
> is kept as an oracle in [`tests/oracles/indigo-go`](../../../tests/oracles/indigo-go).

# Review of step 3: the write path and the firehose (commit b82a59d)

Reviewed at `b82a59d`, against `451a228`. Read whole: `crates/repo/src/frame.rs`,
`crates/repo/src/write.rs`, `crates/store/src/write.rs`, `crates/store/src/schema.rs`,
`crates/http/src/websocket.rs`, `crates/server/src/serve.rs` (subscription and
places), `crates/server/src/respond.rs` (`subscribe`, `Events`), the new commands in
`crates/cli/src/main.rs`, and the changed parts of `crates/store/src/blob.rs` and
`lib.rs`. I did not read docs/, budgets.toml, research/ or any commit message.

The independent checker is Bluesky's relay code: `probes/invert-go` wraps indigo's
`atproto/repo.VerifyCommitMessage` (the relay's MST inversion against `prevData`,
using only the event's blocks), signature checks, and the chain between commits
(`since`, `prevData`, rising `rev` and `seq`). It also loads whole exports and checks
the tree is complete and canonical. The reference TS consumer
(`tests/oracles/reference-ts`) and the reference PDS package (`npm pack
@atproto/pds`, for its behaviour) were used too.

`cargo test --workspace` passes at b82a59d apart from one timing flake (see "Tests
that assert less than they seem", item 8). The release binary was built with the
pinned toolchain into my own target directory.

Every test in `tests/` fails at b82a59d. Each file is named `<crate dir>-<name>.rs`
and goes in that crate's `tests/` directory as `<name>.rs`.

## Proven findings, most serious first

### 1. High: eight silent clients keep every relay off the firehose, indefinitely

- **Where:** `crates/server/src/serve.rs`, `SubscriberPlace::take` (346) and its use
  at 789; `subscription` (901): the read timeout is set to none (985), and the
  sender waits with no timeout (964).
- **What happens:** a subscription holds one of `max_subscribers` places (8 by
  default) for as long as its client stays connected. Nothing takes a place back. A
  client that completes the handshake and then sends and reads nothing triggers no
  read error, no write and no timeout. Anyone on the internet can open 8 such
  connections. After that every relay gets `503 Too many firehose subscribers`, so
  nothing the account writes reaches the network for as long as the attacker likes.
  Idle HTTP connections lose their places to newcomers, but subscribers never do.
- **Proof:** `tests/server-review3_idle_subscribers.rs` (with `max_subscribers: 2`, a
  relay retrying once a second is refused 66 times over 65 s). Live transcript with
  the default limits: `probes/cap_lockout.transcript.txt`. The relay still got 503
  after 125 s, longer than the 120 s HTTP idle limit, and the idle clients were still
  connected.
- **Smallest fix:** this keeps zero wake-ups while idle. Record when each
  subscriber's client last sent a frame (the reader already sees every frame). When
  the places are full, displace the subscriber that has been silent longest, if that
  is over about 60 s, by shutting its socket down. The relay pings every 30 s
  (indigo `events/consumer.go`) and `@atproto/sync` every 10 s, so neither is
  displaced. A client that pings can still hold a place, so also raise the cap:
  the threads sleep and their 256 KiB stacks are mostly untouched. Or limit
  subscribers per client address, taken from the local proxy's
  `X-Forwarded-For`.

### 2. High: a post can never use a new image (or any new blob)

- **Where:** `crates/store/src/blob.rs:366`: `add_blob` refuses a blob that no
  record refers to (`NotReferenced`). `crates/store/src/write.rs:373-377`: `write`
  refuses a record that refers to a blob not already held (`BlobNotFound`).
- **What happens:** the two rules need each other to go first, so neither order
  works. A blob can be taken in only if an imported record already refers to it.
  The owner can never post a new picture, set a new avatar or attach a video. No
  test writes a record with a blob.
- **Proof:** `tests/store-review3_new_blob.rs` tries both orders and both fail.
  CLI transcript: `probes/new_blob.transcript.txt` (`blobs`: "no record in the repo
  refers to …"; `write`: "blob … is not here"; `blobs` again: refused again).
- **Smallest fix:** let `add_blob` keep a blob no record refers to yet (the
  reference PDS keeps it as a temporary blob). Take its MIME type from the caller,
  and let a record that refers to it within some time make it permanent. Remove
  unreferenced ones older than an hour when the store is opened. `write` already
  checks the `blob` table, so nothing else changes.

### 3. Medium: the account's secret signing key is in a world-readable file

- **Where:** `crates/cli/src/main.rs:440` (`create-account` opens the store with
  `open(store, true)`); `Store::set_signing_key` / `create_account`
  (`crates/store/src/write.rs:215, 229`). SQLite creates the file 0644 under the
  usual umask 022.
- **What happens:** 33 bytes (the curve byte and the secret) sit in `store.db`, which
  every local user can read. The reverse proxy's user, or any compromised service on
  the Pi, can sign commits as the account. The code's own comment says "whoever has
  the store file can sign as the account".
- **Proof:** `tests/cli-review3_key_file_mode.rs` (`s.db 644`).
  `probes/key_file_mode.transcript.txt`: `nobody` reads the key out of a fresh
  store.
- **Smallest fix:** create the store file with mode 0600 before SQLite opens it, for
  example `OpenOptions::new().create_new(true).mode(0o600)`. SQLite gives the
  `-wal` and `-shm` files the database's mode. In `set_signing_key` and
  `create_account`, refuse to store a key, or chmod the file, if `mode & 0o077 != 0`.

### 4. Medium: a new handle or DID document is never announced on the firehose

- **Where:** `Store::set_identity` (`crates/store/src/lib.rs:205`), used by
  `solarpds identity` (`crates/cli/src/main.rs:365`). `#identity` is written only
  in `create_account`.
- **What happens:** the owner sets a handle and nothing goes out. Relays and app
  views refresh an identity when they see `#identity`, and the reference PDS
  sequences one on every handle change (`sequenceIdentity`). Until some cache
  expires, the network keeps showing the old handle, or the handle-less identity
  from creation.
- **Proof:** `tests/cli-review3_identity_event.rs` (after `identity`, the firehose
  holds no new events).
- **Smallest fix:** append `Event::Identity { did, handle }` in `set_identity`'s
  transaction. The frame code already exists.

### 5. Medium: writes reach subscribers only when some client speaks; the relay sees them up to 30 s late, a silent consumer never

- **Where:** `crates/server/src/serve.rs:992`. The only wake-up for events written by
  another process is a client frame, and the server never writes. Every commit comes
  from `solarpds write`, another process.
- **What happens:** this is the stated design, but its consequences are worth stating
  plainly. The relay pings every 30 s, so a commit reaches it after up to 30 s.
  `@atproto/sync` pings every 10 s by default. A consumer that never sends anything,
  such as a plain `websocat` or many hand-written consumers, never receives a live
  event while it is the only subscriber. The oracle sets `heartbeatIntervalMs: 1000`,
  which hides the delay.
- **Proof:** `probes/live_delivery.transcript.txt`: after a `solarpds write`, a
  silent subscriber has received nothing 20 s later. It gets the commit 0.000 s after
  sending one ping.
- **Smallest fix:** this also keeps zero wake-ups while idle. After its commit,
  `solarpds write` sends a one-byte poke to the server, for example a datagram on a
  Unix socket beside the store, or a request to a loopback-only path. The server
  turns the poke into `events.poke()`. A second option is inotify on the store's
  `-wal` file, which is written only when something commits.

### 6. Low–Medium: an update to the bytes already there emits an op that Bluesky's verifier calls invalid

- **Where:** `Store::write` (`crates/store/src/write.rs:323`) and `apply_writes`
  (`crates/repo/src/write.rs:239-249`). `solarpds write … update` with an unchanged
  file is enough to trigger it.
- **What happens:** a commit is made over an unchanged tree, with an `update` op
  whose `cid == prev`. indigo's `Operation.IsUpdate` requires `cid != prev`, so
  `VerifyCommitMessage` fails the commit with "invalid operation". The relay logs
  "failed to invert commit MST", and `tap` refuses the commit with an error. The
  reference PDS treats the same `putRecord` as a no-op and emits nothing. The core's
  own `invert` accepts the op, and the TS oracle passes it, which is why no existing
  check notices. The CLI test `an_account_is_made_and_written_to` makes exactly this
  write and asserts only that it succeeded.
- **Proof:** `tests/store-review3_same_value_update.rs`.
  `probes/same_value_update.transcript.txt`: indigo says
  `FAIL seq 5: VerifyCommitMessage (1 ops): invalid operation`, and the reference TS
  oracle exits 0 on the same stream.
- **Smallest fix:** in `Store::write`, compare each update's new CID with the one in
  the tree. If they are equal, drop the write. If every write in the batch is
  dropped, return the current head and append no event, as the reference does.

### 7. Low–Medium: `signing-key` takes a key the stored DID document contradicts; writes "succeed" and every relay refuses them

- **Where:** `crates/cli/src/main.rs:450-477` and `Store::set_signing_key`. Neither
  compares the key with the DID document the store holds. `identity` does check its
  document against the repo, but in the opposite direction.
- **What happens:** with a mistyped key, or the old host's key, `write` signs commits
  that fail the relay's signature check. That check is `VerifyCommitObject`, a hard
  error even in lenient mode. The owner is told `create … event 4`. After one such
  write, `identity` refuses the account's real document, because the current commit
  no longer verifies with it, so the owner is steered towards `--any-key`.
- **Proof:** `tests/cli-review3_signing_key_mismatch.rs`;
  `probes/signing_key_mismatch.transcript.txt`.
- **Smallest fix:** if the account has a stored DID document, require its `#atproto`
  key to be the new key's public key, with an `--any-key` override like
  `identity`'s. In `write`, refuse to sign when the stored document names a different
  key.

### 8. Low–Medium: events are trimmed by the wall-clock time they were stamped with, so young events written while the clock was behind vanish from the middle of the log

- **Where:** `append_event` stores `now_micros` (`crates/store/src/write.rs:188`), and
  `trim_events` (201-209) deletes `WHERE time < now - 3 days ORDER BY seq LIMIT 64`.
- **What happens:** the Pi Zero 2 W has no real-time clock. Until it reaches NTP it
  runs from the last saved time, which after some days powered off is days behind.
  Events written in that window are stamped days ago, and the first write after the
  clock is corrected deletes them although they are minutes old. They sit in the
  middle of the log, so `min(seq)` does not move. A reader whose cursor falls before
  them gets no `OutdatedCursor` and loses those commits. The relay notices only
  through the next `prevData`/`since` mismatch.
- **Proof:** `tests/store-review3_clock_trim.rs`: 20 events at most two minutes old
  are trimmed, and the log runs 1..=34 with seqs 14–33 missing.
- **Smallest fix:** stamp each event with `max(now, newest event's time)`, and trim
  only from the front, stopping at the first event that is young enough, for example
  `… WHERE seq < (SELECT min(seq) FROM event WHERE time >= ?1) ORDER BY seq LIMIT 64`.

### 9. Low: opening the store breaks another process's blob upload

- **Where:** `Store::open_with` calls `blob::clear_stale` (`crates/store/src/lib.rs:138`,
  `blob.rs:151`), which deletes every `.incoming-*` file. `add_blob` ends with
  `fs::rename(&scratch.path, …)` (`blob.rs:394`).
- **What happens:** the comment says the other process's open file "stays usable",
  and that holds for writing to it. The rename then fails with ENOENT. Every CLI
  command opens the store, so running any command while `solarpds blobs` is taking in
  a large file makes the upload fail.
- **Proof:** `tests/store-review3_open_during_upload.rs` (`file: No such file or
  directory (os error 2)`).
- **Smallest fix:** remove only scratch files whose process is gone (the pid is in the
  name; check `/proc/<pid>`), or only files older than an hour.

### 10. Low: every client frame wakes every subscriber's sender and each takes the store lock; one pinging subscriber slows all HTTP traffic 30-fold

- **Where:** `crates/server/src/serve.rs:992` (`events.poke()` on every frame, which
  is `notify_all`), and the sender's `shared.app().store().next_events` (956).
- **What happens:** a 6-byte ping wakes `max_subscribers` threads, and each locks the
  store and runs a query. With 8 subscribers connected and one of them pinging as
  fast as it can, median `getLatestCommit` latency went from 0.09 ms to 3.93 ms. With
  the pinger alone it went to 0.13 ms, so the waking of the other senders is what
  costs. On a Pi Zero 2 W this costs proportionally more.
- **Proof:** `probes/ping_flood.transcript.txt` (`ping_flood_latency.py`,
  `idle_wakeups.py`).
- **Smallest fix:** poke only when the store has changed. The reader can check
  `PRAGMA data_version`, which is cheap, under the app lock before calling
  `notify_all`. Or rate-limit pokes to one per 100 ms per process.

### 11. Low: negative cursors are refused before the upgrade

- **Where:** `crates/server/src/respond.rs:894` accepts only ASCII digits.
- **What happens:** the lexicon's `cursor` is an integer with no minimum. The
  reference PDS takes `-1` as a cursor before every event and replays. Here it gets
  HTTP 400 and no WebSocket, which consumers report as a failed connection.
- **Proof:** `tests/server-review3_negative_cursor.rs`;
  `probes/cursor_edges.transcript.txt`.
- **Smallest fix:** accept a leading `-`. Such a cursor is below `oldest - 1`, so the
  existing `OutdatedCursor` path handles it, or treat it as 0.

## Tests that assert less than they seem

1. **`tests/oracles/reference-ts/firehose-oracle.mjs` (and `tools/compare-firehose.sh`)**
   - `@atproto/sync`'s `verifyProofs` puts a claim that does not match the tree in
     `unverified`, and `parseCommitAuthenticated` drops that op silently, with no
     `onError`. The oracle counts commits, not verified ops, so a commit whose op
     lies passes. `probes/oracle_blind_spot.transcript.txt`: one op's CID is
     replaced in a stored frame. indigo says "record op doesn't match MST tree
     value", while the oracle reports "7 commits with 5 operations, each checked…"
     and exits 0.
   - It never checks `prevData`, `since` or MST inversion, which is what sync 1.1
     relays check. It passes finding 6.
   - `parseCommitAuthenticated` returns early for a commit with no ops, so the
     creation commit's signature is never checked.
   - `heartbeatIntervalMs: 1000` hides finding 5.
2. **`crates/store/tests/writes.rs`, `check_commit_event`:** inverts with the core's
   own `invert`, the same MST code that chose the proof, so a shared misconception
   would pass. (indigo agrees on everything I tried; see below.) `held_has` always
   returns `true`, so `assert!(held_has(value))` checks nothing.
   `random_writes_agree_with_a_model` never updates to the same value, never empties
   the tree on purpose and never starts from an imported repo.
3. **`old_events_are_trimmed_and_numbers_never_reused`** passes without
   `AUTOINCREMENT`. Trimming never deletes the newest row, so plain rowid `max+1`
   would not reuse a number either. The property in its name is not what it tests.
4. **`writes_that_are_refused_change_nothing`** builds `untyped` and then discards it
   (`let _ = untyped;`), so the "it has no $type" refusal is never exercised at the
   store level.
5. **`crates/cli/tests/cli.rs`, `an_account_is_made_and_written_to`:** makes the
   finding-6 write (update with the same `post.json`) and asserts only that it
   succeeded.
6. **`crates/server/tests/firehose.rs`:** "A write in this process wakes the
   subscriber at once" calls `server.events.poke()` by hand. No production code
   pokes after a write (the server never writes), so this tests the test.
7. **`tools/random-commits.py`:** one op per commit, values always differ, never
   imports, never empties the repo on purpose. No test or tool writes a record that
   refers to a blob, which is how finding 2 got through.
8. **`crates/server/tests/review_refusal.rs`,
   `nothing_is_answered_after_a_refusal_that_said_close`:** failed once under the full
   `cargo test --workspace` (`assert_eq!(status, 503)`) and passed 15 of 15 alone
   (`probes/flaky.sh`). It races the 1 s `stall` timer: if more than a second passes
   under load, the stalled place can be displaced and the request is served instead
   of refused.

## Unproven worries

- **A data frame after the server's Close.** The reader sends Close, releases the
  writer lock, and only then sets `stop` and shuts the socket down. The sender can
  take the lock in that gap and send one more frame, which RFC 6455 5.5.1 forbids. I
  saw it in 0 of 100 runs (`probes/after_close.py`). Shutting the socket's write side
  down while still holding the lock after writing Close would close the gap.
- **Trimming is driven by writes, not time.** After a burst of N events, such as a
  scripted backfill, they go 64 per later write once they are 3 days old. A quiet
  account keeps the burst for N/64 writes. For scale: after 6000 single writes to a
  2650-record repo, the log was 22 MB of a 28 MB store, while records and nodes came
  to 0.36 MB. The median frame is 4.1 KB, about 8 blocks. The reference carries a
  similar covering proof, so the per-event size is not unusual.
- **A clock that runs ahead leaves revs ahead.** `Tid::next` takes
  `max(prev+1, now)`. After a forward clock glitch every later rev stays in the
  future, and indigo refuses revs more than 5 minutes ahead (`futureRevTolerance`,
  a hard error) until real time catches up. The reference PDS behaves the same.
  Refusing to write when `now` is far behind the last rev would at least say so.
- **Blob files outlive their records.** After a delete or update, the `record_blob`
  rows go but the `blob` row and file stay. The blob is no longer served
  (`a_blob_no_record_needs_is_not_served`), but it still takes disk. The reference
  removes dereferenced blobs.
- **No `#sync` (or `#account`/`#identity`) after an import.** The reference emits
  `#sync` when a migrated account is activated. Here relays learn of the move only
  from the first commit.
- **Every account's events go out.** The firehose announces events for every account
  in the store, including imported repos whose DID document points elsewhere. Relays
  check that the host matches, so this is noise rather than harm.
- **Client frame edge cases.** A data frame over 4096 bytes is closed with 1002
  rather than 1009. Invalid UTF-8 text and stray continuation frames are ignored
  rather than failing the connection. Both are harmless here.

## Checked and found sound

- **Inversion, independently (indigo, the relay's code; `probes/indigo_checks.transcript.txt`):**
  - 6000 random single CLI writes (`tools/random-commits.py`).
  - 301 commits with 27,347 ops in batches of 1–200 (indigo sorts ops before
    inverting; Solar inverts in reverse order, and the proofs cover both).
  - 600 batches over keys of MST height 0–6, so the root rises and falls and empty
    intermediate nodes come and go.
  - 1500 single CLI writes over such keys.
  - Deleting down to the empty tree, one at a time and in a single 200-op batch.
  - 198 writes to an imported 2000-record repo.
  - Unusual record keys (`a:b`, `~x`, `x.y`, 512 characters) and a long NSID.

  All of these verify, chain (`since`, `prevData`, rising rev) and sign correctly,
  with both K-256 and P-256 (low-S). The only failures are the same-value updates
  (finding 6). Full exports after each run load in indigo complete and canonical:
  rebuilt from their own entries, they have the same root.
- **Lexicon:** the reference TS consumer accepts every frame of the above (lexicon
  validation, signatures, inclusion proofs), including 200-op commits.
- **Atomicity:** 300 `solarpds write` runs killed with SIGKILL at random moments
  (138 killed mid-way) left an unbroken chain, and the records match the tree
  (`probes/kill_writes.py`).
- **Seq numbers:** strictly rising with no repeats, across CLI processes and the
  server and after trimming. `AUTOINCREMENT` is present, although its test does not
  prove it (above).
- **Cursors:** 0, newest−1, newest, newest+1 and 18 digits all behave as intended:
  `FutureCursor` comes as an error frame followed by close 1000, and an empty cursor
  means none (`probes/cursor_edges.transcript.txt`). `OutdatedCursor` is covered by
  the existing test.
- **Idle cost:** 0 context switches in 20 s with 8 subscribers connected, across 17
  threads (`probes/ping_flood.transcript.txt`).
- **Slow and stalled readers:** RSS stays flat at about 8.5 MB with 8 subscribers
  replaying 6000 events from 0 into 4 KiB receive buffers. The store lock is held
  only while a batch is read, never while sending. A reader that stops is dropped
  after about 30 s (`probes/slow_readers_memory.transcript.txt`). Writers run in
  another process and pay nothing.
- **Handshake and frames:** the RFC 6455 sample key gives the right accept value. A
  ping in the handshake's packet, a ping split over 1-byte writes, fragmented text
  with interleaved pings, and unsolicited pongs are all handled. Unmasked, reserved
  bit, unknown opcode, oversized, fragmented control and 2^63-length frames get
  close 1002. A close is echoed with 1000 (`probes/client_frames.transcript.txt`).
- **The subscriber cap:** enforced, and places are given back on disconnect.
- **`datetime`:** matches Python for 20,009 values between 1970 and 9999.
- **Limits:** `blocks ≤ 2,000,000` and `ops ≤ 200` are enforced before anything is
  written.

## Files

- `tests/`: the failing tests, one per finding except 5 and 10, whose proofs are
  transcripts. `server-review3_idle_subscribers.rs` takes about 65 s to fail; the
  others finish in under a second.
- `probes/invert-go/`: the indigo-based checker. Build with `go build` in that
  directory; it fetches `github.com/bluesky-social/indigo` from the Go proxy. Usage
  is at the top of `main.go`.
- `probes/dump-frames.py`: dumps a store's frames for the checker.
- `probes/store-probe_frames.rs`: makes the batch, tall-key, emptying and import
  stores. Drop it into `crates/store/tests/` and run with `PROBE_OUT=<dir>`.
- `probes/*.py`, `probes/*.sh`: the probes. Each `*.transcript.txt` is the output
  the README cites. `wsprobe.py` is the raw WebSocket client they share.
