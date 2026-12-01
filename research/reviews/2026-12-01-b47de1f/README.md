> **Kept as the reviewer wrote it, 1 December 2026.** An independent
> reviewer was given one commit, b47de1f, the fixes for the review of
> e712020, and not the author's notes, and asked what was wrong with it.
> What was done about each finding is in
> [docs/server.md](../../../docs/server.md#what-a-review-of-b47de1f-found).
> The files in [`tests/`](tests) are copied into the crates as
> `review10_<name>.rs`, unchanged.

# Review of b47de1f: the fixes for the review of e712020

Reviewed at b47de1f (`git log --oneline -1` gives `b47de1f Fix what the
review of e712020 found, and keep the review`). The range e712020..b47de1f
holds four commits; the review is of what `git diff e712020 b47de1f --
crates` changes in `crates/server` and `crates/store`, all of which is in
b47de1f itself (the plc and cli changes of 27bf194, dfb031d and d2432ce
were not reviewed). Comparisons are with d2432ce, b47de1f's parent, and
with `@atproto/pds` from npm. I read the review of e712020 in
research/reviews/2026-12-01-e712020 and the author's account of what was
done in docs/server.md, "what a review of e712020 found".

Layout:

- `tests/<crate dir>-<name>.rs`: each is `crates/<crate dir>/tests/review10_<name>.rs`
  in the worktree, self-contained. Each finding's test fails at b47de1f;
  each file's control passes there.
- `test-runs.txt`: the output of those tests at b47de1f and at d2432ce, of
  the measurements below, and of the rest of the server's tests.
- `probes/`: what the measurements used. `server-measure_*.rs` and
  `store-measure_*.rs` are test files to drop into the crate (they are not
  in the worktree); `go-upload.go`, `python-upload.py` and
  `node-upload.mjs` are clients run against a server started by
  `server-measure_serve.rs`.

Builds: b47de1f in the worktree with target directories of its own; d2432ce
from `git archive d2432ce` with a separate target directory, checked to
hold d2432ce's code (a message new in b47de1f is in one binary and not in
the other). Debug builds unless said otherwise. All on an x86_64 machine
over loopback, not on a Pi.

Run the two tests with:

    cargo test -p solarpds-server --test review10_closing_place_taken -- --test-threads=1
    cargo test -p solarpds-store --test review10_sign_out_after_grace

At b47de1f the rest of the server's tests pass (42 test binaries, the five
`review9_*` among them), so each finding of the review of e712020 is
answered as far as its own test goes.

## Findings, most serious first

### 1. Low: a closing connection's place now goes to a newcomer while the client is still sending, which cuts short the drain that `close_gently` exists for

What is wrong. b47de1f has `close_gently` (crates/server/src/serve.rs)
call `place.waiting()` first, so that a connection whose answer ends it no
longer holds its place for the 2 s it waits for the client to go. That
answers finding 3 of the review of e712020, and `review9_closing_connections_hold_places`
passes. But the wait is not only a wait for the client to close: its doc
comment says it takes in and discards "what the client sends for a short
while" because "a proxy passing on a large body takes a moment to stop,
and closing on it before then loses the answer". A newcomer that takes the
place calls `Places::displace`, which shuts the socket down at once; the
draining thread reads what is queued, gets 0, returns and drops the
stream; more of the body arrives at a closed socket and the kernel resets
the connection. The client's next write fails.

Which connection a newcomer takes is the one waiting longest
(`Shared::admit`, `min_by_key(since)`), and a closing connection's
`waiting_since` is set when it begins to close. So it is taken whenever
every place is held and every other displaceable connection is newer than
it. Sixty-four plain TCP connections that send nothing do that: no
request, no token. Before b47de1f such a crowd only displaced one another,
and a closing connection was safe.

Which answers this touches: every answer sent while the client may still be
sending a body the server will not read. That is any refused upload or
write (an expired or revoked token, `BlobTooLarge`, the 429 for too much
unused, an upload without a token), any body over its limit, and any
malformed request. The commonest real one is an upload with an access
token that has just run out: the server answers 400 `ExpiredToken` before
reading the body, and the app must read that answer to refresh and try
again.

Whether the answer is then lost depends on the client, which I measured:

| client | at b47de1f with the crowd | at d2432ce with the crowd |
| --- | --- | --- |
| Python `http.client` (and so `requests`/urllib3, which send the whole body before reading) | `BrokenPipeError`, no answer | 400 `ExpiredToken` |
| Go `net/http` client | 400, read before the body was sent | 400 |
| Go `httputil.ReverseProxy` in front (what Caddy uses) | 400 | 400 |
| Node `fetch` (undici) and `node:http` | 400, read early | 400 |
| a raw socket that reads after its write failed | write fails; the 400 is still readable on Linux loopback | 400 |

nginx is not installed here and I did not test it. It sends the request
body before reading the upstream's answer and, from what I know of its
upstream module, answers 502 when a send to the upstream fails; I am not
certain of that.

Scenario. The server is reachable directly or through a TCP tunnel or
passthrough, as the review of e712020 described for its finding 3. A
script using Python `requests` uploads an image with an access token that
expired a moment ago; meanwhile anyone opens sixty-odd idle connections to
the server. The script gets `ConnectionError: Broken pipe` instead of
`ExpiredToken`, so it does not refresh. The same crowd before b47de1f did
nothing to it. Behind the Caddy the docs recommend, this does not happen:
the attacker cannot hold the server's connections idle, Caddy's own idle
upstream connections are older and go first, and Caddy, being Go, reads
the early answer anyway.

Test: `review10_closing_place_taken.rs` (copy:
`tests/server-closing_place_taken.rs`).
`a_crowd_that_says_nothing_cuts_short_a_refused_upload` sends an upload
with an expired token as a proxy passes one on (64 KiB every 25 ms, 3.75 MiB),
opens 65 idle connections 300 ms in, and reads the answer after the body.
At b47de1f the write fails with a broken pipe after 350 to 380 ms (three
runs alike) and the 400 can still be read afterwards on loopback; at
d2432ce all writes succeed and the 400 is read. The control,
`the_same_upload_with_no_crowd_is_answered`, passes at both.

How sure. Certain of the mechanism and of the measurements on this
machine. The severity is low because it needs every place taken by
connections newer than the closing one, a server reachable without an
HTTP proxy in front, and a client that sends its whole body before reading;
under the attack it trades against, the old behaviour turned newcomers away
instead. A narrower rule would keep both: for example, let a newcomer take
a closing place only once the client has stopped sending (a read in the
drain timed out), or rank closing places after every idle one whatever
their age.

### 2. Low: signing out with a used token ends the session's later tokens only for two hours after it was used

What is wrong. b47de1f's `revoke_refresh_token`
(crates/store/src/session.rs) deletes the given token's chain in both
directions. The walk forward starts from the given token's own row, and a
used token's row lives only for its two hours of grace: the next refresh
or sign-in of the account after that removes it with the account's expired
tokens. Signing out with it then deletes nothing (the function returns
false and `deleteSession` still answers 200), and the replacement it was
given lives on for ninety days. docs/server.md says "Signing out now ends
every token of the session, those before the one given and those after
it", and the doc comment says "one signed out with after it was used must
not leave its replacement good"; both hold only within those two hours.

Scenario. This is the second form of finding 2 of the review of e712020.
Someone copies the refresh token and refreshes with it first. The owner's
app, still holding the copied token, is closed for the afternoon; the
copier refreshes again as any client does, which clears the copied token's
row. When the owner opens the app it is refused ("Token has been revoked")
and shows a signed-out state, and signing out with the token it holds,
were the app to try, reaches nothing. The copier's session goes on for
ninety days; only revoking the app password ends it. Within two hours of
the copier's first refresh, b47de1f does end it, which d2432ce did not.
The reference removes one row whatever the age, so this is a limit of the
fix rather than a difference from the reference.

Test: `crates/store/tests/review10_sign_out_after_grace.rs` (copy:
`tests/store-sign_out_after_grace.rs`), at the store's level, since the
server takes its clock from the system.
`signing_out_with_a_used_token_after_its_grace_leaves_the_session` fails at
b47de1f; the control, `signing_out_with_a_used_token_within_its_grace_ends_the_session`,
passes at b47de1f and fails at d2432ce.

How sure. Certain of the behaviour. Low because the reference is the same,
the remedy (revoking the app password) works, and the owner's own app
cannot usually reach the copier's chain by then anyway. Keeping a used
token's row, with its `next_id`, until the end of its chain, or saying in
the docs that this holds for two hours, would settle it.

## Smaller notes, without tests

- **Tiny chunks are about twenty times as costly per byte, and an upload
  may again be made of them to its end.** The new allowance in
  `BodyReader` (16 KiB and as many bytes again as the data) does what it
  says: chunks of five bytes or more never run it out, trailers and
  extensions are bounded by the data. What it brings back is what
  e310b3c had: one upload can be 128 MiB of 5-byte chunks. Each chunk
  costs three `Vec::drain` calls on a buffer of up to 16 KiB (each moving
  what is left of it) and one `write(2)` of five bytes to the scratch file.
  Measured in a release build here: 2 MiB of data in 5-byte chunks takes
  312 ms against 16 ms in 16 KiB chunks; a 128 MiB upload so made would
  take about 20 s of one core here and, I would guess, several minutes on
  the Pi (not measured there). It needs a token. The per-byte cost is the
  same in a sign-in body, which needs none, but there the data is capped at
  64 KiB (45 ms against 29 ms here), as it was before. Not a regression of
  the per-byte cost, which predates the range; reading from an offset
  instead of draining, and buffering the scratch file's writes, would
  remove it.
- **`getRecord` passed on carries a service token the reference does not
  send.** The reference's handler calls `pipethrough(ctx, req)` with no
  `iss`, so the AppView gets the request without an Authorization header,
  and an expired or invalid token on the client's side does not matter.
  Here the client's token is checked (an expired one gets 400
  `ExpiredToken`, which the app refreshes on) and the AppView is told who
  is reading, with a signature by the account's key made per request. The docs already
  say that a client without a token is not passed on. Harmless as far as I
  can see, and different.
- **`hosted` runs before the `Authorization` check.** In `proxy_call`
  `named.as_deref().is_none_or(hosted)` is evaluated first, so a request
  with no token for `getRecord` or `resolveHandle` takes the store once to
  ask whether the account is here and again to answer. One indexed query;
  checking for the header first would save it.
- **Upload tokens made before the upgrade are refused after it** (401
  `BadJwt`, no `appKey`). The app asks for them with 30 minutes' life, as I
  remember its code, so a video being processed by the video service during the upgrade fails
  once. Transitional.

## What I checked and found sound

- **The framing allowance.** `framing_left` grows by exactly the data
  bytes read in `Framing::Chunk`, saturating; size lines, the line end
  after each chunk and trailers are charged as before. Per chunk the cost
  is the size's digits plus four bytes, so chunks of five bytes or more
  never exhaust it and smaller ones do after a bounded number. Trailers
  are bounded by 16 KiB plus the data, which for a JSON body is at most
  80 KiB. `review9_chunked_upload_framing` passes (40 MiB in 16 KiB chunks
  and 70 MiB in 32 KiB chunks).
- **`close_gently` for answers whose client sends nothing more.** A
  displaced closing connection whose receive queue is empty closes with a
  FIN after what is still queued to send, and the kernel goes on sending
  it. Measured: an export of 522 KB with `Connection: close`, read slowly
  through an 8 KiB receive buffer while a new idle connection arrived every
  5 ms (824 in all), came whole. Firehose subscribers are not affected:
  their place stays busy for the whole subscription, and the only
  subscription path that calls `close_gently` is `FutureCursor`, after
  which the client sends nothing. By my reading of Linux's behaviour after
  `shutdown`, a displaced drain's thread ends at its next read once its
  queue is empty, so displaced threads should not pile up; I did not
  measure the thread count.
- **`begin_upload` before `100 Continue`.** The 429, a 500 from the store
  and the missing-token refusal are now sent before the client is invited;
  the store guard is a temporary dropped at the end of the statement; the
  scratch file made before `100 Continue` is removed if the connection
  then fails, as before.
- **`revoke_refresh_token`'s recursive query.** Chains cannot branch or
  join: each `next_id` is a fresh random id inserted as a new primary key,
  and a token used again returns its existing `next_id`. So the walk back
  (`t.next_id = back.id`) and forward (`t.id = ahead.id`) stay within the
  one session, and a token id comes only from a refresh token the server
  signed; it cannot reach another session's or account's tokens. Rows are
  removed oldest first (a used token's expiry is never later than its
  replacement's), so a live chain is contiguous. Cost: `next_id` has no
  index, so I expected the walk back to scan the table at each step; it
  does not. A session refreshed 20,000 times within its grace was signed
  out with its newest token in 232 ms and with its oldest in 186 ms
  (debug build), consistent with SQLite building an automatic index once
  for the statement. Building that chain took 58 s of refreshes, which is
  the cost of the existing per-refresh pruning, not of this change.
- **`has_app_password_key`.** Exact match on account and key; keys are 128
  random bits per password; a password revoked and made again under the
  same name gets a new key.
- **Access tokens without `appKey`.** Answered 400 `ExpiredToken`, which
  @atproto/api refreshes on; `tokens()` always writes `appKey`, so the
  refreshed token passes and there is no loop. The check comes after the
  HMAC, audience, expiry and scope checks, so nothing but an old token of
  this server's own can reach it. `review9_old_access_tokens` passes.
- **`appKey` in `getServiceAuth` tokens.** Added only when `aud` equals
  this server's DID, which is also the only audience `service_auth`
  accepts, so the two agree; every session that can ask has an `app_key`.
  The Bluesky app, as I remember its code (not
  checked here), asks for its upload token with
  `aud: did:web:<hostname of its PDS URL>` and `lxm: uploadBlob`, which is
  this case. Other services are not given the key. `service_auth` checks
  `appKey` after the signature, `exp`, `aud` and `lxm`, so a forged token
  learns nothing from it. `review9_service_token_after_revoke` passes.
- **`getRecord` passed on.** `hosted` looks a DID up exactly and a handle
  without case, as the reference's `getDidForActor` does; a repo given
  twice, or not at all, is answered here; a hosted repo is answered here
  with or without a token, whatever `atproto-proxy` says, as in the
  reference. The closure takes the store briefly, with nothing else held
  in `next()`, so it cannot deadlock. `resolveHandle` given a DID as the
  handle of a hosted account is now answered here rather than passed on;
  both refuse it.

Not done: nothing on a Pi or an SD card; no nginx (not installed); no real
AppView or video service (the network here does not reach them).
