> **Kept as the reviewer wrote it, 1 December 2026.** An independent
> reviewer was given one commit, 7933de2, which brought signing in and
> writes over the network, and not the author's notes, and asked what was
> wrong with it. What was done about each finding is in
> [docs/server.md](../../../docs/server.md#what-a-review-of-7933de2-found).
> The files in [`tests/`](tests) are copied into the crates as
> `review7_<name>.rs`; the outbound client's has one more lint allowed and
> says so.

# Review of signing in, writes over the network, and the outbound client

Reviewed at 7933de2 (branch claude/gracious-thompson-omakg3). Scope: `crates/repo/src/token.rs`,
`crates/server/src/respond/procedure.rs`, the procedure parts of `crates/server/src/respond.rs` and
`crates/server/src/serve.rs`, `crates/store/src/{session,write,blob,schema}.rs`, the new commands in
`crates/cli/src/main.rs`, and `crates/fetch/src/lib.rs`. Compared with `@atproto/pds` 0.6.1 from npm.

Layout:

- `tests/<crate>-<name>.rs`: each fails on 7933de2. Drop it into `crates/<crate>/tests/<name>.rs`
  (the server tests reach `../../store/tests/common/mod.rs`, as `signed_in.rs` does). The server
  tests all begin with the same harness, a copy of the helpers in `signed_in.rs`, kept on its own in
  `probes/harness.rs.txt`.
- `probes/*.py`: scripts run against the release binary (`cargo build --release -p solarpds`), each
  with its transcript beside it as `*.txt`. Run as `python3 -I probes/<name>.py
  target/release/solarpds <scratch dir>`. `probes/test-runs.txt` is the output of every test above.
- `tools/compare-client.sh` passes on 7933de2 (11 checks, 0 relay failures), so none of this shows
  in the path the Bluesky client library takes.

## Findings, most serious first

### 1. A client with no token can shut everyone out with slow sign-in bodies, and keep a place for ever with trailers

`crates/server/src/serve.rs:874` marks a connection busy as soon as its head is parsed, and a
procedure's body (`run_procedure`, :1513, `BodyReader`, :1624) is then read with the place busy. A
busy place is never given to a newcomer; only one waiting for a request, or one whose head is still
arriving, is. `createSession` needs no token, so anyone can open `max_connections` (64) sign-ins and
send each body a byte at a time. Each holds its place for `Limits::write` (30 s), and every other
client is told 503 "Too many connections" meanwhile. Reconnecting every 30 s keeps it up, at about
two new connections a second and a few bytes each. The protection that exists for slow heads does
not reach bodies.

It is worse with chunked framing: the trailer section (`Framing::Trailers`, :1761) is read line by
line with no limit on how many lines, and chunk size lines with their extensions are not counted
towards the JSON size limit (only data bytes are), while they do count towards the rate. So one
connection that sends about 2.2 KB/s of trailer lines (64 KiB per 30 s) keeps its place
indefinitely; 64 of them hold the whole server at about 140 KB/s.

Proof: `tests/server-slow_sign_in_body_holds_places.rs`.
`slow_bodies_without_a_token_shut_everyone_out` shows that two slow heads do not keep a newcomer out
(it gets 200), and then that two slow sign-in bodies do (it gets 503). `trailers_keep_a_place_for_ever`
sends 6 s of trailers, three times `write`, while 59 newcomers are turned away, and then gets its
200. Whether this reaches the server in production depends on the proxy in front: one that buffers
request bodies (nginx does by default) absorbs it; I believe Caddy's `reverse_proxy` streams them
unless told to buffer, but I have not checked that.

Smallest fix: cap the bytes of chunk framing that are not data (size lines, extensions, trailers),
say to `max_head`, and give a body a total deadline rather than only a rate, at least for the
procedures that need no token (a sign-in body is at most 64 KiB; `limits.head` counted from the
start of the request would do). Alternatively keep the place displaceable, as `arriving`, until the
body of a request that needs no token is whole.

### 2. applyWrites refuses batches of creates that give no rkey (release builds)

`next_rkey`, `crates/server/src/respond/procedure.rs:468`, makes each key with
`Tid::next(None, now, 0)`: the clock alone, with no memory of the last key made. In an applyWrites
batch the keys are made in a loop, one per write as it is parsed, and two writes parsed in the same
microsecond get the same key. The tree then refuses the batch: 400 "write N: path used twice in one
commit". The reference uses `TID.next()`, which never repeats.

Proof: `probes/apply_writes_rkeys.txt`, against the release binary with ordinary like records:
batches of 50 creates with no rkey were refused 6 times in 10. `tests/server-apply_writes_without_rkeys.rs`
fails with `cargo test --release` (200 minimal records) and passes in a debug build, where parsing is
slow enough; run it with `--release`. By reading only, not proven, and unlikely: since nothing keeps keys
increasing, `createRecord` with no rkey after the clock has stepped back (NTP) could in principle be
given the key of a record made at that same microsecond, and be refused with "a record already
exists there".

Smallest fix: remember the last TID handed out (a static `Mutex<Option<Tid>>` or an `AtomicU64` of
its value) and pass it as `prev` to `Tid::next`; a random clock id per process, as the reference
uses, also helps when two processes write.

### 3. Signing out is undone by the refresh token from before the last refresh

`deleteSession` (`procedure.rs:359`) removes the current refresh token's row
(`revoke_refresh_token`, `crates/store/src/session.rs:284`) and nothing else. The token it replaced
is still good for its two-hour grace period and still names it as `next_id`. Using it again goes
through `use_refresh_token`, whose `INSERT OR IGNORE` (session.rs:257) puts the signed-out token back
with a fresh ninety-day expiry, and hands out tokens for it. So anyone who copied the refresh token
before the client last refreshed can undo the sign-out within two hours, and keep the session for
ninety days.

Proof: `tests/server-sign_out_undone.rs`, `the_previous_refresh_token_undoes_a_sign_out`: sign in
(R0), refresh (R1), sign out with R1, R1 refused; then R0 gives a new session (200), whose refresh
token then works (200).

The reference has the same flaw: `rotateRefreshToken` inserts the successor with
`onConflict(doNothing)` after `revokeRefreshToken` deleted it. So this is not a difference from the
reference, but it is a session that outlives sign-out.

Smallest fix: in `use_refresh_token`, insert the successor only when the token had none (`next` was
`None`); when it had one and that row is gone, it was revoked, so return `None`.

### 4. A new app password with a revoked one's name brings its access tokens back

An access token names its app password only by name (the `app` claim), and `authenticate`
(`procedure.rs:174`) checks only that an app password of that name exists (`has_app_password`,
session.rs:177). Revoking deletes the row (session.rs:188), which frees the name. The owner who
revokes "phone" after losing a phone and makes a new "phone" for the new one revives every access
token of the old one for the rest of its two hours, with the old one's scope (privileged or not).
This breaks what `procedure.rs` and the CLI promise: "Revoking the app password ends at once every
session opened with it, the access tokens' as well". The refresh tokens stay dead (their rows were
deleted). The reference does not check access tokens against app passwords at all, so it is no
worse than the reference, only worse than what is promised.

Proof: `tests/server-reused_app_password_name.rs`: refused after the revoke, 200 again after
`create_app_password(.., "phone", ..)`.

Smallest fix: put something unique to the password in the token, such as its `created` time or a
random id kept in `app_password`, and check that along with the name.

### 5. `serve --crawl` can kill the server: `eprintln!` with `panic = "abort"`

The crawl thread in `serve` (`crates/cli/src/main.rs:788`, :792, and :802) reports with
`eprintln!`, which panics when the write to standard error fails, and the release profile has
`panic = "abort"`. When the reader of the server's standard error has gone (a log pipe that died, a
journald stream that was restarted), the first report aborts the whole server. The server's own
`log()` in `respond.rs` exists to avoid exactly this.

Proof: `probes/crawl_stderr_abort.txt`. With the log reader gone and no `--crawl` the server runs;
with `--crawl` and a reader it runs; with `--crawl` and the reader gone it exits with SIGABRT within
a second (the relay was unreachable, so the report came at once).

Smallest fix: write those lines with `let _ = writeln!(std::io::stderr(), ...)`, as `log()` does.

### 6. Finishing an upload holds the store while it fsyncs and re-hashes

The bytes of an upload are taken in with the store free, as intended, but `finish_upload` is called
with the store held (`serve.rs:1594`), and `finish_blob` does two slow things inside it:
`file.sync_all()` on the whole scratch file (`crates/store/src/blob.rs:549`), and, when a file of the
same CID is already in place, `file_holds` (blob.rs:544), which reads and hashes all of it. Every
other request waits, the firehose sender included.

Proof: `probes/upload_stall.txt`. On this VM's disk, with `_health` asked every 5 ms: 1 ms at worst
when quiet, 201 ms at worst while a 120 MiB upload finished, 664 ms while the same bytes were
uploaded again. On an SD card the fsync would be seconds. It needs a token, so it is the owner's
own apps that cause it.

Smallest fix: fsync the scratch file at the end of `Intake::take`, and do the `file_holds` check
there too, before the store is taken; `finish_blob` then only renames and inserts.

### 7. An upload too large is invited with `100 Continue`, then read to 128 MiB before it is refused

`run_procedure` refuses a JSON body whose Content-Length is over its limit before reading it and
before `100 Continue` (`serve.rs:1535`), but has no such check for `Takes::Blob`: a client that says
it will send 200 MB is told to go ahead, and `Intake::take` reads 128 MiB before `TooLarge`.

Proof: `tests/server-upload_too_large_up_front.rs` (the first answer is 100).

Smallest fix: refuse `Takes::Blob` with a known length over `MAX_BLOB_LEN` in the same place.

### 8. Preferences: no namespace check, and every app password reads and writes the birth date

Compared with the reference (`actor-store/preference/transactor.js`, `util.js`):
`put_preferences` (`procedure.rs:380`) keeps a preference of any `$type`, where the reference refuses
any outside `app.bsky`; and the reference never lets an app-password session read or write
`app.bsky.actor.defs#personalDetailsPref`, which holds the birth date, while here every session is an
app-password session and each can do both. The second may be deliberate, since this server has no
full sign-in by which the birth date could otherwise be set; if so it deserves a sentence, because
any app given an app password can read the birth date. The reference also drops the read-only
`declaredAgePref` on write and derives it on read; not done here.

Proof: `tests/server-preferences_scope.rs` (two tests).

Smallest fix: refuse a `$type` that is neither `app.bsky` nor starts with `app.bsky.`; decide and
document the birth-date policy.

### 9. A write naming its repo by a handle in capitals is refused as another account's

Signing in by `Writer.Test` works (`account_by_handle` lowercases), but `writing_to`
(`procedure.rs:402`) compares the handle as given with the stored lowercase one byte for byte, and
answers 403 "Signed in as another account". The reference's `findAccount` normalises the handle.

Proof: `tests/server-repo_handle_case.rs`.

Smallest fix: compare with `eq_ignore_ascii_case`.

### 10. Signing out with an expired refresh token is refused

`authenticate` checks `exp` for every token (`procedure.rs:162`). The reference verifies the
refresh token of `deleteSession` with `allowExpired: true`, so a client can always sign out. Here it
gets 400 ExpiredToken.

Proof: `tests/server-sign_out_undone.rs`, `an_expired_refresh_token_can_still_sign_out`.

Smallest fix: a `Needs` variant for deleteSession that skips the expiry check.

### 11. `Expect: 100-continue` is honoured on HTTP/1.0

RFC 9110 section 10.1.1 says a server must ignore it there. The parser sets `expect_continue`
whatever the version (`crates/http/src/request.rs:236`) and `run_procedure` sends
`HTTP/1.1 100 Continue` (`serve.rs:1543`), which an HTTP/1.0 client takes for the whole answer.

Proof: `tests/server-expect_continue_http10.rs`, also the last case in `probes/bodies.txt`.

Smallest fix: `expect_continue && request.http11`.

### 12. The outbound client takes an interim answer for the answer

`read_answer` (`crates/fetch/src/lib.rs:266`) returns at the first 1xx. RFC 9110 section 15.2: a
client must read past any number of 1xx answers before the final one. A relay that sends
`100 Continue` or `103 Early Hints` first is taken to have refused `request-crawl`.

Proof: `tests/fetch-interim_answers.rs` (status 100 with an empty body, where 200 "ok" follows).

Smallest fix: when the status is 1xx other than 101, drop that head and parse the next.

### 13. Uploads no record takes up are never removed while the server runs (not a test, by reading)

`clear_unused_blobs` is called only when a store is opened (`crates/store/src/lib.rs:168`): by the
server once at start, or by any CLI command. `blob.rs` says so. With uploads now open to the network,
any app holding an app password can upload unreferenced blobs of up to 128 MiB each, as many as it
likes, and they stay until the server restarts or the owner runs a command. Only the owner's apps can
do it, so this is low, but the disk of a small box fills quietly.

Smallest fix: have the server call `clear_unused_blobs` now and then, for example at most once an
hour, after an upload.

## Smaller notes, not shown to matter

- Chunk sizes are parsed leniently (`serve.rs:1737`): a leading `+` and white space around the
  digits are taken (`probes/bodies.txt`). No desync followed in any case I tried, and the head
  parser refuses every ambiguous framing, so this only matters behind a proxy that forwards chunked
  bodies as they are and reads sizes differently.
- A malformed chunked body, or one that comes too slowly, ends the connection with no answer rather
  than a 400 or 408 (`probes/bodies.txt`).
- The fetch client has a limit on each read and write but none on the whole request, so a relay
  that trickles its answer keeps `request-crawl` waiting for up to 30 s a byte. Documented as such;
  harmless for the `--crawl` thread, a hang for the command.
- `crates/fetch/src/lib.rs:4` and :138 say TLS 1.3; `with_safe_default_protocol_versions` (:146)
  allows TLS 1.2 as well.
- `request-crawl bsky.network/` (a trailing slash on a plain host) asks for
  `//xrpc/com.atproto.sync.requestCrawl`: the slash is trimmed only from a full URL
  (`main.rs:643`).
- No lexicon validation: a post with an rkey of `self`, or with 5000 characters and no `createdAt`,
  is taken (`probes/writes.txt`), with `validationStatus: "unknown"`. The reference validates known
  lexicons unless told not to. A deliberate choice as far as I can tell.
- putRecord of the record already there answers with the current commit; the reference leaves
  `commit` out. A blob whose MIME type or size differs from the upload is reported as
  `BlobNotFound`; the reference says `InvalidMimeType`. The blob's MIME type is the client's
  Content-Type, where the reference sniffs it; getBlob's `nosniff`, `attachment` and sandbox CSP
  make that safe.
- Used refresh tokens are pruned only when a session is created (`keep_refresh_token`), so a client
  that only ever refreshes leaves one row per refresh. Small.
- `BodyReader::line` refuses a line only when more than 1024 bytes have arrived with no CRLF at all,
  so a single line can be longer than 1024 bytes when it arrives in one read. Harmless.

## What I checked and found sound

Tokens (`token.rs`, `authenticate`):

- base64url decoding is strict and canonical (left-over bits must be zero, no padding, no other
  alphabet); the signature must be the full 32 bytes (`verify_slice`) and is compared in constant
  time; the header is checked only after the signature, and anything but HS256 is refused, `none`
  included; the payload is parsed only after.
- `typ` keeps access and refresh tokens apart in both directions, and `scope` is checked as well;
  `aud` must be this server's `did:web`; `exp` is checked; `sub` must be an account here; an access
  token needs its app password still present. Claims are built with `json_string`, so an app
  password name cannot inject a claim.
- I found no forgery, algorithm confusion or cross-account use.

Signing in:

- App passwords are 80 random bits, kept as SHA-256 of DID and password; guessing is hopeless
  without rate limits. Lowercasing the password before hashing loses nothing, as the alphabet is
  lowercase.
- Unknown account, bad identifier and wrong password all give the same 401 and message. The timing
  differs by one SHA-256 and one lookup; handles and DIDs are public through `listRepos` anyway.
- Sign-in by handle is case-insensitive; by DID it is exact.
- Refresh: two uses at once are serialised and get the same successor; the grace period is two
  hours, as in the reference, and never extends the token; a revoked app password's refresh tokens
  are deleted and the join to `app_password` refuses any left.

Bodies and connections (`probes/bodies.txt`):

- Content-Length with Transfer-Encoding, two Content-Lengths, any encoding but `chunked`, and
  chunked on HTTP/1.0 are all refused, and the connection closed.
- What follows a body stays in the buffer and is answered as the next request: after a
  Content-Length body, after a chunked body with extensions, and after trailers. A request whose
  body is not read (refused token, too large, a body on a GET) ends the connection, so the body is
  never read as a request.
- The token is checked before `100 Continue` and before any of the body is read; no 100 is sent for
  an empty body; a JSON body over its limit is refused before it is read.
- Chunk sizes of 16 hex digits and more, a size line ended by a bare LF, data longer than its size,
  and data without its CRLF are all refused.
- The minimum rate holds for Content-Length bodies: each 64 KiB within `write`.

Writes (`probes/writes.txt`, and the existing tests):

- The repo must be the signed-in account's, by DID or handle; every write goes to `auth.account`,
  never to what the body names. Another account's repo is refused.
- swapCommit and swapRecord are checked inside the write transaction. putRecord with `swapRecord:
  null` requires no record, and with a CID requires that record; deleteRecord of a record not there
  is a no-op that checks no swap, as in the reference; applyWrites takes swapCommit only, as the
  lexicon has it.
- Collections must be NSIDs and rkeys record keys (`.` and `..` refused); a record's `$type` must be
  its collection; floats are refused; blobs must be here with the same MIME type and size; more
  than 200 writes are refused; a path twice in a batch is refused.
- The firehose gets one event for each commit, none for a no-op, and the server pokes its
  subscribers itself, as `signed_in.rs` checks.

Uploads:

- The bytes go to a locked scratch file with the store free; a cut-off or too-slow upload removes
  its scratch file; an upload is not served until a record refers to it; a record can take it up
  only with the same MIME type and size; getBlob sends `nosniff`, `attachment` and a sandbox CSP.

Outbound client:

- URLs with user information, IPv6 literals, any host character outside letters, digits, `.` and
  `-`, or spaces and control characters in the path are refused; header names must be tokens and
  values printable, so no header injection; the Host header is built from the checked host.
- Answers: the head is bounded, Content-Length is checked against the limit before reading,
  chunk sizes are checked against what is left before reading, and a body that ends at the
  connection's close is taken only on a clean close (rustls reports a TCP close without
  close_notify as an error).
- `request-crawl` and `serve --crawl` check `--hostname` as a plain domain name, so the JSON body
  cannot be injected into, and the relay is the operator's own argument; I found no way for
  anything else to steer where the request goes. TLS is rustls with ring and Mozilla's roots,
  verifying the host name.

Not covered: fuzzing of `from_json` and the DRISL decoder, a real relay over TLS (the network here
intercepts TLS), and timing on an SD card.
