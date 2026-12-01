> **Kept as the reviewer wrote it, 1 December 2026.** An independent
> reviewer was given one commit, e310b3c, which passed requests on to the
> AppView and other services, and not the author's notes, and asked what
> was wrong with it. What was done about each finding is in
> [docs/server.md](../../../docs/server.md#what-a-review-of-e310b3c-found).
> The reviewer named its tests `review7_*`, a name the review of 7933de2,
> which ran at the same time, had already taken; they are copied into the
> crates as `review8_<name>.rs`, with their shared module as
> `review8_support`, and are otherwise as written. The stack probe's
> `certs/`, test keys its `make-certs.sh` makes, is left out.

# Review of e310b3c, "Pass requests for the AppView and chat on, as the account"

Reviewed on the worktree branch fast-forwarded to e310b3c. Nothing in the
code was changed. Six new test files were added under `crates/server/tests/`
(plus a shared helper module, `crates/server/tests/review7_support/mod.rs`,
in the style of `tests/proxy.rs`). Copies are in `tests/` next to this file.
Every finding below that has a test was confirmed to fail on e310b3c; the
commit's own `tests/proxy.rs` still passes (7 of 7).

Run them with:

    cargo test --no-fail-fast -p solarpds-server \
      --test review7_mixed_case_lxm --test review7_preflight \
      --test review7_get_feed_token --test review7_answers_outlive_turns \
      --test review7_unknown_methods_default --test review7_service_address

The reference compared against is @atproto/pds 0.6.1 (`pipethrough.js`,
`api/app/bsky/feed/getFeed.js`, `index.js`) and @atproto/xrpc-server 0.13.20
with express 4.22.3.

## Findings, most severe first

### 1. High: a method name in another case gets past the direct-message and protected-method checks

What is wrong. `prepare` in `crates/server/src/respond/proxy.rs` refuses a
method with `PROTECTED_METHODS.contains(&lxm)` (line 182) and requires a
privileged app password with `procedure::privileged_method(lxm)`, which is
`lxm.starts_with("chat.bsky.")` (procedure.rs line 410). Both compare case
for case. The reference compares without case: `LxmSet` and `LxmPrefix` in
pipethrough.js lowercase the method first, with the comment that methods
"are treated case-insensitively". `Nsid::new` accepts upper case in any
segment, so `CHAT.bsky.convo.sendMessage` is a valid name here, is not
answered here, and is passed on with a service token whose `lxm` is
`CHAT.bsky.convo.sendMessage`, signed for an ordinary app password.

Why that matters. A service built on the reference's xrpc-server routes
`/xrpc/CHAT.bsky.convo.sendMessage` to the real `chat.bsky.convo.sendMessage`
handler, because Express paths are case-insensitive, and its service-auth
check compares the token's `lxm` with the method as it appears in the path,
so the two agree. I checked this with the reference's own packages
(`node/case-check.mjs` next to this file): a server with only
`chat.bsky.convo.sendMessage` registered answered 200 and ran the handler for
`CHAT.bsky...`, `chat.BSKY...` and `Chat.Bsky...`, each with a token whose
`lxm` matched the path.

Scenario. The owner gives an ordinary (not privileged) app password to a
third-party client, which is what app passwords are for. That client sends
`POST /xrpc/CHAT.bsky.convo.sendMessage` with `atproto-proxy:
did:web:api.bsky.chat#bsky_chat`. The server signs a token and passes it on;
`chat.BSKY.convo.getLog`, `listConvos` and the rest work the same way, so
the client can read and send the owner's direct messages, which the
reference forbids to that kind of password. The same trick gets a token
minted for `COM.ATPROTO.server.createAppPassword` and the other protected
methods. `com.atproto.server.getServiceAuth`, added in 3c25299, uses the
same two checks and hands the token straight to the client, so there any
`aud` can be named.

Test: `review7_mixed_case_lxm.rs` (three tests: the proxy for chat, the
proxy for protected methods, and getServiceAuth). All three fail: the
mixed-case requests are answered 200 and the stand-in receives a token for
the mixed-case method.

How sure. Certain that the server signs these tokens. Certain that a service
built on the reference's xrpc-server accepts them. Not verified against
Bluesky's real chat service, which is not public; the reference's explicit
case-insensitive lists suggest the authors expect services to behave as
xrpc-server does.

### 2. High: a browser's preflight for any passed-on method is refused, so the Bluesky web app shows nothing

What is wrong. In `next()` (serve.rs line 949) `proxy_call` is consulted
before `respond`, and `proxy_call` does not look at the HTTP method. An
`OPTIONS` request for `app.bsky.*`, `chat.bsky.*`, `tools.ozone.*` or
`com.atproto.moderation.createReport` becomes `Next::Proxy`, and `prepare`
refuses it 400 "XRPC requests only supports GET and POST". The preflight
handler in `route()` (`preflight`, which answers 204) is never reached for
them. Before this commit those preflights reached `route()` and were
answered 204. The reference answers every preflight with the `cors`
middleware (`app.use(cors(...))`, index.js line 198) before any route or the
proxy.

Scenario. Someone signs in to bsky.app in a browser with this server as
their hosting provider. Every request the page makes to its PDS carries an
`Authorization` header, so the browser first sends `OPTIONS
/xrpc/app.bsky.feed.getTimeline` (and getProfile, getUnreadCount,
chat.bsky.convo.getLog and so on). Each is answered 400 with no
`access-control-allow-headers`, the browser blocks the real request, and the
timeline, profiles, notifications and messages all fail. Methods answered
here (getRecord, putPreferences, createRecord) still work, so the page signs
in and then shows nothing. The native apps do not preflight and are not
affected.

Test: `review7_preflight.rs`. Fails at the first passed-on method:
`app.bsky.feed.getTimeline: the preflight was answered 400
{"error":"InvalidRequest","message":"XRPC requests only supports GET and
POST"}`. The control in the same test, `com.atproto.repo.getRecord`, is
answered 204.

How sure. Certain.

### 3. Medium to high: custom feeds go out with a token for the AppView, not for the feed generator

What is wrong. The reference does not pass `app.bsky.feed.getFeed` on like
other methods (`api/app/bsky/feed/getFeed.js`). It reads the feed's
generator record from the AppView to learn the feed generator's DID, then
sends `getFeed` to the AppView with a service token whose `aud` is the feed
generator's DID and whose `lxm` is `app.bsky.feed.getFeedSkeleton`. The
AppView accepts that token for getFeed and hands it on to the feed generator
so that the generator knows who is asking. Here `getFeed` is passed on like
everything else, with `aud` `did:web:api.bsky.app` and `lxm`
`app.bsky.feed.getFeed`.

Scenario. The owner opens a pinned custom feed that personalises, such as
one built on the feed-generator starter kit that checks its viewer. The
generator receives a token that is not for it. Checked with the reference
verifier (`node/feedgen-check.mjs`): the token this server makes is refused
with `BadJwtAudience` whether or not `lxm` is checked, and the reference's
token is accepted. Depending on the generator, the feed is then empty, an
error, or not personalised. "Following" is unaffected (it is getTimeline).

Test: `review7_get_feed_token.rs`. Fails with
`left: (Some("did:web:api.bsky.app"), Some("app.bsky.feed.getFeed"))`,
`right: (Some("did:web:feeds.test"), Some("app.bsky.feed.getFeedSkeleton"))`.

How sure. Certain about the token and about what the reference does. That
the AppView hands the PDS's token to the generator is from my reading of
the AppView, which is not in the local packages; the reference PDS building
a token for the generator's DID only makes sense if it does. How each real
feed generator reacts is not known; Bluesky's own Discover feed was not
tried.

### 4. Medium: the turn is given back before the answer is sent, so `max_proxied` does not bound memory, and slow readers hold places

What is wrong. `run_proxy` takes the turn as `let Some(_turn) =
shared.proxy_turn()` (serve.rs line 1768) and returns the answer at line
1800, which drops the turn. The answer (up to 2 MiB) is then written by
`connection()` with `send`, which allows a client 30 s for each 64 KiB, so
up to about 16 minutes for 2 MiB, while new requests take the freed turn and
fetch answers of their own. `Limits::max_proxied`'s comment says "Each holds
its answer whole, up to 2 MiB, until it is sent back", and docs/server.md
line 169 says "at most about 16 MiB of memory goes to answers in transit".
The real bound is one answer per connection, 64 by default. A proxied answer
also takes no place for long answers (`max_streams`), unlike a blob over 64
KiB, and `send` does not mark the place as stalled, so such a connection
cannot be displaced by a newcomer.

Scenario. A client with a valid token (an app password, or a buggy client
on a bad link) opens many connections, asks for large answers and reads them
very slowly. Measured in-process with a stand-in AppView whose answer is
1900 KiB (written from one shared buffer, so the growth is the server's):

- `max_proxied` 1, 12 clients that do not read: all 12 answers fetched and
  held, resident memory 14.0 MB to 37.7 MB (+23 MiB).
- default limits, 60 clients that do not read: all 60 held, resident 14.0 MB
  to 132.4 MB (+116 MiB). On a 512 MB Pi Zero 2 W that is a quarter of the
  memory, against the 16 MiB the docs promise. With 64 such connections
  every place is taken and new connections are told the server is busy until
  the writes time out.

Test: `review7_answers_outlive_turns.rs`, `one_turn_holds_one_answer_at_a_time`
fails with "12 answers were held at once with max_proxied = 1 (resident
+23648 KiB)". `measure_with_default_limits` is `#[ignore]`d and prints the
second measurement.

How sure. Certain about the behaviour and the numbers on this x86-64 box.
It needs a valid access token, so it is a bound that does not hold rather
than an open door.

### 5. Low to medium: methods the server does not know go nowhere, where the reference sends them to the AppView

What is wrong. The commit message says the reference sends `app.bsky.*`,
`chat.bsky.*` and createReport somewhere by default. In fact the reference
mounts `proxyHandler` as xrpc-server's catchall (index.js line 161), so every
method it does not implement itself goes to the AppView unless it is a
listed moderation tool or a report (`defaultService`, the `default:` branch).
`proxy_call` (proxy.rs line 121) passes on only the four namespaces and
answers everything else 501.

Scenario. The reference's client library resolves every @-mention in a new
post with `com.atproto.identity.resolveHandle` on the PDS
(`RichText.detectFacets`), and on failure writes the mention with an empty
DID. This server does not implement resolveHandle (that predates this
commit and is listed under "not done"), and because of this narrowing it is
not passed on either, unless the client happens to send an `atproto-proxy`
header. In the reference it is answered, from the AppView for a handle not
its own. `com.atproto.label.queryLabels` and other `com.atproto.*` methods a
PDS does not implement are in the same position.

Test: `review7_unknown_methods_default.rs`. Fails with 501
MethodNotImplemented for `com.atproto.identity.resolveHandle`.

How sure. Certain about the difference. Not sure how much it matters to the
Bluesky app in practice: if the app sends `atproto-proxy` on every request
(I believe it can, through `Agent.configureProxy`, but I did not confirm what
the current app does), these requests are passed on and work.

### 6. Low: service addresses are checked less than their comment says

What is wrong. `check_service` (proxy.rs line 307) is documented as taking
"`https://`, or `http://` for one on this machine or a test's". It takes
`http://` for any host. It also takes ports that do not parse
(`https://api.bsky.app:99999`, `https://api.bsky.app:`) and hosts with more
than one colon (`https://a:b:c`); `solarpds_fetch` then refuses each of
those on every request, which the client sees as 502 "the request could not
be sent on as it is".

Scenario. The operator copies `--service
did:web:api.bsky.app#bsky_appview=http://api.bsky.app` from a note. Every
service token, request body and answer then crosses the internet in clear
text, and the server starts without complaint.

Test: `review7_service_address.rs`. All five bad addresses are taken.

How sure. Certain. Operator-controlled, so low.

## Smaller differences and risks, no test

- No overall deadline on a passed-on request. `solarpds_fetch` allows 10 s
  per address to connect and 30 s per read, with no total. A service that
  sends a byte every 29 s holds a turn indefinitely; eight such requests
  take every turn and the rest wait 10 s and get 503. The services are ones
  the operator named, so this needs a misbehaving AppView. No test: the
  fetch timeouts are not reachable through `Limits`, so a test would run
  for minutes.
- No happy-eyeballs. `connect` tries each address in resolver order with a
  10 s timeout. On a network with an IPv6 address but broken IPv6 routing,
  each request could wait 10 s per AAAA record before trying IPv4; the
  reference's undici uses Node's `autoSelectFamily`. Depends on the network;
  not testable here, and I am not sure how common this is for a home Pi.
- Upstream errors are passed back as given. The reference turns an upstream
  500 into 502 `UpstreamFailure` and re-encodes JSON error bodies as
  `{error, message}`, dropping non-JSON bodies (such as a CDN's HTML error
  page). The Bluesky app should cope with either, so no test.
- When no turn is free the answer is 503 with no `Retry-After`. The
  reference's own limiter answers 429 with `Retry-After` and exposes that
  header to pages. Cosmetic.
- The answer limit is 2 MiB against the reference's 10 MB
  (`proxyMaxResponseSize`). The apps and browsers ask for compressed
  answers, so this should rarely bite. A client that asks for `identity`
  and a large thread could see 502.
- `solarpds_fetch::Limits::max_answer` is described as "head and body
  together", but the head may reach `max` before its end is found and the
  body is then checked against `max` on its own, so up to about 4 MiB.
- `read_answer` parses at most 64 response headers; an answer with more is
  502 "a malformed head". I do not know whether the AppView or a CDN in front
  of it ever sends that many.
- Repeated response headers: only the first `atproto-content-labelers` (and
  so on) is passed back; the reference joins them with commas.
- `ProxyCall` and `Prepared` derive `Debug` and hold the client's access
  token and the service token. Nothing logs them today.
- `tools.ozone.*` methods outside the reference's list (for example
  `tools.ozone.server.getConfig`) go to the AppView in the reference and are
  refused here. Matters only to moderators.

## Checked and found sound

- Header injection: values passed on and back are filtered to printable
  ASCII and tab, names are httparse tokens, and `solarpds_fetch` checks
  method, names and values again before writing. CR and LF cannot reach the
  query string through httparse.
- Reach: only services in the configured list, by exact `did#service`, after
  trimming; `--service` addresses are host and port only, so the path
  cannot be steered. Redirects are not followed.
- No token leak: the client's access token, cookies and `atproto-proxy` are
  not passed on (also covered by `tests/proxy.rs`); the service token has
  the bare DID as `aud`, the method as `lxm`, a 60 s life and a random
  `jti`, as the reference makes them (`tokenAud = did`). Nothing logs a
  token.
- Order of checks matches the reference for exact-case names: protected
  methods before authentication, privileged methods after it, a method this
  server answers is never passed on whatever service is named (the
  reference also runs its routes before the catchall).
- Defaults match `defaultService` for the methods covered: `app.bsky.*` and
  `chat.bsky.*` to the AppView, createReport to Bluesky's moderation service
  (aud `did:plc:ar7c4by46qjdydhdevvrndac`), listed `tools.ozone.*` refused
  with the reference's message.
- The store's lock: the guard from `shared.app()` in `run_proxy` is a
  temporary dropped at the end of its statement, so the wait for the
  service happens with the store free.
- Turn accounting: `ProxyTurn` gives the turn back on every path through
  `run_proxy`, the condvar wait re-checks the count, and the eight-turn
  limit holds for the fetch itself (the problem in finding 4 is only after
  it).
- Request bodies: a declared length over 150 KiB is refused unread, a
  chunked one is cut off at 150 KiB, `100 Continue` is sent only after the
  token is checked, and the body goes on with a `Content-Length`, never
  chunked, so nothing can be smuggled to the service. The refactor of
  `run_procedure` into `read_small_body` keeps the old behaviour, including
  when `100 Continue` is sent for an upload.
- Keep-alive: a passed-on GET with no body keeps the connection; one with a
  body, or a refused POST, closes it gently. HEAD goes as GET and is answered
  with the GET's length and no body.
- Answers: arbitrary upstream status codes are written correctly (empty
  reason phrase for unknown ones, no length for 204 and 304); statuses
  outside 200 to 599 become 502. Chunked parsing guards against size
  overflow with `saturating_add`. Memory per held answer is about its size
  (12 answers of 1900 KiB added 23 MiB), so there is no doubling from vector
  growth.
- Stack: a whole request through `solarpds_fetch`, TLS 1.3 handshake
  included, against a local server with a chain shaped like Let's
  Encrypt's (RSA-4096 root, RSA-2048 intermediate, P-256 leaf), with the
  fetch code copied and the probe's root added to Mozilla's, worked on a
  32 KiB thread in a release build and needed between 64 and 96 KiB in a
  debug build. Connection threads have 256 KiB, so the TLS path, which
  `tests/proxy.rs` never exercises, has room. Probe in `stackprobe/`.
- Threads: passing a request on starts no thread; it runs on the
  connection's own.

## Not done

- `tools/compare-client.sh` (the reference client against stand-ins) was
  not re-run; the commit says it passed.
- Nothing was sent to the real AppView, chat service or a real feed
  generator; this session's network does not allow it, and the test
  accounts are not in the PLC directory.

## Files

- `tests/review7_mixed_case_lxm.rs`, `tests/review7_preflight.rs`,
  `tests/review7_get_feed_token.rs`, `tests/review7_answers_outlive_turns.rs`,
  `tests/review7_unknown_methods_default.rs`,
  `tests/review7_service_address.rs`, and `tests/review7_support/mod.rs`,
  which they share (it goes to `crates/server/tests/review7_support/mod.rs`).
- `node/case-check.mjs`: a reference xrpc-server accepting mixed-case
  method names and matching tokens.
- `node/feedgen-check.mjs`: the reference verifier, as a feed generator uses
  it, on the two shapes of getFeed token.
- `stackprobe/`: the stack measurement for a TLS request.
