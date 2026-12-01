> **Kept as the reviewer wrote it, 1 December 2026.** A second independent
> reviewer was given the code of the fixes for the
> [first server review](../2026-12-01-server) and that review's report, and
> not the author's notes, and asked whether each finding was fixed and what
> the fixes broke. Its six new findings are fixed in commit 6180335, and
> [docs/server.md](../../../docs/server.md) says how. The files in
> [`tests/`](tests) are copied into the crates as `review_fixes.rs` and
> `review_upgrade.rs`; two of them were changed there, and say how and why.

# Review of the fixes to the HTTP server (commit d4c1083)

Reviewed: `git diff 555f5dc d4c1083 -- crates/` (serve.rs, respond.rs, store export/schema/lib,
http response.rs and the tests), read whole where changed. `docs/server.md`, `docs/targets.md`,
`budgets.toml` comments and commit messages were not read.

Headline: **seven of the nine are fixed, one (8) is fixed with a small leftover, one (2) is only
partly fixed. The fix for finding 7 brought in the most serious new problem.** The write limit
now cuts off readers that are far from stalled: a client taking a steady 30 kB/s, 14 times the
floor the limit documents, loses its export after 32 s, where the code before the fix served
it to the end. The cap of four exports means four requests nobody reads shut everyone out of
`getRepo` for 187 B/s. A connection that always has the next request part-way in still keeps
its place for ever. Smaller things: a first-version store cannot be opened while another
process writes, a stray empty line after a request blocks displacement, and the 426 has a
header slip.

Files:

- `tests/server-review_fixes.rs`: 4 tests, all fail on d4c1083. Copy to `crates/server/tests/`.
- `tests/store-review_upgrade.rs`: 1 test, fails on d4c1083. Copy to `crates/store/tests/`.
- `probes/`: the scripts behind every transcript below. `probes/transcripts/` keeps some raw
  output. `probes/*_check.rs` are two extra checks that **pass** (places do not drift; `since`
  against brute force). They are kept as evidence for "sound" below.

Run: `cargo test -p solarpds-server --test <name>` after copying (each file stands alone).

Setup for the transcripts: release binaries from d4c1083 ("new") and from 555f5dc ("old",
built from `git archive`), default `Limits`, on 127.0.0.1:26930 (new) and :26931 (old). The
store holds A (201 small records), B (400 records of 80 kB, 32 MB) and C (60 000 records of
300 B, 28 MB), written by `review_fixes.rs`. Go reverse proxies (`probes/goproxy`, plain
`httputil.ReverseProxy`) ran on :26940 → new and :26941 → old. The machine is a 4-core x86-64
under other load (load average about 3). Linux defaults here: `tcp_wmem` max 4 MiB.

---

## Proven findings

### 1. The write limit cuts off readers moving at 14 to 20 times its floor (new: the fix for finding 7)

**Severity:** breaks legitimate use. A client slower than about 50 kB/s (direct), or about
30-60 kB/s behind a Go reverse proxy on the same machine, cannot fetch a repo larger than a few
MB. It gets a chunked body with no last chunk, and so does every retry. The old code drew the
line at about half that rate.

**Where:** `crates/server/src/serve.rs:444-469` (`send`/`send_slice`: each 64 KiB slice has
`write` to be accepted, enforced with `SO_SNDTIMEO` on a blocking write), documented at
`serve.rs:46-51`.

**What happens:** Linux wakes a writer blocked on a full send buffer only once a third of the
buffer has drained (`sk_stream_write_space`: woken when free space ≥ half of what is queued). A
loopback connection's send buffer grows on its own to `tcp_wmem` max (4 MiB), and the proxy in
front is on loopback. So when the buffer is full, the server's write sleeps until about 1.3 MB
has drained, whatever the size of the slice it is writing. If that takes longer than `write`
(30 s), the write times out having moved nothing, `send_slice` returns `TimedOut`, and the
connection is dropped. 1.3 MB per 30 s is about 45 kB/s. Before, a piece got two units (60 s),
so the line was near 23 kB/s. Finding 7 was fixed for a reader that takes nothing, and the same
change halved what a reader that does take data is allowed.

**Proof:**
- Test `a_reader_well_above_the_floor_gets_the_whole_export`. With `write` = 1 s (a floor of
  64 KiB/s), the client reads at a steady 300 kB/s:
  `a client that took 1814541 bytes in 6 s at a steady 300000 B/s (4.6 times the floor of 64 KiB per 1s) got 3909863 bytes in all, then the server closed the connection, with no last chunk: the export was cut short`.
  This test also fails on 555f5dc, whose 2 s per piece is still too short. The regression shows
  with the default limits:
- `probe_steady_reader.py`, direct, default limits. The server's own socket is watched in
  `/proc/net/tcp`:
  ```
  new, 30 000 B/s (14x the floor):
  [  0.1s] taken 4096, server side ESTABLISHED, its send queue 3889370 bytes
  [ 31.7s] the server's side is now FIN_WAIT1; the client had taken 951309 bytes, never once falling behind 30000 B/s
  old, 30 000 B/s:
  [ 40.4s] taken 1212429, server side ESTABLISHED, its send queue 4143834 bytes      (refilled)
  [100.0s] still served: 3001357 bytes taken
  new, 20 000 B/s: FIN_WAIT1 at 31.6 s.   new, 45 000 B/s: FIN_WAIT1 at 57.7 s.   new, 60 000 B/s: still served at 60 s.
  ```
- End to end through the Go proxy (`probe_steady_proxy.py PROXY SERVER 30000 40 drain`): the
  client reads at 30 kB/s for 40 s and then takes the rest as fast as it comes:
  ```
  new: [ 30.3s] the server's sockets: [('FIN_WAIT1', 3778780)]
       [ 40.2s] then the proxy closed the connection after 7915565 bytes in all; ends with the last chunk: False
  old: [ 80.4s] then TimeoutError after 32076952 bytes in all; ends with the last chunk: True
  ```

**Smallest fix:** make the kernel wake the writer about once per slice. Set `SO_SNDBUF` to
about 64 KiB on each accepted socket. The kernel doubles it, so the writer wakes every ~43 KiB
drained, and each slice's deadline then measures what the doc says. This needs `socket2` (today a
dev-dependency) or `libc`. It also bounds the kernel memory an abandoned connection keeps (see
worries). Another way: on a timed-out write, ask the kernel how much it still holds
(`SIOCOUTQ`), and carry on while that falls by a slice per `write`. Add a test with a reader
that keeps up. Today's tests only try readers that take nothing.

### 2. Never-read requests at 187 B/s shut everyone out of `getRepo` (new: the export cap)

**Severity:** wastes resources (denial of the sync endpoint, which relays depend on).

**Where:** `serve.rs:586-608`, `max_exports: 4` at `serve.rs:63`.

**What happens:** a fifth export at once is refused with 503. An export keeps its place until it
ends or its reader is given up on: 30 s after the buffers fill if nothing is read (less for
finding 1's reasons). An attacker who asks again every half second takes each place as it comes
free. Before the cap an export held one of 64 places, so shutting others out of `getRepo` meant
shutting them out of everything. Now four places do it. Answers to `getRepo?since=` that are
only the commit also take a place.

**Proof:**
- `probe_export_deny.py`, through the Go proxy, 90 s:
  ```
  attacker: one never-read getRepo every 0.5s, 17205 bytes sent in 92s (187 B/s)
  a client asking for a 34 kB export every second got: {'HTTP/1.1 503 Service Unavailable': 86, 'HTTP/1.1 200 OK': 4}
  ```
- `probe_since60.py`, 60 connections polling `getRepo?since=bzzzzzzzzzzzz` (477-byte answers):
  `{'HTTP/1.1 200 OK': 184802, 'HTTP/1.1 503 Service Unavailable': 8933}`.

**Smallest fix:** when every export place is taken, do not refuse the newcomer. Give up on the
export whose writer has been blocked longest, so that a stalled reader keeps its place only
while nobody else wants it. Also, do not count an export that is only the commit
(`commit_only`) against the cap.

### 3. Every place can still be held, for 1.5 B/s each (first review's finding 2, the part not fixed)

**Severity:** wastes resources (denial of service to everyone). It needs direct access to the
listener: a reverse proxy reads whole heads and does not pipeline upstream.

**Where:** `serve.rs:379` (input left over from the last request starts the head clock, so
`place.waiting()` at `:406` is never reached), `serve.rs:24-57` (still no bound on a
connection's lifetime or number of requests).

**What happens:** a connection that sends the first byte of its next request behind each
request is never "waiting", so it is never displaced. Each request has the full head limit
(30 s) to arrive. One request per connection every 25 s keeps a place for ever.

**Proof:**
- `probe_hold.py` (transcript `probes/transcripts/hold2.log`):
  ```
  [   0.3s] A: 64 silent connections open; a 65th client gets: HTTP/1.1 200 OK              <- silent ones are fixed
  [   1.1s] B: 64 connections, each one byte into a request; a 65th client gets: HTTP/1.1 503 Service Unavailable, then ConnectionResetError
  [ 127.2s] B: round 5: 64 connections each sent 39 bytes and got a 200: 64
  [ 131.2s] B: over 130s, a 65th client asking every 2s got: {'HTTP/1.1 503 Service Unavailable, then ConnectionResetError': 51, 'HTTP/1.1 503 Service Unavailable': 14}
  [ 131.2s] B: the 64 connections sent 12544 bytes in all: 96 B/s, 1.51 B/s per place
  ```
- Test `a_connection_that_always_has_a_request_coming_cannot_keep_its_place_for_ever`:
  `for 6.16s all 120 newcomers were refused, while two connections sent 1950 bytes between them`.

**Smallest fix:** the first review's (b). Retire a connection after N requests or T minutes,
with `connection: close` on the last answer. Or let a connection whose head has been arriving
for more than about a second lose its place as a waiting one does: a proxy sends a head in one
go.

### 4. A first-version store cannot be opened, even to read, while another process writes (new, minor)

**Severity:** minor. A command or the server fails to start, once, in a narrow window.

**Where:** `crates/store/src/schema.rs:95` and `:135-151`. The upgrade takes `BEGIN IMMEDIATE`,
and rusqlite's default busy timeout is 5 s.

**What happens:** the first open of a version-1 store by this code needs the write lock. If
another process holds it for more than 5 s, `Store::open_existing` fails with "database is
locked". Two cases hold it that long: an import by the previous version, which is one
transaction, or another process of this version upgrading a large store on a slow board.
`serve`, `export`, `accounts` and `record` all fail then. Before, opening to read needed no
write lock.

**Proof:**
- Test `a_first_version_store_opens_for_reading_while_another_process_writes`:
  `gave Err(Sqlite(SqliteFailure(Error { code: DatabaseBusy, extended_code: 5 }, Some("database is locked")))) after 5.031911097s`.
- `probe_upgrade_locked.py`, a v1 store with another connection in `BEGIN IMMEDIATE` for 7 s:
  ```
  solarpds-old accounts, while another connection writes: exit 0 after 0.0s
  solarpds accounts, while another connection writes: exit 1 after 5.0s   stderr: solarpds: database: database is locked
  ```

**Smallest fix:** if the upgrade finds the store busy, open it as it is and upgrade on a later
open. Without the indexes, `since` still gives right answers, only more slowly. Or wait longer
for the lock during the upgrade.

### 5. An empty line after a request blocks displacement and draws an unasked-for 408 (minor; the displacement part is new)

**Where:** `serve.rs:379`.

**What happens:** RFC 9112 §2.2 lets a client send an empty line before a request-line. The
parser skips it, but `next` counts it as a request begun. The connection never counts as
waiting, so it cannot be displaced. After the head limit it is sent a 408 for a request it
never made, and closed. With nothing left over it would have been closed quietly after `idle`.

**Proof:** test `an_empty_line_after_a_request_is_not_the_start_of_another` (one place;
`GET ...\r\n\r\n\r\n`, then a newcomer):
`a newcomer got Some(503); the connection that sent an empty line then got "HTTP/1.1 408 Request Timeout\r\ndate: Tue,"`.

**Smallest fix:** at the top of `next`, drop leading CR/LF from `buf` before deciding whether a
request has begun.

### 6. The 426 sends `Upgrade` without listing it in `Connection` (minor)

**Where:** `serve.rs:563-581`; the reason table at `crates/http/src/response.rs:39-62` has no
426.

**What happens:** RFC 9110 §7.8 says a sender of `Upgrade` MUST also send the `upgrade`
connection option. The answer carries `connection: close` only. The status line is
`HTTP/1.1 426 ` with an empty reason phrase, which is allowed but unusual.

**Proof:** test `an_upgrade_header_is_named_in_connection`: `Upgrade is sent but Connection is "close"`.
`curl --http1.0 -i .../getRepo?did=...`:
```
HTTP/1.1 426 
date: Tue, 01 Dec 2026 02:34:14 GMT
content-type: application/json
access-control-allow-origin: *
upgrade: HTTP/1.1
content-length: 85
connection: close

{"error":"InvalidRequest","message":"A repo is sent in chunks, which needs HTTP/1.1"}
```

**Smallest fix:** answer 505 (HTTP Version Not Supported), which needs no `Upgrade`, or send
`connection: upgrade, close`. Add the reason phrase.

---

## Verdict on the first review's findings

| # | Verdict | Evidence |
|---|---|---|
| 1 `since` scans the repo | **fixed** | Review test passes. 60 connections making 19 374 `since=bzzzzzzzzzzzz` requests/s: bystander `getLatestCommit` median 4.0 ms, p90 9.9 ms, max 23.3 ms (853 ms median before). A real diff reads through the index (`since=2222222222222`, the whole 28 MB repo through it: 0.116 s against 0.057 s for a plain export, bystander max 8.3 ms). A brute-force check passes (see sound). Leftover: these answers take export places (finding 2). |
| 2 places held cheaply | **partly** | Silent connections: fixed (64 silent, a 65th gets 200; a new connection waits 10.1 s, an idle one 121.9 s). Slow export readers: capped at 4, which made `getRepo` cheap to deny (finding 2). Pipelined part-way requests: not fixed, 1.5 B/s per place (finding 3). No lifetime or request bound. Also, the first review's "1.2 kB/s reader holds an export for 7.3 hours" was measured on the client side. `probe_steady_reader.py 26931 1300 100 4096` on 555f5dc shows the server side in FIN_WAIT1 at 63 s with 2.7 MB still queued; the kernel went on trickling that out. |
| 3 a connection keeps its largest answer | **fixed** | `probe_mem.py`, 60 idle connections after one 1 122 922-byte answer each: VmRSS 46.9 MB (114.6 MB before). It does not fall when they close (46.9 MB), and repeated runs stay flat (47.0, 47.1 MB). What is left is glibc's per-thread arenas, not connections (see worries). |
| 4 empty `cursor=` | **fixed** | Review test passes. Over HTTP, `cursor=`, `reverse=`, `limit=` and all three together give the same page as leaving them out. |
| 5 HTTP/1.0 export cut short looks whole | **fixed** (by refusing) | `GET`/`HEAD` getRepo over HTTP/1.0 → 426, closed; test in serve.rs and transcript above. Consequence: an upstream that speaks HTTP/1.0 can no longer fetch any repo (worries). |
| 6 piece not from one moment | **fixed** | Review store test passes. The new `a_proof_is_read_from_one_moment` (respond.rs) **fails on 555f5dc** (I ran it there: FAILED in 0.21 s) and passes here, so it tests what it says. |
| 7 stalled reader gets 2× the limit | **fixed as stated** | The review test passes: a reader that takes nothing goes after one unit. But see finding 1: the same mechanism now cuts readers that are not stalled. |
| 8 refusal answers HEAD with a body | **fixed, small leftover** | `probe_head_refusals.py`: `HEAD /x#y` 400, 70 headers 431, after leading CRLFs 400, unfinished head 408 after 30.3 s: all with a 0-byte body (`GET` gets 73). Leftover: the accepting thread's 503 to a HEAD still has a body (`probe_head_busy.py`: `content-length: 63`). That 503 is sent before anything is read, so the server cannot know the method; the connection closes, so this is harmless. |
| 9 POST answer lost through a proxy | **fixed** | `probe_post_bodies.py`, 100 each of 300 kB, 1 MB, 5 MB through the Go proxy: new 300/300 got the 501; old 244 got the 501 and 56 got a 502. |

---

## Tests that assert less than they appear to

- `a_stalled_reader_is_let_go_within_the_write_limit`, `a_client_that_stops_reading_holds_nobody_up`
  and `exports_at_once_are_limited` all use a reader that takes nothing. No test has a reader
  that keeps up with the floor, and that is where finding 1 is.
- `a_connection_waiting_for_nothing_gives_up_its_place`: its "crowd" is 20 connections opened
  one after another and then left; 5 asks follow. Nothing keeps a request part-way in (finding
  3), and nothing floods while someone asks.
- `a_store_from_the_first_version_is_upgraded_in_place`: three openers of this version on a
  200-record store, with no writer. The upgrade takes milliseconds, so the 5 s busy timeout is
  never approached (finding 4).
- `an_export_cut_short_is_noticed_by_an_http_1_0_client` (the review copy) now returns at its
  `if !head.starts_with("HTTP/1.1 200")` line, because the answer is 426. It no longer tests a
  cut-short export at all; the 426 has its own test in serve.rs.
- The first review's `probe_slowread.py` (and any "still being served" seen from the client
  side) cannot tell a live export from the kernel draining one the server has already dropped.
  Watch the server's socket instead (`probe_steady_reader.py`).
- `an_export_since_a_revision_holds_what_was_written_after_it` is good. It does not try `since`
  past the head with mixed revisions, or TIDs with the top bit set. My brute-force check covers
  those and passes.

---

## Unproven worries

- **Kernel memory held by abandoned connections.** When the server gives up on a reader, the
  socket's send queue (3-4 MB here) stays in the kernel in FIN_WAIT1 for as long as the peer
  keeps its window open. `probe_orphans.py`, 4 readers trickling 2 kB/s: kernel TCP memory went
  from 0 to 15.3-22.6 MB, with 4 orphans after the write limit. Linux sizes `tcp_mem` at boot
  from RAM, roughly a 25-40 MB hard limit on a 512 MB board by its formula (not measured). A few
  dozen such orphans, four per 30 s, could push all TCP on the board, the tunnel included, into
  memory pressure. This was there before the change. The `SO_SNDBUF` fix for finding 1 would
  bound it to ~128 KiB per connection.
- **glibc arenas.** 47 MB stays resident after 60 one-at-a-time 1.1 MB answers, each on a new
  thread. A 64-bit 4-core board allows up to 32 arenas. A musl build behaves differently. Not
  measured on the target.
- **Displacement race.** Under a direct flood of ~270 silent connections/s (`probes/goflood`),
  1 of 2 801 fresh requests got EOF with no answer: it was displaced after its request arrived.
  A proxy cannot produce such a flood. For keep-alive connections, Go's transport and nginx
  retry idempotent requests on a reused connection that closes. Not chased further.
- **HTTP/1.0 upstreams.** An nginx with `proxy_http_version 1.0` (long its default) now gets
  426 for every `getRepo` and passes it to the client. Before, that worked, with the
  truncation risk.
- **Upgrade time on the board.** 0.08 s for 76 000 rows here. A store of millions of rows on
  an SD card could pass 5 s, and then a second process starting at the same moment fails
  (finding 4).
- Reference behaviour for `since` at or past the head (this server sends the commit block, and
  the TypeScript PDS's `repoRev > since` filter would not) is still unverified. It is not new.

---

## Checked and found sound

- **The suite:** `cargo test --workspace` passes at d4c1083, including the copied review tests
  (4 server, 2 store). Those copies differ from the first review's files only in formatting
  (diffed).
- **The places registry, by reading:**
  - `admit` runs only on the accepting thread and marks the displaced entry under the same
    lock it counts under, so `held()` never exceeds `max_connections`.
  - `admit`, `waiting()` and `busy()` all take the one mutex. A connection is displaced either
    before it marks itself busy (and then `busy()` fails, and the request just read is dropped)
    or not at all. A connection mid-request or mid-response has `waiting_since = None` and is
    never chosen.
  - A displaced thread is always between `waiting()` and `busy()`: in, or about to enter, the
    `read` that `shutdown(Both)` wakes.
  - `Place::drop` removes the entry on every exit path. That includes thread-spawn failure:
    std drops the closure.
  - `try_clone` failure gives a 503.
  - The scans run over at most 64 entries plus the displaced ones not yet gone.
- **The places registry, by test:**
  - `probes/server-places_churn_check.rs`: 12 threads for 4 s mix silent, half-request,
    pipelined, malformed and normal connections against `max_connections` 4. Afterwards
    exactly 4 busy connections fit, the 5th gets 503, and the 4 are then answered. Passed 3
    of 3 runs.
  - After floods of thousands of connections the server is back to 1 thread.
- **`since` against brute force** (`probes/store-since_brute_force_check.rs`):
  - Blocks of a 400-record repo spread over 7 revisions with many ties (0, 1, 2, head-3 …
    head).
  - `since` at each of them, head+1, `bzzzzzzzzzz22`, `bzzzzzzzzzzzz`, `jzzzzzzzzzzzz` (top
    bit) and `2222222222222`.
  - Pieces of 0, 1, 2, 7, 100, 300, 1000, 4096 and 65536 bytes all give the same file, which
    matches brute force block for block.
  - Sentinels: stored CIDs are CIDv1 (first byte 0x01 < 0xff). Collections are NSIDs checked
    at import (`RepoPath`), all ASCII < 0x7f. Resumption is by the full index key, so ties
    cannot be skipped or repeated.
- **`Store::snapshot`:**
  - No handler nests a transaction. `get_repo` only builds an `Export`, and pieces open their
    own transaction later, outside it.
  - A failing handler leaves the closure with `Err`, and dropping the `Transaction` rolls it
    back.
  - `_health` and `describeServer` now run `BEGIN`/`COMMIT` with no reads, which cannot fail.
- **A failed piece restores the `Export`:** the new `a_piece_that_fails_moves_nothing` covers
  it.
- **The schema upgrade, other cases:**
  - Concurrent openers each take `IMMEDIATE` and look again, so exactly one does the work.
  - Each step is one transaction, so no half-upgraded store can exist.
  - A newer store is refused with `NewerSchema`.
  - A new store is made at v1 and brought up through the same path.
- **Pipelining without reading** (`probe_pipe.py`): 200 000 `_health`, 5 000 `listRecords` and
  5 000 `getRepo`, never read: all dropped at the write limit, and resident memory stayed flat.
- **Memory per connection:**
  - `out` is shrunk above 16 KiB before every wait, and `buf` when empty (it is bounded by
    `max_head` + 4 KiB anyway).
  - The response is dropped before the next wait.
  - Large bodies are written from where they are, not copied.
- **32-bit, by reading only (not run on armv7):** `SLICE`/`COPY_LIMIT`/`KEEP`,
  `body.len() as u64` and the chunk arithmetic overflow nothing on a 32-bit `usize`.
- **`end_chunk`** now refuses any position but the one `begin_chunk` returned (the new test
  tries them all).

## Not done

- No Pi, no cloudflared, nginx, Caddy or HAProxy. Go's `httputil.ReverseProxy` stood in.
- Finding 1's exact rate depends on `tcp_wmem` and on the proxy's buffers. It was measured only
  on this x86 box with Linux defaults.
- No armv7/qemu run of the new tests.
