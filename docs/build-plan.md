# building the pds: a first plan

> **What has become of it** (23 December 2026): steps 1 to 5 and 7 are built,
> and so are the server's part of step 6 and spaces, which the plan had left for
> later. Nothing has been on a board or met the internet. The
> [order of work](#order-of-work) says in italics what came of each step, and
> notes marked *since* say where building it changed something below. The rest
> is the plan as it was.
>
> This is the first plan for the
> software itself, written on 29 November 2026 from the
> [research report](../research/pds-anatomy-and-implementations.md) on how a PDS
> works and how the existing ones are built. Figures marked *target* are
> proposals to check against real measurements in phase 0, not promises. The
> crate names are placeholders until the project's name is settled.

The [feasibility study](feasibility.md) covers the hardware, the power budget
and the power states. This document covers the server: what goes in it, what
stays out, how it is put together, and in what order.

## decided so far

| question | decision |
| --- | --- |
| who it hosts | a handful of accounts, each created by the owner from a command line. No public sign-up, invite codes, email or moderation queue in the base |
| hardware | Linux first, on the Raspberry Pi Zero 2 W class. The protocol core is written so it does not assume an operating system, which keeps a microcontroller port realistic |
| language | Rust |
| license | MIT and Apache-2.0 together, the reader's choice of either. It is what the reference PDS and most Rust projects use. The copyright holder is atpotato, LLC |
| name | Solar PDS, as a placeholder. Crates are named `solarpds-*` and are not published |
| PLC rotation key | chosen per account. By default the box holds only the signing key and the owner keeps the rotation key elsewhere, so a stolen box cannot take the identity. An account that wants handle changes and migration to work through the standard endpoints can give the box a low-priority rotation key. *Since:* `create-account` and `move-in` keep a rotation key in the store for every `did:plc` account, and an owner who wants a say of their own [gives a recovery key](trying-it.md#the-account) that comes before it |
| other people's code | read permissively licensed implementations to learn how they work; read only the docs of the three under AGPL (Tranquil, MetalBear, ezpds); copy from none. *Since:* Tranquil has been built and run, unread, to [measure it beside this one](../research/measurements/side-by-side) |
| originality | write the atproto-specific parts ourselves. Use other implementations as test oracles, not as dependencies |

## what efficient means here

The feasibility study found that on a Pi Zero 2 W the board and its Wi-Fi set
the idle draw, and that a leaner server barely changes the watts on that board.
So the goals are not "fewer watts on the Pi". They are the properties that let
the same server run on a smaller board, sleep and wake cleanly, and never be the
reason the processor cannot rest.

| property | target (proposal) | how to measure it | nearest existing figure |
| --- | --- | --- | --- |
| wake-ups while idle | no timers in the base build. With a relay connected, one wake every 30 s per relay to answer its ping | context switches over 10 minutes with no traffic | the reference PDS: 444 in 5 minutes (measured here); Cocoon: about 2 a second (measured here) |
| idle memory | under 8 MiB with one account and one relay connected | resident set size on the Pi | reference 163 to 241 MB and Cocoon 47.9 MB (both measured here, x86-64, empty); zds "~7 MB" on a Pi 1 (one operator's README, no method given); MetalBear 12.7 MiB (its docs, on a laptop) |
| peak memory | under 64 MiB while exporting a large repo and receiving a blob at once, whatever the repo's size | resident high-water mark on the Pi with the 220,000-record test repo | zds: four concurrent 32 MB exports peak at 144 MB (its docs) |
| binary | one static file, under 6 MB stripped for 64-bit ARM | file size | Cocoon 35.6 MB arm64 (measured here); zds 13.6 MB (its docs); a Rust server with SQLite and nothing else, 1.5 to 1.8 MB (built here) |
| start-up | accepting requests within 1 s of launch on the Pi, before the clock check | time from exec to first answered request | the reference took 1.3 to 2.2 s on a fast x86-64 machine (measured here); zds reports 9 ms on a laptop |
| durable writes per commit | one transaction, one sync | count `fsync` calls per write | the reference writes to three database files per commit: the account's store, the event log and a shared copy of the head |
| writes while idle | none: no logs, counters or housekeeping written to the SD card | I/O counters over an idle hour | zds flushes telemetry every 20 s when requests were counted |
| work per write | proportional to the tree's height, not the repo's size | time and blocks read per write on repos of 2,000 and 220,000 records | Cocoon walks the whole tree twice per write; rustproto rebuilds it |
| worst cases | hard caps on concurrent exports, firehose subscribers and replays, set from a memory budget | load tests | zds caps exports at 4 and subscribers at 32 after incidents on a small host |

The 30-second floor in the first row is not ours to remove. Bluesky's relay
pings each PDS it is connected to every 30 seconds
(`indigo/cmd/relay/stream/consumer.go`), and a WebSocket has to answer. The only
way under that floor is for the always-on front door to hold the relay's socket
while the box sleeps, which is an option for later (see "front door").

## why rust, and which rust

Three reasons carry the choice. You can read and maintain it. It is the only
candidate besides C and Zig with a path to microcontrollers, and unlike those
two it checks memory safety at compile time, which matters for a network-facing
server that holds a signing key. And most of the recent PDS work is in Rust
(rsky, atproto-crates, vlpds, Tranquil, ezpds, rustproto), so there are several
independent implementations to test ours against.

To see what each candidate costs before any PDS code exists, the same tiny
server was built in each: answer one HTTP route by reading one SQLite file. It
ran on an x86-64 container, once per variant, so these are indicative floors and
not ARM numbers. Nothing here measures power. The sources, scripts and raw
results are in
[`research/measurements/idle-footprint`](../research/measurements/idle-footprint).

| | binary | memory after 1,000 requests | wake-ups in 60 s idle | in 300 s idle |
| --- | --- | --- | --- | --- |
| C, epoll, static | 0.75 MB | 0.9 MB | 0 | not run |
| Rust, plain threads, static | 1.54 MB | 1.6 MB | 0 | not run |
| Rust, tokio and axum, static, one thread | 1.92 MB | 1.9 MB | 0 | 0 (run with four worker threads) |
| Go, `net/http`, pure-Go SQLite | 9.47 MB | 13.5 MB | 2 | 91 |
| Node 22, built-in SQLite | 124 MB runtime | 53 MB | 6 | 71 |
| reference PDS 0.5.69 on Node 22, no accounts | same runtime | 163 to 241 MB | 69 | 444 |

What the table shows, stated narrowly:

- **The Rust and C servers made no system calls at all while idle**, with or
  without an async runtime. In those languages a timer is something the program
  chooses to have.
- **Go's runtime wakes by itself**, about once every three seconds over five
  minutes, for garbage collection and returning memory. A trivial Go server
  held 12 to 14 MB. Cocoon, a real Go PDS, measured 47.9 MB idle.
- **The reference PDS with no accounts** held 163 to 241 MB, took 1.3 to 2.2 s
  to answer its first request, and woke about 1.5 times a second. That matches
  the one-second poll in its source. It is a design choice, and a port that
  copied it would wake just as often in any language.
- **tokio and axum cost 0.37 MB** over plain threads in the size-tuned build and
  added no wake-ups. So the default is tokio's single-threaded runtime, and the
  HTTP layer on top of it is still to choose. *Since: chosen, and it is not
  tokio. Built both ways on the real server, the two idle the same and use
  the same memory in the static build; a thread for each connection needs
  six fewer crates and nothing but the standard library. The measurement is
  in [`research/measurements/http-layer`](../research/measurements/http-layer)
  and [server.md](server.md) says what was built.*
- **Cross-compiled for 64-bit ARM** (built, not run): Rust 1.5 to 1.8 MB, Go
  9.0 MB, C 0.8 MB.
- **Outbound HTTPS** adds about 1.0 MB with `rustls` and `ring`, or 1.8 MB with
  `rustls`'s default `aws-lc-rs`. We use `ring`.

C is the honest runner-up: about half the size of Rust here. The reasons to
pass on it are the ones above, plus one from the survey: the only C atproto
library found is AGPL, so a C build would have had no permissive code to test
against in its own language. Zig was not measured, because no compiler was
available in this session. zds shows it works on small boards. It is also
pre-1.0, with a breaking release about every five to six months and no date for
1.0.

On targets: Rust's static-musl targets for 64-bit ARM, ARMv7, ARMv6 and 64-bit
RISC-V are all Tier 2, so every Linux board in the feasibility study is covered
by the stock toolchain. The microcontroller picture is mixed. The RISC-V ESP32
chips build with stock Rust. The ESP32-S3 the study names is an Xtensa chip and
still needs Espressif's fork of the compiler. Which chip the moonshot aims at
is worth revisiting when that work is closer.

Evidence on how well AI assistants write each language is thin. In one
benchmark of real bug fixes across nine languages, Rust had the highest score
reported (58% of 43 tasks, with a model from early 2025); other benchmarks order
the languages differently, and only one small one includes Zig.

Rust does not make a server small by default. ezpds is Rust on SQLite and
averages about 470 MB of memory in production; vlpds documents over 768 MiB of
fixed cost. The existing Rust servers pull in 280 to 680 packages. What keeps
ours small is what we leave out and how the base is put together:

- **No protocol dependencies.** The repo tree, the encoding, CAR files, firehose
  frames, tokens and the OAuth logic are ours.
- **A short list of general-purpose dependencies**, chosen because writing them
  ourselves would be reckless: the RustCrypto curve and hash crates (`k256`,
  `p256`, `sha2`, `hmac`), a password hash, SQLite through `rusqlite` with
  SQLite compiled in, `rustls` for outbound HTTPS, and a small HTTP/1.1 and
  WebSocket layer.
- **A dependency budget.** The number of crates in the base build is tracked in
  CI and has to be argued up. *Target: under 60.* *Since:* the list above
  resolves to 52 crates for 64-bit ARM before a WebSocket layer or a JSON
  parser, and this plan never said who writes the JSON parser. Both will have
  to be ours, or the target moves. The core alone is 27 and has its own
  ceiling in `budgets.toml`. *Since: the JSON parser is ours, in the
  `drisl` crate, so the count did not move.*
- **One thread for the network.** A single-threaded event loop serves requests
  and the firehose. One helper thread takes the slow jobs (a full export, an
  import, hashing a large upload) so they never stall the relay's socket.
- **A size-tuned release profile**: optimise for size, link-time optimisation,
  abort on panic, strip symbols.

The existing protocol crates would not have helped with portability in any
case. The low-level ones (`cid`, `multihash`, `serde_ipld_dagcbor`, the
RustCrypto crates) build without the standard library. Every published crate
that implements the tree, commits or CAR files requires tokio.

## the shape

```
 ┌───────────────────────────────────────────────────────────────────────────┐
 │ the binary: command line (accounts, keys, import, status) and the server  │
 ├───────────────────────────────────────────────────────────────────────────┤
 │ modules, chosen at build time                                             │
 │   oauth · migrate · plc · power · read-after-write · lexicon · …          │
 ├───────────────────────────────────────────────────────────────────────────┤
 │ shell (needs an OS)                                                       │
 │   HTTP and WebSocket listener · XRPC router · outbound HTTPS ·            │
 │   SQLite store · blob files · clock · config                              │
 ├───────────────────────────────────────────────────────────────────────────┤
 │ core (no OS, no I/O, no clock)                                            │
 │   identifiers · DRISL encoding · CIDs · the tree · commits and signing ·  │
 │   CAR files · firehose frames · tokens                                    │
 └───────────────────────────────────────────────────────────────────────────┘
```

The core is the part that has to be right and the part that has to travel. It
does no I/O. It is handed blocks and returns blocks, and it is handed the time
as an argument. It reaches storage through one small trait: get a block by its
hash, put a block. That buys three things:

1. The same core can sit on SQLite on Linux today and on flash storage on an
   ESP32 later, without changing.
2. Tests can run it against a fake store that tears writes, fails syncs and
   loses power at every step.
3. Its output can be compared byte for byte with other implementations.

Placeholder crates, bottom to top:

| crate | holds | needs an OS |
| --- | --- | --- |
| `syntax` | DIDs, handles, NSIDs, record keys, timestamp IDs, AT URIs | no |
| `drisl` | the deterministic binary encoding and CID hashing | no |
| `mst` | the tree: lazy loading, insert, update, delete, proofs, the reverse check | no |
| `repo` | commits, signing and verifying, CAR reading and writing, firehose frames | no |
| `auth` | session tokens, service tokens, verifying other services' tokens | no |
| `store` | the SQLite schema and the commit transaction | yes |
| `server` | the listener, the router, the proxy, the handlers | yes |
| one per module | see "what is base and what is a module" | yes |
| the binary | the command line and `serve` | yes |

## storage

One SQLite file and one directory of blobs, so a backup is still a file copy.
Fifteen of the 18 implementations surveyed use SQLite or something built on it.

A handful of accounts share the one file, each row carrying a small account
number. The per-account files the reference uses exist to make hosting
thousands of accounts manageable; they add an open-file cache and a second
database for the event log, and with it the gap between "commit stored" and
"event stored".

Tables, as a first sketch:

| table | holds | note |
| --- | --- | --- |
| `account` | DID, handle, status, signing key, password hash, the current commit and revision | one row per account |
| `record` | collection, record key, CID, the record's bytes, the revision that wrote it | reading or listing records never touches the tree (millipds's layout) |
| `node` | tree nodes by CID, with the revision that wrote them | replaced nodes are deleted in the same transaction, so a full export is two table scans. *Since:* the key has to be the account and the CID together. Two accounts can hold the same node (every empty repo is the same node, and so is every node of a repo imported twice), and one account deleting it must not take it from the other |
| `event` | sequence number, the already-encoded firehose frame, the time | appended in the same transaction as the commit; serving the firehose is a read and a socket write |
| `blob`, `record_blob` | blob metadata and which records reference each blob | bytes are files under `blobs/<did>/<cid>` |
| `pref` | the Bluesky app's private preferences | not part of the repo |
| `session`, `app_password` | sign-in state | expired rows are deleted when the next one is created |
| `meta` | schema version, the sequence floor, secrets' fingerprints | a binary refuses a file written by a newer one |

Keeping the record's bytes in their own table means the records are the source
of truth and the tree is an index over them. A `verify` command can rebuild the
tree from the records and compare roots. That is the guard against the kind of
bug that deleted 64 records at ezpds without any read path noticing.

Settings to confirm by measurement on an SD card: write-ahead logging;
`synchronous=FULL` on the connection that commits, so an acknowledged write and
its sequence number survive a power cut; a second read-only connection for
exports, so a long export never blocks a write. *Since, 27 December 2026:* there
is no second connection. An export is read a piece at a time, so it holds up no
write, and [goes on past the writes in
between](server.md#an-export-while-the-account-writes): what they take out is set
aside for it. A snapshot would keep the write-ahead log from starting again for as
long as the slowest reader takes.

The sequence number must never go backwards, including after a restore from
backup. The store keeps a floor, the restore command raises it by a wide margin,
and the event stream spec's advice to restart "with a healthy margin above any
previous sequence number" becomes a tested behaviour, not a runbook step. *Since:*
[the clock is the margin](store.md#the-numbers-of-events). An event's number is
the time, so what is written after a restore, or in a new store, comes after what
was written before, and putting a copy back needs no command for it. There is one
all the same, `solarpds number-past`, for a clock that was once far ahead.

## one write

1. Check the token and the account. Encode the record and hash it.
2. Load only the tree nodes on the path to the key. Apply the change. Keep a
   list of every node written.
3. Run the change backwards on the new tree and confirm it arrives at the old
   root. This loads the neighbouring nodes a relay needs for its own check, and
   refuses to emit a commit that a relay could not verify. zds, pds.js, vlpds
   and millipds all ended up with this step. *Since:* the reverse run turned
   out not to load everything a commit must carry. The official fixtures also
   require the nodes leading to the records on either side of each changed
   key, which is what the reference sends. Both are done: the neighbour rule
   picks the blocks, and the reverse run is the check.
4. Refuse the write if it exceeds 200 operations or 2,000,000 bytes of blocks,
   the limits Bluesky's relay enforces.
5. Make a revision higher than the last, build the commit and sign it.
6. In one transaction: store the new nodes and records, delete the ones they
   replace, update the account's current commit, and append the encoded event.
7. Only after the transaction has committed, update anything held in memory and
   wake the firehose subscribers.
8. Reply.
9. If no relay is connected and none has been told recently, send a crawl
   request. *Since:* whether a relay is connected is not looked at, since any
   reader of the firehose may be anybody. See
   [asking relays](server.md#asking-relays).

Step 7's ordering is the lesson from Cirrus, whose relay went out of sync when
memory got ahead of disk. Step 6 being a single transaction is what rsky and
millipds do and what the reference does not.

## staying asleep

Every periodic job found in the other implementations has a replacement that
needs no timer.

| what others do on a timer | what we do |
| --- | --- |
| poll the event log for new rows (reference, rsky, rustproto: every 1 s) | the writer wakes the subscribers directly |
| sweep expired sessions and tokens | delete them when the next session is created or refreshed |
| sweep unreferenced uploads (zds: every 60 s) | sweep by age when the next upload arrives |
| trim the event log (Cocoon: hourly) | trim when appending |
| refresh cached DID documents | refresh when next used |
| rotate OAuth nonces | derive them from the clock and a stored secret, as the reference does, so there is no state to rotate. *Since:* from the time since the server started and a secret made then, so that a wrong clock does no harm |
| re-announce to relays | announce after a write or on waking |
| flush telemetry (zds: every 20 s) | no telemetry in the base; a module can add it |
| ping firehose subscribers (Cocoon, rsky: every 30 s) | answer the relay's own 30 s ping and send none, unless testing shows the tunnel drops quiet sockets |

Modules that do need a schedule share one "next wake-up" slot that can only be
moved earlier, the design pds.js uses, so the process has at most one pending
timer whatever is compiled in.

Logging goes to standard error for the system journal to handle, at a level that
is silent during normal operation. Cocoon writes a JSON line for every request;
on an SD card that is wear and power for nothing.

## front door, and where https ends

In the base, the server speaks plain HTTP on the local machine and something in
front of it provides HTTPS: Cloudflare Tunnel to start, as the feasibility study
proposes, or any reverse proxy. That keeps incoming TLS, certificates and their
renewal out of the base entirely. Outgoing HTTPS is still needed, to reach the
AppView, the PLC directory and relays, which is why `rustls` is on the
dependency list.

Three things can change this later, each as a module:

- **Incoming TLS in the binary**, for running with no proxy at all.
- **Our own tunnel client**, replacing `cloudflared`, whose memory use on a
  small board still needs measuring.
- **A front door that does more.** Repo data is signed, so the front door can
  serve cached exports, records and blobs while the box sleeps without being
  trusted with anything. It could also hold the relays' WebSocket connections
  and answer their pings, with the box pushing events to it only after a write.
  That would take the box's idle network activity down to one outbound
  connection. This is a sketch, not a design.

## what is base and what is a module

Groups A to F are from the research report: A is needed to exist on the network,
B for the Bluesky app, C for other apps, D to move the account, E only when
hosting other people, F optional or still moving.

Three presets, so that most people never choose features one by one:

| preset | contains | for |
| --- | --- | --- |
| `pico` | groups A and B: the repo, sync and the firehose, password sessions and app passwords, the proxy, preferences, blobs, service tokens | finding the floor; the smallest thing that works with the Bluesky app; the starting point for small boards |
| `base`, the default | `pico` plus `oauth`, `migrate`, `plc` and `power` | daily use on the box |
| `pico` or `base` plus chosen modules | anything below | particular needs |

Modules, with the group each comes from:

| module | what it adds | group |
| --- | --- | --- |
| `oauth` | the authorization server: metadata, PAR, PKCE, DPoP, client metadata, a sign-in and consent page, scopes | C |
| `migrate` | `importRepo`, missing-blob listing, status checks, activate and deactivate, creating an account from an existing DID | D |
| `plc` | the PLC operation endpoints, and holding a rotation key for the accounts whose owner chose that. Both paths need testing: with the key on the box, and with the owner signing from a command line | D |
| `power` | the power states, refusing writes when winding down, the wake checklist, the status endpoint | this project's own |
| `read-after-write` | patching the user's newest posts and profile edits into AppView replies | B, optional |
| `lexicon` | checking records against bundled schemas; the resolver that OAuth permission sets need | F |
| `passkeys`, `totp` | stronger sign-in | F |
| `account-page` | a page to see and revoke sessions and connected apps | F |
| `tls`, `tunnel` | see "front door" | |
| `backup`, `metrics`, `s3` | off-box copies when power is plentiful; counters; blobs in object storage | F |
| `did-web` | serving a `did:web` document for a hosted account | F |
| `signup`, `email`, `admin` | open hosting | E; may never be built |
| `spaces` | permissioned data | F; see below |

How a module plugs in: each is a crate that registers its routes, its own
tables with their own migrations, and its hooks (after a commit, at start-up,
on a power-state change) when the binary is built. Nothing loads at run time.
A route registered twice is a build error. The base never reads a module's
tables, and the first migration contains no module's schema. That last rule is
the one the reference, rsky, Cocoon and atproto-crates break for Spaces, which
is why none of them can leave it out. *Since:* there is one build, with OAuth,
moving, `did:plc`, power, lexicons and spaces all in it, and no presets. What
is left of the rule is in the store: a part that brings tables of its own has a
version of its own for them, and they are made when it is first used. Spaces are
the first to be kept so; see [the store](store.md#what-is-there).

Each preset, and each module alone on top of `pico`, is built and tested in CI.
Feature flags that are never tested together stop working together.

### spaces

Spaces enters public beta on 1 December 2026 and is the largest thing a PDS
might be asked to add: a second storage model, a new archive format, signed
responses, about 30 endpoints and outbound notifications. Nothing in public sync
or the Bluesky app depends on it today. The plan is to leave it out of the base,
keep the boundary clean so it can be a module, and watch what the first apps
need. One decision cannot wait as long: what to do with the extra `#atproto_kem`
key that every account on a reference PDS now carries, when such an account
moves onto the box.

*Since:* they are built, sooner than this had it: see [spaces](spaces.md). They
are in every build, and a store that nobody uses them in has none of their
tables. An account that moves in gets a new `#atproto_kem` key made here, as it
does a new key for its repo: see
[identity](identity.md#moving-in-and-out).

## what we write, and what we lean on

| | examples | rule |
| --- | --- | --- |
| write ourselves | identifiers, DRISL, CIDs, the tree, commits, CAR files, firehose frames, the XRPC router, tokens, the proxy, PLC operations, the OAuth server | this is the project |
| depend on | curve arithmetic and hashing, a password hash, SQLite, TLS, HTTP parsing | general-purpose, widely used, and dangerous to improvise |
| use only in tests | `atproto-repo` and `atproto-dasl` (MIT), `rsky-repo` (Apache-2.0), Bluesky's relay and verifier (MIT or Apache-2.0), vlpds's firehose checker (MIT), the official test vectors (CC0), the reference dev network, the reference OAuth client | never shipped in the binary |

None of the existing Rust crates builds without the standard library, so a
portable core could not have been assembled from them anyway.

## testing, before it touches the real network

The bugs other implementers documented are the test plan.

1. **The official vectors.** Identifier syntax, signatures (including rejecting
   high-S and DER-encoded ones), the data model, tree key heights, and the six
   commit-proof fixtures that define which blocks a commit must carry. Use the
   standalone `atproto-interop-tests` repo; the copy inside the reference
   monorepo is a subset.
2. **Random operations against a model.** Long random sequences of inserts,
   updates and deletes, checked against a plain sorted map: the root must equal
   a from-scratch rebuild, the reverse check must always return the previous
   root, and no emptied node may be left behind. ezpds and zds each found a tree
   bug in production that this would have caught.
3. **Differential tests.** The same operations through our tree and through two
   other implementations must give identical roots and identical block sets.
   Real repos (including the 220,000-record one already downloaded) must load,
   verify and re-export unchanged.
4. **Fault injection.** With storage behind a trait, kill the write at every
   step and corrupt it in every way a power cut can. After recovery the commit,
   the records and the event log must agree and no sequence number may repeat.
5. **Bluesky's own consumers, locally.** Run the relay from `indigo` in strict
   mode against a development instance, and vlpds's firehose checker, and treat
   any "failed to invert commit MST" as a failure.
6. **Real clients.** Sign in with the Bluesky app against a staging host. Drive
   the reference OAuth client library against the OAuth module. Move a test
   account from a reference PDS to ours and back inside the reference dev
   network.
7. **The hardware gates** in the table at the top, on the Pi.

One caution from ezpds: every `did:plc` created on the real directory is
permanent, and a staging host that federates is not a sandbox. Use the dev
network's local directory until milestone 3.

## order of work

This refines phases 0 to 3 of the feasibility study's roadmap. Each step is
done when its check passes, not when the code is written.

| | what | done when |
| --- | --- | --- |
| 0 | **Measure.** As the study says: a Pi Zero 2 W, a power board, a meter. Run Cocoon and zds on it as yardsticks, zds because it is the closest design and already builds for small ARM boards | a week of watt-hours logged; idle memory and wake-ups for both recorded; relays reconnect after the power is pulled |
| 1 | **The core.** `syntax`, `drisl`, `mst`, `repo`. *Built, apart from firehose frames and the `auth` crate, which move to the steps that first use them* | the official vectors, the model tests and the differential tests pass; the 220,000-record repo loads, verifies and re-exports unchanged. *Met, with one caveat: the tree agrees with the reference TypeScript implementation, run side by side and on real repos, but has not been compared with a second implementation* |
| 2 | **A read-only server.** Serve an imported repo: `describeServer`, `getRepo`, `getRecord`, `listRecords`, `getBlob`, the status calls, the handle check. Settles the HTTP layer. *Built: [the store](store.md) imports, reads and exports repos, and [the server](server.md) answers all of these, `describeRepo` and `listBlobs` too. Handles and DID documents are given by the owner from the command line, since the server makes no requests of its own yet* | standard tools read a repo from it; idle memory and wake-ups are under target on the Pi. *Half met: the reference library reads and verifies the repo, its proofs, its records and its blobs from it. Nothing has run on a Pi* |
| 3 | **Writes and the firehose.** The commit transaction, the event log, `subscribeRepos`, crawl requests, fault injection | a local strict relay and the checker accept 10,000 random commits; a throwaway account's posts arrive through a real relay. *Built. Crawl requests go out over `rustls` with `ring`, which added 8 crates and 747,520 bytes. The reference's own firehose consumer and Bluesky's relay code, the check indigo makes of each commit before taking it, have each read and verified 10,101 random commits from the server, among them posts with new images and updates that change nothing; that is the relay's check run as a program, and no running relay, local or real, has read them. A process killed in the middle of a write leaves a whole repo whose log agrees with it; a power cut has not been tried. Writes come from the command line until step 4 brings sign-in* |
| 4 | **The Bluesky app.** Sessions, app passwords, the proxy, preferences, blob upload, service tokens | a post with an image, a video upload, a custom feed and a DM all work from the official app. *Built, not yet checked: sessions with app passwords, writes, blob upload, preferences, service tokens, uploads from the video service, and requests passed on to the AppView, the chat service and feed generators. The reference's client library signs in, posts with an image, edits the profile, keeps preferences, uploads a video as the video service does, reads its timeline and direct messages through stand-ins that check every service token with the reference's verifier, and refreshes. The check itself needs the official app on a phone and an account in the PLC directory, neither of which this work has had. Records written over the network are checked against their lexicons, in agreement with the reference PDS but for [one type](server.md#records-and-their-lexicons) (`tools/compare-validation.sh`). App passwords are the only passwords: 80 random bits each, so no password hash was added. OAuth brought a second kind, made by the program too; one of a person's own choosing is not there* |
| 5 | **Identity and moving in.** `plc`, `migrate`, the command line for accounts and keys | a test account moves from a reference PDS to ours and back. *Met on this machine: `tools/compare-moving.sh` moves an account from the reference PDS to Solar PDS and back, with the reference PLC directory between them. The core makes, signs and checks `did:plc` operations, in agreement with the reference library and with five real chains; the store keeps a rotation key; accounts are made with a new `did:plc`, deactivated and activated; `move-in` and `move-out` move them. Not yet tried against a real PDS or the real directory; see [identity](identity.md)* |
| 6 | **Power.** The study's phase 2: power states, refusing writes, the wake checklist, the front door's napping reply | a week on a windowsill. *The server's part is built, not checked on a board: the store keeps the state; writes are refused with 503 and `Retry-After` while winding down and waking; thrifty takes one long answer at a time; `wind-down` checkpoints the store, `wake` runs the checklist (the clock against the newest commit, SQLite's quick check, crawl requests), `serve --waking` keeps writes closed until it has, and `/xrpc/_status` says the state and how full the battery is. What is read of a battery and a panel is kept by the hour and the day and shown to the owner, and [a helper](battery.md) reads it from an Anker power station, tried against a stand-in only; nothing acts on it. The supervisor, the e-ink screen, halting the Pi and the front door's reply are not built; see [power](power.md)* |
| 7 | **OAuth.** The study's phase 3 | signing in to atpota.to and other OAuth-only apps; the client library's conformance run passes. *Built, not yet checked with a real app: Bluesky's OAuth clients for Node, for browsers and for Go sign in, write, refresh and sign out against it on one machine, with the rest of the internet played by a stand-in. Permission sets are read and proved. Permissions for spaces came with step 8; see [oauth](oauth.md)* |
| 8 | **Spaces.** Under "later" in the plan of November | an app that keeps something in a space works the same here as on a reference PDS, whichever of the two hosts the space. *Built, not yet checked with a real app: the reference PDS and this server were asked the same things with the reference's client for spaces, in every pairing on one machine. See [spaces](spaces.md#how-it-is-checked)* |
| later | read-after-write, our own tunnel, a smarter front door, the ESP32 | |

Milestone 2 is worth having on its own: a server that only serves signed data
is close to what the front door needs while the box sleeps.

Steps 6 and 7 can swap. Power first keeps the project's point in front. OAuth
first makes the box usable with more apps sooner.

## what could go wrong

- **The relay's rules tighten.** Bluesky has said strict checking will come and
  that new hosts may be held to it first. Emitting fully valid commits from the
  first day, and running the strict relay in tests, is the defence.
- **Spaces becomes expected.** If apps people use in 2027 need it, the module
  moves up the list. It is the biggest single piece of work on the horizon.
  *Since:* it did, in December 2026. What can still go wrong is that the
  proposal changes: it is not final.
- **OAuth grows.** Granular scopes need a lexicon resolver over DNS. ezpds's
  audit shows how much real clients differ from the spec's reading.
- **The tunnel sets the floor.** `cloudflared` is a Go program, and nobody
  publishes its memory use or idle activity on a Pi. A trivial Go server held 12
  to 14 MB here and woke by itself, so the tunnel may cost more than the PDS in
  both memory and wake-ups. Phase 0 has to measure the tunnel as well as the
  server.
- **No hardware hashing on the Pi.** The Pi Zero 2 W's processor lacks the
  ARMv8 crypto extensions (one `/proc/cpuinfo` capture and one kernel
  mailing-list statement), so SHA-256 runs in software. At a few writes a
  minute that is not a problem; it does set how fast a large import can go.
- **SD cards and sync.** A durable sync per commit may be slow or wearing on
  cheap cards. Measure it before fixing the durability setting.
- **Password hashing on small memory.** Server-grade settings use 19 to 64 MiB
  per attempt. Tune for the board and allow one attempt at a time. *Since:*
  there is none. The program makes every password, too random to guess, so a
  plain hash is enough.
- **A small team writing with AI help.** ezpds, MetalBear and Alteran are built
  this way and say so. ezpds's write-up is the clearest warning: tests written
  against its own reading of the protocol let five OAuth bugs ship. Independent
  oracles are what make the tests worth trusting.
- **The clock**, as the study explains: revisions are timestamps and must only
  go up, so the core takes the time as an input and the shell refuses writes
  until the time is trusted.

## still to decide

- **The name**, for good. Solar PDS is a placeholder.
- **`did:plc` or `did:web`** for an account born on the box.
- **Whether OAuth and spaces belong in every build.** They came after the power
  work, and there is one build so far, with both in. A build for small boards
  may leave them out. What each added is in [`budgets.toml`](../budgets.toml).

Decided since: a method the server does not implement is
[passed on](server.md#passing-requests-on) to the service the request names or, if it
names none, to the AppView, as Cirrus does. Messages go to Bluesky's chat service then,
and reports to its moderation service.
