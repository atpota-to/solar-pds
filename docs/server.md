# the server: reading over HTTP

> **Status, 1 December 2026.** The second part of step 2 of the
> [build plan](build-plan.md). `solarpds serve` answers the calls that need
> no signing in: a repo as a CAR file, single records and listings as JSON,
> proofs, and what relays and indexers ask to see what is hosted. It cannot
> write, knows no handles and serves no blobs. It has run on x86-64 and, for
> its tests, on ARM under emulation. Nothing has asked it anything from
> outside this machine, and no board has run it.

## what is there

| | |
| --- | --- |
| [`crates/http`](../crates/http) | HTTP/1.1 with no I/O: reads the head of a request from bytes, writes the head of a response to bytes, encodes chunks, decodes query strings, formats a date. Needs no operating system |
| [`crates/server`](../crates/server) `respond` | one request in, one response out, by asking the store. No sockets |
| [`crates/server`](../crates/server) `serve` | the listener: a thread for each connection, blocking reads and writes |
| `Store::export_start`, `export_next` in [`crates/store`](../crates/store) | an export taken a piece at a time, holding nothing between pieces but its place |
| `solarpds serve <store> --hostname <name>` | starts it, on `127.0.0.1:2583` unless told otherwise |

The split is the point. Everything that decides what a request means and
what the answer is can be driven by anything that can move bytes: threads,
an event loop, a microcontroller's network stack. The listener is the only
part that knows about sockets, and it is about 400 lines.

It speaks plain HTTP and expects something in front of it to provide HTTPS,
as the plan says.

## what it answers

| call | answer |
| --- | --- |
| `com.atproto.server.describeServer` | the server's DID, `did:web:` and its host name; no handle suffixes on offer; an invitation needed, since nobody signs up here |
| `com.atproto.sync.getRepo` | the whole repo as a CAR file, sent in chunks as it is read. With `since`, the commit and what was written after that revision |
| `com.atproto.sync.getRecord` | the blocks that prove a record is in the repo, or that it is not: the commit, the tree nodes on the way, the record |
| `com.atproto.sync.getLatestCommit`, `getRepoStatus`, `listRepos` | what is hosted and at which revision. Every account is reported active; there is no way yet to make one anything else |
| `com.atproto.repo.getRecord` | one record as JSON. With `cid`, only if that is the current version |
| `com.atproto.repo.listRecords` | a page of a collection, newest first unless `reverse`, 50 at a time unless `limit` says otherwise, up to 100 |
| `/xrpc/_health`, `/` | a version; a line of text |
| `OPTIONS` anything | permission for a web page to ask |
| any other `/xrpc/` name | 501 `MethodNotImplemented` |

Errors are JSON in the shape XRPC uses, with the names the lexicons give:
`RepoNotFound`, `RecordNotFound`, `InvalidRequest`. The wording of the
messages is ours.

## what it refuses

The server sits behind a proxy, and the classic attack on that arrangement
is a request the two read differently. So the rules for a request's head are
stricter than the specification asks:

- exactly one statement of where the body ends: one `Content-Length` that
  is digits and nothing else, or `Transfer-Encoding: chunked` alone, never
  both, never twice
- every line ends in CR LF, and neither byte appears anywhere else
- no header continued onto a second line, no space before a colon
- exactly one `Host` on HTTP/1.1
- a path for a target, not a full URL
- at most 64 headers and 16 KiB of head

The head is split into method, target and headers by `httparse`, a small
and widely used crate that does only that. Which requests are acceptable is
decided here, on top of it.

Nothing served yet takes a body. A request that has one is answered and the
connection closed, since what follows it could not be told from the body.

## limits

| | default | why |
| --- | --- | --- |
| connections at once | 64 | each has a thread; one more is told 503 and closed |
| a request's head | 16 KiB, 30 s from its first byte | a request sent a byte at a time is given up on |
| a connection with no request on it | 120 s | closed without a word |
| the rate a client must take a response at | 64 KiB every 30 s | see below |
| a listing's body | about 1 MiB | a page of a hundred large records would otherwise be a hundred megabytes; the page stops early and its cursor carries on |
| a piece of an export | 64 KiB | the store is held for one piece, never while waiting on the client |

There are no timers in the process. Each wait is a blocking call with a
timeout the kernel keeps, and when nothing is asked of the server no thread
runs at all.

These limits assume the proxy in front is the only thing that connects. A
proxy keeps a few connections open and shares them among everyone it serves.
A client that could reach the port directly could take all 64 places and
hold each for two minutes at a time by doing nothing, and nothing here
would stop it. The server listens on this machine only for that reason. The review below
found that slow readers do reach through at least one kind of proxy.

## how it is checked

- **Request heads** ([`crates/http/tests`](../crates/http/tests)): what is
  accepted, a table of what is refused and with which status, heads that
  arrive a byte at a time, the size limit to the byte. Then 60,000 damaged
  requests: none may panic, and every one that is accepted is read again by
  a second, plainer reader written for the test, which must agree on the
  method, the target, every header and the body's framing.
- **Query strings, chunks and dates**: text survives encoding and decoding;
  chunks written in place read back the same; the date is checked for every
  day from 1970 to 2399 against a calendar counted one day at a time.
- **Each call** ([`crates/server/tests/respond.rs`](../crates/server/tests/respond.rs)):
  every record of a repo fetched and turned back into the bytes that were
  stored; listings followed page by page in both directions; proofs loaded
  into an empty store and checked to find the record, or its absence, from
  the signed commit with no block missing; every refusal's status and name.
- **The listener** ([`crates/server/tests/serve.rs`](../crates/server/tests/serve.rs)),
  over real sockets: requests one after another and several at once on a
  connection; a repo arriving in chunks, and to an HTTP/1.0 client without;
  `HEAD`; bad requests; requests with bodies, one of them 4 MB; a request
  that dawdles; more connections than there is room for; sixteen clients at
  once; a client that asks for a large export and reads none of it; an
  export overtaken by a write.
- **The store's cursor**: an export in pieces of any size, from one block to
  the whole file, is byte for byte the export taken at once, and each piece
  is found through the table's key (the query plans are asserted).
- All of it runs for 64-bit and 32-bit ARM under emulation as well.
- **The reference implementation as the client**
  ([`tools/compare-server.sh`](../tools/compare-server.sh)). Bluesky's own
  TypeScript library fetches a repo from the running server and verifies
  it: the export from `getRepo` as a whole signed repo, every record through
  `listRecords`, a spread of records through `sync.getRecord` as proofs,
  proofs that absent keys are absent, and the JSON from `getRecord` against
  its own rendering of the same record. CI does this with a made-up repo.
  Run by hand against six real repos, hosted on at least four different
  server implementations, it verified 341,774 records fetched and listed, 2,524
  proofs and 30 proofs of absence, and the JSON matched every time.

Not done: the answers have not been compared with another server's over
HTTP, header for header, and no app has been pointed at it. The reference
library checks the data, not the manners.

## what it costs

Measured by [`tools/measure-server.py`](../tools/measure-server.py) on the
static x86-64 build, with the made-up 20,001-record repo, and held to
ceilings in [`budgets.toml`](../budgets.toml):

| | measured | the plan's target |
| --- | --- | --- |
| resident after 200 requests, nothing connected | 1.9 MiB | 8 MiB idle |
| resident with 16 connections open | 2.1 MiB | |
| times any thread ran in 20 s idle, 16 connections open | 0 | none |
| most ever resident, after 50 whole-repo exports | 4.4 MiB | 64 MiB peak |
| growth in memory from the 5th round of exports to the 25th | 8 KiB | |
| the static binary for 64-bit ARM | 1,829,888 bytes | 6 MB |

With the largest real repo to hand (220,262 records, 84 MB), four exports at
once peaked at 4.5 MiB and took 1.3 s on loopback.

These are x86-64 figures over loopback, with SQLite's cache at its default
of 2 MiB. The board will differ, and an SD card will be far slower than
this machine's disk.

## what building it turned up

- **A write timeout does not stop a slow reader.** The first listener set
  the kernel's timeout on each write. A test client asked for a large export
  and read none of it, and was served to the end anyway: with a full buffer
  every write still moved a few bytes, so no single write ever timed out.
  The limit is now a rate, enforced across writes. The same mistake was
  waiting in the code that closes a connection politely, and is fixed there
  too.
- **The static builds were growing without limit.** They were linked by Zig,
  whose C library brings its own allocator. Under it the server's memory
  rose with every export it served: 61 MiB after 90 rounds, against a flat
  2.6 MiB with musl's own allocator and 3 MiB with glibc's. Nothing in the
  test suite would have shown it, because the tests run against glibc. The
  static builds now link the musl that comes with Rust, and a budget measures
  the growth on every change. The account is in
  [`research/measurements/http-layer`](../research/measurements/http-layer).
- **Threads, not tokio.** The plan's default was tokio's single-threaded
  runtime. Built both ways and measured, the two idle identically (no
  wake-ups) and, in the static build, use the same memory. Threads are 84 KB
  and six crates smaller; tokio takes a new connection 0.13 ms sooner. The
  listener is the thread one. The same write-up has the numbers and says
  what would change the choice.
- **Taking an export in pieces costs time.** Finding the place again for
  each piece made the command-line export take 0.61 s with 4 KiB pieces
  against 0.29 s in one pass, and holding a 64 KiB piece raised its heap
  from 193 KB to 330 KB, which the budget caught. So there are two paths:
  one pass for a caller that takes it all, pieces for a connection that may
  stall. A test holds them to the same bytes.
- **A host name with a port is a different DID.** `did:web:pds.test:2583`
  is valid and means a path, not a port. The host name has to be a plain
  domain name, and anything else is refused at start.

## not done

- **Handles.** `repo=` takes a DID only. The store does not hold handles,
  so `describeRepo` and the handle check at `/.well-known/atproto-did` are
  not here.
- **Blobs.** `getBlob` and `listBlobs`.
- **Anything that changes with a write.** An export in progress stops if
  the repo's head changes under it, and the client sees a body with no
  final chunk. That is correct and crude. When writes exist, a long export
  will want a snapshot of its own.
- **Request bodies.** There is no reader for them yet, chunked or otherwise.
- **Stopping cleanly.** The process ends when it is killed. With nothing
  written, nothing is lost by that.
- **Account status.** Nothing is ever reported as taken down, suspended or
  deactivated.
## what an independent review found

A reviewer was given the code and not these notes, and asked to find what
was wrong and prove it. Its report, the tests it wrote and the scripts it
used are in
[`research/reviews/2026-12-01-server`](../research/reviews/2026-12-01-server).
**None of this is fixed yet.**

What held: it found no request the server and a proxy would frame
differently, after putting 33,465 awkward request heads through this parser
and through three others (h11, Node's, Go's), and no way to make the process
panic, abort or hang. 320,000 random requests produced no panic and no 5xx.

What did not, most serious first:

1. **`getRepo?since=` with nothing newer reads the whole repo in one call,
   holding the store.** A 119-byte request costs a full scan and returns 477
   bytes. Sixty connections repeating it took another client's
   `getLatestCommit` from 0.1 ms to a median of 853 ms.
2. **All 64 places can be held for next to nothing.** Each limit holds as
   written, but nothing bounds how long a connection lives: 64 silent
   connections lock everyone out for two minutes, one small request per
   connection every 100 s holds them for ever, and a reader taking 1.2 kB/s
   keeps an export's place for hours.
3. **A connection keeps its largest response buffer while it stays open.**
   Sixty idle connections after one 1.1 MB listing each: 115 MB resident.
4. **An empty `cursor=` on `listRecords` gives an empty page**, not the first
   one. The reference treats an empty parameter as absent; here `limit=`,
   `reverse=`, `since=` and `cid=` are a 400, and `cursor=` is silently wrong.
5. **An export that fails part way looks complete to an HTTP/1.0 client**,
   because the connection then closes in good order. nginx speaks HTTP/1.0 to
   what is behind it unless told otherwise.
6. **One piece of an export is not read from one moment.** The check that
   the repo has not changed and the reads that follow are separate
   statements. Nothing can write to an existing account yet, so this is
   waiting for the write path.
7. **The write limit allows a stalled reader twice what it says**: 60 s, not
   30 s.
8. **A request refused before routing gets a body even if it was `HEAD`.**
9. **Behind a Go reverse proxy, the answer to a refused POST with a large
   body is sometimes lost** and the client sees a 502.

It also lists eight places where the tests assert less than they seem to.
The first is that the helper deciding whether a connection has closed
counts a read that timed out as closed.
