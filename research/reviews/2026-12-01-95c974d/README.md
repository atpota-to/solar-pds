# Review of 9bce856..95c974d: a4b4901 and a1166e5

Reviewed at 95c974d (`95c974d File the review of 9bce856, and say what was
done about it`), checked out detached in the worktree. In scope are the two
code commits: a4b4901 (move-out stops, `SubmitError`, `Sent`, list paging
bounds, the DID check in `move-in`) and a1166e5 (which sync calls look at a
token). 15ee5b0 and the docs in 95c974d were not reviewed. I read the code,
not the commit messages, and checked claims by running things.

The reference is `@atproto/pds` 0.6.1 and `@did-plc/server` 0.0.1 (`npm ci`
in `tests/oracles/reference-pds` of the worktree), read in `dist` and run on
this machine with `run.mjs`. Nothing was sent to the real plc.directory or
to any real PDS or relay. I did not read Tranquil, MetalBear or ezpds.

Builds are debug, in the worktree's own `target/`, on x86_64 over loopback.
I have no Pi; memory figures are from `/proc/<pid>/status` (VmHWM) on this
machine. When done I deleted the worktree's `target/` and the reference's
`node_modules`; both come back with `cargo build` and `npm ci`.

Before adding anything, `cargo test --workspace` passes at 95c974d: 141
`test result: ok` lines, none failed.

Layout:

- `tests/<crate dir>-<name>.rs`: each is
  `crates/<crate dir>/tests/review14_<name>.rs` in the worktree, left there
  untracked. Each finding test fails at 95c974d; each file has a control
  that passes there.
- `probes/`: scripts, Rust probes (`cli-probe_*.rs`, to drop into
  `crates/cli/tests/` as `review14_probe_<name>.rs`), and
  `trial-fixes.diff`, a throwaway change used to check that the findings
  can be fixed. None of these are left in the worktree.
- `test-runs.txt`: the output of the finding tests, of the probes, and of
  the whole suite with the trial change.
- `run-findings.sh`: runs the three finding tests in a worktree.

## Findings, most serious first

### 1. Medium: a 503 is taken as "the directory did not take it", and a front that passed the operation on before answering 503 leaves the account active here while the directory names the new server

What is wrong. `plc_directory::submit` (crates/server/src/plc_directory.rs)
maps `400..=499 | 503` to `SubmitError::Refused`, with the comment
"Refused by the directory, or by what stands in front of it before passing
anything on". `send_operation` turns `Refused` into `Sent::No`, and
`stopped` (crates/cli/src/moving.rs) then makes the account active here and
prints "the PLC directory did not take the operation".

The premise does not hold for a 503. The reference directory never answers
503 itself: `@did-plc/server` 0.0.1 answers a POST with 200, 400 (an
invalid operation), 409 (a `prev` that is not the latest, thrown inside the
transaction, so nothing is kept), the body parser's own 4xx, or 500
(`dist/index.js`: the `POST /:did` route, the error handler and both
`validateAndAddOp`). What runs at plc.directory may be a later version than
this one, but on this evidence a 503 comes from something in front of it, and several common fronts answer 503 after they have passed
the request on, when the backend is slow or its connection breaks:
Varnish ("Backend fetch failed", `first_byte_timeout`), Fastly ("503 first
byte timeout"), Heroku's router (H12 request timeout, H13), and Envoy and
the meshes and gateways built on it ("upstream connect error or
disconnect/reset before headers"). The backend may then finish the write.
From the client's side that 503 is the same bytes as one from a front that
shed the request, so it cannot be told apart.

When that happens the outcome is the one finding 1 of the review of 9bce856
described and a4b4901 set out to prevent: the account is active here,
takes writes and announces them, while the DID document names the new
server, where the account is deactivated; `move-out` cannot be run again,
since the operation that landed dropped this store's rotation key; and the
command has told the operator, as a fact, that the directory did not take
the operation. docs/identity.md now says the account stays deactivated in
this case "so that it is never active in two places".

Scenario. A `move-out` while plc.directory is slow, if what stands in front
of it answers 503 on a backend timeout and the backend commits after. I do
not know what is in front of plc.directory and did not contact it.

Test: `cli-proxy_503.rs` (`crates/cli/tests/review14_proxy_503.rs`), on the
stand-ins of `review13_move_out_unsure.rs`: a directory that answers the
move's operation with `503 first byte timeout` and keeps it 2.5 s later.
Once it is visible the directory names the new server, the account is
active here and a `solarpds write` here is taken. Fails at 95c974d, 6 of 6
runs. The control, a 400 with nothing kept, ends with the account active
here and the directory naming this server.

How sure: sure of the behaviour and that such fronts exist; not sure that
plc.directory has one. Medium because the harm is that of the last review's
medium finding; it would be low if nothing in front of plc.directory ever
answers 503 after passing a request on.

The last review suggested this shape ("a 4xx, and a 503 as the review12
test has it"); I think that part of the suggestion was wrong.

Fix: count a 503 as `Unknown`. `review12_move_out_directory_refuses.rs`
encodes the other choice (its directory refuses with 503 and it expects the
account active again); give it a 400 or a 429, which do mean nothing was
done. With `probes/trial-fixes.diff` (503 dropped from `Refused`, among
other trial changes) the test passes and, in the whole suite, only that
review12 test fails (test-runs.txt).

### 2. Low: the CIDs kept to stop a list cost about 7.6 MB for each page a server may give, about 100 MB for an account with no blobs and more for one with many

What is wrong. a4b4901 bounds `listBlobs` (move-in, `copy_blobs`) and
`listMissingBlobs` (move-out, `send_to_new`) to `blob_pages` pages: the
blobs the records here refer to, twice over, over 500, and ten more. To
stop a server listing the same blob page after page, `something_new` keeps
every CID listed as a `String` in a `BTreeSet` (`listed`), for the whole
list. A page is bounded only by `MAX_JSON`, 4 MiB, which holds about 59,000
CIDs, so a server that makes up distinct CIDs with a fresh cursor each time
makes the command hold all of them until the page bound refuses it. The
review of 9bce856 (finding 3) had memory growing with every cursor kept;
cursors are now capped at 1 KiB, and the CIDs took their place. Before
a4b4901 such a server kept the command going for ever; now it ends, but the
memory it may take grows with the account.

Measured (`probes/cli-probe_listed_scaling.rs`, move-out to such a server,
peak resident memory of the command):

| blobs the records refer to | pages allowed | peak |
|---:|---:|---:|
| 0 | 10 | 104 MB |
| 1,000 | 14 | 135 MB |
| 2,500 | 20 | 180 MB |

That is about 7.6 MB more for each page, two pages for every 500 blobs, so
an account with 10,000 blobs would allow about 410 MB (extrapolated, not
measured). The Pi Zero 2 W has 512 MB, shared with the server. On move-in
the old server must also answer `getBlob` for each made-up CID, which makes
it slower, not smaller. An honest server is not affected: the reference
lists 500 a page, and `listed` then holds at most the account's blobs.

Scenario. A buggy or hostile new server (move-out) or old server (move-in),
as in the last review's finding 3: the operator chose it, and the command
can be stopped (move-out says at the start what to do then).

Test: `cli-listed_memory.rs` (`crates/cli/tests/review14_listed_memory.rs`):
move-out of an account with no blobs to a new server whose
`listMissingBlobs` pages each hold 59,000 new CIDs with a new cursor; the
new server reads the command's VmHWM each time it is asked for a page. It
reaches 104 MB where 48 MiB is expected. Fails at 95c974d, 5 of 5 runs.
The control, the same server with one CID a page, is stopped by the page
bound at 10 MB. Linux only (reads /proc).

How sure: sure; low because the server is one the operator chose.

Fix: bound the CIDs rather than the pages: refuse once `listed` holds more
than the bound already used, in CIDs (the referenced blobs twice over and
5,000 more), which also bounds the pages since each must add one; or keep
a 64-bit hash of each CID. With the trial change (a flat cap of 5,000 CIDs,
only to see the effect) the command stops after one page at 36 MB.

### 3. Low: a TLS handshake that fails is counted as "sent, no answer", so the account is left deactivated though nothing reached the directory

What is wrong. `submit` counts only `solarpds_fetch::Error::Url` and
`Error::Connect` as `NotSent`. `Connect` covers name resolution and the TCP
connection; the TLS handshake happens later, inside the first write of the
request (crates/fetch/src/lib.rs, `open`: `input.write_all(&head)` on a
rustls `StreamOwned`), so a handshake that fails or is cut off comes back
as `Error::Io` and is `Unknown`. No byte of the request can have left by
then (rustls sends no early data unless told to), so the directory cannot
have it. `stopped` then leaves the account deactivated here, the new
server's account is deactivated too, and the directory still names this
server: active nowhere until the operator looks and runs `solarpds
activate`, as the message tells them to. At 9bce856 the same failure was
followed by a read of the directory and the account made active again.

Scenario. A TLS front under load that accepts the TCP connection and drops
it, or stalls, before finishing the handshake, for the one POST of the
move (the reads before it went through, or the move would have stopped
before deactivating). Uncommon, and it is the safe side of the trade.

Test: `server-tls_handshake.rs`
(`crates/server/tests/review14_tls_handshake.rs`) calls `submit` against a
loopback listener at `https://127.0.0.1:<port>` that (a) closes the
connection at once and (b) answers the ClientHello in plain HTTP; both come
back `Unknown`, where `NotSent` is expected. Fails at 95c974d, 6 of 6
runs. The control,
a port with nothing listening, is `NotSent`. I could not test it through
`move-out`, since a stand-in directory over TLS would need a certificate
under Mozilla's roots.

How sure: sure of the classification; low because it errs on the safe side.

Fix: finish the handshake in `open` before writing (`while
connection.is_handshaking() { connection.complete_io(&mut stream) }`) and
report its failure as `Connect` or a new variant. The trial change does
that; `cargo test -p solarpds-fetch` passes, and the whole suite fails
only where finding 1's trial change meant it to.

## Smaller notes, without tests

- **`finish` drops what `send_operation` now knows.** `move-in`'s second
  half turns the `Stop` into its text, so after an unknown answer it says
  only the directory's status. `probes/cli-probe_finish_unsure.rs`: the
  directory answers 504 and keeps the operation; afterwards it names this
  server, the account is deactivated here and still active at the old
  server (`deactivateAccount` was never sent), and running the finish
  again fails with "the operation for ... does not follow its chain: an
  operation's signature is not a rotation key's". Nothing says to run
  `solarpds activate` here and deactivate the account there. Not new in
  a4b4901, which left `finish` as it was apart from the messages.
- **After a 200, the move could be finished rather than left.** With
  `Sent::Yes` (the directory said 200, and the read-back failed or showed
  something else, as a replica behind), the command knows the operation was
  taken and holds a session at the new server, yet leaves the account
  deactivated in both places and tells the operator to activate it there.
  Reading again after a pause and, once the operation shows, calling
  `activateAccount` there and keeping the identity here, as the success
  path does, would end it active in one place. The last review
  noted the same of `still_here`; a4b4901 keeps it.
- **The advice still invites the one-read check.** The line printed at
  deactivation still says that if the command is stopped and the directory
  still names this server, run `solarpds activate`; the `Sent::Maybe`
  message says the same once the directory answers. After an operation
  that may land late, that is the check `stopped` no longer makes itself.
  Printing the operation's CID and saying to look for it in
  `/<did>/log/audit`, or to wait, would close the gap.
- **`{to}` is not always what the directory will name.** The `Sent::Maybe`
  and `Sent::Yes` messages compare with `--to`, but the operation names the
  endpoint from the new server's `getRecommendedDidCredentials`, which may
  differ (a trailing slash, an entryway such as one that hands accounts to
  another host). `wanted`'s endpoint is the one to print.
- **A refusal no longer reads the directory.** On a 409 (`prev` is not the
  latest) the account is made active here without looking. If the operation
  that got in first was someone else's (another rotation key, such as the
  owner's recovery key, moving the DID elsewhere), the account is active
  here while the directory names a third place. Contrived.
- **`From<String> for Stop` says `Sent::No`.** Any `?` on a `String` error
  added later after `submit`, in `send_operation` or in the closure in
  `move_out`, would silently claim the operation was not sent. Nothing does
  so now.
- **The page bound assumes 500 a page.** A server that gives fewer than
  asked, as the lexicon allows, needs `N / per_page` pages against
  `2N / 500 + 10` allowed: refused only below 250 a page, past about 1,700
  blobs at 100 a page. The reference gives what is asked. Bounding CIDs, as
  in finding 2, would remove this.
- **Seen in passing, not in these commits.** `resolveHandle` for a handle
  not hosted here, with any Authorization header, is passed on with the
  token and a bad token is refused (400 `InvalidToken`); the reference
  resolves it itself without looking at the token. `repo.getRecord` of a
  deactivated repo: the reference passes it on to the AppView, Solar says
  `RecordNotFound`. `Basic` and `DPoP` on the token-taking sync calls: 400
  here, 401 there, as the last review noted.

## What I checked and found sound

- **What is marked not sent.** Every error before `submit` in the
  `move_out` closure (`send_to_new`, the chain's last operation, signing,
  `check_log`, the "does not say what was asked" check) happens before any
  request to the directory, and the operation goes nowhere else: the new
  server is only asked for its recommended credentials. `Sent::No` is right
  for them. In `submit`, `Url` and `Connect` (resolution, refused,
  connect timeout) are before anything is written.
- **The rest of the classification.** 2xx is taken (and a read-back that
  disagrees is `Sent::Yes`). 4xx: 400 and 409 from the directory keep
  nothing; 429, 408 and 413 are answered before processing. 3xx is
  `Unknown`, which is right, since a 303 may follow processing and
  `solarpds_fetch` follows no redirect. 500, 502, 504 and other 5xx are
  `Unknown`. An I/O error after the request was written (a timeout, a
  reset, a body that cannot be read) is `Unknown`. Interim 1xx answers are
  skipped by `read_head`.
- **`stopped`.** It activates only for `Sent::No` with the account active
  before; `review13_move_out_unsure` (504, dropped connection, a 200 read
  back late, and the 400 control) passes, as do `review12_*`,
  `moving_safely`, `moving_hostile` and `review11_move_out_loses_writes`.
- **The paging bounds against an honest server.**
  `probes/reference-many-blobs.py` moves an account with 1,234 blobs, 100
  to a record, from the reference to Solar (listBlobs: 500, 500, 234, then
  an empty page without a cursor) and finishes the move, then moves a new
  account with 1,234 blobs from Solar to the reference (listMissingBlobs,
  three pages); both went through, all blobs copied, none missing at the
  reference after. The reference lists only blobs records refer to
  (`record_blob`, grouped by CID, keyset on the CID), not two uploaded and
  unreferenced, and gives the last CID as cursor even on a short page. An
  honest list of N blobs at 500 a page needs `ceil(N / 500)` pages with a
  cursor, always fewer than `floor(2N / 500) + 10`. Its cursors are 59
  bytes, far under 1 KiB. `referenced_blob_count` counts the distinct CIDs
  `record_blob` holds after the import, which is where the bound is read.
- **`begin`.** `plc_directory::checked` takes exactly `did:plc:` and 24
  characters of lowercase base32, which is every did:plc, and shows anything
  else with `{:?}`, which escapes control characters and also U+202E and
  the other bidirectional controls. `review13_did_escapes` passes.
- **`finish` otherwise.** Unchanged apart from messages; `moving_hostile`,
  `review11_move_back_in`, `review12_move_in_older_repo` and the reference
  move above finish.
- **a1166e5.** `CHECKS_TOKEN` is exactly the five handlers that call
  `available_repo`, the only readers of `Params.1`. In the reference,
  `authorizationOrAdminTokenOptional` is on getBlob, getBlocks (not served
  here), getLatestCommit, getRecord, getRepo and listBlobs; getRepoStatus,
  listRepos, describeRepo, repo.getRecord, listRecords, resolveHandle and
  describeServer declare no auth. `probes/sync-auth-deactivated.py` (the
  last review's probe with two more calls and a second round after both
  accounts are deactivated): 12 calls, 9 kinds of header. On the sync
  calls the two agree in both rounds apart from `Basic` and `DPoP`. The
  owner's own access token reads its deactivated repo on getRepo,
  getRecord, getLatestCommit, listBlobs and getBlob on both, and no token
  gets `RepoDeactivated` on both. getRepoStatus and listRepos answer 200 to
  every header on both. describeRepo refuses a deactivated repo even to
  its owner on both. `subscribeRepos` is routed before tokens are looked
  at.

## How to run

In a worktree at 95c974d with the three test files copied in as
`crates/<crate dir>/tests/review14_<name>.rs`:

    cargo test --no-fail-fast -p solarpds --test review14_proxy_503
    cargo test --no-fail-fast -p solarpds --test review14_listed_memory
    cargo test --no-fail-fast -p solarpds-server --test review14_tls_handshake

or `sh run-findings.sh <worktree>`.

Probes (need `npm ci` in `tests/oracles/reference-pds`, and a debug build):

- `python3 -I probes/sync-auth-deactivated.py <worktree> <worktree>/target/debug/solarpds`
- `probes/reference-many-blobs.py`: the reference cannot check the service
  token `move-out` sends to a new account while its directory is at
  `127.0.0.1` (its safe fetch refuses an IP address: "Invalid hostname"),
  so make a copy of `run.mjs` with the directory on `localhost`, beside it:
  `sed 's#http://127.0.0.1:#http://localhost:#' run.mjs > run-localhost.mjs`,
  then `RUNNER=tests/oracles/reference-pds/run-localhost.mjs WORK=<dir>
  python3 -I probes/reference-many-blobs.py <worktree> <solarpds> 1234`.
- `probes/cli-probe_listed_scaling.rs` and `probes/cli-probe_finish_unsure.rs`
  as `crates/cli/tests/review14_probe_*.rs`, run with `-- --nocapture`;
  the first takes `BLOBS` and is run one test at a time (`--exact`).
- `git apply probes/trial-fixes.diff` for the throwaway change; it is not a
  proposed patch (its CID cap of 5,000 would refuse a large honest account).
