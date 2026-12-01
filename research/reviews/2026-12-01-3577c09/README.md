# Review of 3577c09

Reviewed: 3577c09 (`Take a 503 as no answer, finish TLS before sending, and
bound lists by size`), in a worktree checked out detached at 3101bb4, which
adds only the filed review of 95c974d on top of it. I read the code, not
the commit message, and checked by running things.

The reference is `@atproto/pds` 0.6.1 with `@did-plc/server` from
`tests/oracles/reference-pds` (`npm ci` in the worktree), read in `dist` and
run on this machine. Nothing was sent to the real plc.directory or to any
real PDS or relay. I did not read Tranquil, MetalBear or ezpds. rustls is
0.23.46 (Cargo.lock), read in the cargo registry.

Builds are debug in the worktree's own `target/`, x86_64, loopback. When
done I deleted `target/` and the reference's `node_modules`.

Before adding anything, `cargo test --workspace` passes at 3101bb4: 144 test
binaries, 439 tests passed, none failed, 2 ignored (`a_real_server_over_tls`
and `measure_with_default_limits`). I did not run the ignored ones.

Layout:

- `tests/cli-<name>.rs`: `crates/cli/tests/review15_<name>.rs` in the
  worktree, left there untracked. Each finding test fails at 3101bb4, 3 of 3
  runs; each file has a control that passes.
- `probes/`: `fetch-probe_tls.rs`, `server-probe_submit_statuses.rs` and
  `cli-probe_finish_recovery.rs` (to drop into `crates/<crate>/tests/` as
  `review15_probe_<name>.rs`); `reference-round-trip.py`, which runs the
  reference; and `trial-fixes.diff`, a throwaway change to see that both
  findings can be fixed. None of these are left in the worktree.
- `test-runs.txt`: every run this README quotes.
- `run-findings.sh <worktree>`: copies the two finding tests in and runs
  them.

## Findings

### 1. Low: an honest reference server's `listBlobs` can go over the new bound, and the move-in then stops for good

What is wrong. `Listing` (crates/cli/src/moving.rs) refuses a list that
names more than twice the blobs the records here refer to and a thousand
more. On move-in (`copy_blobs`) that counts every name the old server
lists, including names no record here refers to, which `copy_blobs` then
downloads whole and drops (`BlobError::NotReferenced`).

The reference lists such names. Its `listBlobs` reads `record_blob`
(`actor-store/blob/reader.js`), and its `importRepo`
(`api/com/atproto/repo/importRepo.js`) applies a deletion with
`store.record.deleteRecord`, which removes the record and its backlinks
but not its `record_blob` rows (`actor-store/record/transactor.js`).
Ordinary deletes go through `deleteDereferencedBlobs`; an import does not.
So after an account moves from the reference to here, deletes posts with
images here, and moves back (`move-out`, whose `importRepo` applies the
deletions), the reference lists those images though no record refers to
them, and still serves them.

`probes/reference-round-trip.py` does exactly that with the reference:
1,100 images in 11 records, moved here, the 11 records deleted here with
`solarpds write ... delete`, moved back, a post written there. The
reference then lists 1,100 blobs with no record in that collection, and
moving in again stops:

    copied did:plc:...'s repo: 2 records
    solarpds: http://localhost:42893 gave com.atproto.sync.listBlobs more blobs than the records here call for

The first half stops before it asks for the code, and nothing gets around
it (`--leave-missing-blobs` belongs to the second half), so this account
cannot move in again from there. With `moving.rs` as at 95c974d the same
run goes through (test-runs.txt sections 7 and 8): the old bound allowed
`2N / 500 + 10` pages of 500, room for about 4,500 such names more than
the new one.

Scenario. A round trip through the reference with more than N + 1000
distinct images deleted in between, where N is the images the remaining
records refer to: for example someone who clears out old image posts while
here, moves back, and later moves here again. Any other server that lists
blobs it holds rather than blobs its records refer to would do the same; I
know of none for certain and did not look.

Test: `tests/cli-stale_listing.rs`
(`crates/cli/tests/review15_stale_listing.rs`). A stand-in old server lists
as the reference does in that case: the 3 images the records refer to and
1,200 that none do, in order of CID, 500 a page, the last CID as cursor,
and serves each. The copy is refused on the third page, after 1,000
downloads. Fails at 3101bb4, 3 of 3 runs; passes with `moving.rs` as at
95c974d. The control, 900 such
names, passes (and shows each of the 903 being downloaded).

How sure: sure of the mechanism, shown with the reference itself; the
scenario is uncommon. Low because it needs a round trip with many
deletions, and fails safely, before anything is sent to the directory.

Fix. On move-in the list is not needed: the store knows which blobs its
records refer to and lacks (`Store::missing_blobs`), and `getBlob` each of
those is the whole copy. That needs no bound, downloads nothing the records
do not refer to, and takes the hostile-list case away from move-in.
`probes/trial-fixes.diff` does that (throwaway): both finding tests pass,
the reference probes go through (1,234 blobs in, and the round trip), and
in the CLI suite only `moving_hostile::a_cursor_given_twice_stops_the_copy`
and `review13_fresh_cursors::a_repeated_cursor_stops_the_copy` fail, since
they check that move-in's listing is bounded and there is none left
(test-runs.txt sections 3, 4, 9, 12). `listMissingBlobs` on move-out can
keep `Listing`: there the new server lists blobs it lacks, which a stale row
there would rarely be.

### 2. Low: what move-in's second half says to do after an unknown answer does not work

What is wrong. New in 3577c09, `MoveIn::finish` prints, when the directory
may have taken the operation: "Once it answers, look at what it names: if
this server, run `solarpds activate <store> <did>` and deactivate the
account at <from>; if <from>, nothing has moved". Both halves are wrong:

- `solarpds activate` refuses: "the store has no DID document for <did>:
  give it one with identity first". The first half of move-in keeps no DID
  document, and the second keeps one only after the operation reads back
  (`keep_identity`), which is the step that did not happen. Following the
  hint, `solarpds identity <store> doc.json` with the directory's document
  is refused too ("the document's #atproto key does not verify the repo's
  current commit; --any-key skips this check"), since the repo is still
  signed with the old server's key. Only `identity --any-key` and then
  `activate` work. Running move-in again says "to make the account active
  here again, run `solarpds activate`", which fails the same way, and
  running the second half again fails with "does not follow its chain: an
  operation's signature is not a rotation key's"
  (`probes/cli-probe_finish_recovery.rs`, test-runs.txt section 5).
- `<from>` is the `--from` address, not what the directory names for the
  old server when the two differ. For an account on bsky.social, `--from
  https://bsky.social` while the DID document names
  `https://<host>.host.bsky.network`, so the operator sees a third address
  that matches neither case.

Scenario. The directory, or something in front of it, answers the move-in's
operation with a 5xx or a timeout and keeps it, or answers 200 and the
read-back fails. The directory then names this server, the account is
deactivated here and still active at the old server (`deactivateAccount`
was never sent), and the one command the operator is given fails. The
account is unreachable until the operator works out `identity --any-key`
from two error messages.

Test: `tests/cli-finish_advice.rs`
(`crates/cli/tests/review15_finish_advice.rs`), on the stand-ins of
`moving_hostile.rs`: a directory that answers 504 and keeps the operation
2.5 s later. Once it names this server, `solarpds activate s.db <did>`
fails (test 1); with the DID's genesis naming `https://old.pds.test` and
the directory not keeping the operation, the message never names
`https://old.pds.test` (test 2). Both fail at 3101bb4, 3 of 3 runs. The
control, a directory that answers 200, ends with the account active here
and `activate` working. Test 1 also passes if a fix has the second half
finish the move itself.

How sure: sure. Low because it needs an unknown answer from the directory,
and the error messages lead, with some effort, to the commands that work.

Fix. After an unknown answer, read the directory again for a while and, if
it shows the operation, go on as on success (keep the identity, activate,
deactivate the account there); and let the second half, run again, see
that the directory already names what it asks for and go on from there
rather than have the old server sign again. Name the old endpoint from
`state`, not `--from`. The trial change reads again six times, two seconds
apart, and names `state`'s endpoint; both tests pass with it. Its message
("run this command again") would still need the second point.

## Smaller notes, without tests

- **A TLS handshake that stalls is now 502 at the proxy, not 504.**
  `not_passed_back` (crates/server/src/respond/proxy.rs) gives 504
  `UpstreamTimeout` for `Error::Io` with `TimedOut` or `WouldBlock`; a
  handshake that times out was that, and is now `Error::Connect`, so 502
  `UpstreamFailure`, as a TCP connect timeout is. The reference answers
  every request error with 502 "Upstream service unreachable"
  (`pipethrough.js`, `handleUpstreamRequestError`), so this is closer to
  it. docs/server.md ("a service that cannot be reached is 502, one that
  takes longer than 30 s for any read is 504") reads either way. Read, not
  run through the proxy.
- **Two failures before anything is sent are still not `Connect`.**
  `tls_config()` failing is `Error::Answer` and `ClientConnection::new`
  failing is `Error::Io`, so `submit` would call them `Unknown`. Both fail
  only with a broken crypto provider or random source; not worth a change
  unless `open` is touched again.
- **The pages a hostile server may give went up.** Each page must name one
  new blob, so a list now runs to at most `2N + 1000` pages, where it was
  `2N / 500 + 10`. Since one page can already be dripped under the per-read
  timeout, this does not change how long such a server can hold the
  command, and the memory is bounded by the names. Noted, not a problem.
- **Seen in passing, not in this commit.**
  - The outbound client offers TLS 1.3 only. rustls is built without its
    `tls12` feature (`default-features = false, features = ["ring",
    "std"]`; `cargo tree -e features -i rustls` shows only those), while
    `tls_config`'s comment says "TLS 1.2 or 1.3", docs/server.md says "over
    TLS 1.3 or 1.2", and its account of the review of 7933de2 says the
    comments were changed to say 1.2 "which is what it allows". That
    review's note (`with_safe_default_protocol_versions` "allows TLS 1.2 as
    well") was wrong: no commit has enabled `tls12`.
    `fetch-probe_tls.rs` against `openssl s_server -tls1_2`:
    `AlertReceived(ProtocolVersion)`. A feed generator that speaks only TLS
    1.2 cannot be reached. Either enable `tls12` or correct the text.
  - The reference's `importRepo` keeps the commit it was sent with a
    revision of its own, so its signature no longer verifies until the
    reference writes a commit. Moving in from it right after a move-out to
    it fails with "the commit's signature does not verify";
    tools/compare-moving.sh writes a post there first, and so does
    `reference-round-trip.py`.
  - Read, not run: `copy_blobs` stops at the first `getBlob` that fails,
    so a blob the old server has lost for good stops the first half before
    the code is asked for, where `--leave-missing-blobs` (a flag of the
    second half) cannot help. The trial change keeps that behaviour.

## What I checked and found sound

- **The handshake loop cannot spin.** In rustls 0.23.46 (`conn.rs`,
  `complete_io`), a call made while handshaking returns `Ok` only once the
  handshake is done or after it has read or written something; a call that
  makes no progress returns the socket's `WouldBlock` (the read or write
  timeout `connect` sets) or `UnexpectedEof` at end of stream. Its early
  "no further progress" return cannot fire while handshaking: `wants_read`
  is true whenever `wants_write` is false, since a `close_notify` is not
  honoured before traffic keys (`common_state.rs`, `process_alert`) and no
  plaintext can be buffered. `fetch-probe_tls.rs` through
  `solarpds_fetch::request`, with a 1 s I/O limit: a silent peer is
  `Connect(WouldBlock)` after 1.02 s; one that closes mid-handshake is
  `Connect(UnexpectedEof)` at once; one that drips 8 bytes 300 ms apart
  and stops is `Connect` after 4.4 s; three warning alerts and silence are
  `Connect` after 2.05 s, ten are `TooManyWarningAlertsReceived` at once;
  every one used 0 ticks of CPU. The same probe against the fetch code of
  95c974d gives the same errors as `Io`, and waits one I/O period longer
  in the drip and alert cases (5.46 s, 3.07 s).
- **Nothing is lost after the handshake.** A handshake that succeeds
  cannot be had through `open`: it trusts only the compiled-in
  `webpki_roots` and takes no other, so I could not test it there. The
  probe runs `open`'s TLS steps, copied, with the same kind of
  `ClientConfig` trusting a throwaway CA, against a rustls server: the
  request and answer go through over TLS 1.3, nothing is left to write
  after the loop (`complete_io` writes the client's Finished before it
  returns), the server sees SNI `localhost` and no ALPN, and a second
  connection resumes, so the TLS 1.3 tickets sent after the handshake are
  taken in while the answer is read, as before. Early data is off by
  default, and was not used before either.
- **`Connect` now covers every handshake failure, and only those.** The
  request is not given to rustls until the loop has ended, so a failure in
  the loop cannot follow any byte of it. An untrusted certificate is
  `Connect`, and the server read no plaintext. A failure after the
  handshake (a server that closes before reading) stays `Io`, the safe
  side: the client cannot tell. `review14_tls_handshake` passes.
- **`submit`.** `server-probe_submit_statuses.rs`: 200, 204 and a 100
  before a 200 are taken; 400, 409, 429 are `Refused`; 101, 302, 500, 502,
  503, 504, 520, 600, a short body and garbage are `Unknown`; over TLS, a
  connection closed at once, one answered in plain HTTP and one refused
  are `NotSent`. `create-account`, the other caller, only shows the error.
  `review14_proxy_503` and `review12_move_out_directory_refuses` (now with
  a 429) pass.
- **`Listing` lets an honest server through otherwise.** The last review's
  `reference-many-blobs.py` at 3101bb4: 1,234 blobs in and out, and 5,000
  in and out (listBlobs ten pages of 500, then an empty page without a
  cursor; listMissingBlobs on the way out), all copied, none missing
  after.
  tools/compare-moving.sh passes. The last page, empty, ends the loop; the
  reference's cursors are 59 bytes and its CIDs 59 characters, under the 1
  KiB and 128-byte limits. A server that gives fewer than 500 a page is no
  longer refused for it, which the last review noted of the page bound.
  `review14_listed_memory` passes.
- **The rest of the commit.** `moving_hostile`'s new expectation matches
  what `Listing::page` says; the comment on `From<String> for Stop` is
  right for every use I found.

## How to run

In a worktree at 3101bb4 (or 3577c09):

    sh run-findings.sh <worktree>

or copy `tests/cli-*.rs` in as `crates/cli/tests/review15_*.rs` and run

    cargo test --no-fail-fast -p solarpds --test review15_finish_advice --test review15_stale_listing

Probes:

- `probes/*.rs` as `crates/<crate>/tests/review15_probe_<name>.rs`, run
  with `-- --nocapture` (`--test-threads 1` for the TLS one, whose CPU
  figures are per thread; its TLS 1.2 case needs `openssl`).
- `reference-round-trip.py` needs `npm ci` in `tests/oracles/reference-pds`
  and a copy of `run.mjs` with the directory on `localhost`:
  `sed 's#http://127.0.0.1:#http://localhost:#' run.mjs > run-localhost.mjs`
  beside it, then
  `RUNNER=tests/oracles/reference-pds/run-localhost.mjs WORK=<dir> python3 -I reference-round-trip.py <worktree> <solarpds> 1100`.
- `git apply probes/trial-fixes.diff` for the throwaway change. It is not a
  proposed patch.
