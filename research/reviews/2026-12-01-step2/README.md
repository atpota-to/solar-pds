> **Kept as the reviewer wrote it, 1 December 2026.** An independent
> reviewer was given the code added for handles, `describeRepo`, the handle
> check, blobs and the JSON reader, and not the author's notes, and asked to
> find what was wrong and prove it. What was done about each finding is in
> [docs/server.md](../../../docs/server.md). The files in [`tests/`](tests)
> are copied into the crates, each as the part of its name after the crate.

# Review of 73cf0a3 (blobs, handles, DID documents, JSON reader), at 451a228

Scope: `git diff 06ef67a 73cf0a3 -- crates/ tools/repocheck tests/oracles`, reviewed
at 451a228. I read only code and diffs. I did not read `docs/`, `budgets.toml`,
`research/` or any commit message. For comparison I used `npm pack @atproto/pds@0.6.0`,
`@atproto/xrpc-server`, `@atproto/common-web`, `@atproto/identity`, and the
interop vectors in `tests/vectors/`.

`cargo test --workspace` passes at 451a228. Every finding below has a failing test in
`tests/` (named `<crate>-<name>.rs`, to be dropped into `crates/<crate>/tests/<name>.rs`)
or a transcript in `probes/`. For findings 4 and 5 I applied the smallest fix
locally and the failing tests passed, then I reverted it.

## Proven findings, most serious first

### 1. Medium: four slow export readers make every image over 64 KiB return 503

**Where:** `crates/server/src/serve.rs`, `Body::Blob` arm: `*size <= SLICE` decides
whether a place is needed, and blobs take places from the same `max_streams` (4) pool
as repo exports.

**What happens:** before this change, only exports used the four places. Now every
blob over 64 KiB needs one too, which covers most images. A place is held for as long
as the client reads, provided it drains about one socket send buffer every 30 s (on
this machine, about 50 KB/s). An export of any real repo is larger than the kernel
buffers, and so is a long video. Four unauthenticated clients that read
`com.atproto.sync.getRepo` slowly therefore get every other request for an image over
64 KiB refused with 503 for as long as they keep reading. A fast client would have
received that image in one write of a few milliseconds. A blob that fits in the socket
buffer gives its place back at once (run 3 of the transcript), so the readers have to
use exports or large blobs. Either works, and exports exist on every PDS.

**Proof:**
- `tests/server-review_image_starved.rs`: four stalled `getRepo` readers, then a 200 KB
  image. Result: `"HTTP/1.1 503 Service Unavailable"`, where the test expects `200 OK`.
- `probes/slow_readers.py` and `probes/slow_readers.transcript.txt`, using the release
  binary and the default limits.
  - Run 4: four `getRepo` readers at 256 KiB per 5 s each. The 200 KB image got 503 at
    every sample for 60 s, and 200 again once the readers left.
  - Run 1: the same readers on a 30 MB blob kept the places for the whole 100 s run.
    Each reader would take about 10 minutes to finish and can then ask again.

**Smallest fix:** stop images from depending on exports:
- give blobs their own pool, or raise the threshold well above 64 KiB (Bluesky images
  are capped at 1 MB); or
- better, send a blob's first slices without a place and take one only after a write
  has actually blocked, so that only slow readers count against the cap.

### 2. Medium: blob references escape import's disk bound (34x what was sent)

**Where:** `crates/store/src/import.rs`. `stored` counts node and record bytes against
the `2 x sent + 1 MiB` allowance (`TooMuchRepetition`). `crate::blob::note_references`
then inserts a `record_blob` row for every reference, and those rows are never counted.

**What happens:** each reference costs about 75 bytes in a record. Its row repeats the
record's collection (up to 317 bytes) and record key (up to 512 bytes) twice: once in
the `WITHOUT ROWID` table and once in `record_blob_by_record`. A repo whose records are
lists of references at long paths therefore grows the store many times past the bound
that import promises: "what is stored may not pass twice what was sent".

**Proof:** `tests/store-review_amplification.rs` uses four records of 20,000 distinct
references each, at the longest valid path:
- `$type blob`: a 5,844,129-byte CAR grew the store by 199,397,376 bytes (34.1x), against
  an allowance of 13,785,410.
- Control, the same records with `$type blox`: grew by 5,853,184 bytes (1.0x), and the
  test passes.

**Smallest fix:** have `note_references` return what it wrote (number of rows times
`(cid + collection + rkey + mime)`, doubled for the index) and add that to `stored`.
Alternatively, key `record_blob` by a record id instead of repeating collection and
record key.

### 3. Medium (latent): `from_json` uses about 95 times its input in memory

**Where:** `crates/drisl/src/from_json.rs`. Objects become `BTreeMap<Key, Value>`, and
the module says only "the caller limits the size of the input".

**What happens:** a one-key object `{"":0}` (7 bytes) costs a B-tree leaf of 11
`(Key, Value)` slots, about 640 bytes.
- At the reference PDS's JSON body limit (150 KB), one request reaches a peak of about
  14 MB.
- At a 1 MB limit, about 100 MB. On a 512 MB Pi Zero 2 W that is a handful of
  concurrent writes, with 64 connections allowed.

Today the only caller is `solarpds identity`, which caps input at 64 KiB (about 6 MB),
so this matters when the parser starts reading records sent over HTTP.

**Proof:** `tests/drisl-review_memory.rs` measures peak RSS, resetting the peak through
`/proc/self/clear_refs` just before parsing. A 1 MiB `{"a":[{"":0},...]}` peaks at
100,573,184 bytes (95.9x), and the test fails at its 16x bound. Other shapes are in
`probes/json_memory.transcript.txt`:
- `{"":[]}`: 84x
- two-key objects: 52x
- integers: 16x

**Smallest fix:** cap the number of values or objects per parse with a limit the caller
passes, and state the multiplier. Holding maps as a sorted `Vec<(Key, Value)>` during
parsing would bring the worst case down to roughly 10–16x.

### 4. Low (latent; gives a silently wrong value): numbers of 1 MB or more are misread

**Where:** `from_json.rs` `number()`: `exponent = (exponent * 10 + d).min(1_000_000)`.
The comment calls this "a bound well past anything that could give a 64-bit integer".
It is not, because the number of digits is unbounded and offsets the exponent.

**What happens:**
- `"0." + 999,999 zeros + "5e1000001"` (value 50) parses as `Int(5)`.
- `"1" + 1,000,001 zeros + "e-1000002"` (value 0.1) parses as `Int(10)` when it should
  be refused as `NotAnInteger`.

The parser does not refuse these inputs; it returns a wrong number, and in a record
that number would be signed into the repo. It needs about 1 MB of input, so today's
callers (64 KiB) and the reference's 150 KB body limit do not reach it.

**Proof:** `tests/drisl-review_exponent.rs` has 3 failing tests, for example
`left: Ok(Int(5)) right: Ok(Int(50))` and `left: Ok(Int(10)) right: Err(NotAnInteger)`.

**Smallest fix:** `.min(1 << 40)`, or any bound above the input length plus 20. With
that one change, these 3 tests and the existing `from_json` tests pass.

### 5. Low: a 503 that says `connection: close` keeps the connection open and answers the next request

**Where:** `serve.rs`, `Body::Blob` arm. When no place is free it runs
`send_refusal(...)?; continue;`. The `continue` skips the
`if !keep_alive { close_gently(..); return }` at the bottom of the loop. The export arm
falls through to that check; the blob arm does not.

**What happens:** a request with `Connection: close`, or HTTP/1.0 without keep-alive,
gets `503` with `connection: close`, and then the socket stays open. A request
pipelined behind it is served, which HTTP/1.1 forbids after `close`. The thread holds
the connection until the 120 s idle timeout or until it is evicted.

**Proof:** `tests/server-review_refusal.rs`, three failing tests:
- the connection is not closed within 5 s;
- the pipelined `getLatestCommit` gets `Some((200, None))`;
- HTTP/1.0 behaves the same.

**Smallest fix:** in that branch, before `continue`, add
`if !keep_alive { close_gently(&mut stream); return Ok(()); }`. With it, all three
tests pass.

### 6. Low: a damaged blob file is never repaired by taking the blob in again

**Where:** `crates/store/src/blob.rs` `add_blob`:
`if self.blob(account, &cid)?.is_some() && info.path.exists() { return Ok(AlreadyHere) }`.

**What happens:** the file's length and content are not checked. If a blob file is cut
short or corrupted on disk, running `solarpds blobs` again prints "was already here".
getBlob keeps sending a body shorter than its `Content-Length`. The only way out is to
delete the file by hand.

**Proof:** `tests/store-review_blob_repair.rs`. After truncating the file to 1,000
bytes, `add_blob` returns `AlreadyHere` and the file is still 1,000 bytes while the
store says 300,000.

**Smallest fix:** also require `fs::metadata(&info.path)?.len() == size`. Or skip the
early return altogether and rename the scratch file, which has just been hashed, over
the old one.

### 7. Low: an interrupted `add_blob` leaves its scratch file forever

**Where:** `blob.rs`. `Scratch` removes `.incoming-<pid>-<n>` only on `Drop`.
Import has `clear_stale` for its own scratch files; blob directories have nothing
equivalent.

**What happens:** after `kill -9`, `kill -TERM` (what systemd sends on stop) or a power
cut during a blob read, the partial file (up to `MAX_BLOB_LEN`, 128 MiB) stays in
`<store>.blobs/<did>/`. Neither reopening the store nor a later `blobs` run removes it.

**Proof:** `probes/scratch_left_behind.sh` and its transcript. A 5,000,000-byte
`.incoming-3908-0` survives `solarpds accounts` and a later `solarpds blobs`, and the
same happens with SIGTERM.

**Smallest fix:** when the store is opened, remove `.incoming-*` files under
`<store>.blobs/*/`, or keep all scratch files in one `<store>.blobs/.incoming/`
directory and empty it on open.

### 8. Low: an account with a long did:web cannot take in any blob

**Where:** `blob.rs` `blob_dir` names the directory after the whole DID. The store
accepts DIDs up to 2,048 bytes, but a file name may be at most 255 bytes.

**What happens:** `did:web:` plus a valid 253-character hostname is 261 bytes. The
repo imports fine, but every `add_blob` fails with `File name too long (os error 36)`.

**Proof:** `tests/store-review_long_did.rs` fails with
`Store(Io(Os { code: 36, ... "File name too long" }))`.

**Smallest fix:** name the directory by the account id, or fall back to a hash of the
DID when it is over about 200 bytes.

## Tests that assert less than they seem

- **The "here but not referred to" check in `server/tests/respond.rs` `blobs_are_listed_and_served`.**
  The case "Bytes that are here but that no record names are not served" asks for
  `Cid::of_raw(b"nobody's")`, which was never taken in, so it only tests "not here".
  - I deleted `AND EXISTS (SELECT 1 FROM record_blob ...)` from `Store::blob`, and every
    existing test in store, server and cli still passed.
  - The documented rule "a blob nothing refers to is not served" is therefore
    untested. It is also unreachable today, because nothing deletes `record_blob` rows.
- **The typed-form strictness in `repo/tests/data_model.rs` `blobs_a_record_refers_to`.**
  The "extra field" case covers only the legacy `{cid, mimeType}` form. I removed
  `if f.others == 0` (the exactly-four-keys rule for typed references) and all tests
  still passed. The code matches the reference's strict zod schemas, but no test pins
  that down.
- **`repo/tests/data_model.rs` `the_official_vectors`** checks `is_err()` only, not
  which rule refused each invalid vector.
- **The two upgrade tests** (`store/tests/blobs.rs` `an_upgraded_store_finds_the_blobs_its_records_need`
  and the upgrade test in `hardening.rs`) build a "version 2" store by dropping version
  3 objects from a version 3 store, not by running old code. I checked with a real
  store made by the 06ef67a binary and it is fine (see below), so the gap is in the
  tests and not in the code.
- **`server/tests/serve.rs` `large_blobs_share_the_places_for_long_answers`** sends only
  keep-alive requests, so it never reaches the `continue` behind finding 5. It also
  asserts the 503 for a blob as intended behaviour, which writes finding 1 into the
  suite as a feature.
- **`tools/compare-server.sh` and `server-oracle.mjs`.** `repocheck --make --blobs`
  makes images of 1 to 4 KB, all under the 64 KiB threshold. The comparison with the
  reference client therefore never exercises streamed blobs or the place cap. The
  oracle also checks only `content-type` from getBlob, not the security headers.
- **`drisl/tests/from_json.rs` `numbers`** uses only short exponents, so nothing tests
  the bound behind finding 4.
- **`store/tests/hardening.rs` `a_record_repeated_at_many_paths_cannot_fill_the_disk`**
  has no blob references, so the disk bound it tests ignores `record_blob`
  (finding 2).

## Unproven worries

These come from reading or from partial evidence, and none has a failing test.

- **Durability of new blob directories.** `fs::create_dir_all` makes `<store>.blobs` and
  `<store>.blobs/<did>`, and their entries in the parent directories are never fsynced;
  only the account directory is. On ext4, later fsyncs commit the journal, which
  covers it. On other filesystems (f2fs, xfs) the claim "never a missing one" is not
  guaranteed. Testing this needs a power-cut rig.
- **Backups to removable media.** The directory name `did:plc:...` contains `:`, which
  FAT, exFAT and NTFS reject. The aim "a backup is still a copy of files" fails when
  copying to a typical USB stick. Not tested.
- **Scratch file name collisions.** The scratch name is pid plus a per-process counter.
  Two containers sharing a store volume can both run as pid 1 and collide on
  `.incoming-1-0`. `File::create` truncates the other's file, which can leave a blob
  file whose bytes do not match its CID. Not tested.
- **Negative sizes.** `check_data` accepts a negative `size` and an empty `mimeType`.
  By reading `add_blob`, a record that gives a blob a negative size makes that blob
  impossible to take in ever (`WrongSize`, since `u64::try_from(-1)` fails). The
  reference compares the size with the uploaded blob when the record is written.
- **Content-Type with commas.** `safe_mime` lets `image/png,text/html` through, and
  browsers take the last type. `nosniff`, `attachment` and `sandbox` neutralise this,
  as they do for the reference.
- **Deleting records later.** When record deletes or updates arrive, `record_blob` rows
  must go with them, or the `EXISTS` check above means nothing. No test would notice
  today.
- **Upgrade time against the busy timeout.** The upgrade holds the write lock while it
  scans every record, and rusqlite's busy timeout is 5 s. I measured 0.19 s for 150,001
  records here; I did not measure on a Pi.
- **HEAD versus GET for a missing file.** HEAD of a blob whose file is missing returns
  200; GET returns 500.
- **Differences from the reference** (`@atproto/pds` 0.6.0), none of them harmful as
  far as I found:
  - `describeRepo` lowercases the document's handle before comparing, and the
    existing test asserts `handleIsCorrect: true` for `at://Alice.Test` against
    `alice.test`. The reference's `getHandle` does not lowercase and would say false.
  - `/.well-known/atproto-did` answers for any stored handle. The reference answers
    only within `serviceHandleDomains`.
  - `listBlobs` gives a cursor only on a full page; the reference gives one on any
    non-empty page.
  - `listBlobs` orders by CID bytes, while the reference orders by CID string. The two
    orders differ, so cursors cannot be swapped between the implementations; fine if
    cursors are opaque.

## What I checked and found sound

- **`from_json` against a strict model** (`probes/json_diff.py`, run through
  `probes/drisl-example-json_probe.rs`). The model is Python's `json` with NaN and
  duplicates refused and exact number handling, plus the data model rules (strict
  UTF-8, lone surrogates, depth 32, whole numbers in i64, `$link` and `$bytes` exactly).
  - Over 900,000 generated and mutated inputs across 3 seeds: 0 disagreements in
    accept/refuse or in the value.
  - Padding in `$bytes` is optional, as the spec says.
  - All 12 invalid and 5 valid official data model vectors behave correctly.
- **`from_json` time and stack.** Linear on 4 MB hostile shapes: many keys, escapes,
  surrogate pairs, long numbers, 32-deep nesting repeated, `$bytes`, `$link`. Each
  took 0.06–0.53 s including encode and `to_json`
  (`probes/json_time.transcript.txt`). Nesting is bounded at 32, so stack depth is
  bounded.
- **`blob_refs`.**
  - It matches the reference's `findBlobRefs` with the strict zod schemas: a typed
    reference has exactly 4 keys, a legacy one exactly 2, and the scan descends
    everywhere else.
  - It reads with the same decoder as `record_type` (`skip` is `next` in a loop), so a
    record accepted at import cannot make it fail and lose references silently.
  - It is linear in the record.
- **getBlob headers** are identical to the reference's getBlob: `x-content-type-options:
  nosniff`, `content-disposition: attachment; filename="<cid>"`,
  `content-security-policy: default-src 'none'; sandbox`, and a fallback to
  `application/octet-stream`. CR, LF and other bytes outside printable ASCII in the
  MIME type are filtered (`probes/wellknown.transcript.txt`).
- **Path and header injection.**
  - `Did::new` forbids `/`, and the path component always starts with `did:`, so a DID
    cannot traverse directories.
  - CIDs are base32.
  - The handle and DID go into JSON through `json_string`.
- **Host handling.**
  - The HTTP parser requires exactly one `Host`.
  - The port is stripped and case is ignored; an empty port, a trailing dot, a double
    port, IPv6 and underscores all get 404.
  - An absolute-form target is refused with 400.
- **Schema upgrade** (`probes/upgrade_real_v2.sh`). A real version 2 store written by
  the 06ef67a binary from a 150,001-record repo upgraded in 0.19 s. Its `record_blob`
  is identical to a fresh import: 1,880 rows, same digest. Each step runs in its own
  IMMEDIATE transaction and re-reads the version, and DDL is transactional, so an
  interrupted upgrade rolls back.
- **`add_blob` ordering and concurrency.**
  - The write order is: fsync the file, rename, fsync the directory, then insert the
    row. A row without a file needs the file deleted from outside.
  - A crash between the rename and the insert leaves a file without a row, which the
    next add repairs.
  - Concurrent adds of the same blob in one process use distinct scratch names, an
    atomic rename and `INSERT OR REPLACE`.
  - A size over the limit and read errors remove the scratch file.
- **listBlobs.** Paging with `limit=1` walks every CID. `since=2222222222222` lists all,
  `since=<head>` lists none, and invalid `since`, `cursor` and `limit` get 400.
- **Fuzzing the new endpoints.** 7,000 random combinations of query and Host on
  getBlob, listBlobs, describeRepo, getRecord, listRecords and the well-known path
  gave no 5xx and no dropped connection (`probes/fuzz_params.py`).
- **Stream places and memory.** Places are always released (RAII, error paths
  included). HEAD and blobs of 64 KiB or less take none. A streaming blob uses one
  64 KiB buffer per connection, and a file shorter than its row ends the connection
  early, as documented.

## Files

- `tests/` holds the failing tests:
  - `drisl-review_exponent.rs`
  - `drisl-review_memory.rs`
  - `server-review_image_starved.rs`
  - `server-review_refusal.rs`
  - `store-review_amplification.rs` (its control test passes)
  - `store-review_blob_repair.rs`
  - `store-review_long_did.rs`
- `probes/` holds the scripts and their transcripts.
  - `setup_server.sh` builds a store and starts a server. It needs
    `store-review_make_car.rs` copied to `crates/store/tests/review_make_car.rs`; that
    file is an ignored test that writes a CAR and blob files.
  - `drisl-example-json_probe.rs` goes in `crates/drisl/examples/json_probe.rs` for
    `json_diff.py` and `json_time.py`.
