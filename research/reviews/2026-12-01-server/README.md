# Review of the HTTP server (commit 870ca7f)

> **Kept as the reviewer wrote it, 1 December 2026. Nothing in it is fixed
> yet.** An independent reviewer was given the code for the HTTP layer, the
> server and the piecewise export, and not the author's notes, and asked to
> find what was wrong and prove it. This is its report.
>
> The files in [`tests/`](tests) are the tests it wrote. Six of them fail on
> the commit reviewed, which is the point of them. They are not part of the
> build: to use one, copy it into the `tests` directory of the crate its
> name starts with, as `review.rs`. The scripts in [`probes/`](probes) made
> the transcripts. The corpus of 33,465 request heads is not kept, only
> the script that generates it (`probes/diff/gen_corpus.py`).
>
> Where the text below names `crates/.../tests/review.rs` in a test's
> location, it means the copy here.


Reviewed: `crates/http/src/*`, `crates/server/src/respond.rs`, `crates/server/src/serve.rs`,
`crates/store/src/export.rs`, `Store::accounts_page` / `Store::list_records`, and `serve` in
`crates/cli/src/main.rs`. `docs/server.md` was not read.

Headline: **no request-smuggling or desync path found, and no way found to panic, abort or
hang the process.** What I did find is about resources (one request that scans the whole repo
under the only lock; connection slots and memory that can be kept cheaply), two ways an answer
can be wrong without the client being able to tell, and a few small HTTP and limit errors.

All six new tests fail on this commit; the existing suites all still pass.

- `tests/server-review.rs` (4 failing tests)
- `tests/store-review.rs` (2 failing tests)
- `tests/http-review_differential.rs` (harness, passes; does nothing without `REVIEW_CORPUS`)
- `tests/server-review_fixtures.rs` (harness, passes; does nothing without `REVIEW_FIXTURES`)

Run: `CARGO_TARGET_DIR=/home/user/review-target cargo test -j2 --offline -p solarpds-server -p solarpds-store --test review`

Transcripts below are against the release binary (`panic=abort`) started with
`solarpds serve s.db --hostname pds.test --listen 127.0.0.1:25830`, default `Limits`, on a store holding
three imported repos: A (201 small records), B (400 records of 80 kB, 32 MB), C (60 000 records of
300 bytes, 28 MB). Probe scripts are in
`probes/` (`probe_*.py`, `raw.py`, `fuzz_params.py`, `check_car.py`, `diff/`).
Machine: 4-core x86-64, store fully in the page cache. A Pi Zero 2 W will be several times slower.

---

## Proven findings

### 1. `getRepo?since=` with nothing newer scans the whole repo in one call, holding the store's lock

**Severity:** wastes resources. The worst of these: on the target board it takes the service away from
everyone for as long as somebody keeps asking, at about 9 kB/s of requests.

**Where:** `crates/store/src/export.rs:162-239` (the node and record loops only stop when `full(out)`;
with `rev > ?` filtering every row away, nothing is ever added, so one `export_next` call runs both
table scans to the end), queries at `export.rs:21-28`; lock held for the whole call at
`crates/server/src/serve.rs:382-389`.

**What happens:** a piece ends when it has at least `target` bytes. When `since` is at or past every
block's revision the answer is the commit alone (285 bytes), but finding that out reads every node
and record row of the account, in a single call, under `Shared::app()`. Any DID works (they are
listed by `listRepos`), and `since=bzzzzzzzzzzzz` is later than any repo, so the attacker need not
know the repo's revision. Requests can be pipelined and repeated without limit; the 477-byte answers
never fill a socket buffer, so nothing slows the sender down.

**Proof:**
- Test `a_diff_with_nothing_new_does_not_read_the_whole_repo` (`crates/store/tests/review.rs`):
  `one call that returns 285 bytes took 17.7ms in a repo of 40 000 records and 480µs in one of 2 000: 36.9 times as long`.
- Transcript (`probe_since.py`, `probe_since60.py`):
  ```
  >>> GET /xrpc/com.atproto.sync.getRepo?did=did:plc:cccccccccccccccccccccccc&since=bzzzzzzzzzzzz HTTP/1.1\r\nHost: a\r\n\r\n   (119 bytes)
  <<< HTTP/1.1 200 OK ... transfer-encoding: chunked\r\n\r\n0000011d\r\n<header + commit>\r\n0\r\n\r\n   (477 bytes, 15-20 ms each)

  bystander GET /xrpc/com.atproto.sync.getLatestCommit, idle server:        median 0.1 ms
  1 connection repeating the request above:                                 median 14 ms, p90 29 ms
  4 connections:                                                            median 80 ms, max 258 ms
  60 connections (824 requests = 98 kB sent in 10.9 s):                     median 853 ms, max 1327 ms
  ```

**Smallest fix:** in `export_start`, if `since` is at or after `account.rev`, go from the header
straight to `Done` (covers "nothing new" and far-future values, three lines). For real diffs once
writes exist: bound the rows one call may examine (select `rev`, skip in Rust, advance the position
over skipped rows, return `Ok(true)` with nothing appended; the listener already drops an empty
chunk), or index `(account, rev)`. The existing `in_pieces` helper asserts every piece adds bytes
and would need loosening.

### 2. All 64 places can be held for nothing, or next to nothing

**Severity:** wastes resources (denial of service to everyone else while it lasts).

**Where:** `crates/server/src/serve.rs:48-59` (`Limits` has no lifetime or request-count bound),
`serve.rs:237-243` (a connection that has never sent a byte gets the full `idle`),
`serve.rs:333-412` (the loop never retires a connection), `serve.rs:265-268` (write allowance is a rate with no total).

**What happens:** each limit is enforced as written (see "sound" below), but nothing bounds how long
a connection lives. Three ways, cheapest first:

```
probe_slots.py, port with default limits:
[   0.3s] 64 silent connections open; a 65th client gets: HTTP/1.1 503 Service Unavailable
[ 122.4s] service came back after 122.4s of 64 connections that never sent a byte
[ 122.9s] round 1: 64 connections each sent 39 bytes; a 65th client gets: HTTP/1.1 503 Service Unavailable
[ 222.9s] round 2: ... 503
[ 322.9s] round 3: ... 503          (one 39-byte request per connection per 100 s: 25 B/s in all, for ever)

probe_slowread.py: GET getRepo for B, reading 1.3 kB/s:
still being served after 240s: 294716 bytes taken, 1228 B/s; at this rate the 32 MB export holds its place for 7.3 hours

probe_slow.py, one connection:
silent                       held 121.9s -> closed
silent 118s, then one byte   held 148.5s -> 408
head, 1 byte/s               held  30.0s -> 408
```

The listener is on 127.0.0.1, so this needs the proxy to pass it on. Idle connections belong to the
proxy, but slow readers do reach the origin through a Go proxy: with `httputil.ReverseProxy` in
front, 10 clients that asked for the 32 MB export and read nothing held 10 server threads
(`Threads: 11`) until the server's own write limit dropped them.

**Smallest fix:** (a) a shorter wait for the *first* request on a new connection than between
requests (a proxy opens a connection in order to send at once; 5-10 s instead of 120 s);
(b) retire a connection after N requests or T minutes (`connection: close` on the last answer);
(c) a floor on an export's overall progress, or a cap on concurrent exports below `max_connections`
so listings and proofs always have places.

### 3. A connection keeps the largest response it has sent for as long as it stays open

**Severity:** wastes resources. 115 MB resident for 60 idle connections on a board with 512 MB.

**Where:** `crates/server/src/serve.rs:332-334` (`out` is cleared, never shrunk) and
`crates/server/src/respond.rs:117-119` via `serve.rs:358` (the body is copied whole into `out`, so
both exist while sending).

**What happens:** a `listRecords` page may be 1 MiB plus one record. After it is sent, `out` keeps
that capacity while the thread waits up to 120 s (or for ever, with finding 2) for the next request.

**Proof (transcript, `probe_mem.py`, `/proc/<pid>/status` of the server):**
```
start:                                                             VmRSS   6752 kB  Threads 1
60 connections have each read one 1122922-byte listRecords answer and now sit idle
                                                                   VmRSS 114588 kB  Threads 62
after they close:                                                  VmRSS  31648 kB  Threads 2
```
About 1.8 MB per connection; 64 of them is about 120 MB. With larger records it scales with the
largest record's JSON (by arithmetic, not measured: a 2 MiB record of control characters is about
12 MB of JSON, held twice).

**Smallest fix:** send head and body as two writes instead of copying the body into `out`; after
each response, `if out.capacity() > 64 * 1024 { out = Vec::new() }`.

### 4. An empty `cursor=` on `listRecords` returns an empty page instead of the first page

**Severity:** misleads a client.

**Where:** `crates/server/src/respond.rs:206-211` (`Params::optional` passes `Some("")` on),
`respond.rs:439`, `crates/store/src/lib.rs:268` and `328-332` (`rkey < ''` matches nothing in the
default newest-first order).

**What happens:** 200, `{"records":[]}`, no cursor, for a collection that has records. The reference
drops an empty value before use: `decodeQueryParam` in `packages/xrpc-server/src/util.ts` on main
(fetched today) begins `if (!value) { return undefined }`, booleans are `value === 'true'`, integers
`parseInt(String(value), 10) || 0`. So there `cursor=` is the first page, `limit=` is the default 50,
`reverse=`/`reverse=1`/`reverse=TRUE` are false, `since=` and `cid=` are absent. Here the last four
are a visible 400; `cursor=` is the silent one.

**Proof:** test `an_empty_cursor_is_the_first_page` (`crates/server/tests/review.rs`). Transcript:
```
>>> GET /xrpc/com.atproto.repo.listRecords?repo=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa&collection=app.bsky.feed.post&limit=2&cursor= HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n
<<< HTTP/1.1 200 OK ... content-length: 14 ... {"records":[]}
(the same without `&cursor=`: two records and a cursor)
```

**Smallest fix:** in `Params::optional`, treat an empty value as absent
(`.map(|v| v.filter(|v| !v.is_empty()))`). `crates/server/tests/respond.rs` pins the stricter
behaviour (`"&limit="`, `"&reverse=1"`, `"&reverse=TRUE"` asserted as 400) and would change with it.

### 5. An export that fails part way looks complete to an HTTP/1.0 client

**Severity:** corrupts an answer (a short CAR delivered as a good 200). Needs `export_next` to fail
after the head has gone: today a store error, later any write to the repo.

**Where:** `crates/server/src/serve.rs:366-370` (`Length::UntilClose`), `serve.rs:382-389` (the error
path just returns, and the stream is closed in the ordinary way).

**What happens:** with chunks, the missing last chunk gives it away (covered by the existing test).
With HTTP/1.0 the body ends when the connection does, and it ends with an orderly FIN. nginx speaks
HTTP/1.0 to its upstream unless `proxy_http_version 1.1` is set, and would pass the short body on,
properly terminated.

**Proof:** test `an_export_cut_short_is_noticed_by_an_http_1_0_client`:
`the export stopped after 3639010 of 32067199 bytes and the connection then closed in good order`.

**Smallest fix:** either do not start a close-delimited export (answer HTTP/1.0 `getRepo` with an
error saying HTTP/1.1 is needed), or make a failed one end in a reset. `TcpStream::set_linger` is
still unstable on 1.97 (I compiled a check: E0658, feature `tcp_linger`), so a reset means
`socket2::SockRef::from(&stream).set_linger(Some(Duration::ZERO))`; socket2 is a dev-dependency only today.

### 6. One piece of an export is not read from one moment

**Severity:** corrupts an answer, but latent: it needs another connection to commit to the same
account during the call, and nothing in the tree writes to an existing account yet (import refuses
one that exists). In-process requests cannot do it, because of the mutex.

**Where:** `crates/store/src/export.rs:121-241`: the commit check (`:133-144`), the commit bytes
(`:151-154`), the node query (`:168`) and the record query (`:200`) are separate statements with no
transaction. The doc comment at `:101-105` says each call "reads the store as it is at that moment".
`sync_get_record` (`crates/server/src/respond.rs:369-396`) has the same shape: account, commit
bytes, tree walk and record are four reads.

**What happens:** a commit that lands between two of those statements is not noticed when the call
is the export's last (or only) piece: it returns `Ok(false)` with one repo's commit and another's blocks.

**Proof:** test `a_piece_of_an_export_is_read_from_one_moment` (`crates/store/tests/review.rs`),
a writer on a second connection swapping the account between two whole repos, one transaction each:
`after 4 good exports and 0 refused as changed, one came back Ok with the commit of one repo and 57 blocks, of which 55 belong to the other repo`.
It fails within a few dozen exports every run.

**Smallest fix:** `let tx = self.conn.unchecked_transaction()?;` around `export_step`, as
`export_repo` already does; the same around the reads of `sync_get_record`.

### 7. The write limit allows a stalled export reader twice what it says

**Severity:** minor.

**Where:** `crates/server/src/serve.rs:266-268`: `write * (1 + len / 64 KiB)`.

**What happens:** `Limits::write` is documented as the time allowed per 64 KiB. A piece of an export
is always just over 64 KiB, so it gets two units: 60 s, not 30 s, before a reader that takes nothing
is dropped, and the slowest reader never dropped moves about 1.1 kB/s. The existing
`a_client_that_stops_reading_holds_nobody_up` passes only because it waits about 1.5 s for a 0.7 s limit.

**Proof:** test `a_stalled_reader_is_let_go_within_the_write_limit`:
`a reader that took nothing held its place for 2.06s; the limit is 1s`.

**Smallest fix:** make it proportional with a floor of one unit
(`write.mul_f64((len as f64 / 65536.0).max(1.0))`), or write in slices of at most 64 KiB, each with
its own `write` deadline, which also notices a stall after one unit whatever the size.

### 8. A refusal made before routing answers `HEAD` with a body

**Severity:** minor (the connection closes afterwards, so nothing stays misframed).

**Where:** `crates/server/src/serve.rs:344-348` (`whole(.., false, false)`), reached from `:229-235` and `late()` at `:288`.

**Proof:** test `a_refused_head_request_gets_no_body`. Transcript:
```
>>> HEAD /x#y HTTP/1.1\r\nHost: a\r\n\r\n
<<< HTTP/1.1 400 Bad Request\r\n...content-length: 73\r\nconnection: close\r\n\r\n{"error":"InvalidRequest","message":"the request's target is not a path"}
```
The same with 70 header lines (431), which a Go proxy does forward.

**Smallest fix:** in the `Refuse` path, take `head_only` from the buffer: after leading CRLFs, does it start with `HEAD `.

### 9. Through a Go reverse proxy, the answer to a POST with a large body is sometimes lost

**Severity:** minor (the client gets an error either way; inside the known gap, but the "answered" half of it does not always hold).

**Where:** `crates/server/src/serve.rs:302-324`: `close_gently` reads at most 256 KiB for 2 s, then closes with input unread, which resets.

**Proof (transcript, `probe_proxy.py`, `httputil.ReverseProxy` in front):**
```
POST with a 5-byte body, 20 times:        {'501 Not Implemented': 20}
POST with a 300000-byte body, 20 times:   {'501 Not Implemented': 18, '502 Bad Gateway': 2}
POST with a 5000000-byte body, 20 times:  {'501 Not Implemented': 19, '502 Bad Gateway': 1}
```
**Smallest fix:** bound the drain by time alone, or read up to the declared `Content-Length` when it is modest.

---

## Tests that assert less than they appear to

- `crates/server/tests/serve.rs` `closed()`: `Ok(0) | Err(_)` counts a 20 s read timeout as "closed". A server that kept the connection open and silent would pass.
- `more_connections_than_there_is_room_for`: the refused client never sends a request. A real one does. (On Linux loopback 200 of 200 such clients still got the 503; the test would not notice if they stopped.)
- `a_head_request_gets_the_head_and_nothing_more` covers routed answers only, not refusals (finding 8). `an_export_overtaken_by_a_write...` covers HTTP/1.1 only (finding 5).
- `since` is only ever tested as all or nothing, in store and server tests alike, because an import stamps every block with one revision. `rev > since` over mixed revisions is untested.
- `crates/store/tests/roundtrip.rs` `in_pieces`: the comment says each piece moves "by no more than the target and one block"; only forward movement is asserted.
- `crates/server/tests/respond.rs` asserts 400 for `&limit=`, `&reverse=1`, `&reverse=TRUE` and an empty list for `cursor=%00`: these pin behaviour stricter than the reference (finding 4).
- `crates/http/tests/responses.rs`, "A place where no chunk was begun": only positions past the end are tried. `end_chunk` at a wrong position inside the buffer overwrites or truncates and returns `true`, contrary to its doc comment. Not reachable from the server.
- `damaged_requests`: the oracle `reread` reads a head the same way the parser does (lines, first colon), so it cannot catch a shared mistake. The differential harness below is an independent check.

---

## Unproven worries

- **Through Cloudflare itself.** No cloudflared, nginx, Caddy or HAProxy binary here. Go's `net/http` stood in for cloudflared and Caddy. Whether Cloudflare's edge passes a slow client's back-pressure down the tunnel (finding 2 by slow download) I could not test.
- **Resets on other kernels.** `busy()` and the `send` error path close with input unread. Linux keeps already-received data readable after a reset, so nothing was lost here; BSD-derived stacks may discard it.
- **`eprintln!` under the lock.** `internal()` prints while the store's mutex is held, and `eprintln!` panics (abort, in release) if stderr is a broken pipe. I found no client-reachable path to `internal()` on a healthy store.
- **An `Export` after an error.** `export_next` truncates `out` on failure, but the stage has already moved (header marked written, node position advanced). A caller that retried would skip blocks silently. No caller retries.
- **Reference behaviour I did not verify:** status for a query asked with POST (400 here), and whether `getRepo?since=<current rev>` includes the commit block (it does here).
- **Header values that are not UTF-8** are refused with 400 by design; a Go proxy forwards them unchanged (seen in the capture), so such a client is turned away. Probably rare.

---

## Checked and found sound

- **Parser against three others.** 33 465 tricky heads (hand-written and mutated: line endings, obs-fold, spaces round colons, `Content-Length` and `Transfer-Encoding` variants and duplicates, NUL/VT/FF/0x80+ in every position, leading junk, versions, targets), each followed by a second request, through `parse`, h11 0.16, Node 22's llhttp (strict and lenient) and Go 1.24's `net/http` server. Cases where this server would read the following bytes as a new request while the other parser takes them as body: **0** against all four. Nothing is accepted here that all three reject. Then every head Go accepts was sent through `httputil.ReverseProxy` and the 5 123 byte streams it wrote upstream were parsed here: no framing disagreement (the only differences were truncated test bodies, the non-UTF-8 header refusal and the 64-header limit).
- **32-bit:** the same corpus gives byte-identical verdicts on armv7 under qemu, and the http crate's tests pass there. The server and store suites also ran on armv7 under qemu: every existing test passes, and the same six review tests fail there.
- **Every close decision.** A request with any body, HTTP/1.0, `Connection: close`, and every refusal end the connection; a second request written behind them is never answered. Half-closed connections (after a request, mid-head, with pipelined requests) behave correctly.
- **Limits as written:** head 1 byte/s and CRLF drip both get 408 at 30.0 s; idle closes at 120 s (plus kernel timer slack); the linger is bounded at 2 s; `buf` never exceeds `max_head` + 4096.
- **Pipelining without reading:** 200 000 requests on one connection: the server stops reading when its writes block, drops the connection at the write limit, resident memory flat at 9 MB.
- **Hostile parameters:** percent-encoded NUL, invalid UTF-8, bad escapes, 15 kB values, 2 500 parameters, on every parameter of every call: 400 or a correct 200, never 500. 320 000 randomised requests against the debug build (overflow checks on): no panic. Paths and heads at 15 k and 17 k: 404 and 431.
- **`limit` and cursors:** bounds exact (0, 1, 100, 101, 1000, 1001), signs, decimals, exponents, ten digits, repeats; cursor paging in both directions; `listRepos` paging.
- **Framing of answers:** `HEAD` and HTTP/1.0 on `getRepo`, chunk sizes, last chunk, 204 without length, `OPTIONS *`, 405 with `allow`, `Expect: 100-continue`, `Upgrade: h2c` ignored.
- **CARs, read with independent code** (`check_car.py`: its own varint, CBOR and MST walk): `getRepo` blocks all hash to their CIDs and the tree reaches exactly the fixture's 201 records; 23 proofs of presence and 5 of absence from `sync.getRecord` each stand on their own blocks; `since` at the revision gives the commit alone, earlier gives the full export.
- **Lexicons** (fetched with the tool for all eight calls): parameters, defaults, limits, output shapes and error names match, apart from finding 4.
- **Arithmetic:** `Content-Length` (19 digits), `limit` (9 digits), chunk sizes, `http_date`, the `send` allowance multiplier, `usize` casts: nothing that overflows or truncates on a 32-bit word.
- **`serve` in the CLI:** read and run; nothing found.

## Not done

- No real cloudflared, nginx, Caddy or HAProxy; no real Pi. All timings are from a fast x86 box.
- `crates/syntax`, `drisl`, `mst` were exercised only through the HTTP surface, not reviewed.
- No coverage-guided fuzzing, no sanitizers, no store larger than memory or on slow storage.
- The memory worst case with maximal records, and the `Export`-after-error state, are argued, not built.
