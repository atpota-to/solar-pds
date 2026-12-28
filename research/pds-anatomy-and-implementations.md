# What a PDS does, and what ours can leave out

> Research report, 29 November 2026: how a Personal Data Server works, which parts the network needs and which it tolerates missing, and how the existing implementations compare. Put together with AI research agents that read the source of 13 implementations, the design documents of one more (vlpds), the structure and route names of another (pegasus), the documentation of three under AGPL whose source we chose not to open, the current atproto specs, and the source of Bluesky's relay and app. Code was read at the commits current on 28 November 2026. Tags in the tables say where a figure comes from: **code** (read in the source), **docs** (the project's own claim), **measured** (run here, on an x86-64 container; scripts and raw results are in [`measurements/`](measurements/)). Nothing in this report was measured on a Raspberry Pi. atproto changes month to month, so check the dates before relying on any of it.

A PDS has five jobs. It keeps one account's records in a signed tree, announces every change on a WebSocket stream, answers requests for the data, proves who the account is, and acts as the account's agent by forwarding app requests to other services with a signed token. The smallest server whose author says it federated, picopds, does the first four and a hard-coded version of the fifth in 1,554 lines of Python. It dates from 2023, and its firehose lacks fields relays now expect.

Everything else in the reference implementation serves one of four further purposes: working smoothly with the official Bluesky app, working with other apps (an OAuth server), letting the owner move the account between hosts, or hosting strangers (sign-up, invite codes, email, moderation, rate limits). A server run by its owner for a handful of accounts needs nothing from the last group.

The community list has 17 active implementations. I looked at 16 of them and two archived ones. None was designed around power draw. Every compiled server with a current feature set wakes on a short timer while nothing is happening: once a second in the reference PDS and rsky, every 3 to 10 seconds in Cocoon and atproto-crates, every 20 and 60 seconds in zds. The quietest full-featured ones are pds.js (one tick an hour) and Cirrus (one a day), both JavaScript written first for Cloudflare's platform, which unloads idle code. The ones with no timers at all are missing something relays or apps now expect. None of the Rust crates that implement the repo tree works without an operating system. Only two memory figures aim at small boards: one operator's README says zds idles at about 7 MB on a Raspberry Pi 1, with no method given, and MetalBear's 12.7 MiB was measured on a laptop. For scale, the reference PDS with no accounts held 163 to 241 MB when I ran it here.

## Who talks to a PDS

```
 apps                                PDS                                the network
 ────                                ───                                ───────────
 Bluesky app  ──── HTTPS ─────►  sessions, writes,  ── HTTPS with a ──►  AppView, chat, video,
 OAuth apps        (XRPC)        preferences,          signed token      feed generators, moderation
                                 proxy
                                    │
                                 the repo:          ── WebSocket ─────►  relays ──► AppViews, feeds,
                                 records, tree,        (the firehose)               Jetstream
                                 signed commits,
                                 blobs              ◄── HTTPS ─────────  indexers, mirrors, CDNs
                                    │                   (getRepo, getBlob, getRecord)
                                 signing key        ── HTTPS ─────────►  PLC directory, DNS,
                                                                         other PDSes
```

A few terms the rest of this report uses:

| term | meaning |
| --- | --- |
| record | one piece of data: a post, a like, a follow, a profile. Stored in a compact binary encoding (DRISL-CBOR, the spec's current name for what used to be called DAG-CBOR) |
| CID | the hash of a block of data, used as its address |
| repo | all of one account's records, arranged in a tree and signed |
| MST | Merkle Search Tree, the tree. Its shape depends only on the record keys, so two servers holding the same records build byte-identical trees |
| commit | a small signed object naming the tree's root hash and a revision (a timestamp-based ID that must only go up) |
| CAR | a file format for a bundle of blocks. A repo export is a CAR |
| firehose | the WebSocket stream (`com.atproto.sync.subscribeRepos`) on which a PDS announces each change |
| relay | a service that subscribes to many PDS firehoses and republishes one combined stream |
| AppView | a service that reads the combined stream and builds what apps display: timelines, threads, notifications, search |
| XRPC | atproto's HTTP API convention: `/xrpc/<method name>` |
| DID | the account's permanent ID. Its DID document says which PDS hosts the account and which key signs its commits |
| PLC | the directory that stores `did:plc` documents, the kind most accounts use |
| lexicon | a schema for a record type or an API method |

## The five jobs

### Keeping the repo

Each record has a key made of a collection and a record key, such as `app.bsky.feed.post/3lxyz...`. The MST maps keys to record CIDs. A commit signs the tree's root.

To get a feel for sizes I downloaded three public repos from Bluesky's hosts and parsed them. The script and its output are in [`measurements/repo-shape`](measurements/repo-shape). Three accounts are not a sample of typical users.

| account | records | export size | tree nodes | tree share of the data | tree height |
| --- | --- | --- | --- | --- | --- |
| atproto.com | 1,906 | 0.9 MB | 527 | 20% | 7 |
| bsky.app | 13,039 | 4.9 MB | 3,489 | 25% | 6 |
| pfrazee.com | 220,117 | 84 MB | 58,684 | 24% | 10 |

The median record was about 212 bytes in all three. A tree node holds about 3.7 entries on average. One write replaces the nodes on the path from the changed key to the root: 6 to 10 nodes, 2 to 3 KB in total, plus a 188-byte commit. Holding every key and CID in memory would take about 15 MB for the largest account and under 1 MB for the other two.

Images and video are blobs. They live outside the tree, are addressed by hash, and are kept only while some record references them.

### Announcing changes

Every write produces one `#commit` event on the firehose. Since the Sync 1.1 changes, an event has to carry enough for a consumer to check it without fetching anything else:

- the new commit and the new record blocks
- the tree nodes that changed, and the unchanged neighbours needed to run the operations backwards
- `prevData`, the tree root before this commit
- for each update or delete, `prev`, the record's previous CID

A consumer applies the operations in reverse and checks that it arrives at `prevData`. The spec caps an event at 2,000,000 bytes of blocks and 200 operations, and Bluesky's relay enforces both (code, `indigo/cmd/relay/relay/verify.go`).

Three other event types exist. `#identity` says the handle or DID document may have changed. `#account` says the hosting status changed (active, deactivated, taken down, deleted). `#sync` restates the current commit when a consumer might otherwise be confused, for example after an account is activated.

Events are numbered. A relay remembers the last number it saw and asks to resume from there. The number must never go backwards: a relay that reconnects with a cursor ahead of the PDS gets a `FutureCursor` error, marks the host idle and does not reconnect by itself (code, `indigo/cmd/relay/relay/slurper.go`). Cocoon and zds both carry special handling for this.

Relays learn a PDS exists when it calls `com.atproto.sync.requestCrawl` on them. Bluesky's relay marks a host offline after more than 15 failed connection attempts, which is a few minutes, and then waits for another `requestCrawl` (code). The reference PDS sends one after a write, at most every 20 minutes.

### Serving the data

Bluesky's relay calls only three things on a PDS: `describeServer` when it first hears about the host, `subscribeRepos`, and occasionally `getRepoStatus` (code, `indigo/cmd/relay`). Everything else is called by other consumers:

- Indexers and mirrors call `getRepo` for a full export. Bluesky's relay answers `getRepo` with a redirect to the PDS.
- A Bluesky service that maps collections to repos calls `listRepos` and `describeRepo`.
- AppViews and image CDNs call `getBlob`.
- Generic clients and tools call `getRecord`, `listRecords` and `describeRepo` with no login.

`getRepo` is the expensive one. ezpds reports that one indexer re-downloading a single unchanged 3.5 MB export every 2 to 3 minutes made up about 93% of its outbound traffic (docs). arroba ships a switch to turn `getRepo` off for older repos (docs).

### Proving identity

The DID document names the PDS's URL and the public half of the repo signing key. Consumers drop events from a host the DID document does not name (code, relay `account.go`).

- **`did:plc`.** The document lives in the PLC directory and is changed by signed operations. Rotation keys can sign those operations; a higher-priority key can undo a lower one's change for 72 hours. The reference PDS holds one rotation key for all its accounts and lets the user add their own above it.
- **`did:web`.** The document is a file at `https://<domain>/.well-known/did.json`. No directory is involved. The account is tied to that domain for good, and there is no recovery window.

A handle is a domain name that points at the DID, through a DNS TXT record or a file at `/.well-known/atproto-did`. A PDS that hands out handles under its own domain has to answer that path for each of them.

The PDS has to hold the repo signing key, because it signs every commit. It does not have to hold a rotation key. millipds deliberately does not: its docs say the server then "cannot make DID document updates on your behalf", and the owner signs PLC operations offline with a CLI.

### Acting as the account's agent

Apps do not talk to the AppView directly. They send every request to the PDS, which does one of two things.

For a small set of methods it answers itself: logging in, writing records, uploading blobs, and reading or writing the Bluesky app's preferences, which are private and stored on the PDS, not in the repo.

For everything else it forwards. The reference PDS has handlers for only 11 `app.bsky` methods. The rest of `app.bsky.*`, all of `chat.bsky.*` and all moderation calls go through a catch-all that picks a target (from the `atproto-proxy` request header, or the configured AppView by default), signs a short-lived token with the account's key naming the target and the method, and streams the response back (code, `packages/pds/src/pipethrough.ts`). This is why a PDS does not need to know how timelines or notifications work.

Apps prove they may act for the account in one of two ways. Legacy sessions come from `createSession` with a password or an app password and return a pair of tokens. OAuth has the PDS act as an authorization server: the app sends the user to a page on the PDS, the user approves, and the app receives tokens bound to its own key.

## One post, start to finish

This is the reference PDS's path for `createRecord`, read from its source. Other implementations differ in storage but follow the same order.

1. Check the token and that the account is active.
2. Fill in the record's type, pick a key if none was given, encode it and hash it to get its CID.
3. Read the current commit. Load the tree nodes on the path to the new key.
4. Insert the key. Collect the nodes that changed, plus the neighbours a consumer needs to reverse the operation.
5. Make a new revision ID higher than the last one, build the commit and sign it.
6. In one database transaction, store the new blocks, delete the ones they replace, and update the record index.
7. Append the event to the event log.
8. Reply to the app.
9. Send the event to every connected firehose subscriber.
10. If no crawl request has gone out in the last 20 minutes, send one to each relay.

Two details matter for a small server. In the reference, steps 6 and 7 write to two different database files and so are not atomic (code). rsky closes that gap by journaling the event in the same transaction as the commit. And step 9 in the reference is not triggered by step 7: a separate loop polls the event log, waiting up to one second between reads, forever (code, `sequencer/sequencer.ts`).

Loading a timeline is simpler. The app calls `app.bsky.feed.getTimeline` on the PDS. The PDS signs a 60-second token and forwards the request to the AppView. Then comes the one piece of app-specific cleverness in the reference: the AppView's reply includes a header saying how far it has indexed this account, and if the PDS holds newer posts or profile edits it patches them into the reply so the user sees their own latest write. This is called read-after-write.

## What is needed, and what for

There is no official list of endpoints a PDS must implement. The specs say so in several places, and the Spring 2026 roadmap acknowledges "a growing need for a protocol test suite". The working definition is whatever consumers call. The groups below are built from three kinds of evidence: what Bluesky's relay and app call (their source), what the minimal implementations chose to build, and what their authors reported breaking.

### A. Needed to exist on the network

All eight minimal implementations I compared do these, and picopds does little else.

| part | what goes wrong without it |
| --- | --- |
| a signing key, a DID document naming this host, a handle that resolves | consumers drop events from a host the DID document does not name |
| the repo engine: encoding, CIDs, the MST, signed commits, increasing revisions | nothing else works |
| `createRecord`, `putRecord`, `deleteRecord`, `repo.getRecord` | no writing or reading |
| `describeServer` | the relay's check when it first hears of the host fails, and it will not subscribe |
| `subscribeRepos` with Sync 1.1 commits, plus `#identity`, `#account` and `#sync` | the relay drops events with bad signatures, old revisions or oversized blocks. Whether it also drops events that fail the reverse check is unsettled (see below) |
| a stored event log with cursor replay and numbers that never go backwards | events during a disconnect are lost; a backwards number stops the relay reconnecting |
| `getRepo`, `getRepoStatus`, `getBlob` | indexers cannot backfill; images do not load |
| one `requestCrawl` to each relay, repeated after downtime | relays never connect, or never come back |
| HTTPS on port 443 at a plain hostname | the relay refuses other ports and IP addresses |

Every implementation after picopds also added `refreshSession`, `applyWrites`, `listRecords`, `describeRepo`, `getLatestCommit`, `listRepos` and `sync.getRecord`. The Bluesky app calls `applyWrites`, and other consumers call the rest, so treat them as part of this group.

On the unsettled point: Bluesky's last statement, from January 2026, was that strict checking was "still disabled for now". The relay code as of 25 November only logs a warning when the reverse check fails. Sampling 1,500 commits from each of Bluesky's two relays on 28 November found about 0.7% without `prevData`, all still passed along. The blog also says new hosts may be held to strict rules first. Emitting fully valid events from the first day is the safe course, and pds.js's source gives a second reason: a commit that consumers cannot verify makes each of them fetch the whole repo again.

### B. Needed for the Bluesky app to feel normal

The official app still signs in with a password and `createSession`. Its source, as of 26 November 2026, contains no OAuth code at all.

| part | what goes wrong without it | who skips it |
| --- | --- | --- |
| `createSession`, `refreshSession`, `getSession`, `deleteSession` | cannot sign in or stay signed in | nobody |
| expired tokens answered as HTTP 400 with error `ExpiredToken` | the app never refreshes and the session dies | found the hard way by millipds, Cirrus and ezpds |
| forwarding to the AppView and chat with a signed token | no timeline, notifications, search or DMs | picopds forwards 19 hand-written methods only |
| `getPreferences` and `putPreferences` stored locally | the app loses its settings, saved feeds and birth date; the AppView does not store them | nobody |
| `uploadBlob`, including when called with a service token | no images; video fails, because the video service uploads the finished file to the PDS on the user's behalf | arroba |
| `getServiceAuth`, allowing a 30-minute expiry | no video upload, no age-assurance flow | picopds, micropod, arroba |
| the server's own DID being `did:web:<hostname>` | video tokens are addressed to the wrong audience; the app derives it from the hostname | |
| `getFeed` tokens addressed to the feed generator | custom feeds may fail | zds has no special case; untested |
| `registerPush` reaching the notification service | no mobile push notifications | the reference and rsky have a dedicated handler; the others rely on the general proxy, which I did not test |
| `resolveHandle`, `updateHandle` | handle lookups and handle changes fail | picopds |
| app-password methods | the app's app-password settings screen has nothing to call; arroba answers with an empty list | millipds, Cocoon, micropod |
| read-after-write | a new post or profile edit is briefly missing from your own view | everyone except the reference, rsky, arroba, ezpds and vlpds |

Two things the app does not need, both checked in its source. It does not gate posting or messaging on a verified email when the account's host is not `bsky.social`. And age assurance needs nothing from the PDS beyond minting a token.

On read-after-write, millipds's author wrote: "things feel a little janky because you don't get to see your writes straight away" ([issue #12](https://github.com/DavidBuchanan314/millipds/issues/12)). He also called the mechanism "a bit of a kludge".

### C. Needed for other apps

Third-party apps commonly sign in through OAuth, and some offer nothing else; atpota.to is one, according to this repo's feasibility study. To support them a PDS has to be an authorization server:

- two metadata documents under `/.well-known/`
- pushed authorization requests (PAR), which the reference has required since version 0.5.62
- PKCE with S256
- DPoP, where each request is signed by the app's key, with server-issued nonces
- fetching and checking each app's client metadata document
- a sign-in and consent page
- a token endpoint with single-use rotating refresh tokens
- scope checks on every request

Scopes began as a few broad ones (`transition:generic` covers most older apps). Granular scopes and permission sets shipped during 2026. A permission set is a named bundle that the PDS resolves by looking up a lexicon over DNS and fetching a record, so supporting them means the PDS needs a lexicon resolver.

It is a large subsystem wherever it appears: 10k lines in rsky's OAuth crate, 4.9k in Cirrus's, 3.1k in Cocoon's.

I found no announced date for retiring app passwords or password sessions. The spec calls sessions "legacy", and current guides still describe them as acceptable for bots and command-line tools.

### D. Needed to own and move the account

| part | purpose | evidence it is optional |
| --- | --- | --- |
| `getRecommendedDidCredentials`, `submitPlcOperation` | moving an account in | millipds, micropod and arroba have none; millipds does it offline with a CLI |
| `requestPlcOperationSignature`, `signPlcOperation` | moving an account out. The reference emails a confirmation code first | same |
| `createAccount` with an existing DID, `importRepo`, `listMissingBlobs`, `checkAccountStatus`, `activateAccount`, `deactivateAccount` | the standard migration flow, driven by tools such as `goat` and PDS MOOver | present in Cirrus, pds.js, pegasus, Cocoon, zds, rsky and the reference |

On an owner-run box the email step can be replaced by something local, since the owner is at the machine. The standard endpoints are still worth having, because existing migration tools drive them.

One new wrinkle: since version 0.5.69 the reference gives every account a second key, a P-256 key published in the DID document as `#atproto_kem`, in preparation for Spaces. It refuses PLC operations that drop that key. A PDS that takes in a migrating account now has to decide what to do with it.

### E. Needed only when hosting other people

Open sign-up, invite codes, email confirmation and password reset by email, per-account rate limits, admin endpoints, takedowns, trust in an external moderation service, captcha, reserved-handle and slur lists, an entryway in front of many PDS hosts, Redis, S3, a cloud key service.

Every single-user implementation leaves all of these out. Cirrus's planning notes count about 32 of 70 core endpoints as necessary for a single-user server (docs). pds.js's README puts it this way: "A single-account server has nobody to administer."

### F. Optional, or still moving

- **Spaces (permissioned data).** A way to store and sync non-public data, in public beta from 1 December 2026, when the reference PDS and Bluesky's own hosts gain it. It is still a proposal, not a spec page. It asks a lot of a PDS: a second storage model with its own commit format, a new archive format, three kinds of token, signed HTTP responses, about 30 endpoints, and outbound notifications with retries. Nothing in public sync or in the Bluesky app depends on it today. In the implementations that have it, it runs to about 9k lines in Cocoon and over 30k in atproto-crates. Of the ones I could check, zds, vlpds, pds.js and Cirrus can switch it off; rsky, Cocoon and atproto-crates cannot.
- **Record validation.** The reference checks records only against the 195 lexicons compiled into it, and accepts unknown types unless the caller asks for strict checking. Cocoon and millipds validate nothing (*since:* Cocoon 0.17.1 of December does). zds checks the type and key shape for about 20 known types.
- **Passkeys and two-factor sign-in.** Present in Tranquil, zds, pds.js, Cirrus, pegasus, atproto-crates and Cocoon in various combinations. The reference has email codes only.
- **An account web page.** The reference has had one at `/account` since June 2026 for sessions, connected apps and password changes. The OAuth spec says a server "should" offer a way to view and revoke sessions.
- **Metrics, backups, S3 blob storage, hosting `did:web` documents.**

## How the implementations compare

Dates are the last commit in the copy I cloned on 28 November. Line counts exclude tests where I could separate them. dnproto (C#) is on the community list but I did not read it.

### Basics

| | language | license | accounts | lines | last commit |
| --- | --- | --- | --- | --- | --- |
| reference PDS 0.5.69 | TypeScript on Node 24 | MIT or Apache-2.0 | many | 27k, plus the shared packages it builds on | 28 Nov |
| rsky-pds 1.14.21 | Rust | Apache-2.0 | many | 94k, of which 21k generated | 27 Nov |
| Tranquil 0.9.1 | Rust | AGPL-3.0-or-later | many | source not read | 28 Nov |
| atproto-crates PDS 0.15.0 | Rust | MIT | many | 174k | 27 Nov |
| vlpds 1.5.1 | Rust | MIT | many, clustered | 115k | 27 Nov |
| ezpds 0.20.0 | Rust | AGPL-3.0-only | many, invite-only | about 148k (docs) | 27 Nov |
| rustproto 0.4.0 | Rust | MIT | one | 45k | 28 Nov |
| Cocoon 0.15 | Go | MIT | many | 28k | 21 Nov |
| zds 0.18.4 | Zig | MIT | many | 30k, plus 28k in its `zat` library | 24 Nov |
| MetalBear 0.64.1 | C23 | AGPL-3.0 | many, with a single-user switch | source not read | 25 Nov |
| pegasus | OCaml | MPL-2.0 | many | 27k | 19 Nov |
| Cirrus | TypeScript on Cloudflare Workers | MIT | one | 11k server, 4.9k OAuth, 6.3k Spaces | 28 Nov |
| pds.js | JavaScript on Node, Deno or Workers | MIT | one | 21k core | 24 Oct |
| Alteran | TypeScript on Cloudflare Workers | MIT | one | 19k | 10 Nov |
| micropod | JavaScript on Node | Apache-2.0 | one | 5.5k | 10 Nov |
| arroba | Python library | CC0 | many | 7k | 23 Nov |
| millipds (archived) | Python | MIT | a few, created by CLI | 3.6k | 9 Oct 2025 |
| picopds (archived) | Python | MIT | one, hard-coded | 1.6k | 15 Nov 2024 |

Who runs them, as far as the repos say: the reference runs Bluesky's hosts and most self-hosted servers. Blacksky runs rsky in production and appears to be moving accounts from the reference to it one at a time (inferred from its docs). Tranquil lists five public instances and is one of two community servers named in atproto.com's self-hosting guide; Cocoon is the other. zds runs its author's hosts, and its changelog says a user runs it on a Raspberry Pi 1. The rest are their authors' own instances or unstated.

### Storage and what has to run beside it

| | database | blobs | must run alongside |
| --- | --- | --- | --- |
| reference | SQLite: one file per account plus three shared | disk or S3 | a reverse proxy for TLS (the installer uses Caddy) |
| rsky-pds | SQLite in the reference's exact schema, so both can share a data directory | disk or S3 | an edge proxy for TLS |
| Tranquil | Postgres by default; its own embedded engine as an option (docs) | disk or S3 | Postgres unless the embedded engine is used; a proxy in the documented setups, though it can terminate TLS itself |
| atproto-crates | SQLite: one file per account plus one shared | inside SQLite by default | a proxy for TLS |
| vlpds | an object-store bucket (S3, R2, GCS) | the bucket | the bucket |
| ezpds | one SQLite file | disk, optional S3 mirror | Litestream for backup in production (docs) |
| rustproto | one SQLite file | in SQLite | |
| Cocoon | SQLite or Postgres, one shared database | inside SQLite in 64 KiB parts, or S3 | a proxy for TLS |
| zds | one SQLite file | disk | a proxy or tunnel for TLS |
| MetalBear | SQLite: several files per account plus shared ones (docs) | disk | a proxy for TLS; system libraries (docs) |
| pegasus | SQLite | disk or S3 | a proxy for TLS |
| Cirrus | SQLite inside one Durable Object | R2 | Cloudflare |
| pds.js | SQLite | disk, S3 or R2 | a proxy for TLS, or Cloudflare |
| Alteran | Cloudflare D1 | R2 | Cloudflare |
| micropod | libSQL (Turso, or a local file) | in the database | |
| arroba | Google Cloud Datastore, or memory | not stored; `getBlob` redirects to the original URL | the embedding app |
| millipds | one SQLite file | inside SQLite in 64 KB parts | nginx for TLS |
| picopds | one SQLite file | inside SQLite | nginx for TLS |

Fifteen of these 18 use SQLite or something built on it (D1, libSQL). The exceptions are Tranquil's Postgres default, vlpds's object store and arroba's Datastore. How the tree is stored differs more:

- **Every node as a row** (reference, rsky, atproto-crates, Cocoon, zds, Cirrus, pds.js). Simple, and a write reads only the path it touches if the tree is loaded lazily.
- **Tree nodes and records in separate tables** (millipds). Reading or listing records never touches the tree.
- **Interior nodes only, leaves rebuilt from the records** (vlpds, docs).
- **No nodes stored; the whole tree rebuilt from the records on every write** (rustproto). Simple to get right, and the cost grows with the size of the repo.

Whether old blocks are deleted when a commit replaces them also varies. The reference, Cirrus, Cocoon and millipds delete them, so a full export is a plain table scan. zds, picopds and micropod keep everything.

### Features

| | Sync 1.1 commits | app passwords | OAuth server | passkeys or 2FA | migration in and out | record validation | read-after-write | Spaces |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| reference | yes | yes | yes | email code | yes | bundled lexicons | yes | key rollout only so far |
| rsky-pds | yes | yes | yes | no | yes | type and blob limits only | yes | yes, always on |
| Tranquil (docs) | not stated | yes, scoped | yes | passkeys, TOTP | yes, with a web migrator | not described | not stated | groundwork only |
| atproto-crates | yes | yes | yes | passkeys | yes, with a wizard | full | no | yes, always on |
| vlpds (docs) | yes | yes, scoped | yes | TOTP, email, passkeys | yes, with a page | has a validator | yes | yes, behind a flag |
| ezpds (docs) | yes | yes | yes | device-key sessions | yes | some | yes | yes, the most complete |
| rustproto | yes | not determined | yes | passkeys | activate and deactivate only | not determined | not determined | yes |
| Cocoon | yes | no, by choice | yes | email code, TOTP, YubiKey | yes ("use with extreme caution", its README) | none; every write reports "valid" | no | yes, always on |
| zds | yes | yes | yes | passkeys | yes | type and key shape for about 20 types | no | yes, behind a flag |
| MetalBear (docs) | not stated | yes | yes | TOTP, passkey module | out yes, in partly | not stated | not stated | no |
| pegasus | terms present, behaviour not read | no | yes | passkeys, TOTP | yes | files exist, not read | no trace | no |
| Cirrus | yes | yes | yes | passkeys | yes | 19 bundled schemas | no | yes, behind a flag |
| pds.js | yes | yes | yes | passkeys | yes | bundled plus resolver | no | yes, optional package |
| Alteran | partly; its `#sync` body is wrong | yes | yes | no | docs describe it, code lacks it | bundled | no | no |
| micropod | no `prevData` or `prev` | no | yes | no | no | none | no | no |
| arroba | yes | no | no (scope checker only) | no | import only | via its XRPC library | yes | no |
| millipds | yes, except `#sync` | no | stub | no | no | none | no | no |
| picopds | no | no | no | no | no | none | no | no |

### Footprint and idle behaviour

This is the table closest to this project's purpose, and it has the most gaps.

*Since:* on 28 December 2026 Solar PDS and eleven others were run [side by side](measurements/side-by-side), with the same records in each and one firehose reader connected. That fills in the memory and the wake-ups for the reference, rsky, Tranquil, atproto-crates, vlpds, rustproto, Cocoon, zds, pds.js, Pegasus and millipds. Most of the versions run there are newer than these, so the figures do not have to agree.

| | what wakes it when nothing is happening (code, unless marked) | memory | binary or image |
| --- | --- | --- | --- |
| reference | an event-log query at most 1 s apart, forever; two 60 s loops for the Spaces key rollout. **444 wake-ups in 5 idle minutes** (measured) | **163 to 241 MB** idle with no accounts, on Node 22, x86-64 (measured). README recommends 1 GB for 1 to 20 users | Node 24 image; 402 locked packages; 1.3 to 2.2 s to first response (measured) |
| rsky-pds | an event-log query every 1 s; a 30 s ping per firehose subscriber | none published | none published; about 680 packages in its lockfile closure |
| Tranquil (docs) | config shows a 1 s notification-queue poll and hourly jobs | none published; its compose file caps the app at 1 GB | none published |
| atproto-crates | three 5 s loops for Spaces queues, a 60 s heartbeat, a 5 to 60 s poll per subscriber | none published | none published for the server |
| vlpds | object-store polls; measured by its author in requests per second, not CPU or memory | over 768 MiB fixed (docs) | |
| ezpds | not read | about 470 MB average in production (docs) | |
| rustproto | a 1 s poll per subscriber; a 15 s job | none published | |
| Cocoon | two 3 s cache tickers; a 10 s Spaces worker; a 30 s ping per subscriber | **47.9 MB** idle, empty database, amd64 (measured) | **38.1 MB** amd64, **35.6 MB** arm64, stripped (measured) |
| zds | a 20 s telemetry flush; a 60 s blob sweep; a 1 s poll if Spaces is on | "~7 MB" on a Raspberry Pi 1, from one operator's [setup README](https://tangled.org/chadtmiller.com/zds-pi-setup), no method given; nothing in the project's own docs | 13.6 MB with compressed debug info (docs) |
| MetalBear (docs) | a 20 s ping per subscriber | 12.7 MiB idle, 29.5 MiB peak, on an Apple laptop in Docker | 79 KB, dynamically linked against system libraries |
| Cirrus | one alarm every 24 h; the platform unloads it between requests | not applicable | not applicable |
| pds.js | one maintenance tick an hour | none published | |
| Alteran, micropod, millipds, picopds | none found | none published | |

Cocoon's idle figures were measured here over 60 seconds with no subscribers: 122 voluntary context switches, about two a second, on 7 threads. The reference was run the way its Dockerfile runs it, with an empty data directory and logging off; the machine had 16 GB of memory, and Node sizes its heap from what is available, so a 512 MB board would behave differently.

The language matters less than these numbers suggest. A Rust or C server that answers one route from one SQLite file measured 0.9 to 2.1 MB of memory here and made no system calls at all in a minute of idling; the same thing in Go held 12 to 14 MB and woke 91 times in five minutes; in Node, 53 MB and 71 times. The reference's one wake-up a second comes from its polling loop, not from Node. The [build plan](../docs/build-plan.md) has that table.

MetalBear deserves a note. It is the only project with a written small-board target (a Raspberry Pi 1B or Zero, with acceptance limits of 64 MiB idle and 128 MiB peak) and a compile-time `minimal` profile. Its own docs say no result has been measured on a real Pi yet.

## Bugs the others already paid for

Each of these is documented by the project it happened to. They read as a list of tests our build should have before it touches the real network.

1. **A tree library silently deleted records.** On 27 August 2026 an ordinary write removed 64 records from a production ezpds repo. The cause was a bug in a third-party MST crate when an inserted key landed on a higher layer of the tree. Nothing noticed, because no delete events were emitted and every read path walked the same tree. Recovery came from the retained event log. Their earlier hand-written tree had also been wrong.
2. **A lazily loaded tree sent incomplete proofs.** zds loads only the path a write touches. Undoing a delete can need a neighbouring node the forward operation never read, so some of its commits could not be reversed and Bluesky's relay logged "failed to invert commit MST" until a fix on 24 November 2026. The fix undoes and redoes each commit before sending it, which also works as a self-check.
3. **An emptied tree node was left behind.** In zds on 18 August 2026, a delete left an empty node in the tree. Six days later every write for two accounts failed.
4. **Memory got ahead of disk.** Cirrus once updated its in-memory repo before the write was durable. When storage rolled back, the next commit named a previous revision the relay had never seen, and the relay marked the repo out of sync until someone sent a crawl request by hand.
5. **Sequence numbers went backwards.** Restoring a database or recreating the event table leaves the relay holding a higher cursor than the PDS. Cocoon seeds an empty log from the wall clock to stay above it; zds has a setting to raise the floor.
6. **OAuth worked with the author's own client and little else.** ezpds's August 2026 audit lists what broke real apps: the wrong error shape for expired tokens, access tokens that were too short-lived, refresh tokens with no grace period for two simultaneous refreshes, single-use DPoP nonces, missing metadata fields, and scope matching that was strict about a `#fragment` real apps write both ways. Tranquil documents an iOS app whose sign-in still fails after consent, for reasons not yet found.
7. **One stuck connection took the CPU.** A half-closed `getRepo` connection made zds's event loop spin at 100% on a small host.

## What none of them do

These are the gaps a low-power PDS would be filling, as far as this survey found.

- **A compiled server that idles without short timers and has a current feature set.** pds.js and Cirrus get down to one tick an hour and one a day, in JavaScript. Among compiled servers the quietest is zds, at 20 and 60 seconds. The ones with no timers lack OAuth or Sync 1.1.
- **A firehose driven only by events.** Every Rust implementation polls its event log or pings on a fixed period. zds comes closest, with subscriber threads that sleep until a writer wakes them.
- **Measured power, or a documented measurement on a small ARM board.** No project publishes watts. The only on-device figure is the operator's "~7 MB" for zds on a Pi 1; MetalBear has targets but no on-device result.
- **Protocol code that runs without an operating system.** No crate in rsky, atproto-crates, vlpds or rustproto builds without the standard library. Across the wider Rust ecosystem the low-level pieces do (CIDs, the CBOR codecs, the curve and hash crates), but every published crate for the tree, commits or CAR files requires tokio.
- **A power-aware mode.** Nothing refuses writes on a low battery, drains cleanly on a signal and announces itself again on waking. MetalBear's graceful drain on shutdown is the nearest thing.
- **A base build that leaves Spaces out entirely.** The reference, rsky, Cocoon and atproto-crates all create the Spaces tables and keys for every account whether or not the feature is used.

## What I could not determine

- Whether Bluesky's relays will start dropping commits that fail the reverse check, and when. The last statement is ten months old.
- Whether a PDS without Spaces will be disadvantaged once the beta is under way. No source says so, and the absence of a statement is not proof.
- What a migrated account should do with an `#atproto_kem` key published by its old host when the new host does not implement Spaces.
- Whether `did:web` accounts work end to end with Bluesky's relay and AppView today. The code paths exist; I did not test one.
- A documented idle-memory measurement for zds, and any memory figure for rsky, Tranquil, atproto-crates or pegasus.
- How much memory and idle activity the tunnel (`cloudflared`) adds on a Pi. Nobody publishes it and I did not measure it.
- What the closed chat, video and age-assurance services require of the PDS beyond what the app's source shows.
- How relays other than Bluesky's treat small or intermittent hosts.
- pegasus's behaviour in detail, since its handler bodies were not read (MPL), and everything about Tranquil, MetalBear and ezpds that their docs do not state.

## Sources

Specs and announcements:

- [Repository](https://atproto.com/specs/repository), [Sync](https://atproto.com/specs/sync), [Event stream](https://atproto.com/specs/event-stream), [Account](https://atproto.com/specs/account), [XRPC](https://atproto.com/specs/xrpc), [OAuth](https://atproto.com/specs/oauth), [Permissions](https://atproto.com/specs/permission), [DID](https://atproto.com/specs/did), [Handle](https://atproto.com/specs/handle)
- [Relay updates for Sync 1.1](https://atproto.com/blog/relay-updates-sync-v1-1) (May 2025), [Relay rollout](https://atproto.com/blog/relay-rollout) (January 2026), [relay limits](https://bsky.network/docs/rate-limits)
- [Spaces alpha](https://atproto.com/blog/atproto-spaces-alpha) (August 2026), [Getting ready for the Spaces public beta](https://atproto.com/blog/getting-ready-for-the-spaces-public-beta) (November 2026), [proposal 0016](https://github.com/bluesky-social/proposals/tree/main/0016-permissioned-data)
- [Spring 2026 roadmap](https://atproto.com/blog/2026-spring-roadmap), [Account migration guide](https://atproto.com/guides/account-migration), [Self-hosting guide](https://atproto.com/guides/self-hosting)
- [Interop test vectors](https://github.com/bluesky-social/atproto-interop-tests)

Code read (permissive licenses):

- [bluesky-social/atproto](https://github.com/bluesky-social/atproto) (reference PDS), [bluesky-social/pds](https://github.com/bluesky-social/pds), [bluesky-social/indigo](https://github.com/bluesky-social/indigo) (relay), [bluesky-social/social-app](https://github.com/bluesky-social/social-app)
- [rsky](https://github.com/blacksky-algorithms/rsky), [atproto-crates](https://tangled.org/ngerakines.me/atproto-crates), [vlpds](https://github.com/jazware/vlpds), [rustproto](https://github.com/threddyrex/rustproto)
- [Cocoon](https://github.com/haileyok/cocoon), [zds](https://tangled.org/zat.dev/zds), [Cirrus](https://github.com/ascorbic/cirrus), [pds.js](https://tangled.org/chadtmiller.com/pds.js), [Alteran](https://github.com/alteran-social/alteran), [micropod](https://github.com/samuelgoto/micropod), [arroba](https://github.com/snarfed/arroba)
- [millipds](https://github.com/DavidBuchanan314/millipds) and [picopds](https://github.com/DavidBuchanan314/picopds), both archived
- [pegasus](https://tangled.org/futur.blue/pegasus) (MPL-2.0; structure, route names and docs only)

Documentation only (AGPL; no source files opened):

- [Tranquil PDS](https://tangled.org/tranquil.farm/tranquil-pds), [MetalBear](https://github.com/ewanc26/metalbear), [ezpds](https://github.com/malpercio-dev/ezpds)

The list of implementations came from [threddyrex/atproto-links](https://github.com/threddyrex/atproto-links).
