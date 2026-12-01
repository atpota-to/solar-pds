# Review of 53edacf: new did:plc accounts, deactivation, moving in and out

Reviewed at 53edacf (`git log --oneline -1` gives `53edacf Move an account
in from another PDS and back out`). The range is `git diff b47de1f 53edacf
-- crates tools tests/oracles`: b56aa3c (create-account with a new
did:plc), be1565a (deactivate and activate), d404ee1 (the fixes for the
review of b47de1f: closing connections' places in serve.rs, refresh-token
clearing in session.rs) and 53edacf (move-in, move-out, the streaming
outbound client). I read docs/identity.md and docs/server.md for what is
intended, and compared with `@atproto/pds` 0.6.1 (the npm copy, and the
same version run on this machine by tests/oracles/reference-pds/run.mjs)
and `@did-plc/server` 0.0.1.

Layout:

- `tests/<crate dir>-<name>.rs`: each is `crates/<crate dir>/tests/review11_<name>.rs`
  in the worktree, self-contained. Each finding test fails at 53edacf;
  each file has a control that passes there.
- `probes/`: `reference-probes.py` runs the reference PDS and directory and
  checks findings 1, 2, 3 and 8 against them; `*-measure_*.rs` are test
  files to drop into a crate's `tests/` for the measurements below (they
  are not left in the worktree).
- `test-runs.txt`: the output of every test and probe named here.

Builds: 53edacf in the worktree with its own `target/`. b47de1f from `git
archive b47de1f` with `CARGO_TARGET_DIR` set to a directory of its own,
checked to hold b47de1f's code (its serve.rs has no `fn closing`, its
session.rs no `CLEAR_SPENT_TOKENS`). Debug builds unless I say release. All
on an x86_64 machine over loopback. I have no Pi, so every time below is
from this machine.

At 53edacf, `tools/compare-moving.sh` passes in the worktree, and `cargo
test --workspace` passes apart from the review11 files (116 of 124 test
binaries all ok; the 8 others are mine).

## Findings, most serious first

### 1. Medium: move-in can finish with blobs missing, and says nothing about it

What is wrong. `MoveIn::copy` (crates/cli/src/moving.rs) takes an account
that is already in the store and deactivated to be a finished copy: it
prints "was copied here already; asking for a new code" and copies nothing.
But the first run makes that account (the repo is imported, deactivated)
before it copies a single blob, then sets the signing key, then copies the
blobs one by one, then the preferences. A first run that fails anywhere
after the import, a connection reset or a 30 s read timeout on one blob, or
the old server restarting, leaves exactly that state. Run again, as anyone
would after an error, the first half copies nothing more; the second half
signs the move at the old server, sends it to the directory, activates the
account here and deactivates it there. Nothing in `finish` looks at blobs.
The records here refer to images that are not here, and the old server, the
account now deactivated there, no longer serves them to anyone but the
owner.

The same end comes with no failure at all if the old server gives back
bytes that are not the blob its records name (a recompressed image, a
proxy, a bug): `add_blob` answers `NotReferenced` and `copy_blobs` passes
over it without a word. The first run then says "9 records and 2 blobs"
when three were listed.

Scenario, against the reference: an account on the reference PDS with one
image; `move-in` with the old server's `getBlob` answering 502 once (a
proxy on this machine does it); the first run fails with "refused
com.atproto.sync.getBlob: 502"; run again, it says "copied here already";
`--token` finishes the move. Here: active, "0 blobs of the 1 the records
name". The reference: deactivated, `getBlob` 400. (`probes/reference-probes.py`,
part D, in test-runs.txt.)

Test: `cli-move_in_missing_blobs.rs` (`review11_move_in_missing_blobs.rs`).
A stand-in old PDS and directory, three images. Cut short at the second
blob, the move finishes with `[true, false, false]`; with the third blob's
bytes changed, `[true, true, false]`. The control, nothing going wrong,
gets all three.

How sure: sure. The code path is short and both the stand-in and the
reference show it. A fix could have `copy` carry on with the blobs (and
the signing key and preferences) when the account is here and deactivated,
and have `finish` refuse while any blob a record refers to is missing; the
store already knows both sets (`record_blob` and `blob`).

### 2. Medium: move-out loses whatever is written here while it runs

What is wrong. `move_out` exports the repo while the account is still
active here, then sends it, lists and sends the missing blobs, sends the
preferences, asks for the recommended credentials, signs and sends the PLC
operation, activates the account at the new server, and only then
deactivates it here. The server goes on running beside the command, and
nothing stops it taking a write in that time or checks for one afterwards.
`move-in` has exactly this check for the other direction ("refuses if
anything has been written to the old server since the copy, which would be
lost"); `move-out`, the direction where this program controls the old side,
has none. A post made from the owner's phone during the move stays in an
account here that is then deactivated and not served; the new server never
has it. On a Pi with a home upload link, sending a large repo and its blobs
can take many minutes, so the window is not small.

Scenario, against the reference: an account moved in from the reference and
written to here; `move-out` back to the reference, with `solarpds write`
run here at the moment the repo arrives there (a proxy on this machine runs
it). `move-out` reports success. The reference holds "first, on the
reference" and "written on solar", not "written during the move out"; the
store here holds it, deactivated. (`probes/reference-probes.py`, part C.)

Test: `cli-move_out_loses_writes.rs` (`review11_move_out_loses_writes.rs`).
A stand-in directory and new PDS; when `importRepo` arrives, a post is
written to the store with `solarpds write`. `move-out` succeeds, and the
commit the new server was sent is not the commit the store holds. The
control, with no write, sends the commit the store holds.

How sure: sure. Deactivating first (and activating again if the move
fails), or comparing the commit after the operation is sent and before the
account is deactivated here, would each close it.

### 3. Medium-low: an account moved out cannot be moved back in

What is wrong. The same branch as finding 1, from the other side.
`move-out` leaves the account here deactivated with the repo as it was when
it left. Moving it back with `move-in` finds it "copied here already" and
copies nothing; the second half compares the old server's latest revision
with the stale one here and refuses, correctly, "the copy here would lose
that". Every later run does the same, and there is no command that removes
an account or replaces its repo (`import` refuses an existing account), so
the account cannot come back without editing the SQLite file by hand.
docs/identity.md covers moving back the other way ("signs in there if the
account is there already, as when moving back") but not this way. Nothing
is lost; the account stays where it is.

Scenario, against the reference: the round trip of compare-moving.sh
(reference, here, reference), then one post on the reference, then
`move-in` again: "copied here already", then "has been written to at
http://localhost:... since it was copied here; the copy here would lose
that". (`probes/reference-probes.py`, part B.)

Test: `cli-move_back_in.rs` (`review11_move_back_in.rs`). The store holds
the account as move-out leaves it; a stand-in PDS holds it with two posts
more. Both halves, run twice, fail. The control, the same account with
nothing of it here, moves in.

How sure: sure of the behaviour. How much it matters depends on how often
owners move back; the round trip is what the build plan's check exercises.

### 4. Low: since d404ee1, a closing connection outranks every newcomer for two seconds

What is wrong. d404ee1 has `Place::closing` (crates/server/src/serve.rs)
set `waiting_since` to now plus `PATIENCE`, two seconds in the future, so
that the connections that began waiting before then give way first. A
connection just accepted, whose first request has not yet fully arrived, is
one of those: `admit` marks it waiting from the moment it is accepted. So
when every place is held, and the closing connections began closing less
than two seconds ago, the next arrival takes the newcomer's place, not a
closing one's.

A client that wants to keep others out needs only cheap requests: it fills
the 64 places with connections that each ask for something small with
`Connection: close` and then stay open (the server waits up to two seconds
on each), and opens another every few tens of milliseconds. Every newcomer
whose request takes longer than that to arrive, which is any client a
network away, is shut before it is read. At b47de1f the closing
connections were the oldest and gave way first, and a newcomer kept its
place until about 64 more connections had arrived after it, so the same
effect needed about 64 times the rate.

The review of b47de1f wanted the opposite for its case (an idle crowd
taking a closing connection's place while a client is still sending a
refused body). At admission an idle newcomer cannot be told from one whose
request is in flight, so the two pull against each other. One way to have
both: protect a closing connection only while the client is still sending
to it; the attacker's connections here send nothing after their request.

Test: `server-closing_outranks_newcomers.rs`
(`review11_closing_outranks_newcomers.rs`). Default limits, 64 closing
connections, a newcomer whose request arrives 150 ms after it connects, and
one more closing connection 30 ms after the newcomer. At 53edacf the
newcomer's connection is shut unanswered (5 of 5 runs); at b47de1f it is
answered (5 of 5). The control, with nobody after the newcomer, passes at
both.

How sure: sure of the mechanism. Unsure it matters as deployed:
docs/trying-it.md puts Caddy in front on the same machine, and then the
server's connections come from Caddy, which closes its side as soon as an
answer ends the connection (so a closing connection ends at once) and
sends each request head without delay. I did not test behind Caddy. It
matters when the port is reached directly.

### 5. Low: since d404ee1, a session keeps a refresh-token row for every refresh it has ever made

What is wrong. `CLEAR_SPENT_TOKENS` (crates/store/src/session.rs) keeps a
used token "while any later token of its session is still good". Every
refresh gives the new token 90 days, so a session in regular use never runs
out, and none of its rows is ever cleared: one per refresh, for as long as
the app is used. Each refresh and each sign-in of the account runs the
recursive `keep` query over all of them (joining on `next_id`, which has
no index) inside an immediate transaction, and signing out walks the chain
back the same way. The cost of each grows without bound with the age of
the account's sessions. At b47de1f a session held one or two rows however
long it lived; the reference clears a used token after its grace too.

Measured (release, this machine, rows put in place as 53edacf leaves them;
`probes/store-measure_aged_session.rs`): about 4 µs a row. A refresh with
4,380 rows behind the session (a year of refreshing every two hours, as the
Bluesky app does when its access token runs out) took 22 ms, a sign-in 21
ms, signing out 29 ms; with 50,000 rows (a client that refreshes every
minute for five weeks), 195, 193 and 358 ms, all of it holding the store.
A Pi Zero 2 W is several times slower than this machine; I have not
measured there.

Test: `store-refresh_rows_grow.rs` (`review11_refresh_rows_grow.rs`). One
session refreshed 1,000 times two hours apart leaves 1,001 rows at 53edacf
and 2 at b47de1f. The control checks the aged session still refreshes and
signs out.

How sure: sure of the growth and of the timings here; the size of the
effect on a Pi is an estimate. Keeping a session id on each row (with an
index), so that signing out finds the whole session without the chain,
would let used tokens go after their grace again.

### 6. Low: the outbound client bounds an answer's head only by the body's limit, 4 GiB for the move commands

What is wrong. `read_head` (crates/fetch/src/lib.rs) holds the head in
memory until it sees the blank line, refuses only past `max_answer`, and
searches the whole head again from its start after every 8 KiB read. Before
53edacf every caller used 1 or 2 MiB. `move-in` now opens `getRepo` and
`getBlob` with `max_answer` at 4 GiB (`MAX_TRANSFER`), so a server that
sends a head with no end is read up to 4 GiB, eight times the Pi's memory,
in time that grows with the square of its size.

Measured (release, `probes/fetch-measure_head.rs`): a 2 MiB head took 0.13
s, 4 MiB 0.45 s, 8 MiB 1.8 s, 16 MiB 7.2 s, 32 MiB 40 s, peak resident
memory growing with it. In practice a hostile old server pins a core for
hours long before memory runs out. Only a server the owner chose to move
from (or to, for `send_file`'s answer, which is read with 4 MiB) can do
this, and the command can be interrupted, hence low.

Test: `fetch-head_without_end.rs` (`review11_head_without_end.rs`). A 4 MiB
head with no end, asked as move-in asks: read whole (18 s in debug) and
then refused only because the connection ended. The control, with the 1
MiB limit the directory is asked with, is refused with `TooLarge`.

How sure: sure. A head limit of its own (tens of KiB), and searching only
the newly read bytes, would fix both parts.

### 7. Low: create-account finds a taken handle only after publishing the new DID

What is wrong. `create_plc_account` (crates/cli/src/main.rs) sends the
genesis operation to the directory, makes the account, and only then
gives it its handle and document with `set_identity`, which is where a
handle already held by another account here is found. The command fails,
but each try has published a DID for good that names this server and a
handle it does not have, and left an active account here with no handle
and no document. Those accounts emit `#identity`, `#account` and
`#commit` events like any other, and their DIDs say this server hosts
them.

The same order is in `move-in`'s second half: `keep_identity` runs after
the operation naming this server has gone to the directory, so a handle
held here by another account stops the move half way, the DID naming a
server where the account is deactivated and the old server still active.
Running `finish` again cannot mend it, since the old server's key no longer
signs for the DID. I found this by reading and did not test the move-in
case.

Test: `cli-handle_taken_after_directory.rs`
(`review11_handle_taken_after_directory.rs`). Three tries with the same
handle publish three DIDs and leave three accounts, two of them without a
handle. The control makes two accounts with two handles.

How sure: sure for create-account. Checking the handle before anything is
sent would fix both.

### 8. Low: four answers for a deactivated account differ from the reference

Checked against the reference run on this machine
(`probes/reference-probes.py`, part A):

- A write is refused with `AccountDeactivated` and status 400; the reference
  refuses it from `AuthVerifier.findAccount` with `AuthRequiredError`,
  status 401. A client that tells an authentication failure from a bad
  request by its status takes the two differently.
- `describeRepo` answers `RepoNotFound`; the reference answers
  `RepoDeactivated`, as the sync calls do here.
- `resolveHandle` (and `/.well-known/atproto-did`) still give the DID for
  the account's handle; the reference's `getAccount` leaves deactivated
  accounts out and answers `HandleNotFound`.
- The sync calls refuse the account's own token; the reference lets the
  account itself read its deactivated repo (`isUserOrAdmin` in
  `assertRepoAvailability`): `getRepo` with the owner's token is 200 there.

Test: `server-deactivated_answers.rs` (`review11_deactivated_answers.rs`),
one test for each, and a control with the account active.

How sure: sure of each difference; each is small.

## Smaller notes, without tests

- **Rotation keys on move-in.** `finish` replaces the DID's rotation keys
  with the `--recovery-key`s given and this store's key, as documented. An
  owner who had a recovery key at the old server and does not give it
  again loses it without a word; `move-out`, by contrast, keeps the other
  keys. A line saying which keys are being dropped would help.
- **Windows the reference also has.** In `move-in`'s second half the old
  server stays active from the revision check until `deactivateAccount` at
  the end, so a write there in those seconds is lost. And after the move
  the current commit is still the one signed by the old server's key until
  the next write here (relays checking the `#sync` event's signature
  against the new document would refuse it). The reference's `importRepo`
  keeps the imported commit block too, so neither is a difference from it.
- **An interrupted move after the operation is sent.** Re-running cannot
  recover (the old server's key no longer signs; for move-out, this store's
  key is no longer listed). The doc says to finish with `activate` and
  `deactivate` by hand, but `activate` needs a stored document first
  (`identity`), and activating at a new server or deactivating at an old
  one needs a tool this program does not provide.
- **What a hostile remote can do beyond finding 6.** Repeat a `listBlobs`
  or `listMissingBlobs` cursor forever, and the command loops forever.
  Error messages from remote servers and the directory (`refused`, `said`)
  are printed with control characters intact, so terminal escape sequences
  reach the operator's terminal. Neither is serious for a command the
  operator runs and can interrupt.
- **Passwords and http.** `--password` (and `--token`) are on the command
  line, visible to other local users in the process list and kept in shell
  history; `--from` and `--to` accept `http://` without a word, which sends
  the account's full password in the clear.
- **JSON answers.** Remote JSON is read up to 4 MiB; with the existing
  `review_memory` test that costs 45 to 67 MB at the peak. Acceptable.

## What I checked and found sound

- `plc::state_of` is the old `plc_operation` parsing moved out unchanged;
  `check_log` is unchanged. `plc_directory` puts only a DID that is exactly
  `did:plc:` and 24 base32 letters in a URL, reads at most 1 MiB, checks the
  whole chain before believing it, and reads an operation back after
  sending it.
- Who can move an account. No XRPC method here signs PLC operations;
  `getServiceAuth` refuses the reference's protected methods and needs a
  privileged app password for `createAccount`. Only the command line, with
  the store's rotation key, moves an account. In `move-in`, the operation
  the old server signs is checked to follow the chain and to say exactly
  what was asked before it is sent, so a hostile old server cannot slip in
  a key or a service; the repo is checked against the DID and the key the
  directory names, and a revision in the future is refused. In `move-out`
  only this store's key signs, the owner's other keys stay ahead of the new
  server's, and the result is read back from the directory.
- The rotation key and new signing keys come from /dev/urandom and are
  refused into a store others can read.
- Events. `activate` appends `#account` (active), `#identity` and `#sync`
  (the signed commit alone) in one transaction, in the reference's order
  and shape (`sequenceAccountActivation`); `deactivate` appends `#account`
  with `status: deactivated`; an import appends nothing, as the
  reference's `importRepo` sequences nothing. `getRepoStatus` gives `rev`
  only while active and `listRepos` gives `head`, `rev`, `active` and
  `status`, as the reference does. A session for a deactivated account says
  `active: false` and its status. All writes go through `Store::write`,
  which refuses a deactivated account; uploads and preferences still work,
  as in the reference.
- Schema version 8 adds one nullable column; the old-version tests pass.
- The streaming client's framing: chunked bodies, lengths, and bodies that
  run to the end of the connection (a clean end only) are read as they
  come, cut short bodies are errors, the body limit holds as it streams,
  interim answers are read past, and memory is one 16 KiB buffer; the
  import and the blob intake read 64 KiB at a time, so the buffer's
  `drain` costs nothing much.
- d404ee1's two fixes do what they say: `review10_sign_out_after_grace` and
  `review10_closing_place_taken` pass, as do the `review9_*` tests, and my
  control signs out an aged session completely. Findings 4 and 5 are what
  they cost.

## How to run

    cargo test -p solarpds --test review11_move_in_missing_blobs
    cargo test -p solarpds --test review11_move_out_loses_writes
    cargo test -p solarpds --test review11_move_back_in
    cargo test -p solarpds --test review11_handle_taken_after_directory
    cargo test -p solarpds-server --test review11_closing_outranks_newcomers
    cargo test -p solarpds-server --test review11_deactivated_answers
    cargo test -p solarpds-store --test review11_refresh_rows_grow
    cargo test -p solarpds-fetch --test review11_head_without_end
    python3 -I probes/reference-probes.py <worktree> <worktree>/target/release/solarpds
