# Review of e8dafcf

Reviewed: e8dafcf (`Copy the blobs the records name, and finish a move the
directory took`), in a worktree checked out detached at 2fd00ba, which adds
85cc757 (the filed review of 3577c09 and doc changes), 79afdc1 (a test-only
change) and a merge. I read the code rather than the commit message, and
checked by running things.

The reference is `@atproto/pds` 0.6.1 with `@did-plc/server` from
`tests/oracles/reference-pds` (`npm ci` in the worktree), read in `dist`
and run on this machine. Nothing was sent to the real plc.directory or to
any real PDS or relay. I did not read Tranquil, MetalBear or ezpds.

Builds are debug, x86_64, loopback. 2fd00ba in the worktree's own
`target/`; 3101bb4 (e8dafcf's parent) from `git archive` into a scratch
directory with a target of its own, to compare. When done I deleted both
targets, the scratch copy and the reference's `node_modules`.

`cargo test --workspace --no-fail-fast` at 2fd00ba, with my files in
place: the two finding tests fail, everything else passes (146 binaries of
the project's own, 444 passed, none failed, 2 ignored:
`a_real_server_over_tls` and `measure_with_default_limits`, not run).
test-runs.txt section 1.

Layout:

- `tests/cli-<name>.rs`: `crates/cli/tests/review16_<name>.rs` in the
  worktree, left there untracked. Each finding test fails at 2fd00ba, 3 of
  3 runs; each file has a control that passes.
- `probes/reference-move-in.py`: runs the reference and its directory with
  a proxy of mine in front of the directory that can answer an operation
  with a 504, and moves accounts in with this program
  (`WORK=<dir> python3 -I reference-move-in.py <worktree> <solarpds> [<3101bb4 solarpds>] [scenario...]`).
- `probes/cli-probe_deactivate_fails.rs`: a probe for a note below (drop
  in as `crates/cli/tests/review16_probe_deactivate_fails.rs`; it is left
  there untracked too).
- `probes/trial-fixes.diff`: a throwaway change to see that both findings
  can be fixed. Not a proposed patch.
- `test-runs.txt`: every run this README quotes.
- `run-findings.sh <worktree>`: copies the two finding tests in and runs
  them.

## Findings

### 1. Low: a write at the old server before the command is run again leaves no command that finishes the move

What is wrong. After an operation sent with no answer, `MoveIn::finish`
(crates/cli/src/moving.rs) now says "Once it answers, run this same
command again: if the directory names https://<hostname> by then, that
finishes the move". Run again, `finish` reaches the new check
(`canonical(&state) == canonical(&wanted)`, line 696) only after it has
compared the old server's latest revision with the copy here (lines
632-641). Until the move finishes the account is still active at the old
server, and an app still signed in there can write to it until it looks
the DID up again. One post or like there before the
operator runs the command again, and each message sends them to a command
that refuses:

- the same command: "has been written to at <from> since it was copied
  here; ... run move-in again without --token to copy it again";
- `move-in` without `--token`: "the PLC directory names this server for
  <did>, not <from>: to make the account active here again, run `solarpds
  activate`" (lines 505-515, unchanged by e8dafcf). It could not copy the
  repo again anyway: `copy` checks the old server's commit against the key
  the directory names, which is now this store's;
- `solarpds activate`: "the store has no DID document for <did>: give it
  one with identity first".

The directory names this server, where the account is deactivated, so
the account is unreachable for anyone resolving its DID; the old server
still has it active. Only `identity --any-key` with the directory's
document and then `activate` get it going (the review of 3577c09 found
that path), and no message names them; the old server then still needs
`deactivateAccount` by hand. The writes made at the old server in between
cannot come here in any case, since its commits are signed with a key the
DID no longer names.

The same "run `solarpds activate`" message is also what an operator gets
who, following the advice's other branch ("if it still names <old>, ...
run move-in without --token for a new one first"), looked at the directory
before it showed the operation and runs the first half after it does. Read,
not tested separately.

Against the reference (`reference-move-in.py`, scenario `gap`,
test-runs.txt section 6): the directory keeps the operation and the proxy
answers 504; a post on the reference; then the same command, `move-in`
without `--token` and `activate` give exactly the three refusals above,
and the account stays deactivated here and active there.

Scenario. The directory, or something in front of it, gives no answer
(a 5xx, a timeout, a read-back that fails) and keeps the operation, and
the account is written to at the old server before the operator runs the
command again: the advice says to wait until the directory answers, so
minutes or hours.

Test: `tests/cli-finish_after_write.rs`
(`crates/cli/tests/review16_finish_after_write.rs`), on the stand-ins of
review15_finish_advice.rs: a directory that answers 504 and keeps the
operation 2.5 s later. Once it names this server, the old server's
`getLatestCommit` and `getRepo` give a commit one record later. The test
then does what each message says, as worded now: the same command, then
`move-in` without `--token`, then `activate`, and checks that the account
is active here. Fails at 2fd00ba, 3 of 3 runs. The control, with nothing
written there, finishes with the same command, as review15_finish_advice
does. A fix that words different advice would need the test's chain
changed.

How sure: sure; the stand-in and the reference agree. Low because it
needs an unknown answer first, as finding 2 of the review of 3577c09 did,
and the account can be brought back by hand.

Fix. When the directory already names this server with this store's keys,
take that first, before the revision and blob checks, and finish, saying
what the old server holds that is newer and cannot be copied. Have the
first half, when the directory names this server and the store has no DID
document for the account, say to run `move-in ... --token` rather than
`activate` (the token is not used on that path). `probes/trial-fixes.diff`
does the first part: the test passes, and the reference run finishes with
"has been written to at ... since it was copied here; that is lost"
(section 9). The two CLI tests that fail with the trial change fail for
its other part (finding 2).

### 2. Low: a blob the old server will not give stops every first half, so `--leave-missing-blobs` is never reached

What is wrong. `copy_blobs` now asks the old server for every blob the
records here refer to and the store lacks, in order of CID, and still
returns at the first `getBlob` that is refused (`old.open(...)?`, line
771). That ends the first half before `requestPlcOperationSignature`, so
no code is asked for. Run again, it stops at the same blob, and none after
it is ever asked for. `--leave-missing-blobs` is a flag of the second half,
which needs the code. docs/identity.md says the flag is "for one the old
server has lost for good"; the fix for the review of 53edacf (finding 1)
had a missing blob end in the second half refusing unless it is given.
That holds for a first run cut short (review11_move_in_missing_blobs
passes) but not for a blob the old server cannot give.

What e8dafcf changed. Before, the first half asked only for the blobs the
old server listed; one it did not list was counted as missing, and the
second half then refused unless the flag was given. Now every blob the
records here name is asked for, so any of them the old server refuses
stops the move. Against the reference:

- A reference this program counts and the reference does not
  (scenario `odd`, section 6). The reference's getBlob answers only for a
  CID some record of the account names in its `record_blob` table
  (`hasRecordsForBlob`, 400 `BlobNotFound` otherwise), and it fills that
  table with `enumBlobRefs(record, { allowLegacy: true, strict: false })`.
  `blob_refs` (crates/repo/src/record.rs) takes some shapes that does not:
  an old-form `{"cid", "mimeType"}` with an empty MIME type, and a typed
  reference whose `mimeType` has no `/` or whose `size` is negative (other
  than -1) or above 2^53. A record holding an old-form reference with an
  empty MIME type, written to the reference: at 3101bb4 the first half goes
  through ("1 the records refer to not here"), the second half refuses, and
  with `--leave-missing-blobs` the account moves. At 2fd00ba every first
  half stops at "refused com.atproto.sync.getBlob: 400 BlobNotFound".
- A blob the reference has lost (scenario `lost`: its file removed). Its
  getBlob answers 400 "Blob not found", and its `listBlobs` lists it (it
  reads `record_blob`), so this stopped at 3101bb4 too. Read, not run: the
  same holds for a blob taken down there (`getBlobMetadata` skips
  soft-deleted rows) and for a record imported there without its blob,
  which leaves a `record_blob` row and no `blob` row.
- A server that lists the blobs it holds rather than those its records
  name: the stand-in of the test below, which passes at 3101bb4 (section
  4).

The way past is to get a code some other way and run the second half with
`--leave-missing-blobs`: the first half has imported the repo and set the
signing key before it stops. That moves the account without every blob
after the refused one in order of CID, even those the old server has
(scenario `workaround`, section 7: a refused CID that sorts first, three
images the reference holds, none of them here after the move, and the
account deactivated there).

Scenario. An account whose old server cannot give one blob its records
name: one lost or taken down there, one left behind by an earlier move to
that server, or a malformed reference like the one above. I do not know
how common these are.

Test: `tests/cli-lost_blob.rs` (`crates/cli/tests/review16_lost_blob.rs`).
A stand-in old server with three images has lost the first in order of
CID, answering getBlob for it as the reference does (400 `InvalidRequest`
"Blob not found"), and lists the other two. The test runs the first half
twice and expects the two images copied and a code asked for, then the
second half refusing without the flag and moving the account with it. At
2fd00ba both first halves stop at the lost blob with nothing copied and no
code asked for; fails 3 of 3 runs. It passes at 3101bb4 (section 4). The
control, nothing lost, passes.

How sure: sure of the mechanism, shown with the reference for both the old
and the new cases. Low because it fails safe, before anything reaches the
directory; but the only way through loses blobs that are there.

Fix. Let `copy_blobs` pass over a blob the old server refuses, saying so,
and stop only for a failure of the store (and perhaps after many refusals
in a row, so that a server that is down is not asked thousands of times).
The same goes for `add_blob`'s `WrongSize` and `TooLarge`, which stop the
first half for good the same way, before e8dafcf too. The count of blobs
still missing is then said, the code is asked for, and the second half
refuses as it does now. `probes/trial-fixes.diff` does only the refused
getBlob: the test passes, and with the reference the `odd` account gets
to "1 the records refer to not here" and a code (section 9). In the CLI
suite only `moving_hostile::control_characters_from_the_old_server_are_escaped`
and `review13_did_escapes::control_characters_in_a_refusal_are_escaped`
then fail, because they expect the first half to stop at a refused getBlob;
the refusal is still printed escaped (section 5).

## Smaller notes, without tests

- **A `deactivateAccount` that fails after the account is active here is
  never sent again.** Not new in e8dafcf; `finish_after` keeps the order of
  the code it replaced. The run ends with only "refused
  com.atproto.server.deactivateAccount: 502", not that the move otherwise
  finished, and the same command run again says "<did> is already here, and
  active" and asks nothing of the old server, so the account stays active
  in both places until someone deactivates it there by hand
  (`probes/cli-probe_deactivate_fails.rs`, section 10).
- **Finishing needs the old server.** The new path runs after `begin`
  signs in to the old server and after `getLatestCommit` there. If the old
  server is gone once the directory has taken the operation, the same
  command cannot finish; `identity --any-key` and `activate` can. Read, not
  run.
- **`missing_blobs` looks only at the `blob` table.** The old loop used
  `Store::blob`, which also checks that the file exists. The store writes
  the file before the row, so a row without a file comes only from outside;
  the second half's check uses the same table, so the two agree. Read.
- **The path that skips sending also skips `handle_free`.** `set_identity`
  refuses a handle another account holds (`HandleTaken`), so a handle
  taken here between the runs stops it with an error, not a clash. Read.
- **docs.** docs/identity.md still says `--leave-missing-blobs` is "for one
  the old server has lost for good" (finding 2), and that the first half
  refuses "a move while the directory names this server, where the account
  here is the one that counts and is to be activated instead" (finding 1).
  docs/server.md's account of the review of 3577c09 leaves out its note
  that a lost blob stops the first half.

## What I checked and found sound

- **The new path cannot be reached by a directory naming this server for
  another reason.** It needs the directory's state to equal, field for
  field, the one this move asks for: this store's rotation key after the
  `--recovery-key`s given, in that order; this store's signing key for the
  account; `https://<hostname>`; everything else as it was. Only a holder
  of one of the DID's rotation keys can make that state, and it is the
  state the move wants whoever made it. The account must be here and
  deactivated, and the revision and missing-blob checks still run before
  it (finding 1 is about that order). The note on dropped rotation keys
  prints nothing on that path, since none are dropped.
- **Each answer, against the reference** (section 6).
  - Taken: the same command finishes ("names this server for <did>
    already: finishing the move"), active here, deactivated there; run
    once more, "already here, and active".
  - Taken, and the account deactivated at the reference by hand before the
    run again: the same command still finishes. The reference lets a
    deactivated account sign in, answers its owner's `getLatestCommit`
    (`assertRepoAvailability` passes the owner), and takes a second
    `deactivateAccount`.
  - Not taken: the same command is refused "400 InvalidToken: Token is
    invalid", since the reference spends the code when it signs
    (`assertValidEmailTokenAndCleanup`), which the advice warns of; then
    `move-in` without `--token` says "copied here already" and asks for a
    new code, and the second half with it moves the account. The advice
    names the old server as the directory names it (review15's second test
    passes).
  - `before` falls back to `--from` only if the directory names no PDS.
- **`copy_blobs`, apart from finding 2.** A first run cut short carries on
  where it left off and the second half refuses while a blob is missing
  (review11_move_in_missing_blobs). Bytes that are not the blob asked for
  are said and not kept; if they are another blob the records name, they
  are kept as that one, and the one asked for stays missing. No list is
  read, so a listing that grows, repeats or never ends cannot matter
  (moving_hostile and review13_fresh_cursors, changed by the commit, check
  that none is asked for, which is what the code does).
- **Nothing the reference would serve is missed.** Its getBlob serves
  only CIDs its own records name, and the records here are its records at
  the same revision, so what the store lacks is what its getBlob serves,
  except for the shapes in finding 2. A blob stored under another account
  cannot be named by a record the reference wrote (its writes look in the
  account's own `blob` table); one named by an imported record is a missing
  blob there, as in finding 2. The outbound client follows no redirect, so
  a getBlob that redirects is refused, before e8dafcf and after; the
  reference's getBlob streams and never redirects.
- **Many blobs.** 3,000 images from the reference (section 8): the first
  half took 16.6 s at 2fd00ba and 14.1 s at 3101bb4 when 2fd00ba ran first,
  14.3 s and 18.0 s when 3101bb4 ran first; peak RSS 11,508 to 11,884 KiB
  in each. One `getBlob` a blob as before, less one `listBlobs` per 500. The
  list held is 36-byte CIDs, about 3.6 MB for 100,000, where the old
  `Listing` held up to `2N + 1000` names. Over the internet each `getBlob`
  is a new connection with its own TLS handshake, as it was.

## How to run

In a worktree at 2fd00ba (or e8dafcf):

    sh run-findings.sh <worktree>

or copy `tests/cli-*.rs` in as `crates/cli/tests/review16_*.rs` and run

    cargo test --no-fail-fast -p solarpds --test review16_finish_after_write --test review16_lost_blob

The reference probe needs `npm ci` in `tests/oracles/reference-pds`, then

    WORK=<dir> python3 -I probes/reference-move-in.py <worktree> <worktree>/target/debug/solarpds [<3101bb4 solarpds>] [scenario...]

with scenarios `taken gap deactivated untaken odd workaround lost many`
(`MANY=<n>` sets the images for `many`, `OLD_FIRST=1` runs 3101bb4 first).
`git apply probes/trial-fixes.diff` for the throwaway change.
