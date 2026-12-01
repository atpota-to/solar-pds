> **Kept as the reviewer wrote it, 1 December 2026.** An independent
> reviewer was given the range e310b3c to e712020 (uploads with a service
> token, and the fixes for the reviews of 7933de2 and e310b3c), and not the
> author's notes, and asked what was wrong with it. What was done about
> each finding is in
> [docs/server.md](../../../docs/server.md#what-a-review-of-e712020-found).
> The files in [`tests/`](tests) are copied into the crates as
> `review9_<name>.rs`, unchanged.

# Review of e310b3c..e712020: uploads with a service token, and the fixes of two reviews

Reviewed at e712020 (worktree reset to it; `git log --oneline -1` gives
`e712020 Fix what the review of e310b3c found, and keep the review`). The
range is three commits: c705f08 (uploadBlob with the account's service
token), ddbe1e7 (fixes for the review of 7933de2) and e712020 (fixes for the
review of e310b3c). Compared with `@atproto/pds` from npm,
`@atproto/xrpc-server` and `@atproto/api` 0.32.2 from
`tests/oracles/reference-ts/node_modules`.

Layout:

- `tests/server-<name>.rs`: each is `crates/server/tests/review9_<name>.rs`
  in the worktree, self-contained (it reaches
  `../../store/tests/common/mod.rs`, as `signed_in.rs` does). Each finding's
  test fails at e712020; where a file has a control test, the control
  passes.
- `test-runs.txt`: the output of every test below at e712020, and of the two
  files also run at e310b3c.

Run them with:

    cargo test -p solarpds-server --no-fail-fast \
      --test review9_chunked_upload_framing --test review9_sign_out_two_back \
      --test review9_closing_connections_hold_places \
      --test review9_old_access_tokens --test review9_service_token_after_revoke \
      -- --test-threads=1

The rest of the server's tests (37 test binaries) pass at e712020, the
reviews' `review7_*` and `review8_*` among them, and so do the tests of the
store, fetch, repo and http crates.

A warning for anyone repeating the e310b3c comparison: a tree extracted
with `git archive | tar` has the commit's old file times, and Cargo names a
path dependency's output by its path inside the workspace, so building it
into the same target directory as the worktree silently reuses the
worktree's newer libraries. My first run "at e310b3c" was in fact e712020's
code. The results in `test-runs.txt` are from a target directory of the
copy's own.

## Findings, most serious first

### 1. Medium: an upload sent in chunks is cut off after about 2000 chunks (a regression in ddbe1e7)

What is wrong. ddbe1e7 answers the trailers part of the 7933de2 review's
first finding with `BodyReader::framing_left` (crates/server/src/serve.rs),
set to `Limits::max_head`, 16 KiB, for the whole of a chunked body. `line()`
charges every line of framing to it: each chunk's size line with its CRLF,
and the CRLF after each chunk's data (the `Framing::Chunk(0)` arm also reads
it with `line()`). That is about 8 bytes for every chunk whatever its size,
and the same 16 KiB applies to an upload, which may be 128 MiB, as to a
64 KiB sign-in. When it runs out, `Intake::take` gets an I/O error,
`run_procedure` returns it, and the connection ends with no answer at all.
So the largest chunked upload is about 2048 chunks:

| chunk size | per chunk | largest upload |
| --- | --- | --- |
| 1 KiB | 7 bytes | 2.3 MiB |
| 4 KiB | 8 bytes | 8 MiB |
| 16 KiB | 8 bytes | 32 MiB |
| 32 KiB | 8 bytes | 64 MiB |
| 64 KiB | 9 bytes | 113 MiB |

The reference (Node's HTTP parser) puts no limit on the number of chunks; it
limits chunk extensions only. Before ddbe1e7 these uploads were taken.

Scenario. A video of 70 MB uploaded by a Go program with `net/http` and a
body whose length it does not know (an `*os.File` or a stream passed as an
`io.Reader`): Go sends it chunked, one chunk per 32 KiB read, and the server
drops the connection after 64 MiB. A Node client that streams a file
(`fetch` with a `ReadableStream`, `duplex: 'half'`) sends chunks of 16 or
64 KiB and is cut off at 32 or 113 MiB. Uploads with a Content-Length are
not affected, so the Bluesky app's own image uploads are fine. Whether
Bluesky's video service, which c705f08 is for, uploads chunked I could not
find out; if it does, any video over 64 MiB (Bluesky allows 100 MB) fails
with a reset connection.

Test: `review9_chunked_upload_framing.rs`. At e712020,
`a_forty_mebibyte_upload_in_sixteen_kibibyte_chunks` and
`a_seventy_mebibyte_upload_in_go_sized_chunks` get no answer (the client's
write is reset), and the control, 24 MiB in 16 KiB chunks, gets 200. At
e310b3c all three get 200 with the right size.

How sure. Certain of the behaviour and of the arithmetic; the cause is read
from the code and agrees with where the cut comes. Not sure which real
clients upload chunked. Counting only extensions and trailers would keep the
protection: plain size lines and line ends cannot outrun the data, which is
already limited, since every chunk but the last carries at least one byte.

### 2. Medium to low: signing out is still undone by a refresh token from two refreshes back

What is wrong. The fix of the 7933de2 review's third finding makes
`use_refresh_token` (crates/store/src/session.rs) give a used token's
replacement again only if the replacement's row is still there. It looks one
link down the chain. After two refreshes, R0 to R1 to R2, signing out
removes R2's row. R1 has been used, but its row stays for its two hours of
grace (its `expires` is moved to the end of the grace, not to now), so R0
still finds R1 and is given a session for it: a new access token, good for
two hours, each time R0 is used, until R0's own grace ends. R1's refresh
token is then refused (its replacement is gone), so the session cannot be
kept going; what is gained is up to about four hours of access after the
owner signed out.

The same gap the other way: signing out with a token that has already been
used removes that token's row only, and its replacement stays good for
ninety days. The reference does both of these the same way, so neither is a
difference from it, but the commit's account ("A used token now gives its
replacement again only while that replacement is still there") reads as a
fix of signing out being undone, and it holds only for one refresh.

Scenario. Someone copied the account's refresh token (from a backup of the
phone, a log, a shared machine). The Bluesky app refreshes each time it
starts (`resumeSession` in @atproto/api 0.32 forces a refresh), so two
refreshes within two hours are ordinary. The owner notices and signs out.
The copied token, two refreshes old, still gives a working access token.
For the second form: the copier refreshes first; the owner's app, holding
the token that was copied, signs out with it; the copier's session lives on
for ninety days. Revoking the app password does end both, as before.

Test: `review9_sign_out_two_back.rs`.
`the_token_from_two_refreshes_back_undoes_a_sign_out`: after R0, R1, R2 and
signing out with R2, R2 and R1 are refused (400) and R0 gives 200, whose
access token then gets 200 from `getSession`.
`signing_out_with_a_used_token_leaves_its_replacement`: signing out with R0
after R0 was refreshed leaves R1 refreshing (200).

How sure. Certain.

### 3. Medium to low, and not new: requests that end their connection hold places for 2 s, enough to keep most newcomers out

What is wrong. The review of 7933de2 found that "anyone could shut everyone
out" by holding places with slow sign-in bodies. ddbe1e7 makes those bodies
give up their place to a newcomer. A cheaper way to the same end is left.
Every request whose answer ends the connection (HTTP/1.0, `Connection:
close`, any refused or unread body) is followed by `close_gently` in
`connection()` (crates/server/src/serve.rs), which waits up to `PATIENCE`,
2 s, for the client to close, and all that time the place is still busy: it
was marked so when the head was parsed, and is never marked waiting or
arriving again. A client that sends such a request and then neither reads
nor closes holds a place for 2 s without a token. With 64 places that
needs 32 connections a second to keep every place taken; the attacker's own
new connections then compete with newcomers for each place that frees up.

Scenario, measured here. A hundred connections a second, each
`GET /xrpc/_health HTTP/1.0` (about 50 bytes, so 5 KB/s), left open:
29 of 40 newcomers in 4 s were told 503 (forty a second turned away 18 of
40). The same flood in HTTP/1.1, whose connections then wait for their next
request, turned none away. At e310b3c the numbers are the same (28 of 40),
so this predates the range; it is a residual of the fix, not caused by it.

Whether it reaches the server depends on what is in front of it, as the
earlier review said of slow bodies. A reverse proxy that keeps its own
connections to the server and closes them itself (nginx, Caddy) absorbs it,
since the attacker cannot make the proxy hold its upstream connection open.
A TCP proxy or tunnel that passes connections through does not.

Test: `review9_closing_connections_hold_places.rs`.
`a_hundred_requests_a_second_that_end_their_connections_keep_everyone_out`
fails (29 of 40 turned away); `the_same_flood_kept_alive_keeps_no_one_out`
passes (0 of 40).

How sure. Certain of the measurement on this machine. The counts vary a
little between runs (27 to 30 of 40 at 100 a second). How it matters in
deployment depends on the proxy, as above.

### 4. Low: access tokens from before the upgrade are refused in a way the client library does not refresh on

What is wrong. ddbe1e7 adds an `appKey` claim to access tokens and refuses
a token without it (schema version 7). docs/server.md says "access tokens
from before it are refused, and the clients refresh them". They are refused
by `authenticate` (crates/server/src/respond/procedure.rs) with 400
`InvalidToken`, "Token could not be verified". @atproto/api's
`fetchHandler` (atp-agent.js, 0.32.2) refreshes the session only on a 401 or
a 400 `ExpiredToken`; on `InvalidToken` it returns the error.

Scenario. The owner upgrades the server while the Bluesky app is open on a
phone or in a browser. Every request the app makes fails with "Token could
not be verified" until the access token it holds runs out, up to two hours;
then the server says `ExpiredToken`, the app refreshes, and all is well. An
app started after the upgrade is fine, since `resumeSession` refreshes
first. The same answer is given for an access token whose app password was
revoked; there the app keeps failing until the token runs out and only then
learns it is signed out, which is harmless.

Test: `review9_old_access_tokens.rs` signs an access token as 7933de2 made
them (no `appKey`) with the store's secret and asks `getSession`: 400
`InvalidToken`, which the test's copy of the library's rule says is not
refreshed on.

How sure. Certain of the server's answer and of what @atproto/api 0.32.2
does. I did not check the Bluesky app's own code for a second path that
might refresh on `InvalidToken`; I believe there is none. It happens once,
at the upgrade.

### 5. Low: an upload token outlives the app password whose session asked for it

What is wrong. c705f08 takes an upload with a service token the account
signed for this server and `com.atproto.repo.uploadBlob`. Any app password's
session can have one made with `getServiceAuth`, good for up to an hour. The
token names no app password and nothing ties it to the session that asked,
so revoking the app password does not end it. procedure.rs promises
"Revoking the app password ends at once every session opened with it, the
access tokens' as well", and ddbe1e7 went to some length to make that true
for access tokens.

Scenario. A third-party client given an ordinary app password asks for an
upload token for an hour. The owner revokes the app password. For the rest
of the hour the client can still upload, up to the 1 GiB of unused uploads
an account may have; it cannot write records, so nothing is published, and
what it uploads is cleared an hour or two later. The reference behaves the
same, so this is a gap in this server's own promise rather than a
difference from the reference.

Test: `review9_service_token_after_revoke.rs`: after the revoke the
session's access token gets 400, and the upload token's upload gets 200.

How sure. Certain. Low because the harm is bounded disk use for an hour or
two.

## Smaller notes, without tests

- **The proxy's memory budget is now held while a slow client reads.**
  This is what e712020 meant to do, and it bounds memory, but the cost moves
  to availability: a client with a token that asks for large answers on
  many connections and reads each at 64 KiB per 30 s holds the 16 MiB for
  as long as that takes (16 minutes for 2 MiB), and every other client of
  the account waits 10 s and gets 503 for anything passed on (timeline,
  notifications, messages). No test: it needs a token, and the outcome is
  the documented one; it deserves a sentence in docs/server.md.
- **The budget counts an answer's length, not what it occupies.** The body
  is read into a `Vec` grown by doubling and never shrunk, so its capacity
  can be up to twice its length (an answer of 1.04 MB read 8 KiB at a time
  ends in a 2.07 MB allocation). Resident memory follows the length, since
  the untouched part of a large allocation is never paged in, so I believe
  this costs address space and not memory; not measured on the Pi's musl
  allocator. Upstream heads may also be up to about 2 MiB, of which the six
  passed-back headers are kept and counted as 1 KiB. Upstreams are the
  operator's, so this needs a misbehaving AppView.
- **The 1 GiB limit on unused uploads is checked only when an upload
  begins.** Uploads in flight do not count, so 64 connections at once can
  each add up to 128 MiB past it. And the 429 comes after `100 Continue` has
  been sent (`begin_upload` runs after it in `run_procedure`), so a client
  that waited is told to go ahead and then refused unread. Both need a
  token.
- **The hourly clearing of unused uploads costs in proportion to their
  number, under the store's lock.** The limit is in bytes, so 1 GiB can be
  a hundred thousand one-byte uploads, each a file; the first upload after
  the hour then removes them all, one `unlink` each, holding the store. On
  an SD card that could be minutes with every request waiting. Needs a
  token and patience; not measured.
- **`getRecord` for another account's record is answered here, not passed
  on.** The reference's `getRecord` passes a repo it does not host to the
  AppView (`api/com/atproto/repo/getRecord.js`); here it is 400
  `RecordNotFound`. e712020's docs say every method this server does not
  answer goes on; this one is answered, wrongly for other accounts. It
  predates the range. Clients that read other people's records through
  their own server (some third-party clients do) get nothing.
- **The birth date can never be set or read.** Following the reference for
  app-password sessions, ddbe1e7 hides `personalDetailsPref` from every
  session and refuses to store it, and every session here is an app
  password's. The Bluesky app asks for a birth date when it has none and
  saves it with `putPreferences`, which will be refused each time. The
  reference does the same to an app-password session; I have not checked
  how persistently the current app asks.
- **A service token's signature is checked with the store's lock held, and
  anyone can ask for that.** `authenticate_call` holds the `App` for the
  whole of `service_auth`, ECDSA verification included, and an upload with
  a forged token naming any account here costs the server one verification.
  On the Pi that is probably a millisecond or two each. Heavier unsigned
  requests exist (an export), so this is not a new class of load.
- **`exp` equal to now.** The reference refuses a service token only when
  `now > exp`; here `exp <= now` is refused. A second's difference.
- **Account-management methods this server does not have** (for example
  `listAppPasswords`, which the app's settings ask for) were 501 and are
  now 400 `InvalidToken` "Bad token method", since they are protected and no
  longer simply unknown. The app shows an error either way.

## What I checked and found sound

c705f08, the service-token upload:

- A token is taken as a service token only if its claims name `lxm`, as the
  reference's `isDefinitelyServiceAuth` does; a session's token never has
  one. Only `uploadBlob` takes such a token: the other procedures, the
  signed-in queries and the proxy all go through `authenticate`, which
  needs the server's HMAC (`service_upload.rs` checks two of them).
- `iss` must be an account here, by exact DID; the key is the stored DID
  document's `#atproto` key (controller checked) or the store's own key when
  there is no document; `alg` must be the key's curve; `typ` of a session
  token or DPoP proof is refused; the signature must verify, low-S only;
  the `iss` read before verifying must equal the signed one; `exp`, `aud`
  (this server's `did:web`, no fragment) and `lxm` (exactly
  `com.atproto.repo.uploadBlob`, so a mixed-case `lxm` fails) are checked.
- No one can get the server to sign a token that passes for another
  account or for this server's uploads except through `getServiceAuth`
  with a session of that account: the proxy's tokens have the service's
  DID or a feed generator's DID as `aud`, and the feed's `lxm` is always
  `getFeedSkeleton`, so a feed record naming this server's DID gets nothing
  usable here.
- The account an upload goes to is the token's `iss`; the session is not
  privileged; the blob's MIME type is the request's, and the answer the
  video service hands back to the app is what the record must then match.

ddbe1e7, finding by finding:

1. Slow sign-in bodies: the body's place is now `arriving` and given to a
   newcomer, with a 30 s deadline; `review7_slow_sign_in_body_holds_places`
   passes. Chunk sizes are strict. See findings 1 and 3 for what the cap
   breaks and what is left.
2. Record keys: `next_rkey` passes the last key as `prev` and a random clock
   id; keys are strictly increasing within the process. I ran
   `review7_apply_writes_without_rkeys` only in a debug build, where by the
   earlier review's account it passed before the fix too, so the run proves
   little; by reading, the fix is right.
3. Signing out: right for one refresh back; see finding 2.
4. App password names: `appKey` is a random 128-bit value per password,
   checked on every access token; revoking deletes the password's refresh
   tokens in the same transaction, so a new password of the same name gets
   no old refresh tokens. Refresh tokens are still joined to passwords by
   name only; the only way I see to exploit that is a command-line revoke
   racing a sign-in in the server, which I did not try.
5. `serve --crawl`: the crawl thread's lines go through `note()`, which
   ignores a failed write. The `eprintln!` left in main.rs run only at exit.
6. Finishing an upload: `settle()` syncs the scratch file and checks an
   existing file before the store is taken; `finish_blob` then only checks
   the existing file's length again, renames and inserts. A file removed or
   replaced between the two is handled (it is renamed over or put back).
7. An upload said to be over 128 MiB is refused before `100 Continue`.
8. Preferences: only `app.bsky` kinds are taken; the birth date is neither
   shown nor taken, and one already stored is kept; the declared age is
   dropped. As the reference does for app passwords.
9. Handles in another case name the right repo.
10. An expired refresh token can sign out (`RefreshAnyAge`), and only sign
    out.
11. `Expect: 100-continue` is ignored for HTTP/1.0, in the parser.
12. The outbound client reads past any number of 1xx answers other than
    101, and they count towards the answer's limit, so a server cannot keep
    it reading them for ever.
13. Unused uploads are cleared at most once an hour while the server runs.
    An upload of bytes that are already here unreferenced takes the
    `INSERT OR REPLACE` path (`blob()` returns only referenced blobs) and so
    starts its hour again, as `blobs.rs` checks; I first suspected it did
    not.

e712020, finding by finding:

1. Mixed case: the protected list is compared without case over the whole
   name, the privileged rule lowercases the whole name, and a name whose
   authority has capitals is not passed on at all. `getServiceAuth` still
   makes tokens for such names, but only after the same case-insensitive
   checks, so it gives nothing that an ordinary name would not.
2. Preflights are answered before anything else for any path.
3. `getFeed`: the generator's record is read from the AppView, its `did`
   must be a DID, and the token is for that DID and `getFeedSkeleton`, sent
   to the service the request names, as the reference does. The record's
   URI parts are checked as an identifier, an NSID and a record key before
   they go into the AppView's query, so nothing can be injected there.
4. Answers in transit: the share is reserved before the fetch, shrunk to
   the answer's size, and given back only after the answer has been
   written or the connection failed; every path through `run_proxy` and the
   proxy branch of `connection()` drops it. `review8_answers_outlive_turns`
   passes. See the notes for what it now costs.
5. Unknown methods go to the AppView with a token, as the reference's
   catchall does; without a token they are 401. `resolveHandle` is
   answered here for hosted handles (case-insensitively) and for clients
   without a token, and passed on otherwise; `answered_here` covers every
   method `respond` serves, so nothing served here is passed on.
6. Service addresses: `http://` only for `localhost` and 127.x, a port must
   be 1 to 65535, the host only letters, digits, dots and hyphens.

Also checked: the HTTP/1.0 change is in the parser, so every path sees it;
`request-crawl` with a trailing slash; the schema 7 migration gives every
existing password a key and the old-version tests go back through it;
`use_refresh_token` prunes only the account's expired tokens; the 1xx loop
in the fetch client cannot spin without reading.

Not done: nothing was sent to Bluesky's real video service, AppView or a
real feed generator (the network here does not allow it), so finding 1's
reach and the birth-date note are unconfirmed against real services; no
release-build or SD-card timing; `tools/compare-client.sh` was not re-run.
