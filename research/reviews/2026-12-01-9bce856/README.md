# Review of 5799f60..9bce856

Reviewed at 9bce856 (`9bce856 File the review of 5799f60, and say what was
done about it`), checked out detached in the worktree. The range is df8e4ac
and 0ea9865 (move hardening, `--password -`), 9bfba7f (memory budgets),
f60f79e (32-bit `MAX_TRANSFER`), 6df2c23 (lexicon descriptions, `$type`,
integers), fff6e49 (`still_here`, move-in guards), ca0e127 (bad tokens on
sync calls, 200 writes) and 9bce856 (docs). I read the code, not the commit
messages and docs, and checked claims by running things.

The reference is `@atproto/pds` 0.6.1 (`npm ci` in
`tests/oracles/reference-pds` of the worktree), read in `dist` and run on
this machine with `run.mjs` and its local PLC directory. Nothing was sent to
any real directory, PDS or relay. I did not read Tranquil, MetalBear or
ezpds.

Builds are debug unless I say otherwise, in the worktree's own `target/`, on
an x86_64 machine over loopback. The memory figures use static x86-64 musl
release builds made as `tools/build-static.sh x86_64` makes them. I have no
Pi; nothing here was run under emulation.

Before adding any file, `cargo test --workspace` passes at 9bce856: 137
`test result: ok` lines, none failed.

Layout:

- `tests/<crate dir>-<name>.rs`: each is
  `crates/<crate dir>/tests/review13_<name>.rs` in the worktree, left there
  untracked. Each finding test fails at 9bce856; each file has a control
  that passes there.
- `probes/`: scripts and Rust probes (`*-probe_*.rs`, to drop into a crate's
  `tests/` as `review13_probe_<name>.rs`). They are not left in the worktree.
- `test-runs.txt`: the output of the finding tests and of every probe.
- `run-findings.sh`: runs the four finding tests in a worktree.

## Findings, most serious first

### 1. Medium: a move-out whose operation the directory may have taken is undone here on one read, and the account can end active here while the directory names the new server

What is wrong. fff6e49 runs everything from `send_to_new` to
`send_operation` in one closure in `move_out` (crates/cli/src/moving.rs),
and on any error calls `still_here`, which reads the DID's log from the
directory once and, if the PDS endpoint is the one from before the move,
makes the account active here. It does that whatever the error was,
including errors after the operation was sent, where the directory may have
kept it or has kept it:

- `plc_directory::submit` got no answer (the connection broke, or the
  command's own 30 s read timeout, `solarpds_fetch::Limits::default().io`,
  ran out), or a 502/504 from a gateway in front of the directory, and the
  directory finishes the write a moment later;
- `submit` got a 200, and the read-back in `send_operation` did not show
  the operation yet (a replica or a cache behind the primary). The command
  then prints, in this order, "is active here again: the PLC directory
  still names this server" and "the PLC directory took ...'s operation, and
  gives back something else": it knows the operation was taken, and undoes
  the deactivation anyway.

When the operation lands after that one read, the account is active here,
takes writes and announces them, while the DID document names the new
server, where the account is deactivated (`activateAccount` is never sent
there). Anything that goes by the DID document, a relay that checks the
host or an AppView, finds the account at the new server, deactivated; what
is written here reaches no one, and is not in the repo the new server holds.
The operator has been told the account is active here because the directory
still names this server. Running `move-out` again is refused ("rotation keys
do not include this store's"), because the operation that landed dropped
this store's rotation key. If someone then activates the account at the new
server, it is active in two places. At 5799f60 the same failures left the
account deactivated here, which was safe in this respect; fff6e49 traded
that for the case the last review found (a refusal leaving it active
nowhere), and the trade is not limited to refusals.

Scenario. A `move-out` while the directory is slow: the POST takes more than
30 s, the command gives up, reads the log (served quickly, the write still
waiting on the database), finds this server, and activates the account; the
write then commits. Or a directory or gateway that answers 504 while the
backend completes. I do not know how often plc.directory does either; I
sent it nothing.

Test: `cli-move_out_unsure.rs` (`crates/cli/tests/review13_move_out_unsure.rs`),
built on the stand-ins of `review12_move_out_directory_refuses.rs`, with a
directory that (a) answers 504 and keeps the operation 2.5 s later, (b)
closes the connection without answering and keeps it 2.5 s later, (c)
answers 200 and shows it in reads only 2.5 s later. In each, once the
operation is visible, the directory names the new server, the account is
active here, and a `solarpds write` here afterwards is taken. 3 of 3 runs
fail. The control, a directory that refuses with 400 and keeps nothing,
ends with the account active here and the directory naming this server.

How sure: sure of the behaviour; not sure how often a real directory gives
such an answer, which is why this is medium and not high.

A fix of this shape: remember whether the operation was sent, and how it
failed. Make the account active here again only if it was never sent, or
the directory refused it with a status that means it did not process it (a
4xx, and a 503 as the review12 test has it); never after a 200; when the
outcome is unknown (no answer, 502, 504, a read that disagrees), leave it
deactivated and say how to check (whether the operation's CID is in
`/<did>/log`), or read again after a pause rather than once at once.
`probes/trial-fix-move-out.py` is a throwaway change of that shape (it
matches on error text): with it, all four tests here pass together with
`review12_move_out_directory_refuses`, `moving_safely` and
`review11_move_out_loses_writes`. I restored the file afterwards.

### 2. Low: getRepoStatus and listRepos now refuse a token the reference ignores

What is wrong. ca0e127 refuses a token that is no good on every
`com.atproto.sync.*` call it answers (`route` in
crates/server/src/respond.rs: `Err(refused) if nsid.starts_with("com.atproto.sync.")`),
"as the reference has them". The reference checks a token only on the sync
calls that declare `authorizationOrAdminTokenOptional`: getBlob, getBlocks,
getLatestCommit, getRecord, getRepo and listBlobs
(`dist/api/com/atproto/sync/*.js`). getRepoStatus and listRepos declare no
auth, and it answers them whatever Authorization header comes along.

`probes/sync-auth.py` sends 10 read calls with 9 kinds of header to the
reference and to `solarpds serve`. For getRepoStatus and listRepos the
reference answers 200 to a garbage bearer token, the account's own refresh
token, the other server's access token, `Basic`, `DPoP`, an unknown scheme,
and a real service token from `getServiceAuth` for that method; Solar answers
each with 400 `InvalidToken`. On the five token-taking calls Solar serves
(getBlocks is not served) the two agree, apart from the status of `Basic`
and `DPoP` (smaller notes).

Scenario. A client or tool that sends one Authorization header with every
request (a session whose app password was revoked, a service token, an HTTP
client set up with a header for all hosts) asks getRepoStatus or listRepos,
which relays and crawlers use, and gets 400 where the reference answers. I
know of no relay or AppView that sends a header to these two calls, so the
effect is likely small.

Test: `server-sync_status_token.rs`
(`crates/server/tests/review13_sync_status_token.rs`): both calls with each
of four bad headers expect 200 (2 tests fail). The control, getLatestCommit
refusing a bad token with 400 `InvalidToken` and getRepoStatus with no header
answered, passes.

How sure: sure of the difference. Fix: refuse a bad token only on the calls
whose handlers read the owner (`Params.1`), which are the reference's six
less getBlocks, not served here.

### 3. Low: a server that gives a new cursor with every page still keeps a move going for ever, and now costs memory for each cursor

What is wrong. df8e4ac's `next_cursor` (moving.rs) stops a list only when a
cursor comes back that it has seen before. `copy_blobs` (move-in,
`listBlobs`) and `send_to_new` (move-out, `listMissingBlobs`) stop otherwise
only on an empty page or no cursor. A server that gives a different cursor
each time, listing the same CIDs, keeps either going until the command is
killed, as before the change. And every cursor is kept in `seen`: a server
that sends long cursors (a JSON answer may be 4 MiB) makes the command grow
by about that much a page, where before each cursor replaced the last.
`probes/cli-probe_cursor_memory.rs`, 50 pages: peak resident 10 MiB with
one-byte cursors, 68 MiB with 1 MiB cursors, 177 MiB with 3 MB cursors. The
Pi Zero 2 W has 512 MB.

Scenario. A buggy or hostile old server (move-in) or new server (move-out)
whose cursor changes with every request, a timestamp for example, while it
ignores the cursor it is given. The move never ends; during a move-out the
account is deactivated here all that time (the message printed at the start
says what to do after Ctrl-C).

Test: `cli-fresh_cursors.rs` (`crates/cli/tests/review13_fresh_cursors.rs`),
on the stand-ins of `moving_hostile.rs`: an account with 3 blobs, every page
listing the first blob with cursor `page<N>`; `listBlobs` is asked 51 times
(the stand-in gives up after 50) where at most 10 are expected. The control,
a cursor given twice, stops after 2 pages.

How sure: sure; low because the server is one the operator chose and the
command can be stopped. Fix: stop when a page lists nothing not listed
before (for `listMissingBlobs`, nothing not sent before), or bound the
pages by the blobs the records refer to; keep a hash of each cursor, or
only the last few, and cap a cursor's length.

### 4. Low: the DID an old server names reaches the terminal with control characters

What is wrong. df8e4ac escapes control characters in what a server says when
it refuses (`Remote::refused`, using `solarpds_fetch::printable`), but
`MoveIn::begin` puts the DID from the old server's `createSession` answer
into its error as it came when it is not a did:plc:
`"{did} is not a did:plc: only those can move here yet"`. An old server can
write escape sequences to the operator's terminal. Every other remote
string I followed is escaped, parsed first, or never printed (see below).

Test: `cli-did_escapes.rs` (`crates/cli/tests/review13_did_escapes.rs`): an
old server whose session names `"\u001b[2J\u001b]0;owned\u0007"`; the error
holds the raw ESC and BEL. The control, the same escapes in a refusal's
message, comes out escaped.

How sure: sure; low. Fix: `{did:?}` or `printable`.

## Smaller notes, without tests

- **An answer lost after the directory kept the operation.** When the read
  in `still_here` does show the new server, the account stays deactivated
  here, `activateAccount` is never sent to the new server, the store's
  identity is not updated, and running `move-out` again is refused with the
  rotation-key message (`probes/cli-probe_lost_answer.rs`, output in
  test-runs.txt). docs/server.md lists this as left for now. `still_here`
  has what it needs to finish instead: the directory's state compared with
  `wanted`, and the signed-in `new`. The last line also says "the PLC
  directory refused ...'s operation: 500" for an operation it kept.
- **Errors where the operation was never sent** (`check_log`, "does not say
  what was asked of it", signing) also go through `still_here`, so if the
  directory cannot be read at that moment the account stays deactivated
  though nothing was sent.
- **`still_here` compares with the state before the move, not with this
  server.** If the directory named some other server when `move-out`
  started (an account active here with a stale entry), a stopped move makes
  it active here again and says "the PLC directory still names this server".
  It restores what was, so harmless, but the message is wrong.
- **After the operation is in** (`keep_identity` or `activateAccount` at the
  new server failing), the error says nothing of the state the account is
  in. Not new.
- **`move-in`'s "names this server" check** is `endpoint == format!("https://{}", hostname)`.
  `--hostname` is taken in any case (`Handle::new` keeps it as given), so a
  `--hostname PDS.example.com` misses an entry `https://pds.example.com`, and
  a trailing slash or `:443` in the entry is missed too. Little follows: the
  revision comparison still keeps a newer repo here from being replaced, and
  this server writes the entry itself in one spelling. With no account here
  at all, the refusal's advice to run `solarpds activate` cannot work.
- **Move-in never refreshes its access token.** With ca0e127 an old Solar
  server refuses the expired token on `listBlobs` and `getBlob` after two
  hours, as the reference already did, where before it answered an active
  account's sync calls anyway. Running `move-in` again resumes, so this
  costs a rerun on a long copy.
- **`Basic` and `DPoP` on the token-taking sync calls**: Solar answers 400
  `InvalidToken`, the reference 401 (`AuthenticationRequired`,
  `invalid_dpop_proof`). Both refuse.
- **`printable` escapes only `Cc` characters.** Bidirectional controls such as
  U+202E (`Cf`) pass and can reorder what the operator reads. Minor.
- **Budgets.** RssFile, which 9bfba7f takes as the program's pages, also
  holds SQLite's `-shm` mapping, 32 KiB here, which is written to and not
  the program's. The anon budgets have 48 and 212 KiB of room over what I
  measured.
- **`--password -`** leaves no way to give a password that is `-`. Trivial.

## What I checked and found sound

- **`still_here` where it is meant to act.** A refusal with 400 or 503 and
  nothing kept: the account is active here again and writes work
  (`review12_move_out_directory_refuses`, and the control above). A
  directory that cannot be read: it stays deactivated and the message says
  to run `solarpds activate` if the directory still names this server.
  `was_active` false (deactivated before the move): left alone. The message
  printed at deactivation covers Ctrl-C.
- **The move-in revision comparison.** `Tid` derives `Ord` on its `u64`, which
  is the string order; the reference makes each commit's rev with
  `TID.nextStr(prev)`, so a repo written to elsewhere after leaving here has a
  higher rev than the copy here, and a newer repo here is refused. Equal revs
  skip the copy as before. `review12_move_in_older_repo` and
  `review11_move_back_in` pass. `finish` still requires the same rev.
- **The "names this server" check** for a hostname given the same way each
  time, which is how this server writes the entry (`create-account` and
  `finish` both use `https://<hostname>`).
- **f60f79e.** The `MAX_TRANSFER` expression compiles for
  `armv7-unknown-linux-gnueabihf` (checked with rustc alone) and is 4 GiB on
  64-bit.
- **Remote text reaching the terminal**, apart from finding 4: refusals and
  the directory's errors go through `printable`; `solarpds_fetch` errors and
  `from_json` errors are fixed strings; listed CIDs are parsed before they
  are printed and printed with `{:?}` when they do not parse; an imported
  repo's DID is parsed before `WrongDid` prints it; `plc_directory::checked`
  prints a bad DID with `{:?}`.
- **Dropped rotation keys named, `--password -`**: as described, and
  `moving_hostile.rs` passes.
- **Lexicons (6df2c23).** lexicons.txt gains exactly the six `description`
  fields the last review listed. `compare-lexicons.mjs` now finds only its
  own three `ageassurance` artefacts. The last review's corpus (7,612 cases
  at 9bce856) through the reference's own `validateRecord` and Solar's check:
  93 differ, all of kinds that review left (legacy blob shapes, empty
  `$type`, CIDv0, blob size -1, dag-cbor blob refs, the 8 KiB uri cap,
  compiled-only types, base64url bytes); none about `$type` or integers.
  `probes/realistic-corpus.py`, 43 records written as client libraries
  write them (`$type` on facets, byte slices, images, aspect ratios,
  strongRefs, reply refs, self labels, threadgate and postgate rules,
  starter pack items, labeler policies; integers at 2^53-1 and 2^53):
  0 differ. `tools/compare-validation.sh`: 0 different, 2 known. So the
  `$type` and integer changes refuse nothing the reference takes, on what I
  tried. The `$type` check of a ref'd object and the exact union match read
  correctly against `TypedObjectSchema` and `$type()` in lex-schema 0.4.0;
  integers match `Number.isSafeInteger` in strict mode.
- **applyWrites** refuses 201 writes with the reference's message
  ("Too many writes. Max: 200"); `compare-validation.sh` agrees.
- **Sync tokens on the calls that take one.** For getRepo, getRecord,
  getBlob, listBlobs and getLatestCommit, Solar and the reference agree for a
  garbage token, a refresh token, another server's access token, a service
  token and an unknown scheme (all 400 `InvalidToken`), and for the account's
  own access token and none (answered). The firehose upgrade is routed
  before the token is looked at, so `subscribeRepos` is untouched.
  `repo.getRecord` and `repo.listRecords` ignore any header, as the reference
  does.
- **Budgets (9bfba7f).** Static x86-64 builds of 7669e03, 5799f60 and 9bce856,
  three rounds each (`probes/measure-three.sh`): the server's own memory
  (RssAnon) is 344 to 352 KiB settled and 2,880 to 2,888 KiB held for all
  three; the totals differ only by RssFile: 2,876, 2,824 and 2,900 KiB. On my
  builds 7669e03 is above 5799f60, the opposite of the commit's figures,
  which supports its point that the file pages move with layout. smaps puts
  2,940 KiB of the 9bce856 server's resident pages in the binary itself.
  9bce856 measures 3,248 to 3,252 settled (budget 3,400), 348 to 352 anon
  (400), 5,784 to 5,788 held (5,950), 2,884 to 2,888 anon (3,100).

## How to run

In a worktree at 9bce856 with the four test files copied in as
`crates/<crate dir>/tests/review13_<name>.rs`:

    cargo test --no-fail-fast -p solarpds --test review13_move_out_unsure
    cargo test --no-fail-fast -p solarpds-server --test review13_sync_status_token
    cargo test --no-fail-fast -p solarpds --test review13_fresh_cursors
    cargo test --no-fail-fast -p solarpds --test review13_did_escapes

or `sh run-findings.sh <worktree>`.

Probes (need `npm ci` in `tests/oracles/reference-pds`, and a debug build):

- `python3 -I probes/sync-auth.py <worktree> <worktree>/target/debug/solarpds`
- `probes/cli-probe_cursor_memory.rs` and `probes/cli-probe_lost_answer.rs`
  as `crates/cli/tests/review13_probe_*.rs`, run with `-- --nocapture`;
  the first takes `CURSOR_BYTES`.
- `probes/realistic-corpus.py > realistic.jsonl`, then, from
  `research/reviews/2026-12-01-5799f60/probes`, `validation-reference.mjs`,
  `probes/server-probe_validate.rs` (that review's probe, copied in as
  `crates/server/tests/review13_probe_validate.rs` with `CORPUS` and `OUT`)
  and `validation-compare.py`.
- `sh probes/build-static-at.sh <source tree> <target dir> <out dir>` for
  each commit (`git archive` gives the trees), then
  `sh probes/measure-three.sh <dir of out dirs>` and
  `python3 -I probes/smaps-files.py <out dir>`.
- `probes/trial-fix-move-out.py` is the throwaway change from finding 1.
