# Review of 53edacf..5799f60

Reviewed at 5799f60 (`git log --oneline -1` gives `5799f60 Run the ARM
tests in one job for each processor`), checked out detached in the
worktree. The range is 00df698 (closing connections), 7669e03 (lexicon
validation), 5141952 (deactivated answers), 532ba88 (outbound head limit),
4b2cd54 (handle checked first), 3721989 (refresh-token sessions), 4b4add0
(move-in resume, move-out rollback), 8723a19 and 5799f60 (docs, CI). I
read the code rather than the commit messages and docs, and checked claims
by running things.

The reference is `@atproto/pds` 0.6.1 from `tests/oracles/reference-pds`
(`npm ci` in the worktree), read in `dist` and run on this machine with
`run.mjs` and its local PLC directory. For record validation I also loaded
its own `validateRecord` (`dist/repo/prepare.js`) and its compiled lexicons
directly in Node, which is what it validates with. Nothing was sent to any
real directory, PDS or relay.

Builds: debug unless I say release, in the worktree's own `target/`, on an
x86_64 machine over loopback. I have no Pi; every time here is from this
machine. I ran nothing under emulation: none of the findings depends on
timing. I built nothing for armv7 (the coordinator says the 32-bit build
failure at 5799f60 is known and fixed at f60f79e).

Before adding any file, `cargo test --workspace` passes at 5799f60: 122
test binaries, every result 0 failed, the `review11_*` tests among them.

Layout:

- `tests/<crate dir>-<name>.rs`: each is `crates/<crate dir>/tests/review12_<name>.rs`
  in the worktree, left there untracked. Each finding test fails at
  5799f60; each file has a control that passes there.
- `probes/`: Node and Python probes against the reference, and four Rust
  probes (`*-probe_*.rs`) to drop into a crate's `tests/` as
  `review12_probe_<name>.rs`; `run-probes.sh` runs them all. They are not
  left in the worktree.
- `test-runs.txt`: the output of the finding tests and of every probe.
- `run-findings.sh`: runs the four finding tests in a worktree.

## Findings, most serious first

### 1. Medium: a move-out the PLC directory refuses leaves the account deactivated here, and active nowhere

What is wrong. 4b4add0 has `move_out` (crates/cli/src/moving.rs)
deactivate the account here before it sends anything, and the docs say "If
anything fails before the operation goes to the directory, the account is
made active here again" (docs/identity.md; docs/server.md says "activates
it again if the move stops before the directory is told"). The code makes
it active again only when `send_to_new` fails. After `send_to_new`
returns, the steps that still come before the directory has the operation
all return with `?` and leave the account deactivated: `log.last()` and
`plc::cid`, `plc::sign`, and in `send_operation` the `check_log` check, the
"does not say what was asked" check, and `plc_directory::submit` itself.
The directory then still names this server, the new server holds a
deactivated copy, and this server refuses writes, answers
`RepoDeactivated` to the sync calls and `describeRepo`, and no longer
resolves the handle. Deactivating appended an `#account` event with
`status: deactivated`, so relays and AppViews take the account as
deactivated too. The output ends with the directory's refusal; nothing
says the account is still deactivated or that `solarpds activate` is
needed.

The same end comes from a `move-out` interrupted (Ctrl-C, a lost SSH
session) while `send_to_new` uploads the repo and blobs, which the commit
itself says can take minutes on a Pi; nothing restores the account then
either. After the operation is in the directory (the read-back failing,
`keep_identity`, `activateAccount` at the new server), reactivating here
would be wrong; the account is again active nowhere, which the review of
53edacf noted.

Scenario. A move-out at a moment the directory is down or rate-limits
(503, 429) or refuses the operation. The repo, the blobs and the
preferences reach the new server; the operation does not reach the
directory; the account shows as deactivated everywhere until the operator
notices and runs `solarpds activate`. Running `move-out` again also
recovers, if the directory has come back.

Test: `cli-move_out_directory_refuses.rs`
(`crates/cli/tests/review12_move_out_directory_refuses.rs`), built on the
stand-ins of `moving_safely.rs`, with a directory that answers 503 to
every operation after the genesis. The move fails, the directory still
names `https://pds.solar.test`, and the account is left deactivated here
(3 of 3 runs). The control, the directory taking the operation, ends with
the account deactivated here and the directory naming the new server.

How sure: sure. The code path is short and the test shows it. A fix:
reactivate on any failure up to the submit; when the submit itself fails,
read the DID back from the directory and reactivate only if it still names
this server; and on a failure after the operation is in, say plainly what
is left to do.

### 2. Medium-low: every lexicon field named `description` is missing, so profiles, feed generators, lists, starter packs, link cards and label definitions take any description as `valid`

What is wrong. `tools/extract-lexicons.mjs` drops the prose from the
lexicon documents with `strip`, which removes every key named
`description` from every object, including the `properties` maps, where
`description` is the name of a field. So `crates/lexicon/src/lexicons.txt`
has no `description` field in:

| definition | reference limit |
| --- | --- |
| `app.bsky.actor.profile` | string, 256 graphemes, 2560 bytes |
| `app.bsky.feed.generator` | string, 300 graphemes, 3000 bytes |
| `app.bsky.graph.list` | string, 300 graphemes, 3000 bytes |
| `app.bsky.graph.starterpack` | string, 300 graphemes, 3000 bytes |
| `app.bsky.embed.external#external` | string (required) |
| `com.atproto.label.defs#labelValueDefinitionStrings` | string, 10000 graphemes, 100000 bytes (required) |

Where the field is required the presence is still checked (the `required`
list survives), but its type and length are not. Found by
`probes/compare-lexicons.mjs`, which reduces the reference's compiled
record schemas and Solar's documents to one shape and compares all 60
definitions a record can reach: these six are the only real differences
(the three `ageassurance` lines it also prints are its own artefact, see
test-runs.txt).

Scenario, against the reference run on this machine
(`probes/reference-records.py`): a profile whose description is 300
graphemes, or the number 5; a feed generator description of 301
graphemes; a post whose link card description is an object; a labeler
whose label definition description is a number. The reference answers 400
`InvalidRequest` to each; Solar answers 200 with `validationStatus:
valid`, keeps the record and sends it on the firehose. Any client that
does not enforce the limits itself (bots, scripts, third-party clients)
gets told its record is valid when the reference would have refused it. I
did not check what the Bluesky AppView does with such a record.
`tools/compare-validation.sh` does not catch it: none of its 41 writes
holds a description.

Test: `server-descriptions_unchecked.rs`
(`crates/server/tests/review12_descriptions_unchecked.rs`), end to end
through `serve`: four writes the reference refuses are taken (4 of 4
fail); the control, descriptions within their limits, passes.

How sure: sure. I checked the fix too: with `strip` keeping keys inside
`properties` (`probes/extract-lexicons-keeping-fields.mjs`, one line), the
regenerated lexicons.txt leaves no real difference in
`compare-lexicons.mjs`, the four finding tests pass, and the `validation`
and lexicon `vectors` tests still pass (test-runs.txt). The tracked
lexicons.txt was restored afterwards.

### 3. Low (data loss when it happens): `move-in` replaces a newer repo here with an older one from the old server

What is wrong. `MoveIn::copy` (moving.rs) says, and docs/identity.md and
docs/server.md say, that run again it copies the old server's repo "in
place of the old one" when the copy here is older. It does not compare
which is older. For an account here and deactivated, it takes the old
server's repo whenever its revision is not the same string as the one
here, and `Store::replace_repo` deletes the records and tree here and
puts the old server's in their place. Nor does it check that the DID
names the old server and not this one. A repo here that is newer than the
old server's copy is replaced by the older one. Blobs only the newer
records used are then unreferenced, and go with the next clearing of
unused uploads.

What it takes: the account deactivated here (by `solarpds deactivate`);
an old server that still has a copy; and that copy signed with the key the
DID names now, or the import refuses it as `BadSignature`. The last holds
when the copy there is this store's own export, as after moving out and
back with no write at the other server. Then `move-in --from` that server,
as an owner wanting the account back might run, loses every record written
here since. Unlikely, which is why this is low; but the guard is one TID
comparison, and the docs promise it.

Test: `cli-move_in_older_repo.rs`
(`crates/cli/tests/review12_move_in_older_repo.rs`), the scene of
`review11_move_back_in.rs` turned round: the store holds the account
deactivated with eight records, the stand-in old server a copy with six,
the directory naming this server. After the first half of `move-in` the
store holds the six (fails at 5799f60). The control, the old server's copy
newer, replaces it as intended.

How sure: sure of the behaviour; the likelihood rests on the preconditions
above.

### 4. Low: `$type` inside a record is taken differently from the reference

What is wrong. The reference validates with `@atproto/lex-schema` 0.4.0.
There an object definition reached through a `ref` is a typed object: a
`$type` it holds must be that definition's own name (`TypedObjectSchema`);
and a union member is found by its `$type` exactly as written
(`TypedUnionSchema.validatorsMap`), so `app.bsky.embed.images#main` is no
member at all. `Check::check` in crates/lexicon/src/lib.rs does neither:
for `"ref"` it never looks at the value's `$type`, and for `"union"` it
matches `nsid#main` to the member `nsid`.

Scenario, against the reference run on this machine
(`probes/reference-records.py`):

- a like whose subject says `"$type": "app.bsky.feed.post"`, or
  `com.atproto.repo.strongRef#main`, and a post whose `reply` says it is a
  like: reference 400, Solar 200 `valid`;
- a post whose embed is `{"$type": "app.bsky.embed.images#main"}`:
  reference 200 `valid` (an open union takes an unknown member unchecked),
  Solar 400 (checked as an image embed, `images` missing).

The corpus probe (`probes/validation-*.mjs`, 7,445 records over all 24
record types) finds 44 cases of the first kind and 9 of the second.

Test: `lexicon-nested_type.rs`
(`crates/lexicon/tests/review12_nested_type.rs`), at the validator: three
tests fail at 5799f60; the control (no `$type`, the right one, an unknown
member) passes.

How sure: sure of each difference; each is small, and real clients do not
write these.

## Smaller notes, without tests

- **Other validation differences the probes found**, each small and most
  not new in this range (all in test-runs.txt):
  - `uri` format: `formats::uri` refuses a URI over 8 KiB "as the
    reference has it"; the reference's `isValidUri` is a regular
    expression with no length limit. Its `\s` also differs from Rust's
    `char::is_whitespace`: U+FEFF is white space there and not here, U+0085
    here and not there. 77 of 32,130 fuzzed format strings differ, all
    `uri` or `cid`.
  - `cid` format: the reference takes CIDv0 (and, loosely, mangled
    variants of one, and a base32 CID with a trailing `=`); Solar does not.
    formats.rs says so.
  - Integers past 2^53 in a lexicon integer field: the reference refuses
    them (or answers 500, for a facet's `byteEnd`); Solar takes them.
  - An empty `$type`, or a malformed `$type: blob` map, inside an open
    union member: the reference takes them; Solar's data-model check
    refuses them. `$bytes` in base64url: refused here as bad JSON, taken
    there.
  - A legacy blob shape (`{cid, mimeType}`) anywhere: the reference
    refuses it as legacy; Solar refuses it too, as `BlobNotFound`.
  - Blob refs with `size: -1`, a `mimeType` without a slash, or a
    dag-cbor `ref`: the reference's validator refuses them, Solar's
    `check_blob` takes them; by my reading the store then refuses them
    (`BlobNotFound`, `BlobDiffers`), so no end-to-end difference. Not run.
  - The 14 types the reference knows only compiled (`site.standard.*`
    and others) are `unknown` here, as docs/server.md says; `validate: true`
    then refuses a valid `site.standard.document` the reference takes.
- **applyWrites has no limit on the number of writes** (the reference
  refuses more than 200). Not new. Each record's check re-reads the
  lexicon documents it needs: 16,000 minimal posts, about what a 2 MiB body
  holds, take 289 ms to check in release on this machine, and the largest
  single post (2 MiB, 12,263 facets) 46 ms; the commit itself costs more.
  Only a signed-in account can do this.
- **A refresh token of any age signs out its session for good.**
  `deleteSession` takes expired refresh tokens (`RefreshAnyAge`), and
  `session_of` names the session from the id after the row is gone, so a
  refresh token that leaked once, however long ago, can end that session at
  any time. Version 8 did the same through the kept chain; the reference
  deletes one row and so does not. It is the price of "signing out with a
  used token ends the session", which is worth it; a note only.
- **Tokens from before version 9**: a used one whose row has been cleared
  (two hours after use) names only itself, so signing out with it ends
  nothing. Transitional, and the reference has the same limit.
- **The owner-read path ignores a bad token.** A sync call with an
  expired or invalid access token is answered as anonymous. The reference
  (`authorizationOrAdminTokenOptional`, by reading) refuses it with
  `ExpiredToken` or `InvalidToken`. For the owner of a deactivated repo
  with an expired token that means `RepoDeactivated` instead of
  `ExpiredToken`, so a client does not know to refresh.
- **The closing rule's quarter.** As designed, a client that keeps
  sending after an answer that ends its connection holds a place ahead of
  every newcomer for up to 2 s, for at most 16 places by default. An
  attacker can take all 16 with about 8 such requests a second that
  trickle bytes; then 48 fresh arrivals within a newcomer's head time
  displace it (64 at b47de1f), and 48 within 2 s cut short a legitimate
  client's refusal (64 at b47de1f; 64 protected ones at 53edacf). A 25%
  discount on both attacks, not a new one; I did not write a test.

## What I checked and found sound

- **serve.rs (00df698).** `unread` peeks without blocking; `O_NONBLOCK` is
  shared with the place's cloned socket, but nothing else reads it, and
  the flag is put back before the result is used. Returning at once when
  the peek finds the client gone is safe: nothing is unread, so the close
  sends a FIN after the queued answer. The quarter is counted and set under
  the places lock, so concurrent closings cannot exceed it; a protected
  connection still ends at `PATIENCE`; a client found sending later is
  protected then, if there is room. `closing_floods.rs`, the `review9_*`,
  `review10_closing_place_taken` and `review11_closing_outranks_newcomers`
  pass.
- **Lexicon validation (7669e03), apart from the findings.** 7,445 records
  over all 24 record types (every field removed, null, of each other type,
  at and past each bound; formats; union and typed-object `$type`s; blob
  variants; record keys) run through the reference's own preparation and
  Solar's: the 172 that differ are all listed above. 32,130 fuzzed strings:
  `datetime`, `at-uri`, `did`, `handle`, `nsid`, `language`, `tid`,
  `record-key` and `at-identifier` agree exactly. Grapheme counts agree for
  family emoji, flags, odd regional indicators, CRLF, combining marks,
  Devanagari conjuncts, skin tones, ZWJ and Hangul jamo. `$type` filled in
  or refused before the check, with `validate: false` too; `validate` must
  be a boolean; `validationStatus` left out when nothing was checked; one
  bad record refuses a whole batch. No `unknown`, `nullable` or closed
  union is reachable from the 24 record types, so those paths only meet
  the vectors. A hostile record cannot nest past `from_json`'s limit, and
  the check is linear in its size.
- **Deactivated answers (5141952).** A write is 401 before the records are
  read. The owner-read path takes only this server's HMAC access tokens for
  that account (type, audience, expiry, scope, app password still there);
  refresh and service tokens are not accepted for it. It covers getRepo,
  sync.getRecord, getBlob, listBlobs and getLatestCommit, which with
  describeRepo are the calls the reference guards with
  `assertRepoAvailability` (getBlocks is not served here; getRepoStatus
  answers anyway). Handle resolution and `/.well-known/atproto-did` skip
  deactivated accounts. `review11_deactivated_answers` passes.
- **Outbound head limit (532ba88).** Heads, interim ones counted, stop at
  64 KiB (one 8 KiB read past at most); the search starts three bytes
  before the new data, so a blank line split across reads is found; many
  interim heads in one read are drained and still counted.
- **Refresh-token sessions (3721989).** The migration assigns each chain
  its first token's id and is linear: a 50,000-row chain upgrades in 270 ms
  (release, this machine). Refresh and sign-out both take the write lock
  first, so a refresh racing a sign-out either fails or makes a token the
  sign-out then deletes. Ids do not grow (`session_of` of a candidate).
  `revoke_app_password` still deletes by app password. 1,000 refreshes
  leave 2 rows.
- **replace_repo (4b4add0).** The delete, the update and the whole walk
  are in one immediate transaction, so a repo that fails half way leaves
  the old one. It removes the account's `node`, `record` and `record_blob`
  rows and keeps blobs, keys, app passwords, preferences, handle, document
  and events; it refuses an active account. `missing_blobs` is the
  referenced CIDs with no blob row. `finish` refuses while a blob is
  missing unless `--leave-missing-blobs`, and while the old server's
  revision is not the one here.
- **Handles first (4b2cd54).** `create-account`, `move-in` and `move-out`
  check the handle before anything reaches the directory;
  `account_by_handle` lowercases, so case does not slip past.

## How to run

In a worktree at 5799f60 with the four test files in place:

    cargo test -p solarpds-server --test review12_descriptions_unchecked
    cargo test -p solarpds-lexicon --test review12_nested_type
    cargo test -p solarpds --test review12_move_out_directory_refuses
    cargo test -p solarpds --test review12_move_in_older_repo

or `sh run-findings.sh <worktree>`. The probes need `npm ci` in
`tests/oracles/reference-pds`, the four `probes/*-probe_*.rs` copied into
the worktree as `crates/<crate dir>/tests/review12_probe_<name>.rs`, and a
debug build of `solarpds`; then `sh probes/run-probes.sh <worktree>`.
`probes/reference-records.py <worktree> <solarpds binary>` alone runs the
end-to-end comparison with the reference PDS.
