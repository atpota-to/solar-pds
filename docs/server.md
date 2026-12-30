# the server

> **Status, 23 December 2026.** Steps 2 and 3 of the [build
> plan](build-plan.md), and the first part of step 4. `solarpds serve` answers
> the calls that need no signing in: a repo as a CAR file, single records and
> listings as JSON, proofs, handles, blobs, and what relays and indexers ask
> to see what is hosted, and it serves the firehose. An account signs in with
> an app password and writes, uploads and keeps its preferences over the
> network; the reference's own client library has done all of that against it.
> Apps that sign people in with [OAuth](oauth.md) can do the same, within what
> the owner allowed them, and can keep things for members only in
> [spaces](spaces.md). What the app asks the AppView through its server is
> passed on to it as the account, as are direct messages; this has been tested
> against stand-in services, not the real AppView. It has run on x86-64 and,
> for its tests, on ARM under emulation. Nothing has asked it anything from
> outside this machine, and no board has run it.

## what is there

| | |
| --- | --- |
| [`crates/http`](../crates/http) | HTTP/1.1 with no I/O: reads the head of a request from bytes, writes the head of a response to bytes, encodes chunks, decodes query strings, formats a date. Needs no operating system |
| [`crates/server`](../crates/server) `respond` | one request in, one response out, by asking the store. No sockets |
| [`crates/server`](../crates/server) `serve` | the listener: a thread for each connection, blocking reads and writes |
| `Store::export_start`, `export_next` in [`crates/store`](../crates/store) | an export taken a piece at a time, holding nothing between pieces but its place and, if the account is [written to meanwhile](#an-export-while-the-account-writes), what is gone from the store and has still to be sent |
| `solarpds serve <store> --hostname <name>` | starts it, on `127.0.0.1:2583` unless told otherwise |

The split is the point. Everything that decides what a request means and
what the answer is can be driven by anything that can move bytes: threads,
an event loop, a microcontroller's network stack. The listener is the only
part that takes connections.

It speaks plain HTTP and expects something in front of it to provide HTTPS,
as the plan says.

Once it can be asked it prints `listening on <address>` to standard output, and
that is always the first line there. One more may follow, if an active account
here has no [key for spaces](spaces.md#turning-it-on): it says which
command gives it one. Everything else it has to say goes to standard error.

## what it answers

| call | answer |
| --- | --- |
| `com.atproto.server.describeServer` | the server's DID, `did:web:` and its host name; no handle suffixes on offer; an invitation needed, since nobody signs up here; the size of the largest blob that is taken, in bytes, which is 128 MiB. What stands before the server may take less |
| `com.atproto.sync.getRepo` | the whole repo as a CAR file, sent in chunks as it is read. With `since`, the commit and what was written after that revision, read through an index on revision so that a small diff of a large repo costs what the diff holds |
| `com.atproto.sync.getRecord` | the blocks that prove a record is in the repo, or that it is not: the commit, the tree nodes on the way, the record |
| `com.atproto.sync.getLatestCommit`, `getRepoStatus`, `listRepos` | what is hosted, at which revision, and whether each account is [active](identity.md#account-status) |
| `com.atproto.repo.getRecord` | one record as JSON. With `cid`, only if that is the current version |
| `com.atproto.repo.listRecords` | a page of a collection, newest first unless `reverse`, 50 at a time unless `limit` says otherwise, up to 100 |
| `com.atproto.repo.describeRepo` | the account's handle, DID, DID document and collections, and whether the document gives the same handle. Until the owner has given the document with `solarpds identity`, a 400, as the reference answers when it cannot resolve the DID |
| `com.atproto.sync.listBlobs` | the blobs the account's records refer to, in order of CID, 500 at a time unless `limit` says otherwise, up to 1,000. With `since`, those referred to by records written after that revision. Whether each blob is here is not asked |
| `com.atproto.sync.getBlob` | a blob's bytes, sent from its file as they are read, if they are here and a record refers to them. With the reference's headers against a browser running it: `nosniff`, a download and not a page, and a policy that allows nothing |
| `/.well-known/atproto-did` | the handle check: for the handle the request's `Host` names, its DID as plain text, or 404 |
| `/.well-known/change-password` | where a password manager sends whoever is to change a password: a 302 to [`/account/settings`](oauth.md#settings), which makes a new one |
| `com.atproto.sync.subscribeRepos` | the firehose, over a WebSocket: every event after `cursor`, then each as it happens; with no cursor, from now on, but for a relay that [is expected](#asking-relays). See below |
| `/xrpc/_health`, `/` | a version, and a 503 [if the store cannot be read](#whether-all-is-well); a line of text, or for a browser (`Accept: text/html`) the front door as a page |
| `/oauth/…`, two documents under `/.well-known/` | signing in to apps, on a page of its own; see [OAuth](oauth.md) |
| `/@<handle or DID>`, and below it `/feed`, `/post/<key>` and `/picture/<cid>` | [a page of somebody's own](trying-it.md#a-page-of-your-own), its feed (Atom), one post and one picture, if its owner has switched it on, and else a 404 that does not say whether there is such an account. `/` is the same page to a browser that asks by the handle's name, where nobody else's page is |
| `/robots.txt` | asks robots not to fetch the older pages of such a page, or any picture on one. The newest page, each post and the feed they may fetch, and are asked there not to list them |
| `/account`, `/account/apps`, `/account/passwords`, `/power`, `/box` | pages for whoever has an account here; see [the places](oauth.md#the-places) |
| `com.atproto.space.…`, `com.atproto.memberspace.…` | what apps keep for members only; see [spaces](spaces.md) |
| `/xrpc/_status` | the power state, whether writes are taken, since when, and how full the battery is if something reports that; see [power](power.md#the-status-endpoint) |
| `OPTIONS` anything | permission for a web page to ask |
| any other `/xrpc/` name | [passed on](#passing-requests-on) to another service, for somebody who is signed in, unless it is [about an account or its server](#what-is-never-passed-on). That, and what is no method's name at all, is a 501 `MethodNotImplemented` |

Errors are JSON in the shape XRPC uses, with the names that the lexicons or the
reference give: `RepoNotFound`, `RecordNotFound`, `BlobNotFound`, `InvalidRequest`,
and `InvalidMimeType` or `InvalidSize` for a record that gives a file another type or
size than it has here. Three names are this server's own: `ServiceUnavailable` for most
503s, where the reference has `NotEnoughResources`, `MethodNotAllowed` for a 405 and
`RequestTimeout` for a 408. So is the wording of the messages. A browser that asks for an
address where there is nothing is given a page that says so instead, but never under
`/xrpc/`, `/.well-known/` or `/oauth/`.

Every answer has `x-content-type-options: nosniff`. What answers a request with
a token, what a procedure answers and what comes back from another service is
`cache-control: private, no-store` with `vary: Authorization`, so that no cache
on the way keeps anybody's tokens or preferences: a proxy in front is often one.
The reference says `private` alone, which lets the browser write it to its disk.
Most of what anybody may read says nothing of that, so a cache in front can be set to
keep it; blobs above all, which never change. [A page of somebody's
own](trying-it.md#a-page-of-your-own) and its feed say that anybody may keep them for five
minutes, and its pictures for a day.

Where a call takes `repo`, a handle does as well as a DID. Handles, and the
DID documents they come with, are given by the owner: the server does not look
up those of the accounts it has. `solarpds identity` takes a document as the
PLC directory serves it, takes the handle from it, and refuses it unless its
`#atproto` key verifies the repo's current commit.

A parameter given with an empty value, such as `cursor=`, is taken as not
given, which is how the reference implementation reads it. A value that is
there and wrong is refused: `reverse=1` is a 400 here, where the reference
quietly reads it as false.

Each answer is read from one moment. A proof is the commit, the tree nodes
on the way to the key and the record, and all of them come from inside one
read transaction, so a write that lands meanwhile cannot leave a proof that
mixes two states of the repo.

### whether all is well

`/xrpc/_health` is for a program that watches the server and asks now and then.
While the server can read its store the answer is a 200 with the version of the
program, as in `{"version":"0.0.0"}`. If it cannot, it is a 503 with the version
and `"error":"Service Unavailable"`, as at the reference, and the log has what the
store said.

What is read for that is one row, and it nearly always comes from memory. So this
finds a store that is damaged or cut short where that row is, once somebody has
written to it since. It does not surely find a card that is dying, and it does not
find a store that is damaged or cut short anywhere else, a disk that is full or can
only be read, a store whose file was deleted under the server or replaced, a picture
that is gone, or a relay that has stopped reading. Whether writes are open is another
question, for [`/xrpc/_status`](power.md#the-status-endpoint).

Nothing here asks it by itself, and the service file does not go by it. It was tried
on a store with a table missing, on one that was cut to its first page, which it finds,
and on one that was cut to a half, behind that row, which it does not find. It was not
tried on a card that fails.

## signing in and writing

An account signs in with an app password: sixteen random letters, made at
[`/account/passwords`](oauth.md#the-places) in a browser or with `solarpds
app-password <store> <did> create <name>`, shown once and kept as a hash. A
privileged one, which only the command makes, with `--privileged`, will let an
app read direct messages. The account's other password, made with `solarpds
password`, is for this server's own page, where an app that uses OAuth is
allowed in ([oauth.md](oauth.md)); given here it is refused, with a word
about which is meant. Everything below is for a session opened with an app
password. A session opened with OAuth uses the same calls with a different
kind of token, each held to what the owner allowed.

No app password, privileged or not, reaches [spaces](spaces.md): whoever made
one was not told that it would. It gets no token to use them on another server
either.

| call | answer |
| --- | --- |
| `com.atproto.server.createSession` | with a handle or DID and an app password, an access token for two hours and a refresh token for ninety days, as the reference gives them: JSON Web Tokens signed with HMAC-SHA256 under a secret the store keeps |
| `com.atproto.server.refreshSession` | new tokens for a refresh token, which is used up; one used twice at once, as by two requests racing, gives the same replacement both times |
| `com.atproto.server.getSession`, `deleteSession` | who is signed in; signing out, which ends the refresh token. A session that a tool has at the [door](identity.md#an-account-that-a-tool-brings) of a move is not ended by it: that is as good as the door, and `solarpds let-in` or `let-out` with `--close` ends both |
| `com.atproto.server.listAppPasswords`, `revokeAppPassword` | what the account's app passwords are called, when each was made and whether it is privileged, newest first; taking one away, which is a 200 also if there is none by that name. An app that signed in with OAuth may do neither. See [below](#what-one-app-password-can-do-to-another) |
| `com.atproto.repo.createRecord`, `putRecord`, `deleteRecord`, `applyWrites` | one commit each, as the command line makes them, with `swapCommit` and `swapRecord` checked inside the commit's transaction. A record must keep to the data model, and its `$type`, if it has one, must be its collection; one without is given it. Then it is checked against its lexicon, as [below](#records-and-their-lexicons) says. A like, repost, follow or block that `createRecord` makes [takes the place of an older one](#what-is-put-right) |
| `com.atproto.repo.uploadBlob` | the bytes, streamed to a file as they arrive, kept for an hour for the record about to refer to them, as [what they begin as](#what-is-put-right). Also taken with a service token in place of a session, as Bluesky's video service uploads a video: one the account signed (see `getServiceAuth`) for this server and this method, not expired, checked against the key the account's DID document names, as the reference checks it |
| `app.bsky.actor.getPreferences`, `putPreferences` | the app's preferences, kept as given, but for the birth date and [how old somebody is](#how-old-somebody-is). Each must name its kind; unlike the reference, they are not checked against the lexicon |
| `com.atproto.server.getServiceAuth` | a token for another service to accept as the account, such as the video service before an upload: a JWT signed with the account's own key, which never leaves the store, with the reference's rules. A minute by default, an hour at most, a minute without a method; never for account management, nor for what one server tells another of a space; for direct messages, only with a privileged app password. The reference gives any app password a token for the service that has them if it names no method, which would do for all of them; here that takes a privileged one too |

Revoking an app password ends every session it opened at once, access
tokens included: each request checks that the password is still there.
So does a token `getServiceAuth` made for an upload to this server. Signing out
ends less: the refresh token is of no use from then on, and the access token is
good until its two hours are over, as at the reference. Whoever may have either
of them is shut out by revoking the password. At the reference an access token
outlives that too.

An upload's service token can be used again until its time is over, an hour at
most, by whoever has it: this server remembers none of them, as the reference
does not. What can be done with it is to upload blobs as the account, of the
kinds that whoever asked for it may, up to the gigabyte that blobs no record
refers to may take.
Errors are the reference's: 401 `AuthMissing` for no token, 400
`InvalidToken` for a bad one, and 400 `ExpiredToken` for one past its time,
which tells a client to refresh.

A procedure's token is checked from the head of the request, before its body is
read, so a request without one is refused unread. The body is then read with
the store not taken, at the rate a response must be taken at, each 64 KiB
within 30 s, fixed-length or in chunks, after `100 Continue` if asked. A
write's JSON may be 1,000,000 bytes, as at the reference, and so may that of
preferences, for which the reference stops at 300 KiB; anything else's 64 KiB.
What is larger is a 400 `InvalidRequest`. The reference answers 413, as this
server does for a file over 128 MiB and in the methods for spaces and for tools
that move an account. The JSON is made sense of before the store is taken,
so that whoever only reads need not wait for that: a megabyte of it can take a
small board half a second and more. But the next body waits until the one before it
is written and gone from memory, where it can take some thirty times its size.
The worst found was lists in lists: a million bytes of them in one write had
the server at 35 MB for a moment, and eight clients at once at 42. As
preferences, which are there beside those that were kept, they had it at 59 and
67 (the static build, on x86-64, on 28 December 2026). A body read to its end
leaves the connection open for the next request.

Checked by [`crates/server/tests/signed_in.rs`](../crates/server/tests/signed_in.rs)
over real connections, and by the reference's own client library,
`@atproto/api`, which the Bluesky app is built on
([`tools/compare-client.sh`](../tools/compare-client.sh)): it signed in,
posted, uploaded an image and posted it, edited the profile twice as the
app does, liked and unliked, liked twice and unliked once, deleted a post, kept
preferences through its own helpers, was told how old the account's owner is and
not their birth date, asked for a service token, which the reference's own
verifier accepted, read its timeline and its direct messages through the
server (see [passing requests on](#passing-requests-on)), was refused what
is about the account with the command that does it, listed the app passwords
and revoked one, uploaded a video with a service token and no session, as the
video service does, and posted it, refreshed and signed out, twenty checks in
all; then Bluesky's relay code read every commit it made, with no failures. The
video service itself has not been asked: it would look up the account's DID.

### what one app password can do to another

Any app password lists all of them and revokes any of them, itself and a
privileged one among them, whether it is privileged or not, as at the reference.
So an app that has a page for app passwords can show them and take them away.
It cannot make one: that is refused, with the page
[`/account/passwords`](oauth.md#the-places) and the command named, since whoever
has a stolen one could make it a successor.

What does that leave to whoever has a stolen one, an ordinary one too? They can
read what the others are called and when each was made, so a name should say no
more than every app may know. And they can revoke them, so that every app which
signed in with one is signed out, and again with each that is made anew. That is
a nuisance and no way in: nothing is had by it that they did not have. What
signed in with OAuth goes on, and so do the account's own password and its page,
where the stolen one is revoked, as with `solarpds app-password <store> <did>
revoke <name>`.

An app password that is gone is on no list any more, so the server's log has a
line when an app revoked one: which, of which account, and what the one is called
that the app signed in with. If that was not you, revoke the one that the app signed in
with. The page and the command leave no such line.

While [writes are closed](power.md), revoking goes on, as on
the page: whoever is after a thief cannot wait until they are open. On [a full
disk](store.md#what-is-there) only the command is sure to do it. A tool that moves
an account, with a [door](identity.md#an-account-that-a-tool-brings), may neither
list nor revoke.

Whether an app that people use shows any of this has not been tried. The
reference's own client library did both
([`tools/compare-client.sh`](../tools/compare-client.sh)), and the answers were
compared with the reference's
([`tools/compare-validation.sh`](../tools/compare-validation.sh)).

### how old somebody is

The Bluesky app keeps the owner's birth date with the preferences
(`app.bsky.actor.defs#personalDetailsPref`), and other apps go by what a server
makes of it: whether they are 13, 16 and 18 or older
(`#declaredAgePref`). As in the reference, that is worked out each time the
preferences are read, so it is right from each birthday on, and the date itself
is neither shown to nor taken from a session of an app password or of OAuth.
Here every session is one of those, so the page at
[`/account/settings`](oauth.md#settings) or a command does what the app cannot:

- `solarpds birth-date <store> <did> 1990-05-17` keeps the date, as the app
  writes it: midnight in UTC;
- `solarpds birth-date <store> <did> remove` takes it out;
- `solarpds birth-date <store> <did>` shows it, and what apps are told.

What is no day, what has not come yet by this machine's clock and what is more
than 130 years ago is refused, and so is any change while
[writes are closed](power.md). A running server goes by the new date the next
time an app asks. If the Bluesky app itself asks for a birth date, it cannot
keep one here: a save with one in it is refused whole, as by the reference.

The day is the one in UTC, by the machine's clock. If that is before the birth
date, as on a machine that has started in 1970, nothing is said of an age, since
"not yet 13" would be a guess. The reference goes by the day where it runs, and
by the time of day in a date that has one; here the day counts as it is written.

An account can come from a server that sent what it made of a birth date and not
the date. That copy is given out as it came, and stays when an app saves its
settings: an app that is told nothing may take a child for somebody who was
never asked. It grows no older, which can only have it say too little of
somebody who has. As soon as there is a birth date the copy counts no more, and
giving one here, or `remove`, takes it out. The reference sends both to a session
of the main password and the copy alone to one of an app password, so `move-in`
[keeps a date that is here](identity.md#moving-in-and-out) if none comes.

The reference also takes a day that there is not, such as 30 February, and makes
one in March of it. Here such a date is kept as it came and goes along with a
move. It counts as none, and `solarpds birth-date` says that one is kept that it
cannot read.

Checked by [`crates/server/src/age.rs`](../crates/server/src/age.rs) with days
given to it, [`crates/server/tests/declared_age.rs`](../crates/server/tests/declared_age.rs)
and [`crates/cli/tests/birth_date.rs`](../crates/cli/tests/birth_date.rs). The
reference PDS is given the same birth dates by
[`tools/compare-validation.sh`](../tools/compare-validation.sh), those a day
before and after the birthdays that count among them, and an app password's
session has to be told the same by both, before and after it saves something.

### records and their lexicons

A record written over the network is checked against its lexicon, as the
reference checks it: `createRecord`, `putRecord` and each create and
update of `applyWrites`. A record of a type the server has a lexicon for
is `valid` or refused; one of any other type is taken as it is and is
`unknown`; `validationStatus` in the answer says which. A client that sends
`validate: true` has a record of an unknown type refused, and one that
sends `validate: false` has nothing checked and is told nothing. A record
refused is a 400 `InvalidRequest` that says where it went wrong, such as
`Invalid app.bsky.feed.post record: record/text must not be longer than
its maximum graphemes`. The record key is checked too: a profile is only
ever `self`. Records written at the command line are not checked.

The lexicons are those of the 24 record types the reference PDS checks that
the pinned `@atproto/api` has documents for, kept as text in the program
([`crates/lexicon/src/lexicons.txt`](../crates/lexicon/src/lexicons.txt), made
by [`tools/extract-lexicons.mjs`](../tools/extract-lexicons.mjs)), and only
the definitions a record can reach, 21 KB. They were taken with `@atproto/pds`
0.7.3. Each is read when a record needs it and let go after. The reference
checks 14 more types, `site.standard`, `social.grain`, `place.stream` and two of
its own spaces among them, from compiled code with no document to take; here
they are `unknown`. The checker, [`crates/lexicon`](../crates/lexicon), takes
the official vectors for records and for the string formats, and
[`tools/compare-validation.sh`](../tools/compare-validation.sh) makes the same
writes to the reference PDS (0.7.3) and to this server, valid and invalid, and
compares the answers: what the check finds is the same for all but the one of a
type the reference knows only from compiled code. Integers are held, as the
reference holds them in records, to what a JavaScript number keeps exactly;
`$type` inside a record is taken as the reference takes it, both where a field
names an object and in a union; and `applyWrites` takes 200 writes at most.

### what is put right

Some of what apps send is put right, as the reference does it:

- **A like that is there already.** A like, repost, follow or block made with
  `createRecord` takes the place of any older one of the same post or account. An
  app that lost the answer and asks again would otherwise leave two, and taking
  one back would leave the other. The older ones are deleted in the commit that
  makes the new one, before it, and the answer is that of the new one alone. It
  counts as one new record, and an app that may make likes and not delete any may
  do this. With `validate: false` nothing gives way, nor for what `putRecord`,
  `applyWrites` or the command line writes, nor in a space.

  Only the newest hundred of the collection are looked at, and 256 KiB of them at
  most: an older one stays beside the new one, where the reference finds it however
  old it is. And a new one at the very record key of the old is refused, where the
  reference deletes one and makes the other at the same place in one commit:
  Bluesky's relay code takes no commit that names a place twice.
- **What a file is.** `curl --data-binary` calls a picture a form, and an app may
  call every picture a JPEG. A post or a profile that then shows it is refused, or
  shows it under a wrong name. So an upload is kept as what its first bytes say it
  is, and the answer gives that type. What begins as a JPEG, PNG, GIF, WebP or
  AVIF is kept as one whatever the header says, except that a PNG may be called
  `image/apng`: whether it moves shows only further in, where the reference looks
  and this server does not. HEIC, MP4 and WebM each begin like others of their
  kin, and there the header stands if it names what the beginning leaves open:
  that the film is to be shown as a `video/mp4`, that there is only sound in it,
  or which kind of HEIF a picture is. Under any other name it is kept as what it
  begins as. The reference goes by the bytes alone, so it calls a QuickTime film
  sent as `video/mp4` `video/quicktime`, which no post can show. It also knows
  many other kinds, such as PDF, which are what their header says here, or
  `application/octet-stream`.

  What an app may upload is still held to the header, as at the reference, since that
  is asked before the first byte comes. So one that may only send pictures can send a
  film under the name of one, which is then kept as a film.

  A file that a public record here names already is what that record calls it,
  whatever its bytes are. One that only a record in a space names is that if the
  header says the same or nothing: nobody but the app that wrote that record may
  have seen it. Nor do the bytes count for what [a tool
  brings](identity.md#an-account-that-a-tool-brings) in a move. So a record that
  has called a PNG `image/jpeg` for years can be saved again.
- **A profile picture from the network's first months.** Records then named a file
  by `cid` and `mimeType` alone, and an app that changes the name in such a profile
  sends the picture back as it found it, which the lexicon refuses. With
  `putRecord`, for the `avatar` and `banner` of a profile that is there already,
  today's form is put in its place, with the type and size that the file has here.
  If the file is not here it is a 400 `BlobNotFound`. In a batch, in a space or in
  any other record nothing is changed.

Checked by
[`crates/server/tests/what_apps_send.rs`](../crates/server/tests/what_apps_send.rs),
and by [`tools/compare-validation.sh`](../tools/compare-validation.sh), which
sends the same to the reference and names each difference with its reason. The
files there are beginnings made by hand. Sixteen that ffmpeg made, pictures, films
and sound, were sent to both under thirteen names each, once, on 28 December 2026,
and differed as is said here and in no other way. Not tried: files from real
cameras and phones, and a profile that is really from 2023.

### how much may be written

What an account writes over the network is counted as the reference counts it.
It has 5,000 points for an hour and 35,000 for a day: a new record takes three,
one written over another two, one taken out one, and `applyWrites` what its
writes would take one by one. That is 1,666 posts in an hour. What is written in
[spaces](spaces.md) has as many points of its own. Every session of an account
draws on the same ones, so an app that somebody let write can use up all there
is for the hour, as at the reference. Ending that app then stops it and gives
nothing back. An app that was let into spaces alone can use up only what there
is for those, and one that may write nothing uses nothing up.

An answer to a write says how it stands, in the reference's headers:
`RateLimit-Limit`, `RateLimit-Remaining`, `RateLimit-Reset`, which is a time in
seconds since 1970, and `RateLimit-Policy`. A write that there is no room for is
a 429 `RateLimitExceeded` with a `Retry-After`, and changes nothing. An hour
begins with the first write that is counted and ends an hour later, and a day
likewise.

Two things differ from the reference:

- **Bytes are counted too.** An account may send 64 MiB of writes in an hour and
  256 MiB in a day, and as much again to spaces. The reference has no such bound,
  and 1,666 records of a megabyte are 1.7 GB, which fills a small card in an
  afternoon.
  Whoever writes records of up to 15 KB runs out of points first, as they would
  at the reference. With longer ones, such as long articles, it depends: new
  ones of up to 40 KB run out of points first in any one hour, but a tool that
  brings them all day comes to the bytes for a day sooner. The refusal says that
  it was the bytes, and its headers count bytes. An answer that is no refusal
  always counts points.
- **What there is no room for is not itself counted.** A batch that is too large
  leaves the points where they were, and a smaller one goes through.

A write refused for something else, such as a record that does not keep to its
lexicon, has taken its points, as at the reference. So has one that there is no
room for [on the disk](store.md#what-is-there): it is told to come back in a
minute, and an app that tries more often than that can have used up the hour by
the time there is room.

The counts are in memory, so they begin anew when the server is started, which
is also the way out when an app has used up a day. Not counted are the
preferences, which take the place of those there were, and whatever does not
come in as one of these calls: what the commands write, and a repo in a space
that is [brought as an archive](spaces.md#what-is-bounded), as a move does it.
Uploads are not counted either. Those that no record refers to may come to 1 GiB
for an account, but an app that writes the records as well can still fill the disk
with what they refer to. The reference takes 1,000 uploads from an account in a
day, whatever their size.

## passing requests on

Most of what the Bluesky app shows comes from the AppView, and it asks for
it through the account's own server, which passes the request on as the
account. Solar PDS does this as the reference does: a request for a
method this server does not answer itself is passed on, to the service an
`atproto-proxy` header names, as `did#service`, or to the AppView if there is
no such header or nothing in it. What is about an account or its server is
[not](#what-is-never-passed-on). Without a service named, `chat.bsky.*` goes to
Bluesky's chat service, `com.atproto.moderation.createReport` to its moderation
service, and `tools.ozone.*` nowhere, since no moderation service of one's own is
configured. A method this server does answer, such as
`com.atproto.repo.createRecord`, is answered here whatever service the
request names. Preferences are the one exception: an app someone signed in
to with OAuth that names another service for them has them from there. A name
that begins like those of spaces and is not answered here is [never asked of the
AppView](spaces.md#what-it-answers), which has no part in them.
`com.atproto.identity.resolveHandle` and `com.atproto.repo.getRecord` are
answered here for an account hosted here, and for anyone else's are passed
on for a signed-in client and not found for anyone else, where the reference
answers both without a token too. A handle is always asked of the AppView,
whatever service the request names, as at the reference. A browser's preflight
is answered here, whatever it is for.

Before anything is sent, the access token is checked as for any signed-in
request, and `chat.bsky.*` needs a privileged app password; without one the
answer is the reference's, 400 `InvalidToken`.
That is compared without regard to case, as the reference compares it, and a
method's name is passed on only in its normal form, lowercase but for its
last part: a service built on the reference's code reads
`CHAT.bsky.convo.sendMessage` as `chat.bsky.convo.sendMessage`. The
request then goes on with a new service token in place of the session's:
signed with the account's own key, for that service's DID and that one
method, for a minute, as the reference makes them. The store is taken only
for that; the answer is waited for with it free.

A custom feed, `app.bsky.feed.getFeed`, is passed on as the reference
passes it on: the feed generator's record is first asked of the AppView,
and the token is for the DID it names and for
`app.bsky.feed.getFeedSkeleton`, which the AppView hands on to the
generator so that it knows who is asking.

`app.bsky.notification.registerPush` and `unregisterPush` go by the header like any
other method. The reference goes by the `serviceDid` in the body instead. So an app with
a push service of its own has to name that in the header here as well, as
`did#bsky_notif`.

The address of these services is known:

| service, as clients name it | address |
| --- | --- |
| `did:web:api.bsky.app#bsky_appview` | `https://api.bsky.app` |
| `did:web:api.bsky.app#bsky_notif` | `https://api.bsky.app` |
| `did:web:api.bsky.chat#bsky_chat` | `https://api.bsky.chat` |
| `did:plc:ar7c4by46qjdydhdevvrndac#atproto_labeler` | `https://mod.bsky.app` |

These are what the services' DID documents gave on 1 December 2026.
`solarpds serve --service <did#service>=<url>` adds one or changes one: an
`https://` address, or `http://` on this machine only. Any other service is
[looked up](#services-that-are-looked-up).

What goes on: the method, `GET` or `POST` (`HEAD` goes as `GET`, so the length sent
back is the body's), the query as given, the headers `accept-encoding`,
`accept-language`, `atproto-accept-labelers`, `x-bsky-topics` and any starting
`x-atproto-`, and for a `POST` its body, up to 150 KiB, where the reference has no
bound, with its type and encoding. Cookies and anything else stay here. What comes
back: the status, the body as it was given, compressed if the client asked for that,
and the headers `content-type`, `content-encoding`, `content-language`,
`atproto-repo-rev`, `atproto-content-labelers` and `retry-after`. To a browser it is
then this server that says it, whatever the service has it be, so a policy goes with
it under which a page can do nothing (`default-src 'none'; sandbox`). A service that
cannot be reached is 502 `UpstreamFailure`. One that takes longer than 30 s to begin
its answer, or then for any 64 KiB of it, is 504 `UpstreamTimeout`: that is the pace a
client has to take answers at here, and without one a service that sent a byte now and
then would keep its turn for as long as it liked. The log is told of the first nine of
these in five minutes.

A [service that was looked up](#services-that-are-looked-up) has 30 s for
the whole of its answer.

The answer is held whole until it has been sent back, up to 2 MiB; a
larger one is 502. Answers in transit share 16 MiB: each counts as 2 MiB
while it is fetched, since its size is not known, and as its own size from
then until the client has all of it. A request that would go over waits up
to ten seconds for room and is then told 503, or is told so at once if too
many wait already for [services that were looked up](#services-that-are-looked-up).
So eight fetches at once at most, and many more small answers on their way to
slow clients. The cost
falls on the account's own apps: one with a token that asks for large
answers on many connections and reads them slowly holds the 16 MiB, and
the others are told 503 until it has them.

Checked by [`crates/server/tests/proxy.rs`](../crates/server/tests/proxy.rs)
against a stand-in service on this machine, which checks each service
token's signature against the account's key, and by the reference's
client library through [`tools/compare-client.sh`](../tools/compare-client.sh),
with a stand-in AppView that checks the tokens with the reference's own
verifier. The real AppView has not been asked: it would look up the
account's DID, and the test accounts here are not in the PLC directory.

### services that are looked up

An app can name a service that this server was told nothing of, such as another
AppView or a labeler: `did:web:feeds.example.com#feeds`, say. Its address is then
looked up in the document of its DID, as the reference does, with what [looks people
up for spaces](spaces.md), and is good for ten minutes. A service given with
`--service` is never looked up, whatever its document says, and neither are the
four above. A `did:plc` is asked of the [PLC directory](#asking-relays), a `did:web`
of the host it names. An account that is active here is read from the store.

That is done after everything this server can refuse by itself, such as a token
that is no good, an app that has no scope for the service, or a method that is [never
passed on](#what-is-never-passed-on). An app that signed in with OAuth needs that scope
for `getRecord` as well, which it may ask of the services above without one. It is done
before the body is read, with the store free, and without a turn that another request
may be waiting for.

The name has to be the document's, letter for letter. Of a document the first sixteen
services are read, with names of up to 128 bytes and addresses of up to 512. Whoever
has the DID chose the address, so it is asked [in the stricter
way](#asking-relays), as an address in OAuth is: over TLS 1.3 only, on port 443, at
public addresses only, never on this machine or in the network at home, and no
redirect is followed. Only the name in it is gone by, so a path is left out. For a
service at home there is `--service`, which takes `http://` on this machine or any
`https://` address.

| what is wrong | the answer |
| --- | --- |
| there is no such DID, its document is no good, or it is of another kind than those two | 400 `InvalidRequest`, `could not resolve proxy did` |
| the document has no such service | 400 `InvalidRequest`, `could not resolve proxy did service url` |
| it has, at an address that is not asked | the same, and how this server asks |
| the address is this server's own, as for the accounts here | the same, and that it is here |
| the document cannot be had just now, or too many are being looked up | 503 `ServiceUnavailable` |
| one person's apps have had 300 looked up in five minutes | 429 `RateLimitExceeded` |
| the service cannot be reached, or its name leads to an address that is not public | 502 `UpstreamFailure`; the log says which |

If a document cannot be had again, the last there was serves for up to a day, or for an
hour if it is only that everybody's turns are taken. It does not serve a person whose
apps have used up their 300.

What a service says goes back as it is, a 401 about the token too, but without a
`WWW-Authenticate`, which would be read as this server's.

The token is for the DID, as for any service. Within its scopes, if it signed in with
OAuth, an app chooses which servers this one asks, and they learn the address of the home
it is in, unless what it sends goes out some other way.

A custom feed asked for through an AppView that was looked up still has its generator
found through the AppView that this server knows. The token is then for that generator,
which no scope names, and it goes to the AppView that the app named. So an app that may
ask a service of its own for feeds can read this person's feeds from their generators, as
at the reference.

Six documents at once are looked up, two of them for one person's apps and one of
those for one service. Of many requests that name a service at once, as when an app
is opened, the first looks it up and up to sixteen more wait for that, five seconds at
the most. So a server that never answers holds up only the requests of whoever named
it, and of those only the ones for that service. An app that names several such servers
holds up all that have to be looked up for the same person, and three people whose apps
do that hold up everybody's.

The services themselves have half of the eight turns, four at once, and the known ones
always have the rest. One person's apps have three of those four, so that a slow service
leaves somebody else a turn at theirs. Two people whose apps go on asking slow ones can
have all four, for as long as they go on. Whoever else asks for a service that was looked
up is then told 503 after ten seconds. At most sixteen requests of one person wait for
such a turn, and 32 of everybody's. What is more is told 503 at once, since a request that
waits keeps the place of a connection, and there are 64 of those. So the apps of one
person cannot take all the places by asking slow services and naming ones that never
answer. Those of two people can, for some seconds at a time.

When such a request fails the log says where it was going: `passing on
com.example.getThing to https://feeds.example.com`. It counts towards the nine that the
log is told of in five minutes.

Checked by [`crates/server/tests/proxy_found.rs`](../crates/server/tests/proxy_found.rs),
with a stand-in for the internet that has the documents and leads each address to a
service on this machine, and by
[`tools/compare-spaces.sh`](../tools/compare-spaces.sh), which asks the reference and
this server for services that cannot be found. The real way out is held to the stricter
bounds by the tests of [`crates/fetch`](../crates/fetch), and
[`crates/cli/tests/serve_plc.rs`](../crates/cli/tests/serve_plc.rs) has the program
itself refuse a name that nobody can have. No test has a name that leads to an address
at home, since that takes a hosts file. It was tried by hand on 28 December 2026, in a
network closed off from every other: names for this machine, for one at home, for both
at once with a public address, and for this server's own were each refused, and nothing
connected to them. No service on the internet has been asked, no app has been used with
an AppView that was looked up, and it is not known how many of them speak TLS 1.3.

### connections that are kept

The connection that a `GET` was answered over is kept for the next `GET` to the
same service, which then waits for no new connection and no TLS handshake. At most
four are kept, for all services together, each until nobody has used it for 90
seconds. The next request may be another account's: each has a service token of
its own. A `POST` always has a connection to itself, since it must not arrive
twice.

[Services that were looked up](#services-that-are-looked-up) are among the four. If all
places are taken, the connection that has waited longest makes room for the new one,
the AppView's too, and that one is then opened anew. One opened for a service that was
looked up is never used for one that this server was told of, nor the other way about,
though both have the same name: the first may lead only to public addresses.

One is kept only if the answer leaves no doubt where it ends: it is HTTP/1.1, gives
either one length or chunks, has nothing after it, and says nothing of closing. A
204 or a 304 does not count, nor does an answer too large to be taken. Before the
connection is used again it is looked at, and closed if it has an end, an error or
anything else on it, so that nobody is given what was meant for somebody else. The
look waits for nothing. Should a service go on and on with what is TLS's own, such
as new tickets, it is over after a second, and the connection is closed.

A service can still close one just as a request goes out over it. If nothing of
the answer has come by then, the request is sent once more over a new connection. So
is one that gets a 408 over a kept connection: some services say that as they close
what has been idle for long enough, and it is no answer to anybody. It is the same
request with the same service token, which is good for its minute. The client does
not notice, and the log is told nothing. What is not sent again: a request whose
answer had begun, one that had no answer in 30 s, and one that failed over a new
connection.

If a request fails over a kept connection before the head of its answer is there,
or gets that 408, whatever else was kept is closed too. Where part of a service
hangs, whoever asks once that wait is over gets a new connection. Requests made
before then can each meet another of the four, and each of those is a 504. A service
that was looked up closes only those of its kind, or it could have the AppView's
opened anew as often as it liked.

This asks two things of a service, which may matter for one on this machine. It has
to take several connections at once: one that serves them in turn waits on the
one that is kept, and the next `POST` waits behind that until it is a 504. And it
has to say how long an answer is or close by itself, as HTTP/1.1 has it do, since a
`GET` no longer tells it to close. Else each `GET` is a 504 after 30 s.

After the provider has given the home a new address, what was kept leads nowhere,
and nothing says so. So what is sent over such a connection counts as lost if
nobody acknowledges it within five seconds, and the first request after that takes
those five seconds longer. Only Linux can be told so. Elsewhere it is a 504 after
30 s.

No timer closes them. What is too old is closed when the next request is passed
on, and whenever a client's connection to this server ends. A proxy that keeps
its own open has them ended after 120 s, and by then these are too old as well. If
the last client goes sooner than that, what it left stays until the next one goes.
Each takes some 8 KiB of memory if the service shows one small certificate and some
10 if it shows three, since rustls keeps them, measured on x86-64 on 27 December 2026.
It would be 28 more, but the look as it is put away has rustls give back the room it
took for the answer. A stranger's service can show 64 KiB of certificates and no more.
On 28 December 2026 such a connection took some 115 KiB more, both of its ends counted,
so four of them are half a megabyte at the worst.

Checked by [`crates/server/tests/proxy_kept.rs`](../crates/server/tests/proxy_kept.rs)
and the tests of [`crates/fetch/src/kept.rs`](../crates/fetch/src/kept.rs), with
stand-ins that count the connections made to them and close them at every point of
a request, over TLS and without. They try the five seconds with one that stops
reading. By hand, on 27 December 2026, a firewall dropped whatever came over the kept
connection, and the answer was there after 5.7 s. And 1,500 timelines were asked of
Node's own HTTP server, without TLS and 46 to 56 ms apart, where it closed what had
been idle for 50: all came, over 1,048 connections.

The real AppView has not been asked here either. So it is not known how long
Bluesky's services keep a connection, nor how much sooner the app shows something.
And no machine was given a new address.

### what is never passed on

A call to delete an account has its password in it. The reference answers every
such method itself; this server has fewer of them, since much of it is done by
commands, and must not hand the rest to the AppView. So whatever begins with
`com.atproto.server.`, `.admin.`, `.repo.`, `.sync.`, `.identity.` or `.temp.`
stays here, also a method that nobody has thought of yet, in whatever capitals it
is written, and whichever service the request names. The body is not read. What
goes on all the same looks up something public, as in the reference:
`resolveHandle` and `getRecord` as above, `identity.resolveDid`,
`resolveIdentity` and `refreshIdentity`, `sync.getHostStatus`, `listHosts` and
`listReposByCollection`, and `temp.fetchLabels` and `dereferenceScope`. Some that
the reference would pass on, having no answer either, stay here:
`admin.searchAccounts`, `admin.updateAccountSigningKey`, `sync.notifyOfUpdate`,
`sync.requestCrawl`, and of those under `com.atproto.temp.` every other but
`checkSignupQueue`, which it answers. They can carry an email address, a birth
date or a telephone number. One of them, `checkHandleAvailability`, is asked while
somebody signs up, so without a token. Nothing is passed on without one, and it
is refused like the rest. What one server tells another of a space is passed on
for no app either.

What stays and is not answered here is a 501 `MethodNotImplemented`, with or
without a token, and the message says what to do instead, for an app to show:

| what is asked for | what the message names |
| --- | --- |
| making an app password | the page at `/account/passwords`, and `solarpds app-password` |
| a new password | the same for an app password; for the account's, `/account/settings` or `solarpds password` |
| activating or deactivating the account | the page at `/account/settings`, and `solarpds activate`, `solarpds deactivate` |
| a new account | `solarpds create-account`, `solarpds move-in`, and `solarpds let-in` for a tool |
| moving, and signing what the directory is told, for whoever has no [door](identity.md#an-account-that-a-tool-brings) | `solarpds move-in`, `solarpds move-out`, and `solarpds let-in` and `solarpds let-out` for a tool |
| another handle | the page at `/account/settings`, and `solarpds plc change`, or `solarpds identity` for a `did:web` |
| deleting the account | `solarpds delete-account`, and `solarpds deactivate` before that |
| an email address, or anything sent by email | that there is none |
| invite codes | that there are none, and `solarpds create-account` |
| a relay's visit | `solarpds serve --crawl`, `solarpds request-crawl`. For one that reads here and has an old handle, or not all of an account, there is [`solarpds announce`](identity.md#account-status) |
| telling another server of a space, by way of this one | that this server does so itself |
| anything of an admin | that whoever runs the server uses its commands |

The reference tells an app password's session 400 `InvalidToken` for many of
these. The Bluesky app, as we remember it, turns that into advice to sign in
with the main password, which would not help here; its source was not at hand to
check, and nor has the app been seen to show the words above. An app that uses
OAuth is given the same 501 with the same words. Listing and revoking app
passwords are answered here, though not for such an app: it is told 403
`Forbidden`, as at the reference, with the words for making one. Only a token or a
proof that is no good is a 401 first, as anywhere, for the app to ask again with a
good one.

Checked by [`crates/server/tests/own_methods.rs`](../crates/server/tests/own_methods.rs)
with stand-ins for every service there is, which must not hear of any of it, and
by [`tools/compare-client.sh`](../tools/compare-client.sh), which reads in the
reference's own source which methods it answers itself, asks for each, and
fails if one arrives at the AppView.

## what it refuses

The server sits behind a proxy, and the classic attack on that arrangement
is a request the two read differently. So the rules for a request's head are
stricter than the specification asks:

- exactly one statement of where the body ends: one `Content-Length` that
  is digits and nothing else, or `Transfer-Encoding: chunked` alone, never
  both, never twice
- every line ends in CR LF, and neither byte appears anywhere else
- no header continued onto a second line, no space before a colon
- exactly one `Host` on HTTP/1.1
- a path for a target, not a full URL
- at most 64 headers and 16 KiB of head

The head is split into method, target and headers by `httparse`, a small
and widely used crate that does only that. Which requests are acceptable is
decided here, on top of it.

A request that has a body where none is taken is answered and the
connection closed, since what follows it could not be told from the body.
Before closing, the server reads and discards what the client goes on
sending for up to 2 s. Closing with input unread resets the connection, and
a reset can destroy the answer before the client reads it.

A repo is never sent to an HTTP/1.0 client. Its length is not known until it
has all been read, HTTP/1.0 has no chunks, and a body that ends when the
connection ends looks the same whether the export finished or failed half
way. Such a request gets 426 and `upgrade: HTTP/1.1`. nginx speaks HTTP/1.0
to what is behind it unless `proxy_http_version 1.1` is set; Cloudflare's
tunnel, Caddy and Go's reverse proxy speak HTTP/1.1.

A `HEAD` request gets no body, including when it is refused before it
reaches a handler. The one exception is the 503 sent when every place is
taken, which goes out before anything has been read.

## the firehose

Each commit's event is written in the same transaction as the commit, as
the frame the firehose sends, so the log and the repo cannot disagree and
serving the firehose is reading frames back. A subscriber gets every event
after its cursor, then each new one. Events are kept for three days. If one after
the cursor has been trimmed, at the start or because trimming overtook a slow
reader, it gets `OutdatedCursor` before the first that is left. A gap between two
numbers is no reason: [they go by the clock](store.md#the-numbers-of-events).

A cursor past the newest event is one from another store, as when a copy was put
back or a new store is behind the name. Up to five minutes past the clock it is
answered with every event from now on, whatever its number. If it is further
ahead than that, the subscriber gets `FutureCursor` and the close, as the event
stream specification has it, and the log a line: who it was, its cursor, the
newest number here, the time its cursor is from, and what to do if it is a relay
that one has asked. That is [`solarpds
number-past`](store.md#the-numbers-of-events). The same cursor from the same
address is said once a day, since a relay comes back with it each time it is asked.
Anybody can ask with any cursor, so no more than ten lines are written in five
minutes.

What Bluesky's relay does with this was read in its code (indigo's `cmd/relay`),
and on 25 December 2026 that code did all of it in [a closed
network](trying-it.md#what-was-tried-and-what-was-not). It keeps the last number
it read, also one that is lower than what it had, and says nothing of it. While
it runs, it comes back after a lost connection with the highest number that it
has read. So if the clock was up to five minutes behind that number, and the
connection is lost before the numbers here have passed it, the relay does not
get what was written while it was gone. After `FutureCursor` it does not come
back by itself. It does once it is asked to crawl this host, with the same
cursor, and is turned away again until that time has come, or until `number-past`.
What was written in between has lower numbers than its cursor and never gets
there. It passes over `OutdatedCursor`.

Two more things it did there matter to what is sent. It drops a commit whose
revision is not past the last one it has of the account, and refuses one whose
revision is more than five minutes ahead of its clock, and takes neither later. So
[a clock that was ahead](store.md#the-numbers-of-events) costs posts. And it takes
2,500 events in an hour from one host, and 50 more for each account there. The
rest waits, and comes after.

A subscription is two threads. One reads what the client sends: it answers
pings and honours the close. The other sends events, and when there are
none it waits on a condition variable with no timeout, so a quiet firehose
costs no wake-ups; the measurement below holds a silent subscriber through
its idle window.

Commits are made by the command line, a separate process, so the server
has to hear of them. After each commit the store sends one byte to a Unix
socket beside it, `<store>.poke`, which the server listens on with a thread
that sleeps until a datagram comes. One byte in particular says that an account
has become active, and [has writers elsewhere asked](spaces.md#while-this-one-sleeps)
what they wrote meanwhile. For the rest the server does not take the byte's
word for anything: it asks SQLite whether another connection has committed
since it last asked (`PRAGMA data_version`), and only then wakes the
subscribers. A client's frame sets off the same question, which covers a
write whose byte was lost, as when the socket cannot be made because the
store's path is too long for one. That is asked four times a second at most for
each client, however much it sends, since the store has to be had for it, which
every request needs. Asking first matters: a client pinging as
fast as it could, with seven others connected, used to wake all eight
senders each time, and took the median time of an HTTP request from 0.09 ms
to 3.93 ms. It is now 0.19 ms against 0.11 ms with nobody pinging.

The server sends no pings of its own and has no timeout on reading from a
subscriber, since a reader may legitimately say nothing for hours. The
kernel's keepalive probes find a client that has vanished without closing:
they begin after two quiet minutes and four unanswered end the connection,
about four minutes in all, and no thread runs for them. Behind a proxy on
the same machine they reach only the proxy, which answers them, so there it
is the proxy that must notice a vanished client; the quiet rule below frees
the place whenever it is wanted.

There are at most 16 subscribers: at most 2 from one address, an IPv6
address counting by its /64, and at most 4 from one group, an IPv4 /24 or
an IPv6 /48, since one home is often given a whole /56 or /48 of IPv6. The
address is the connection's own, or, when the connection comes from this
machine or a private network, as through the proxies in front, the
nearest address in `X-Forwarded-For` that is not itself local: each proxy
adds the address it was reached from, so the entries are read from the
nearest, past every local hop, and what the client wrote further out is
not believed. A newcomer from an address or group at its limit takes the
place of that address's or group's subscriber heard from least recently,
if that one has said nothing for longer than the quiet limit: most likely
the same client, after its connection died. Otherwise it is refused. A
place still in use is never taken this way, or clients behind one address,
or neighbours in one block of addresses, would throw each other out for
ever.

A place is given back before its reader is told that this is the end: that
its cursor is in the future, or that its close was heard. Whoever comes back
at once then finds it free, though the old connection may take two seconds
more to end.

When all 16 places are taken, a newcomer takes the place of the subscriber
whose client has said nothing for longest, if that is over a minute. A
relay pings every 30 seconds and the reference consumer every 10, so
neither is ever the one to go. Failing that, the group holding the most
places gives up its least lately heard, if it holds two more than the
newcomer's group. So clients that ping now and then cannot keep a relay out
unless they come from 16 groups, one place each. The first version of this
let one address hold every place by pinging once a minute, and the second
let one home with an IPv6 /56 do it.

Without an address from the proxies, connections through them are not told
apart, and only the quiet rule applies. A proxy that is not on this
machine or a private network, or a CDN in front of the proxy, makes the
server see the CDN's or proxy's addresses, so that clients are grouped by
those instead; the proxy has to be told to pass the client's address on.
An idle subscriber costs about 50 KiB, measured on the ordinary build, so
all 16 places come to well under a megabyte.

## limits

| | default | why |
| --- | --- | --- |
| connections at once | 64 | each has a thread. When all are taken, a new one takes the place of the connection that has waited longest on its client, for a request or for the rest of one, or to go after an answer that ends it. If none has waited for two seconds, it takes the place of one whose client has let its answer wait for longest, past two seconds: that answer is cut off, which its client can tell. If every one is in the middle of an answer that is being taken, or has a request that is being dealt with, the new one is told 503 and closed. A connection closing on a client still sending, as one sending a body it was refused, keeps its place for up to 2 s, so that the client can read the refusal, while fewer than a quarter of the places are kept so. What an app signed in to with OAuth is sending gives up its place last, while such bodies have no more than a quarter of the places |
| exports and videos at once, those out of spaces with them | 4 | either can take hours to a slow reader. When all four are taken, a new one takes the place of the one whose reader has stopped for longest, past two seconds; if all four are keeping up, it is told 503 and its connection carries on. A blob of up to 2 MiB, which covers the app's images, and an export that is the commit alone, need no such place |
| repos taken in at once | 1 | [a tool that brings an account](identity.md#an-account-that-a-tool-brings) sends it. It goes to a file as it comes, and from there into the store over a connection of its own, so everybody else is answered and can read. A write waits while the repo is [put in its place](store.md#how-an-import-works). Any number may be on their way here, two through one door at the most, and whichever has come waits in its file for its turn. The caches take 2 MiB, which is given back, and what is known of each record afterwards 16 bytes: the process went from 6.0 MB to 7.4 at the most with 1,000 records, to 11 with 100,000 and to 18 with 400,000, on x86-64 on 26 December 2026. A record can name any number of files besides, and a repo of 400 MB can name millions: how many of them are not here yet is counted over a connection of its own as well, without any being held |
| what the PLC directory is asked about one account for a tool that moves it | 30 times a minute, what is sent to it among them | the directory is somebody else's, and turns away who asks too much. An answer is good for a minute, but a tool may just have sent something, and some of its calls have the directory asked again each time. What is more is told 503 and to come back. A move as goat does it took four |
| lines in the log about what a tool at a door asks | one of each sort in ten seconds | whoever has the pass can ask the same as often as they like, and the log is on the SD card. An operation that was signed is one line for good |
| uploads that no record names yet | 1 GiB for each account | an app could fill the disk. For an account that a tool brings they are counted at its door instead, against what `let-in --most` allows, 20 GB if nothing is said: the files may come before the posts that name them. Each file counts there as 4 KiB at least, which is what the disk has for one, and what comes of a repo counts as it is written, every 8 MiB or ten seconds, also if the rest never does. The door is looked at each time, so closing it ends what is on its way. A file that is cut off is not kept and not counted |
| a request's head | 16 KiB, 30 s from its first byte | a request sent a byte at a time is given up on |
| a new connection with no request on it | 10 s | a proxy opens a connection when it has something to send |
| a connection with no request on it, after its first | 120 s | closed without a word |
| the rate a client must take a response at | each 64 KiB within 30 s | one that reads more slowly is let go |
| the rate another service must answer at | 30 s to begin, then each 64 KiB within 30 s; 30 s for all of it from a service that was looked up | one that sends more slowly is [given up on](#passing-requests-on) |
| services looked up at once | 6; 2 for one person, 1 of those for one service | servers that never answer hold up [only whoever named them](#services-that-are-looked-up), unless three people did |
| requests to services that were looked up | 4 of the 8 at once, 3 for one person; 32 wait, 16 for one person | the AppView and the others this server was told of always have the rest |
| connections kept to other services | 4 in all, 90 s without use | the next request waits for [no new one](#connections-that-are-kept). The 90 s are less than the 120 above, since it is a client's connection ending that has them closed |
| the kernel's send buffer for a connection | 64 KiB, which Linux doubles | see below |
| a listing's body | about 1 MiB | a page of a hundred large records would otherwise be a hundred megabytes; the page stops early and its cursor carries on |
| a piece of an export | 64 KiB | the store is held for one piece, never while waiting on the client |
| what is set aside for an export while the account writes | 128 KiB for each | a post takes a few kilobytes of it, and the posts after it next to nothing. An export that would need more [ends](#an-export-while-the-account-writes). Only an export that has one of the four places has any: a question for the head alone, and one that is refused, have let go of theirs before the answer is sent |
| what a connection keeps between requests | 16 KiB of buffer | a large answer is written from where it is, and the room it needed goes back to the allocator |
| firehose subscribers at once | 16; 2 from one address, 4 from one /24 or /48 | each holds two threads for as long as it stays. When all are taken, a new one takes the place of the subscriber whose client has been quiet for longest, past a minute, or else the least lately heard place of the group holding the most; otherwise it is told 503 |

There are no timers in the process. Each wait is a blocking call with a
timeout the kernel keeps, and when nothing is asked of the server no thread
runs at all. Two threads wait for a time of their own, and each does so only
while it has something to do: the one that [asks relays](#asking-relays),
which waits for the next write once all is asked for, and the one that tells
other servers what was written in a [space](spaces.md), which ends when they
have all heard. A third, which [looks at the identities](#looking-at-the-identities),
is there for as long as a look takes and waits only for answers. Taking a
waiting connection's place is done by the thread that accepts connections: it
shuts the waiting connection's socket, which wakes that connection's thread.

A connection waiting on its client holds nothing anyone else needs, so neither a
crowd of silent connections nor one that keeps the start of its next request
always in flight keeps anyone out. What does hold a place is an answer being
taken. Its writer waits while the client has not made room for the next 64 KiB
at the most, and once it has waited for two seconds its place goes to whoever
needs it. So a crowd that asks for large listings and reads none of them keeps
nobody out either, but for the first two seconds. One that asks anew before
those are over still can. A client that takes less than some 80 KiB in a second
can have an answer cut off, and only while every place is taken and no
connection has been idle for two seconds. A request that is [passed
on](#passing-requests-on) holds its place as well, while it waits for its turn and
then for the other service. How many may wait is bounded for services that were looked
up and not for the AppView and the others this server was told of. So if the AppView is
slow, an app that asks 64 things of it at once keeps everybody else out until the first
of those are answered or have waited their ten seconds. The rate limit decides how slow a
taker may be, and it can only measure a rate if the kernel wakes the writer
often: Linux wakes a writer waiting on a full buffer once a third of it has
drained, and lets a buffer grow to 4 MiB, so with its default a write waited for
1.3 MB to drain whatever it was writing, and readers twenty times faster than
the floor were cut off. Each connection's buffer is therefore set small. That
also bounds what an abandoned connection holds in the kernel, and costs no
speed, since the proxy in front is on the same machine. Setting it needs
`socket2`, which brought the crate count to its ceiling. The server still
listens on this machine only, and expects a proxy to be the only thing that
connects. Told with `--listen` to take connections from a home network without
one, it takes what a machine there writes in `X-Forwarded-For` for the word of a
proxy, since it cannot tell the two apart. Whoever is on that network can then
say they come from anywhere, and so get past whatever is counted by address or by
network, here and in [spaces](spaces.md#what-is-bounded): places at the firehose,
turns at having an app's document read, and large repos read whole out of a space,
among others.

### an export while the account writes

An export is of the repo as it stood when it began, and it goes on while the
account posts, edits and deletes. The store is written to between two of its
pieces. What is new has a later revision, by which the export passes it over.
What a write takes out and the export has still to send is set aside in memory,
and goes out with the next piece. For ordinary posts that is a few nodes of the
tree, once, however many posts there are. It is the server's own writes that are
treated so.

Two things follow for whoever reads one slowly, or writes meanwhile:

- A reader who is slow, but quick enough for the limits above, stays to the end.
  Until 27 December 2026 the owner's next post ended its export and freed its place.
- A record that is deleted while an export goes on is still in that export. It
  was in the repo when the export began, and its deletion comes over the firehose
  as ever.

An export ends without its last chunk, so that its reader can tell and ask again:

- if more than 128 KiB would have to wait for it at one time, taken out by one request
  or by many. Each old record that is deleted or changed takes a few nodes of the tree
  with it, so that is soon reached: with likes of 212 bytes, by some 55 of them at
  places all over a repo of 20,000, by 140 all over one of 2,000, and by some 370 side
  by side in either (measured on 27 December 2026). So a program that clears out old
  posts is likely to end an export that has still to send them. A single record of
  128 KiB does too. The write is made all the same, and waits for nobody;
- if something that has to be set aside cannot be read. The write does not fail for
  that either, unless SQLite has taken all of it back by itself, as it may after an
  error of the disk or of memory: then the write fails, as it would anywhere else;
- if the repo changes in any other way: a command writes to the account, its repo
  is taken in anew, or it is deleted;
- if the account was written to since the export began, and then is deactivated, its
  handle or its DID document is set anew, or [`solarpds
  announce`](identity.md#account-status) tells relays of it again. An export under which
  nobody wrote goes on past those, as it always has.

`solarpds export` is not touched by any of this: it reads the repo from one
moment.

## how it is checked

- **Request heads** ([`crates/http/tests`](../crates/http/tests)): what is
  accepted, a table of what is refused and with which status, heads that
  arrive a byte at a time, the size limit to the byte. Then 60,000 damaged
  requests: none may panic, and every one that is accepted is read again by
  a second, plainer reader written for the test, which must agree on the
  method, the target, every header and the body's framing.
- **Query strings, chunks and dates**: text survives encoding and decoding;
  chunks written in place read back the same; the date is checked for every
  day from 1970 to 2399 against a calendar counted one day at a time.
- **Each call** ([`crates/server/tests/respond.rs`](../crates/server/tests/respond.rs)):
  every record of a repo fetched and turned back into the bytes that were
  stored; listings followed page by page in both directions; proofs loaded
  into an empty store and checked to find the record, or its absence, from
  the signed commit with no block missing; every refusal's status and name.
- **The listener** ([`crates/server/tests/serve.rs`](../crates/server/tests/serve.rs)),
  over real sockets: requests one after another and several at once on a
  connection; a repo arriving in chunks, and an HTTP/1.0 client told to
  ask with HTTP/1.1; `HEAD`; bad requests; requests with bodies, one of
  them 4 MB; a request that dawdles, and silent connections closed after
  the first wait or the longer one; more connections than there is room
  for; a waiting connection giving up its place, oldest first, while one
  part way through a request keeps its own; exports capped at once;
  sixteen clients at once; a client that asks for a large export and reads
  none of it; an export overtaken by a change from outside.
- **Exports while the account writes**
  ([`crates/server/tests/exports_go_on.rs`](../crates/server/tests/exports_go_on.rs)),
  over real sockets and with readers who stop in the middle: a post and a
  deletion over HTTP, after which the export holds the blocks of the commit
  before and no others; four at once, each begun at another commit and stopped at
  another place, with six posts and twelve deletions in between; 200 records of
  100 KB deleted in one request, which goes well and ends the exports; an account
  deactivated from the command line's side. In a program of its own, sixty clients
  who ask for heads or are refused, and take none of their answers, while 28 records
  are deleted: nothing is set aside for them
  ([`exports_go_on_memory.rs`](../crates/server/tests/exports_go_on_memory.rs)). Then in
  the store
  ([`goes_on.rs`](../crates/store/tests/goes_on.rs) and the files beside it):
  random batches with up to four exports going on, whole and since a revision;
  the room for each, to the record; that an export since a revision does not read
  its way through what is newer; writes and pieces that fail half way; a repo
  taken in over itself; the memory that a batch of 20 MB takes; and SQLite with
  too little memory at one point after another.
- **The review's own tests** ([`crates/server/tests/review.rs`](../crates/server/tests/review.rs),
  [`crates/store/tests/review.rs`](../crates/store/tests/review.rs)), as the
  reviewer wrote them. Each failed before its fix.
- **The store's cursor**: an export in pieces of any size, from one block to
  the whole file, is byte for byte the export taken at once; no piece runs
  more than one block past its target; each piece is found through the
  table's key or the index on revision (the query plans are asserted). A
  diff over blocks written at mixed revisions holds exactly those written
  after the one asked about, and a small diff of a repo of 40,000 records
  takes no longer than the same diff of a repo of 2,000. A piece that fails
  moves nothing. A store at schema version 1 is upgraded by three openers
  at once.
- **A proof under writes**: proofs asked for while another connection keeps
  swapping the account between two repos each stand on their own blocks.
- **The firehose** ([`crates/server/tests/firehose.rs`](../crates/server/tests/firehose.rs)),
  with a WebSocket client written for the test: replay from a cursor, a
  commit from another connection arriving at once through the socket, one
  whose word was lost found on the client's ping, which is answered, the
  close, both kinds of cursor out of range and a negative one, a cursor from the
  store before this one, `OutdatedCursor` for what was trimmed and never for a
  gap, at the start and on the way, the cap on
  subscribers and a quiet subscriber giving up its place, refused
  handshakes, and a frame a client may not send ending the subscription.
- **Asking relays** ([`crates/server/src/crawl_tests.rs`](../crates/server/src/crawl_tests.rs)):
  when each is asked and what is said of it, with the time made up, over weeks
  of a relay that is there, says no and is gone by turns; that nothing is waited
  for once all is asked for; that nothing is asked while writes are closed, and
  that the store is free while a relay takes its time; where a relay begins that
  comes without a cursor. The program itself, with stand-in relays that say yes,
  refuse or do not answer, and as it wakes, is in
  [`crates/cli/tests/crawl.rs`](../crates/cli/tests/crawl.rs). That a request
  ends after a minute, whichever part of its answer a relay is slow with, is in
  [`review40_asking_limits.rs`](../crates/cli/tests/review40_asking_limits.rs).
- **The reference's firehose consumer and a relay's own check**
  ([`tools/compare-firehose.sh`](../tools/compare-firehose.sh)):
  `@atproto/sync` reads random commits from the server, checks each message
  against the lexicon and each operation against a proof signed with the
  account's key. Because it drops an operation whose proof fails without
  saying so, the script also counts operations, checks each commit's
  signature and checks that each follows the one before. Then Bluesky's
  relay code (indigo's `VerifyCommitMessage`, in
  [`tests/oracles/indigo-go`](../tests/oracles/indigo-go)) reads them all
  again and runs each commit backwards against the tree it claims to
  follow, as a relay does before taking it. The commits include posts with
  new images and updates to what a record already is. Before this review,
  10,101 commits were verified by the consumer alone; with both, CI runs
  1,100 on each change.
- It runs for 64-bit and 32-bit ARM under emulation as well: see
  [targets.md](targets.md#arm-linux).
- **The reference implementation as the client**
  ([`tools/compare-server.sh`](../tools/compare-server.sh)). Bluesky's own
  TypeScript library fetches a repo from the running server and verifies
  it: the export from `getRepo` as a whole signed repo, every record through
  `listRecords`, a spread of records through `sync.getRecord` as proofs,
  proofs that absent keys are absent, and the JSON from `getRecord` against
  its own rendering of the same record. CI does this with a made-up repo.
  Run by hand against six real repos, hosted on at least four different
  server implementations, it verified 341,774 records fetched and listed, 2,524
  proofs and 30 proofs of absence, and the JSON matched every time.

Not done: the answers have not been compared with another server's over
HTTP, header for header, and no app has been pointed at it. The reference
library checks the data, not the manners.

## what it costs

Measured by [`tools/measure-server.py`](../tools/measure-server.py) on the
static x86-64 build, with the made-up 20,001-record repo, and held to ceilings in
[`budgets.toml`](../budgets.toml), which has the story of each number. Last measured on 26
December 2026, at 7e76b83, ten times: a figure here is the highest of them. Once more on 28
December 2026, at f9eb882, and twice on 30 December, the last at cb41e59, none was higher
but the growth. The size of the file is from there. This is a server nobody uses spaces on:
what they cost one that does is in [spaces.md](spaces.md). Nor does it [look at the
identities](#looking-at-the-identities): its name is one for tests, and its account is made
up. A server that has looked has some 60 to 110 KiB more of the program's file resident, for
as long as the kernel keeps them, and has allocated no more.

| | measured | the plan's target |
| --- | --- | --- |
| resident after 200 requests, nothing connected | 3.8 MiB (3,892 KiB), of which 392 KiB is what the server allocated | 8 MiB idle |
| resident with 16 connections open, after each has taken a listing and a whole export | 6.3 MiB (6,484 KiB), of which 2,980 KiB is what the server allocated, and about 2 MiB of that SQLite's cache | |
| times any thread ran in 20 s idle, 16 connections and a firehose subscriber open | 0 | none |
| most ever resident, after 50 whole-repo exports | 6.6 MiB (6,716 KiB) | 64 MiB peak |
| growth in memory from the 5th round of exports to the 25th | 4 to 116 KiB, by when one looks; over 400 rounds it goes up and down by some 100 KiB and stays | |
| the static binary for 64-bit ARM | 3,845,832 bytes | 6 MB |

The rest of what is resident is pages of the program's own file, which the
kernel can drop and read again. How many of them it has mapped depends on how
the file was read before the server was started: the same file has come out some
500 KiB higher or lower, with what the server allocated unchanged. So the script
starts the program with none of its file in memory, as after a boot. The totals
of up to 5e56bf4 were measured without that, and are 350 to 450 KiB higher than
with it, so do not hold those above against them. What the server allocated is
the same either way.

A server that [asks relays](#asking-relays) keeps a thread for it, which the
table leaves out. Measured on 25 December 2026 with `--crawl`, the same way:
44 KiB more that the server allocated, and no thread ran in 60 idle seconds
once the relay had said yes. It runs once more after twenty minutes, to ask
again.

With the largest real repo to hand (220,262 records, 84 MB), four exports at
once peaked at 4.5 MiB and took 1.3 s on loopback, as the server was on
1 December 2026.

These are x86-64 figures over loopback, with SQLite's cache at its default
of 2 MiB. The board will differ, and an SD card will be far slower than
this machine's disk.

The allocator matters here as much as the code. With the reviewer's probe,
60 connections left idle after one 1.1 MB listing each, the static build
(musl's allocator) held 3.2 MiB, and 1.9 MiB once they closed. The ordinary
glibc build of the same code held 44 MiB, and still 45 MiB after they
closed. The likely reason is that glibc gives each thread an arena of its
own and does not hand freed memory in it back to the kernel; that has not
been traced. The board runs the static build.

## what building it turned up

- **A write timeout does not stop a slow reader.** The first listener set
  the kernel's timeout on each write. A test client asked for a large export
  and read none of it, and was served to the end anyway: with a full buffer
  every write still moved a few bytes, so no single write ever timed out.
  The limit is now a rate, enforced across writes. The same mistake was
  waiting in the code that closes a connection politely, and is fixed there
  too.
- **The static builds were growing without limit.** They were linked by Zig,
  whose C library brings its own allocator. Under it the server's memory
  rose with every export it served: 61 MiB after 90 rounds, against a flat
  2.6 MiB with musl's own allocator and 3 MiB with glibc's. Nothing in the
  test suite would have shown it, because the tests run against glibc. The
  static builds now link the musl that comes with Rust, and a budget measures
  the growth on every change. The account is in
  [`research/measurements/http-layer`](../research/measurements/http-layer).
- **Threads, not tokio.** The plan's default was tokio's single-threaded
  runtime. Built both ways and measured, the two idle identically (no
  wake-ups) and, in the static build, use the same memory. Threads are 84 KB
  and six crates smaller; tokio takes a new connection 0.13 ms sooner. The
  listener is the thread one. The same write-up has the numbers and says
  what would change the choice.
- **Taking an export in pieces costs time.** Finding the place again for
  each piece made the command-line export take 0.61 s with 4 KiB pieces
  against 0.29 s in one pass, and holding a 64 KiB piece raised its heap
  from 193 KB to 330 KB, which the budget caught. So there are two paths:
  one pass for a caller that takes it all, pieces for a connection that may
  stall. A test holds them to the same bytes.
- **A host name with a port is a different DID.** `did:web:pds.test:2583`
  is valid and means a path, not a port. The host name has to be a plain
  domain name, and anything else is refused at start.

## asking relays

A relay starts reading a server's firehose when the server asks it to, with
one HTTPS request to the relay's `com.atproto.sync.requestCrawl`. After a
short break the relay comes back of its own accord. After a longer one it
does not: Bluesky's relay marks a server offline after some five minutes out
of reach, by its code (`cmd/relay/relay/slurper.go` in indigo), and reads it
no more until it is asked again. A home line that is down for that long is
enough, and what is written afterwards would then stay on this server.

`solarpds request-crawl <relay> --hostname <host>` asks once. `solarpds
serve --crawl <relay>` asks for as long as the server runs, each relay named
on its own:

| when | what happens |
| --- | --- |
| the server starts | the relay is asked once the server is listening |
| the relay has said yes | it is asked again if something has been written since, and no sooner than 20 minutes after that ask. What is written within them is asked for when they are over |
| it has said yes to the first ask, or to one after a write or after an ask that failed | it is asked once more 20 minutes later, though nothing has been written |
| no answer comes from it | it is asked again after a minute, then after ten, then every hour, until it says yes. What is written meanwhile is asked for at once, or when a minute has gone by since the last try, and the waits begin again with a minute |
| it answers, and not with a yes | it is asked again after the same waits, but they do not begin again with what is written. That is asked for 20 minutes after the last ask, if the wait is longer |
| [writes are closed](power.md), while the box winds down, sleeps or wakes | nothing is asked. What is due by then is asked when they open |
| a write is refused since [the clock is held for ahead](#a-clock-that-is-wrong) | that counts as something written, until one relay has been asked |
| the store cannot be read | it is looked at again after ten minutes, or when something is written |

So a relay that had gone is asked within twenty minutes for what was written
while the line is up, and within an hour of the line coming back for what was
written before. The relays are asked one after another, and a request is given
up after a minute, so that one that hangs holds the others up no longer.

It is asked once more because a yes may mean nothing. Bluesky's relay says yes
and does nothing for a server that it still counts among those it reads, and it
counts one so for half a minute after the last try, before it gives it up. A
relay that says no was reached and has decided, so it is not asked every minute
while people write.

There is one exception to [the firehose](#the-firehose) for this. By the
[specification](https://atproto.com/specs/event-stream) a reader without a
cursor begins with what is written next, and that is the rule here. But a relay
that has read nothing from this server yet has no cursor, so it would not be
told of the very post that it was asked for. So where `--crawl` is given, a
reader without a cursor that comes while a relay is being asked, or within a
minute after, whatever the answer, is told of every event that is kept, however
often the relay has said yes before. So is one that comes before the first ask,
since a relay that has lost the server dials it by itself, and that lasts for as
long as writes stay closed after a start. The server cannot tell the relay from a
stranger here either: a stranger's reader is then told of older public events
too, which does no harm, and which it could have had by giving a cursor. With a
relay in the list that never answers this is so nearly always while people write,
since that relay is asked again a minute after a write. A reader that gives a
cursor gets what it asks for, as always.

If a relay takes longer than a minute to come, or comes because another process
asked it, as `request-crawl` and `wake --crawl` do, the rule holds: it is told of
what is written next. As long as it has read nothing yet (at the relay, `seq` is
-1), start the server again, with `--crawl`, to have it told of the rest. Once it
has read something it has a cursor, and the rest does not get to it. [`solarpds
announce`](identity.md#account-status) then tells it of an account, and where its repo
stands.

Whether anybody reads the firehose makes no difference. The server cannot
tell a relay from any other reader, and a stranger's reader must not hide
that the relay has gone. The reference asks after a write too, at most every
20 minutes; what is written within them it asks for only at the next write
after, where this server asks when they are over.

This costs one request out for each ask, and one in, since the relay looks
whether the server is there. A relay that has others beside it passes the ask on
to them, and each of them looks as well (`cmd/relay/forward.go` in indigo). That
makes three asks an hour for each relay while people write, one more after the
last of them, and none while nobody does. A relay that does not answer is tried
once an hour, and up to once a minute while people write. One that says no is
asked no more than three times an hour, after the first few minutes. Nothing
waits for a time once all is asked for: the thread that asks sleeps until
something is written.

What is written elsewhere, as by `solarpds write` in another process, counts
as far as the server hears of it, by the socket beside the store or by a
reader's ping ([the firehose](#the-firehose)). Where there is neither, it counts
once this server writes something itself. That writes are open again after
`solarpds wake` it hears in the same way.

On standard error the server says that a relay was asked the first time and
after a failure. It says a failure when the ask before went well, when it
differs from the one said last, and when that one is a day old, but no more
than five for one relay in a day. That the store could not be read is said as
seldom. An ask after a write that goes well is not worth a line.

An ask that went well says that the relay will read the server, not that it
does. `com.atproto.sync.getHostStatus` at the relay says how the server
stands there.

Outbound requests are [`crates/fetch`](../crates/fetch): HTTP/1.1
over TLS 1.3 only with `rustls` and `ring`, trusting Mozilla's roots, compiled in.
Each request has a connection of its own, but for those [passed
on](#connections-that-are-kept) to other services. Every part has a limit: ten seconds to
connect, thirty for any read or write, a megabyte for the answer. The
AppView and the PLC directory are asked through the same crate. An address
that came from a stranger, as OAuth's do, is asked for in a stricter way:
only over HTTPS, only at public addresses, looked up once and connected to
as found, with one deadline for the whole of it.

The server asks the PLC directory for the documents of people who live elsewhere,
for [spaces](spaces.md), for [services that apps name](#services-that-are-looked-up)
and for the lists of permissions that they name, and for the
[operations of its own accounts](#looking-at-the-identities). That is
`https://plc.directory`, asked in the stricter way too, unless `solarpds serve --plc
<url>` gives another: an `https://` address, or `http://` on this machine only, as for
trying things out where nothing may reach the internet. Whoever keeps that directory
says who everybody with a `did:plc` is, so it is not a thing to change on a server that
people use. `wake` and `delete-account` go by the directory that the last server on the
store went by. The other commands that ask one have a `--plc` of their own, and are not
told by this one.

A directory on this machine is a way in for nobody else. Of all that the server reads
only the documents of `did:plc`s are asked for at an address that need not be public,
and that address is put together from what the owner gave and the 24 letters of the DID
([`directory.rs`](../crates/server/src/oauth/directory.rs)). An address that comes from
anybody else, of an app, of a `did:web`, of a handle's server or of what a document from
that very directory names, is refused as before, also when it reads word for word as the
directory's. [Checked](../crates/cli/tests/serve_plc.rs) with something real that listens
there and writes down who comes.

When outbound requests were first put in they added 8 crates, taking the program
from 39 to 47, and 747,520 bytes to the static program for 64-bit ARM, where the
plan had estimated about 1.0 MB.
Reading the system's roots instead of compiling Mozilla's in was measured
too: 37,760 bytes smaller and one crate more, at the price of a box whose
trust depends on what its system holds. Compiled in, they change with each
release of the program.

## looking at the identities

What a DID says can change without this server: its owner moves the account with a tool
of others, somebody has a rotation key who should not, or the whole store is a copy that
was put back and older than what the directory has. So the server looks at the DID of
every account ([what it holds against what](identity.md#an-operation-on-its-way)) as it
starts, and once a day beside a request of any kind. There is no timer for it: a server
that nobody asks anything does not wake.

- **Nobody waits for it.** It has a thread of its own, which ends with it, and the store
  is taken only once an answer is there. With a directory that sends a byte at a time,
  posts and reading go on as ever.
- **One account after the other**, ten seconds for each at the most. After 25 seconds
  of waiting for nothing the rest are left for the next time.
- **Only an answer is a look.** Whoever could not be read is asked for again after a
  minute, then after ten, then every hour, each time beside a request. The log says
  that once. The others have their next look a day after the last all the same.
- **What it finds is a line in the log**, with the command that sees to it, and
  `solarpds accounts` shows it too. If a `did:web` names this server by another address,
  no command does, and the line says that its owner publishes another document. An
  account whose DID names another key takes no writes from then on: 503 with
  `Retry-After`. That is taken back by a look which finds the DID naming its key again.
- **Other rotation keys than it is to have are told for as long as the DID has them**,
  beside its address and whatever else is changed: there are 72 hours in which that can be
  undone. It is to have those that it had when it was first read here, or that the last
  operation of `plc change`, `recover` or a move gave it, so each of these settles it. The
  line names the keys that came and went, so that a second change does not read as the first.
  If you put one there yourself with another tool, `solarpds plc change <store> <did>
  --recovery-key <that key>` shows them once more, asks, and settles it too. Where
  somebody else changed the DID and the keys are the same, what is named is `plc change
  --new-keys`: there is nothing to have back, but somebody can sign.
- **What was sent from here is no alarm**, also if it landed while writes were closed and
  names new keys that are not in use yet: it is settled once they are open.
- **What was on its way is settled**, and a door that is over is closed. If the command
  that sent it was cut off, the line in the log also says what that would have said is
  left: to restart the server for new keys, or to run the move again.
- **Not while the store sleeps or winds down**: it may be being copied.

Before the first request the server also says by what the store has, so without waiting
for anybody, which accounts have a door, which have an operation on its way, and which
take no writes and why.

`solarpds wake` looks before it opens writes, so that a copy which was put back takes no
post for an account that has moved away since. It asks for four accounts at once and
waits ten seconds for all of them together. Without an answer it says so and opens. It
goes by the address and the directory that the last server on the store noted as it
started. On a store that no server has noted anything in, it does not look.

A server whose name is one of those kept for tests, such as `pds.test` or
`pds.example.com`, asks for nobody unless it was given a directory with `--plc`. No DID
can name it, and nothing that is tried out should ask the public directory.

[Tried](../crates/cli/tests/looking.rs) with the program against a directory on this
machine: with nobody there, with one that drips, with thirty accounts at one that takes
0.4 seconds for each answer, which `wake` was through with in some three seconds, and
with a copy put back after the account had moved. Measured with thirty accounts, after a
look that was answered, one that dripped and one with nobody there: no thread ran in the
30 seconds after it. The server's own memory, after a thousand requests, was 400 to 424
KiB, and 412 to 432 in the version before that did not look. For that, what SQLite keeps
of statements and pages is given back after each look: some 20 KiB that nobody asks for
again until the next day.

## a store that another program is writing to

One program at a time can write to the store. Most commands take a moment, and an
import of a large repo takes minutes. SQLite would wait for that by itself, for five
seconds, and here with the lock in hand that every answer needs.

So before a request that writes is answered, the server tries whether a write could
begin (`BEGIN IMMEDIATE`, and back). If not, it lets go of the lock and tries again
after a few milliseconds, then after a tenth of a second each time, for five seconds. Whoever
only reads is answered meanwhile, and so are those of this server's [own
pages](oauth.md#the-places) on which nothing can be changed. After that the answer is 503 with `Retry-After: 5`,
and with OAuth `temporarily_unavailable`. What the server writes by itself waits for five
seconds or for a minute, and is tried again later if that was for nothing.

Between the trying and the write another program can still get in first. Then that
one request waits as before, for five seconds at the most and with everybody behind it,
and is told the same if it takes too long.
[Checked](../crates/cli/tests/busy_store.rs) with the store held for three seconds and
for ten.

What the server writes by itself has no such gap: the looks at the identities, what came
of telling other servers, and who wrote in a space that is here. Nor has what is noted of
a DID while a tool moves its account, but for the account that `createAccount` makes. There
the write itself is tried, and SQLite is told not to wait for it
([`busy.rs`](../crates/server/src/busy.rs)). It is one transaction, so one that was too
late has done nothing, and is done anew once the lock was free for the others.

*Since 28 December 2026.* Before that a [look at the identities](#looking-at-the-identities)
could have everybody wait for five seconds: if another program began to write in the
moment before the look was written down, and always if that program took longer than ten
seconds. The test above failed by it on GitHub, where the emulated machine is slow enough
for the first look to be still under way when the test begins to write. Who wrote in a space
was written down without any trying before it.

## a clock that is wrong

One post written while the clock is a year ahead keeps everything the account
writes after it from everybody [for a year](store.md#the-numbers-of-events), and
nothing on the machine can tell that its clock is wrong. So the server learns
the time from answers that it gets anyway. Nearly each has a `Date`. One that
comes over TLS from a host that the owner has named, a relay, the PLC directory
or the AppView, is believed, and the last one counts. One from a host that a
stranger has named is not, nor one that came out of a cache, which an `Age`
tells. Nobody is asked for the time, and there is no timer for it. From that
answer on, the server knows the time by how long the machine has run
(`/proc/uptime`), so it also notices a clock that is put ahead later, and one
that is put right.

While the clock is more than five minutes ahead by that, which is what Bluesky's
relay bears, every write is refused with 503 and `Retry-After: 300`, as it is
while [the box winds down](power.md). The log has one line, in capitals, with
the host that says so, and at most one in an hour. `/xrpc/_status` says
`"writes":false`. Reading what is public goes on, and so does signing in. Tokens
for [spaces](spaces.md) are made and judged by the wrong clock meanwhile. So an app
that was let in by another server may be told that its credential has run out,
though it has not, and one that asks here for a token to be let in elsewhere gets
one from the future, which may be refused there. What was given out here by the
same clock is taken here. A clock that is
behind is only told of in the log, since it does no such harm. `create-account`
does not make an account with a clock that is ahead by what the directory says:
it stops once the directory has the DID, and the same command goes on with it
once the clock is right. Whatever is done by what the directory says of an account,
such as opening [a door](store.md#an-identity-on-its-way) for it, is not done
either while the clock is ahead, whether by a command or by the server.

What this does not see:

- **A clock that was months ahead when the server started.** Every certificate
  looks as if it had run out, so no answer comes. All there is then is the failed
  ask of a relay in the log, with `certificate expired` in it.
- **The first moments after a start**, until a relay has answered.
- **A server that asks nobody**, without `--crawl` and with an app that never asks
  for a timeline.
- **The other commands that write**, such as `solarpds write` and `move-in`. They
  go by the clock of the machine, whatever it is.
- **A machine without `/proc/uptime`**, which is any that does not run Linux.

An app that signed in with an app password while the clock was ahead has an
access token that is good until two hours after that wrong time, unless the app
password is revoked. A date from before 2026 is not believed.

A clock that is right can be held for ahead too: a host that is believed has the
wrong time itself, or the machine stood still without counting it, as a rented one
may that is moved, and the network has set its clock since. Then writes are closed
until another answer says otherwise. An app that shows a timeline brings one. One
that does nothing but write does not, so a relay is asked for a write that was
refused, as it would have been [for one that was
made](#asking-relays), within twenty minutes. A server that asks nobody
by itself, without `--crawl`, has to be started again.

All of it was tried in the [closed
network](trying-it.md#what-was-tried-and-what-was-not) on 26 December 2026, with
the relay's code and the reference's directory behind Caddy: the clock put ahead
by twenty minutes and by five years while the server ran, a start with it twenty
minutes ahead, and one with it five years ahead, which is the first case above.

## not done

- **A crawl request has not reached a relay on the internet.** It has been
  tested against stand-ins on this machine. The program refuses a certificate
  authority that is not Mozilla's, so to try it on 25 December 2026 against
  Bluesky's relay package, behind a small program of our own in a closed
  network, it was built to trust one more. The line was down for nearly seven
  minutes, the relay marked the server offline, and a post written soon after
  it was back reached the relay when the twenty minutes were over. After a
  second break, a post written once the line was back had the relay asked ten
  seconds later, a minute after the last try, and the one written during the
  break came with it. On the same day and in the same way a relay that came
  without a cursor was tried. The proxy in front of the server came up after it,
  somebody posted, and the relay had the account and the post with the next ask.
  One that was asked by hand after a post did not get that post, and did once the
  server was started again with `--crawl`. And with the server's clock for
  asking twenty times as fast, a relay said yes to a post just before it gave the
  server up, and got it with the ask that followed, though nothing more had been
  written. With that clock four times as fast, a relay said yes three times and
  could not read, since the proxy in front of the server passed no WebSocket on.
  Once the proxy was put right the relay had every post with the next ask. Whether
  bsky.network runs that code, and how often it lets itself be asked, is not known.
- **Preferences and their lexicons.** They are kept as given. No app can set
  the birth date, not even the Bluesky app: that takes a sign-in with the
  account's main password, which there is not.
- **Passing requests on, more fully.** Answers are held whole rather than passed
  along as they arrive. The reference also patches a few AppView answers with
  the account's own writes that the AppView has not seen yet; here a post may
  take a moment to show up in one's own timeline.
- **Looking things up.** The DID document of an account here is what the owner or a
  command gave it last, and goes stale if the account's key or handle changes elsewhere.
  The server [looks once a day](#looking-at-the-identities) whether that has happened, and says so.
  A new handle is taken over by [`solarpds announce`](identity.md#account-status).
- **Fetching blobs.** After `solarpds import`, the blobs the records need are
  listed and not held. They are taken in from files. Only [what moves an
  account](moving.md) brings them.
- **Stores on a disk without Unix permissions**, such as a USB stick
  formatted FAT or exFAT, report every file as readable by everyone, so a
  key is always refused there. Not tried.
- **`#sync` after an import.** An account brought in with `solarpds import` is
  announced by its first commit. The `#sync` event that the reference sends
  when an account is activated is sent here too, but an import activates
  nothing. `solarpds announce` sends it, once the DID names the account here. The
  firehose also carries the events of every account in the store, imported ones
  whose document points elsewhere included; relays check the host, so this is
  noise rather than harm.
- **An export under a clearing out.** Whoever deletes old records, fifty or more,
  while an export goes on [may end it](#an-export-while-the-account-writes), and the client
  sees a body with no final chunk. That is correct, and it can be asked for again.
  A snapshot for each export would not have it, at the price of a connection to
  the store for each and of a write-ahead log that grows for as long as the slowest
  reader takes.
- **Stopping cleanly.** The process ends when it is killed. `solarpds
  wind-down`, run before that, closes writes and leaves everything in the
  store's file; see [power](power.md).
- **Taking down and suspending.** An account can be deactivated, activated
  again and deleted (see [identity](identity.md#account-status)); nothing is ever
  taken down or suspended.

## what an independent review found

A reviewer was given the code and not these notes, and asked to find what
was wrong and prove it. Its report, the tests it wrote and the scripts it
used are in
[`research/reviews/2026-12-01-server`](../research/reviews/2026-12-01-server).
Its tests are now in the crates' own test directories, and pass.

What held: it found no request the server and a proxy would frame
differently, after putting 33,465 awkward request heads through this parser
and through three others (h11, Node's, Go's), and no way to make the process
panic, abort or hang. 320,000 random requests produced no panic and no 5xx.

What did not, most serious first, and what was done:

1. **`getRepo?since=` with nothing newer read the whole repo in one call,
   holding the store.** A 119-byte request cost a full scan; sixty
   connections repeating it took another client's `getLatestCommit` from
   0.1 ms to a median of 853 ms. A revision at or past the commit's now
   gets the commit with no table read, and a real diff reads through a new
   index on revision. The index adds 14% to the store's size on disk; a
   small diff of a repo of 40,000 records took 38.6 times as long as of
   one of 2,000 without it, and about the same with it.
2. **All 64 places could be held for next to nothing.** A connection
   waiting for a request now gives its place to a newcomer, the longest
   waiting first; a new connection has 10 s to begin, not 120 s; exports
   are capped at 4 at once. The next review found what this left open,
   and what the cap brought with it.
3. **A connection kept its largest response buffer while it stayed open.**
   With the reviewer's probe on the static build, 60 connections left idle
   after one 1.1 MB listing each held 69 MB; now 3.2 MB.
4. **An empty `cursor=` gave an empty page.** Empty values are now taken as
   absent, as the reference reads them.
5. **An export that failed part way looked complete to an HTTP/1.0
   client.** HTTP/1.0 clients are no longer sent exports.
6. **One piece of an export was not read from one moment.** Each piece,
   and each query's whole answer, is now read inside one transaction. A
   test that swaps the account between two repos from another connection
   found a mixed proof within a dozen requests before, and none after.
7. **The write limit allowed a stalled reader twice what it said.**
   Responses go out in 64 KiB slices, each with the limit to itself. This
   fix cut off readers that were keeping up; see the next section.
8. **A refusal made before routing answered `HEAD` with a body.** It no
   longer does.
9. **Behind a Go reverse proxy, the answer to a refused POST with a large
   body was sometimes lost.** The drain before closing was capped at
   256 KiB. It is now bounded by time alone. With the reviewer's probe,
   run here against the server before and after the change, 3 of 100
   answers were lost before and none after.

Of the eight places where the tests asserted less than they seemed to, six
are mended: the helper that decides whether a connection has closed no
longer counts a timeout; the refused client in the full-server test sends a
request; refused `HEAD` requests and HTTP/1.0 exports have tests; `since`
is tested over mixed revisions; the bound on a piece is asserted; the tests
that pinned stricter parameters than the reference now follow it. A
seventh, `end_chunk` accepting a wrong place inside the buffer, was a
defect and is fixed. The eighth stands: the second reader in the test of
damaged requests reads a head the same way the parser does, so the reviewer's
comparison with three other parsers remains the independent check, and it
is not run in CI.

## what a review of the fixes found

A second reviewer checked the fixes above, from the code and the first
report, and wrote
[`research/reviews/2026-12-01-server-fixes`](../research/reviews/2026-12-01-server-fixes).
It found seven of the nine fixed, finding 8 fixed with a harmless leftover
(the 503 sent before a request is read cannot know it was `HEAD`), and
finding 2 only in part. It also proved that one fix had made things worse.

- **The fix for finding 7 cut off readers far above the floor.** A client
  taking a steady 30 kB/s, fourteen times the documented minimum, lost its
  export after 32 s, where the code before the fix served it to the end.
  The cause, the kernel's send buffer, is under [limits](#limits); the
  buffer is now 64 KiB, and the reviewer's test of a reader at 300 kB/s
  against a one-second limit passes.
- **Four requests nobody read shut everyone out of `getRepo`**, through
  the new cap of four exports. A newcomer now takes the place of the export
  whose reader has stopped for longest, and an answer that is the commit
  alone needs no place.
- **A connection that always had the start of its next request in flight
  kept its place for ever**, at 1.5 bytes a second. A request still
  arriving now counts as waiting, from when it began.
- **A first-version store could not be opened while another process held
  the write lock for more than 5 s.** This code cannot read a store before
  bringing it up to date, so the upgrade now waits up to a minute. The
  reviewer's test asked for the store to open within a second instead; it
  is changed, and says why.
- **An empty line after a request counted as the start of another**, and
  drew a 408 for a request never made. Empty lines are now dropped first.
- **The 426 named `upgrade` only in `Upgrade`**, and RFC 9110 asks for it in
  `Connection` too. It is now in both, with the reason phrase.

It also corrected the first review: the reader it saw holding an export
for 7.3 hours had been dropped by the server at 63 s, and was reading what
the kernel still held.

## what a review of handles and blobs found

A third reviewer took the code for handles, `describeRepo`, the handle
check, blobs and the JSON reader, and wrote
[`research/reviews/2026-12-01-step2`](../research/reviews/2026-12-01-step2).
Eight findings, all fixed:

- **Four slow export readers made every image a 503**, because blobs over
  64 KiB shared the places for long answers with exports. A blob of up to
  2 MiB no longer needs one.
- **An import could grow the store 34 times past what it promises**, since
  the rows recording which records refer to which blobs were not counted.
  They are, and such an import is refused.
- **The JSON reader took about 95 times its input in memory** for a body of
  small objects: each was a tree. Maps are now sorted lists, and the worst
  shape measured takes 18.5 times its input. This matters when records
  arrive over the network, in step 4, and a body there will be limited in
  size as well.
- **A number of a megabyte or more could be misread** instead of refused.
- **A 503 that said `close` did not close.**
- **A damaged blob file was never repaired** by taking the blob in again,
  **a blob cut short left its scratch file for ever**, and **an account with
  a long `did:web` could not keep blobs at all**, its directory name being
  longer than a file name may be.

## what a review of writes and the firehose found

A fourth reviewer took the write path and the firehose, with the code and
not these notes, and wrote
[`research/reviews/2026-12-01-step3`](../research/reviews/2026-12-01-step3).
It checked commits with Bluesky's relay code as well as the reference
consumer, over about 11,000 commits and 40,000 operations, including
batches of 200, deleting down to an empty repo, writes to an imported repo,
and keys that make the tree's root rise and fall. All of them verified,
apart from finding 6. It found eleven problems:

1. **Eight silent subscribers kept every relay off the firehose**, for as
   long as they stayed. A newcomer now takes the place of the quietest,
   past a minute: see [the firehose](#the-firehose).
2. **A post could never use a new image.** A blob was taken in only if a
   record already referred to it, and a record only if its blobs were
   here. A blob can now come first and is kept for an hour for the record
   that is about to refer to it, which must give it the same MIME type and
   size ([store](store.md)).
3. **The signing key was in a file every user on the machine could read.**
   A new store is made readable by its owner alone, and a key is refused
   in one that others can read.
4. **A new handle was never announced.** Setting an identity now puts an
   `#identity` event on the firehose, so relays and app views look again.
5. **Commits from the command line reached subscribers only when a client
   spoke**, up to 30 s late for a relay and never for a client that does
   not ping. The store now tells the server through its socket.
6. **An update to the record already there made an op a relay refuses**,
   one whose new record is its old. It is left out of the commit, and on
   its own makes no commit, as the reference does. The reference consumer
   passed this; the relay's code did not.
7. **`signing-key` took a key the stored DID document contradicts**, after
   which every commit was refused by relays while the owner was told it
   worked. The command checks, and the store will not sign with a key the
   document does not name.
8. **Events written while the clock was behind were trimmed from the middle
   of the log**, where a reader's cursor could fall into the gap unseen. An
   event is now stamped no earlier than the newest before it, and trimming
   stops at the first event young enough to keep.
9. **Any command opening the store broke a blob upload in another
   process.** Only the scratch files of processes that have ended are
   removed now.
10. **Every client frame woke every subscriber.** One now wakes them only if
    the store has changed.
11. **A negative cursor was refused before the upgrade.** The lexicon allows
    it; it is taken as zero.

Its tests are in the crates. One is changed and says how: the new-image
test calls the new way of taking a blob in. Another unwraps a commit's
number, which is now absent when nothing was committed. It also named tests
that asserted less than they seemed, and each now asserts what it claimed. The oracle that let finding 6 through
now counts what it verifies, and the relay's check runs beside it in CI.

Not changed, from its list of worries it could not prove: trimming is
driven by writes, so a burst of events goes 64 per later write once it is
three days old; a clock that jumps ahead leaves revisions ahead, which
relays refuse until real time catches up, and do not take then either, as with
the reference; and the
`#sync` event after an import, under [not done](#not-done).

## what a review of those fixes found

A fifth reviewer checked the fixes above, from the code and the fourth
report, and wrote
[`research/reviews/2026-12-01-step3-fixes`](../research/reviews/2026-12-01-step3-fixes).
It found findings 2, 4, 5, 6, 7, 10 and 11 fixed, 3, 8 and 9 fixed with a
case left over, and 1 only partly fixed, and measured several of the fixes
for itself: 964 commits from other processes reached silent subscribers
with no wake-up lost, the slowest in 2.5 ms. Seven new findings, all now
fixed:

1. **Clients that pinged once a minute still held every firehose place.**
   Places are now limited by address, as above.
2. **`solarpds write` hung after its commit, from the twelfth on, when the
   server was stopped with Ctrl-Z.** The byte to the server's socket waited
   for a reader. It no longer waits; a full queue already holds a reason
   for the server to look. The commit was made before the hang, so an owner
   who gave up and tried again posted twice.
3. **A subscriber replaying old events lost those trimmed ahead of it
   without being told.** Older than the change, and rare: it needs a
   backlog more than three days old and a reader slower than the writes. A
   jump in event numbers can only be trimming, and now sends
   `OutdatedCursor` before the next event.
4. **One event stamped while the clock was ahead stopped all trimming**,
   and gave every later event its time: the fix to finding 8 carried the
   newest time forward without limit. A time is now carried only up to
   five minutes, a lone event stamped far ahead is trimmed when it reaches
   the front, and the log keeps at most 20,000 events whatever their times
   say. A run of events far ahead of the clock, which is what a clock
   that is behind sees, is left alone.
5. **Taking a blob in again while another process's cleanup removed it**
   could leave its row and not its file. The file now goes into place and
   its row in under the store's write lock, and the cleanup removes a file
   under the same lock, only if no row has come back.
6. **An upload in another container was still taken for one left
   behind**, process numbers being different there. A scratch file is now
   locked while it is written, and only one that can be locked is removed.
7. **A second server on the same store took the first one's socket**
   without a word. It now leaves a socket that another server is
   listening on, and says so.

It also found three checks weaker than they said, each now strict: the
firehose oracle let a commit wait for the next ping, so a broken socket
cost a minute and passed, and it now fails if nothing arrives for 20 s;
the relay checker passed a stream that ended short or with an error frame;
and the test of an upload during another open ran both in one process. It
is now run across two, with the upload held part way by a pipe, and fails
if the scratch file is taken. Of its other notes, a store others can read
now refuses writes as well as keys, and a DID document's key is taken from
a verification method named `#atproto` or the document's own id followed
by `#atproto`, as the reference takes it.

## what a review of the last fixes found

A sixth reviewer took the commit with the fixes above and nothing else, and
wrote [`research/reviews/2026-12-01-a946f79`](../research/reviews/2026-12-01-a946f79).
Seven findings, all fixed:

1. **Behind two local proxies, every client was one address**, as with
   `cloudflared` and then Caddy: the nearest entry of `X-Forwarded-For`
   was the first proxy, the same for everyone, and the firehose took two
   subscribers in all. The entries are now read past every local hop.
2. **One home with an IPv6 /56 could still hold every place**, from sixteen
   /64s. Addresses are now also counted in groups of a /24 or a /48.
3. **A relay's dead connections counted ahead of its live one.** A relay
   whose two old connections had died was refused with fourteen places
   free, and when places ran out its newest, live place was the one given
   up. An address at its limit now gives up its own least lately heard
   place, a crowded group its least lately heard, and keepalive probes end
   dead connections.
4. **Two events from a clock once ahead still stopped trimming by age.** A
   run of events far ahead of the clock now goes once the event after it
   is older than the log keeps, which a clock that is behind now never
   makes happen early.
5. **A cleanup that lost the write lock between removing rows and files
   left the files for ever.** Both now go in one transaction.
6. **A scratch file could be removed in the moment between its creation and
   its lock.** The upload checks the name is still its file, and takes a
   new one if not.
7. **A DID document's key was taken from a later `#atproto` method** when
   the first had none that could be read. Only the first counts, as in the
   reference and indigo.

It found sound: no false `OutdatedCursor`, a bounded cost of trimming per
commit, no deadlock between the file locks and SQLite's, and that a client
reaching the server directly cannot choose its address. Two small gaps it
noted are left: a server that finds another listening on its socket does
not take it over when that one stops, and two servers starting at the same
moment can both remove a stale socket. Its descriptions of how particular
proxies behave are from memory, as it says, and so are the claims above
about `cloudflared` and Caddy.

## what a review of 31de3cc found

A seventh reviewer took 31de3cc, the commit with the fixes above, and
wrote [`research/reviews/2026-12-01-31de3cc`](../research/reviews/2026-12-01-31de3cc).
Eleven findings; three were made worse by that commit, and all are dealt
with:

1. **A neighbour could end a relay's subscription.** A newcomer from the
   relay's /24 or /48, at the group's limit, took the place heard from least
   recently, which could be the relay's, with twelve of sixteen places free.
   It now takes only a place that has been quiet past the limit.
2. **Clients behind one address threw each other out without end**, by the
   same rule at the address's limit. Fixed the same way.
3. **A blob cleanup cut short could leave rows without files**, and a
   long-running server would then let a post take one up and serve a file
   that was not there. A row whose file is gone now counts as a blob that
   is not here, so the post is refused and the client takes it in again.
4. **Two processes with the same number, as in two containers, could share
   a scratch file name**, and the second emptied the first's file: a 100 MB
   blob was kept with 6,881,280 zero bytes at its start. Scratch files now
   carry something random in their names and are made only where nothing
   is.
5. **Keepalive does not find a vanished client behind a local proxy.** Said
   above; the probes now stop after four, not nine.
6. **A limit of zero for an address or a group turned off the overall
   limit.** It now refuses as a zero should.
7. **Trimming could read 20,000 events in every commit** for three days
   after a clock was wrong; the look for the end of a run of far-ahead
   events now stops after 1,024.
8. **The store signed commits for a document whose `#atproto` method had no
   key it could read.** With the account's document here, the store now
   signs only with the key it names.
9. **The key was read without regard to the method's `type`.** It is now
   read as the reference and indigo read it, `Multikey` and the two older
   types; a method under another DID's control gives no key, where the
   two disagree.
10. **The server's own address was not recognised behind a proxy when the
    server listened on `[::]`**, where it sees itself as IPv4-mapped IPv6.
    Addresses are now compared in their plain form.
11. **Notes on the proxy path.** Where the hop next to the server is a
    plain TCP forwarder, such as Docker's port forwarding, it writes no
    `X-Forwarded-For`, and what the client wrote is taken as its address.
    A connection the proxies give no address for is not limited by address
    at all. Both are as before; they are why the server is meant to be
    reached only through a proxy that writes the header.

Three of its tests, and two of the earlier reviews', set up more
subscribers from one block than the group limit now lets in, or stored a
document naming no key; each is changed in its setup and says so.

## what a review of 7933de2 found

An eighth reviewer took 7933de2, which brought signing in, writes and
uploads over the network, and wrote
[`research/reviews/2026-12-01-7933de2`](../research/reviews/2026-12-01-7933de2).
Thirteen findings, all dealt with:

1. **Anyone could shut everyone out with slow sign-in bodies.** A body was
   read with its connection's place held, and a sign-in needs no token, so
   64 sign-ins sending a byte now and then kept every other client out, 30 s
   at a time. The trailers of a chunked body had no limit at all, so one
   connection could keep its place for ever. Now a body anyone may send
   leaves its place free for a newcomer until all of it has come, as a head
   still arriving does, and must all come within the 30 s a head has; and the
   lines of a chunked body that are not data, sizes and trailers, are at most
   16 KiB in all. Chunk sizes are read strictly: hex digits, no sign, no
   white space in front.
2. **A batch of writes without record keys was refused** six times in ten
   with fifty likes, in a release build: two keys made in the same
   microsecond were the same. Each key is now later than the last this
   process made, and the low ten bits are a clock id chosen at random when
   the process starts, as the reference does.
3. **Signing out could be undone** within two hours by the refresh token
   from before the last refresh, which put the signed-out token back for
   ninety days. The reference has the same flaw. A used token now gives its
   replacement again only while that replacement is still there.
4. **A new app password given a revoked one's name brought back the old
   one's access tokens** for the rest of their two hours. Each app password
   now has a random key of its own, which its access tokens carry and each
   request checks (schema version 7; access tokens from before it are
   refused, and the clients refresh them).
5. **`serve --crawl` could end the server.** Its thread wrote to standard
   error with `eprintln!`, which panics when the reader has gone, and a
   panic ends the process. It now writes the way the server's log does.
6. **Finishing an upload held the store** while it synced the file and, for
   bytes already here, read the whole of the old file again: 201 ms for a
   120 MiB upload and 664 ms for the same one twice, on this machine's
   disk. Both now happen before the store is taken.
7. **An upload said to be over 128 MiB was told `100 Continue`** and read
   that far before it was refused. It is now refused unread.
8. **Preferences.** Any kind was kept; now only the app's (`app.bsky` and
   under), as the reference has it. The birth date
   (`personalDetailsPref`) is neither shown to nor taken from an app
   password's session, privileged or not, as the reference does; one kept
   from before stays as it is. Since every session here is an app
   password's, nothing could set it then. The declared age, which the
   reference works out from the birth date when preferences are read, was
   not worked out here, and was dropped when given. A command sets the date
   now, and [the age](#how-old-somebody-is) is worked out.
9. **A write naming its repo by the handle in capitals was refused** as
   another account's. Handles are now compared without case.
10. **Signing out with an expired refresh token was refused.** It is
    allowed, as the reference allows it.
11. **`Expect: 100-continue` was honoured on HTTP/1.0,** whose clients take
    the `100` for the answer. It is now ignored there, as RFC 9110 says.
12. **The outbound client took an interim answer for the answer**, such as
    a relay's `100 Continue` before its 200. It now reads past them.
13. **Uploads no record took up stayed until the server restarted.** An
    upload now clears those over an hour old, at most once an hour, and an
    account with 1 GiB of them is refused more until some clear (429).
    That limit has no test of its own: a test would write a gigabyte.

From its smaller notes: a `putRecord` that changes nothing now names no
commit, as the reference's answer does; used refresh tokens past their
time are cleared on each refresh, not only on each sign-in;
`request-crawl bsky.network/` no longer asks for `//xrpc/...`; and the
outbound client's comments and this page now say TLS 1.2 or 1.3, which is
what it allows. Lexicon checks of records were not done then; they are
now, as [records and their lexicons](#records-and-their-lexicons) says.

## what a review of e310b3c found

A ninth reviewer took e310b3c, the first commit that passed requests on,
and wrote [`research/reviews/2026-12-01-e310b3c`](../research/reviews/2026-12-01-e310b3c).
Six findings, all dealt with:

1. **A method's name in capitals got past the direct-message and
   account-management checks.** An ordinary app password could have the
   server sign a token for `CHAT.bsky.convo.sendMessage`, which a service
   built on the reference's code takes as `chat.bsky.convo.sendMessage`;
   `getServiceAuth` gave such tokens out too. Both lists are now compared
   without regard to case, as the reference compares them, and a name not
   in its normal form is not passed on at all.
2. **A browser's preflight for anything passed on was refused**, so the
   Bluesky web app would have signed in and shown nothing. Preflights are
   now answered here first, as before passing on began.
3. **A custom feed's token was for the AppView**, which a feed generator
   that checks its tokens refuses. It is now made as the reference makes
   it, for the generator.
4. **The limit on answers in transit did not hold**: a turn was given back
   before its answer was sent, and sixty clients that did not read held
   116 MiB. The memory is now counted until the answer has been sent, by
   size, as above.
5. **Unknown methods were 501 where the reference sends them to the
   AppView.** They are now passed on too, so that, for one,
   `resolveHandle` of someone else's handle works, which the client
   library asks for each mention in a post. A request with no token for a
   method this server does not answer is now 401 rather than 501, as in
   the reference. What is about an account or its server has since become 501
   again, and [is not passed on](#what-is-never-passed-on).
6. **A service's address was checked less than its comment said.**
   `http://` is now taken only for this machine, and a port must be one.

Not done from its smaller notes: no overall deadline on a request passed
on (each read has 30 s), no fallback from IPv6 to IPv4 when IPv6 is broken,
upstream errors passed back as given where the reference rewrites a 500 as
502, and only the first of repeated answer headers passed back.

## what a review of e712020 found

A tenth reviewer took the range from e310b3c to e712020, the uploads with a
service token and the fixes for the two reviews before, and wrote
[`research/reviews/2026-12-01-e712020`](../research/reviews/2026-12-01-e712020).
Five findings, each dealt with:

1. **Long uploads in chunks were cut off**, after about 2,048 chunks: the
   new limit on a chunked body's framing counted every chunk's size line
   for the whole of a 128 MiB upload. A 40 MiB upload in 16 KiB chunks
   ended with no answer. The allowance now grows with the data: 16 KiB and
   as many bytes again as have come, which a body in chunks of a few bytes
   or more never reaches, and endless trailers still do.
2. **Signing out held for one refresh only.** Two refreshes back, a token
   still found its successor's successor within the two hours' grace, and
   got a new access token. Signing out now ends every token of the
   session, those before the one given and those after it. The reference
   leaves both open.
3. **A request that ended its connection held a place for two seconds**
   while the server waited for the client to go, so a stream of small
   requests that closed their connections turned newcomers away. That wait
   now gives the place up to a newcomer, as waiting for a next request
   does. This was older than the range.
4. **Access tokens from before schema version 7 were answered 400
   `InvalidToken`**, which the reference's client does not refresh on. They
   are now answered as expired, and replaced in one request.
5. **An upload's service token outlived the app password whose session
   asked for it**, for up to an hour. A token `getServiceAuth` makes for
   this server now names that app password's key, and an upload with it is
   refused once the app password is gone. Tokens for other services are
   not changed. The reference has no such check.

From its smaller notes: an upload refused for the 1 GiB of unused uploads
is now refused before `100 Continue` is sent, and `getRecord` for another
account's record is passed on, as above. Left as they are, and said here: a
slow app holding the proxy's memory, as above; the hourly clearing of
unused uploads, which removes each file with the store held and so takes
longer the more small uploads there are (up to 1 GiB of them); the birth
date, which no session here can set; account-management methods this
server does not have, such as `listAppPasswords`, which were answered 400
`InvalidToken` where they were 501 before, and are [501 again
now](#what-is-never-passed-on), with what to do instead, but for that one, which is
[answered](#what-one-app-password-can-do-to-another) since; and a service token that
expires in the very second it is checked, refused here and taken by the reference.

A test of the listener's, `a_connection_waiting_for_nothing_gives_up_its_place`,
failed once while every test ran at once beside ARM tests under emulation:
it opened twenty connections and asked at once, and one still waiting to
be taken in could take the place of the request. It now gives the server
a moment first.

## what a review of b47de1f found

An eleventh reviewer took b47de1f, the fixes for the review before, and
wrote [`research/reviews/2026-12-01-b47de1f`](../research/reviews/2026-12-01-b47de1f).
Two findings, both low, and both dealt with:

1. **A closing connection's place could be taken while its client was
   still sending a body it had been refused.** Marking a closing
   connection as waiting let an idle crowd that arrived after it take its
   place first; the server then closed on the incoming body, the kernel
   reset the connection, and a client that sends its whole body before
   reading, such as Python's `http.client`, never read the refusal. Go's
   client and proxy and Node's read it in time. A closing connection now
   gives way only after the connections that began waiting before its two
   seconds are up: the crowd gives way among itself, and a flood of
   connections that end, which the review before found holding places,
   still gives way to newcomers.
2. **Signing out more than two hours after a token's last use did not end
   its session**: the used token was cleared away at the end of its grace,
   and signing out with it then found nothing to follow. A used token is
   now kept while any later token of its session is still good, so a
   session keeps a row for each refresh until it ends. The reference has
   the same gap.

Its smaller notes are left as they are: a body sent in chunks of a few
bytes costs about twenty times as much to read per byte as one in large
chunks (it needs a token); `getRecord` passed on carries a service token
where the reference sends none; the store is asked whether a handle is
hosted here before a request without a token is turned away; and upload
tokens made before the upgrade are refused once after it.

## what a review of 53edacf found

A twelfth reviewer took b47de1f to 53edacf: new `did:plc` accounts,
deactivation, moving in and out, the outbound client's streaming body, and
the fixes for the review before. It wrote
[`research/reviews/2026-12-01-53edacf`](../research/reviews/2026-12-01-53edacf),
and checked three of its findings and the deactivated answers against the
reference PDS and directory run on this machine. Eight findings, the worst
two medium, all dealt with; each has its test in the crate it is about,
named `review11_*`.

1. **`move-in` could finish with blobs missing** (medium). A first run cut
   short after the repo was in left an account the next run took as
   copied, and bytes that were not the blob asked for were passed over in
   silence. `move-in` now carries on where it left off, and its second
   half refuses while a blob the records refer to is not here, unless
   `--leave-missing-blobs` is given. See [identity](identity.md#moving-in-and-out).
2. **`move-out` lost what was written here while it ran** (medium). It
   now deactivates the account before the repo is sent, and activates it
   again if the move stops before the directory is told.
3. **An account moved out could not be moved back in** (medium-low). The
   copy left here is now replaced when it is older than the old server's
   repo. `tools/compare-moving.sh` now moves the account in a second time.
4. **Closing connections outranked newcomers for two seconds** (low). The
   fix for the review before marked a closing connection as waiting from
   two seconds ahead, so a newcomer not yet read was the one a later
   arrival displaced. The same was found apart from the review: under
   emulation of the Pi's processor, `review9_closing_connections_hold_places`
   turned away 15 to 22 of 39 newcomers. A closing connection now keeps its
   place only while its client is still sending, and only while fewer than
   a quarter of the places are kept so; see [limits](#limits).
   `closing_floods.rs` floods with both kinds against newcomers that take
   50 ms to send: 0 of 40 answered before, 40 of 40 after.
5. **A session kept a refresh-token row for every refresh** (low), which
   each refresh, sign-in and sign-out walked. Schema version 9 names each
   token's session, and a replacement's id begins with its session's, so a
   used token is cleared after its grace again and signing out with it
   still ends the session. 1,000 refreshes leave 2 rows, not 1,001.
6. **The outbound client bounded an answer's head only by its body's
   limit** (low), 4 GiB for a move, and searched the whole head after each
   read. Heads now stop at 64 KiB, and each read searches only what it
   added.
7. **A taken handle was found only after the DID was published** (low),
   in `create-account`, and in the same order in `move-in` and `move-out`.
   Each now checks the handle first.
8. **Four answers for a deactivated account differed from the reference**
   (low): a write is now 401, `describeRepo` says `RepoDeactivated`, the
   handle does not resolve, and the account's own token may read its repo.

Of its smaller notes, four are dealt with since: `move-in` now names the
rotation keys its operation does not keep, so that an owner who had a
recovery key at the old server knows to give it again; a cursor a server
gives a second time for `listBlobs` or `listMissingBlobs` stops the move
rather than keeping it going for ever; and control characters in what
another server or the directory says are written as escapes before they
reach the terminal ([`crates/cli/tests/moving_hostile.rs`](../crates/cli/tests/moving_hostile.rs)).
A password can now be read from standard input with `--password -`.
Two were left at that time: a move interrupted after its operation went to the
directory, which running it again [finishes](identity.md#moving-in-and-out)
since; and `--from` and `--to` take `http://`, which sends the password in the
clear. So were two windows that the reference has too: a write at the old server
in the seconds a move finishes, and the old server's commit served until the
next write here, which is [signed anew](identity.md#account-status) since.

## what a review of 5799f60 found

A thirteenth reviewer took 53edacf to 5799f60: the fixes for the review
before, lexicon checks of records, and the closing rule for connections.
It wrote [`research/reviews/2026-12-01-5799f60`](../research/reviews/2026-12-01-5799f60),
compared 7,445 records of all 24 record types and 32,130 made-up strings
in the lexicons' formats with the reference's own code, and ran the moves
against stand-ins. Four findings, all dealt with; each has its test, named
`review12_*`.

1. **A `move-out` the directory refused left the account active nowhere**
   (medium): deactivated here, while the directory still named this
   server. Whatever stops a move now, the directory is asked again, and
   the account is made active here again while it still names this server.
2. **No field named `description` was checked** (medium-low): the lexicon
   extraction dropped every key of that name, profile descriptions among
   them. Only descriptions written for people are dropped now.
3. **`move-in` could copy an older repo over a newer one here** (low,
   though records are lost when it happens). A newer repo here is refused,
   and so is moving in while the directory names this server.
4. **`$type` inside a record was taken differently from the reference**
   (low): an object a field names may give its `$type`, which must then be
   that definition's name, and a union's member is chosen by its `$type`
   exactly as written.

Of its smaller notes, three are taken: integers past what a JavaScript
number holds exactly are refused in records, `applyWrites` takes at most
200 writes, and a token given to a sync call that is not good is refused,
so the owner of a deactivated repo is told to refresh. Left as they are:
the `uri` format's 8 KiB cap and its view of two unusual space characters,
CIDv0 strings, which are refused here and taken there; a refresh token of
any age ending its session, which is by design; and the quarter of the
places a closing connection may keep, which makes the closing floods a
quarter cheaper than at b47de1f, also by design.

The same work found apart from the review that the program had not built
for 32-bit ARM since 53edacf, a 4 GiB limit too large for a 32-bit
integer; that is fixed, and the ARM tests in CI now run in one job for each
processor, as together they had outgrown their 45 minutes.

## what a review of 9bce856 found

A fourteenth reviewer took 5799f60 to 9bce856, the fixes for the review
before and some hardening, and wrote
[`research/reviews/2026-12-01-9bce856`](../research/reviews/2026-12-01-9bce856).
It checked the memory budgets' reasoning on its own builds and found it
held. Four findings, all dealt with; each has its test, named `review13_*`.

1. **A stopped `move-out` could make the account active here while the
   directory named the new server** (medium). After an operation sent with
   no answer, or taken a moment after the directory was read, the account
   was made active here again. The directory client now tells an operation
   that never reached it, or was refused, from one sent with no answer, and
   only in the first two cases is the account made active here again.
2. **`getRepoStatus` and `listRepos` refused bad tokens** (low), which the
   reference does not look at. Only the five sync calls the reference
   checks tokens on refuse one now.
3. **A server giving a new cursor with every page kept a list going**
   (low). A page that names nothing new stops it, cursors are 1 KiB at
   most, and a list runs to the pages the records here call for.
4. **Control characters in a DID an old server named reached the
   terminal** (low). The DID is checked whole as a `did:plc` first.

Its smaller notes were left as they were: an operation the directory took
but whose answer was lost still left a move that could not be run again,
though the command said what to do; the check that the directory names
this server compared addresses exactly, which the revision check backs up;
`move-in` signed in once, so a copy that takes more than two hours had to be
run again; and the memory budgets count SQLite's 32 KiB shared-memory mapping
among the program's pages. The first three have been seen to since: see
[identity](identity.md#moving-in-and-out).

## what a review of 95c974d found

A fifteenth reviewer took the two commits that fixed the review before,
and wrote [`research/reviews/2026-12-01-95c974d`](../research/reviews/2026-12-01-95c974d).
It found the narrowed token check right against the reference, on twelve
calls with nine kinds of header, and three findings in the moves, all dealt
with; each has its test, named `review14_*`.

1. **A 503 was taken as the directory's refusal** (medium). A proxy in
   front of the directory may answer 503 after passing the operation on,
   so a 5xx is now taken as no answer, and a stopped `move-out` leaves the
   account deactivated.
2. **The set that stops a looping list held all a server named** (low),
   some 7.6 MB a page. A list may now name at most twice the blobs the
   records here refer to and a thousand more, and every page must name
   something new. A server making up 59,000 names a page is stopped
   holding 28 MB, where the review measured 104 MB.
3. **A TLS handshake that failed was taken as a request sent** (low). The
   handshake is now finished before any of the request is written. Its
   failure is tested; a handshake that succeeds is tested only against the
   real directory, which is not run here.

Of its smaller notes, one is taken: `move-in`'s second half says what to
look at when the directory may have taken its operation. Left at that time: a
move whose operation the directory took but whose answer was lost, which
running it again [finishes](identity.md#moving-in-and-out) since; the messages
name the `--to` address, which the new server's recommended credentials may
write differently; a 409 taken as a refusal without reading the directory; and
two differences from the reference outside these commits, `resolveHandle`
refusing a bad token for a handle not hosted here and `repo.getRecord` of a
deactivated repo.

## what a review of 3577c09 found

A sixteenth reviewer took 3577c09, the fixes for the review before, and
wrote [`research/reviews/2026-12-01-3577c09`](../research/reviews/2026-12-01-3577c09).
It found the TLS handshake now finished before the request can neither
spin nor hang, and reported every handshake failure as a failure to
connect, against a silent peer, one that closes, one that drips bytes and
one that sends warning alerts; with a throwaway certificate authority it
showed a handshake that succeeds still offers SNI, leaves nothing unsent
and takes in the tickets that let a second connection resume. Two
findings, both low, and both dealt with; each has its test, named
`review15_*`.

1. **The bound on a `listBlobs` listing could stop an honest server**: the
   reference's list, after an import over a repo, still holds blobs no
   record refers to. `move-in` now asks for each blob its records name by
   its CID, and asks for no list.
2. **What `move-in` said to do after an unknown answer did not work**:
   `solarpds activate` needs a DID document the store does not have until
   the directory gives it back. Run again, the second half now finishes a
   move the directory has taken, and that is what it says to do.

From its notes: the outbound client offers TLS 1.3 only, as `rustls` is
built without its `tls12` feature, where its comment and this page said
1.2 or 1.3; they say 1.3 now. A service that speaks only TLS 1.2 cannot be
reached.

Main was moved to 3101bb4 after this review, as its findings were low.

## what a review of e8dafcf found

A seventeenth reviewer took e8dafcf, the fixes for the review before, and
wrote [`research/reviews/2026-12-01-e8dafcf`](../research/reviews/2026-12-01-e8dafcf).
It ran each answer the directory can give against the reference PDS and
found the second half's new path reached only when the directory's state
is exactly the move's, and 3,000 blobs copied in the time and memory they
took before. Two findings, both low, and both dealt with; each has its
test, named `review16_*`.

1. **One write at the old server, after an answer that did not come, left
   no command that finished the move.** The second half now sees first
   whether the directory names this server, and finishes the move if so,
   saying what was written there since and which blobs are missing.
2. **A blob the old server would not give stopped every first half**,
   before `--leave-missing-blobs` could be used; the reference refuses to
   serve an old-form blob reference with no MIME type, which this program
   counts as a blob. It is now said and passed over, and the rest still
   come.

Its notes were left as they were: a `deactivateAccount` at the old server that
failed after the account was active here was not sent again, and finishing a
move needed the old server to answer. Neither is so any more: running the same
command again [does both](identity.md#moving-in-and-out).

## what a review of 7a68956 found

An eighteenth reviewer took 7a68956, the server's part of the power states
(see [power](power.md)), and wrote
[`research/reviews/2026-12-05-7a68956`](../research/reviews/2026-12-05-7a68956).
It found that no finding can leave the store broken: every commit is synced
under write-ahead logging, so a power cut leaves a whole store, as far as
the SD card keeps its word on flushes, which only a board can show. Eight
findings, one medium and seven low, all dealt with; each has its test,
named `review17_*`.

1. **`serve --waking` closed writes on every start** (medium), so a
   restart in the afternoon refused posts until the next boot. The state
   now keeps the boot it was set in, and a start in the same boot after
   `wake` leaves writes open.
2. **A write whose body arrived after winding down began was kept after
   the checkpoint**, and 3. **the command line's own writes ignored the
   state**. The store now refuses every change to a repo inside its own
   transaction while writes are closed.
4. **`power` and `wake` looked and set apart**, so a `wind-down` between
   was undone. Both look and set under one lock now.
5. **`wind-down` could wait 65 seconds**, stalling sign-ins meanwhile; each
   try now waits a tenth of a second at most, for ten seconds in all.
6. **A slow relay kept writes closed**: relays are asked after writes open.
7. **The clock was checked only against the newest commit**, and now
   against the newest firehose event too.
8. **An upload made before winding down was cleared on waking**: none are
   cleared while writes are closed, and waking gives them a fresh hour.

From its notes: a store whose newest time ran ahead of the true one kept
writes closed with no way out, and `wake --trust-clock` is that way; and
reads are served from when the server starts, before the quick check the
study's checklist puts first, which [power](power.md) now says.

## what a review of 72dbb28 found

A nineteenth reviewer took 72dbb28, the fixes for the power review before,
and wrote [`research/reviews/2026-12-05-72dbb28`](../research/reviews/2026-12-05-72dbb28).
It found every change to a repo checked inside its own transaction, and
nothing that must stay open gated. Six findings, two medium and four low,
all dealt with; each has its test, named `review18_*`.

1. **The store's refusals came after steps that cannot be undone**
   (medium): `create-account`, `move-in` and `move-out` sent to the PLC
   directory before the store refused what they kept. Each looks first now.
2. **`power awake|thrifty` stamped the current boot on a state left from
   an earlier one** (medium), so `serve --waking` opened writes without the
   checklist. It keeps the boot writes were opened in.
3. **`wake` could open over a wind-down still checkpointing**: `wind-down`
   now ends in an asleep state, which is what `wake` opens from.
4. **The store's own 503 had no `Retry-After`**: it has.
5. **Opening the store cleared uploads with a state from an earlier boot**,
   on a clock not yet trusted: no longer.
6. **`wake --trust-clock` could not open from an earlier boot's winding
   down** whose time was ahead of the clock: it can.

After the review, the full budget run found the server's settled memory
over its budget, 416 KiB against 400: 72dbb28 read the power state when
the store was opened. The state is asked in the query that clears unused
uploads instead, and the figure is 348 KiB, as before.

## what a review of 57ac6fc found

A twentieth reviewer took c56aafa and 57ac6fc, the memory fix and the
fixes for the review of 72dbb28, and wrote
[`research/reviews/2026-12-05-57ac6fc`](../research/reviews/2026-12-05-57ac6fc).
It confirmed the memory figure (416 KiB settled before c56aafa, 348
after), found the asleep state handled wherever a state is matched, and
the boot rules right on every path but the first row. Four findings, all
low, all dealt with; each has its test, named `review19_*`.

1. **A wind-down that finished while `wake` ran was opened over**, after
   it had said the power could go. `wake` read its quick check of the
   whole file while the wind-down waited, and the two often finished in
   that order. `wake` now opens from asleep only if the store was asleep
   when it began, and says to run it again otherwise.
2. **A `wake` during the wind-down's last checkpoint** opened writes, and
   the wind-down still said the power could go. It looks at the state
   once more after that checkpoint, and fails if another command changed
   it. (A `wake` that began during that checkpoint could still open after
   it; the review of 18c0c55, below, found that, and a lock now closes it.)
3. **A wind-down while the PLC directory answered `create-account`** left
   the DID published and its signing key nowhere. Once the directory has
   the DID, the account and its identity are kept whatever the power
   state: the one change the store takes while writes are closed.
4. **The first row of the power table**, made by `power awake|thrifty` on
   a store never told, was stamped with this boot, so `serve --waking`
   left writes open without the checklist; and a row with no boot was
   cleared at opening as if set in this boot. The first such row has no
   boot now, and opening the store clears nothing while the state may be
   left from an earlier boot: one with no boot counts.

The notes without tests were mostly wording: the store's comments and its
refusal still spoke of four states, the server told a client "about to
sleep" while asleep, and `wind-down` said the store was checkpointed after
saying it was not. Those are fixed, and the server's test covers asleep.

## what a review of 18c0c55 found

A twenty-first reviewer took 18c0c55, the fixes for the review of 57ac6fc,
and wrote [`research/reviews/2026-12-05-18c0c55`](../research/reviews/2026-12-05-18c0c55).
It found `wake`'s first read right in each case asked about (a restart with
`--waking`, a second `wake`, no boot id, a battery reading meanwhile), the
account kept after publishing letting nothing else in, and the rule for a
row with no boot clearing and keeping uploads as it should. One finding,
low, dealt with; its test is `review20_wake_begun_during_last_checkpoint`.

1. **A `wake` begun during the wind-down's last checkpoint** read asleep as
   it started, and so opened from it, usually after the wind-down had
   looked again and said the power could go: `wake`'s quick check of the
   whole file is the slower of the two. `wind-down` now holds a lock on a
   file beside the store while it runs, and `wake` does not open from an
   asleep it read while that lock was held.

Its notes: the comment on when the server clears unused uploads said
opening the store always does, which is no longer so (fixed); and the
account kept after publishing is still made in two transactions, so a
handle taken between them leaves it without its handle or document until
`solarpds identity` is run, as before.

## what the reviews of what a first real run needs found

Events numbered by the clock, relays that are asked until they say yes, keys that are
kept before a new account is public, the owner's age, and the guide for trying it were
read by thirteen reviewers, in three rounds and a last look, all of them AI agents, as
the authors were. They found 42 things: none of high weight, seven of medium weight and
the rest low or a matter of words. The relays were tried with the code of Bluesky's own, in a closed
network. What was found, what held and what nobody has tried is in
[`research/reviews/2026-12-25-499d901`](../research/reviews/2026-12-25-499d901).

## what the review of the pages found

The pages for people and for the owner of the box, the figures of the battery and the
sun, and the helper that asks a power station were read by four reviewers and a fifth
who doubted the mends, all of them AI agents, as the authors were. The four found 42
things: one of high weight, nine of medium weight and the rest low or a matter of words.
The fifth found four more. The one of high weight was a sentence: "Every app is signed
out", where an app that had come in by an app password was not. No figure and no page could be had by somebody it
was not meant for. What was found, what held and what nobody has tried is in
[`research/reviews/2026-12-26-b891ea7`](../research/reviews/2026-12-26-b891ea7).

## what the audit of the whole server found

Six readers attacked fac7338 at the same time: the way in, who is let in, what is
private in spaces, what is asked of others, the machine with its keys, files and clock,
and bytes from strangers. Three more tried to refute what they found, and the mends were
read by somebody new. All of them were AI agents, as the authors were. Nobody found a way
for a stranger to take over an account, to write to one, or to read what is private in a
space. One finding was of high weight: a single post with a language tag of 2 MB held up
the whole server for more than two minutes. What was found, what held and what is left
open is in [`research/reviews/2026-12-26-fac7338`](../research/reviews/2026-12-26-fac7338).

## what the review of the moves found

Every way of moving an account, and of having one back, was read by five reviewers, and
the mends of what they found by three more and then, three times, by two, all of them AI
agents, as the authors were. The first five found 56 things, four of them of high weight.
The rounds after that found 49 more, most of them in the mends, and four of those were of
high weight as well, which is why there were so many rounds. What was found, what became of each,
and what nobody has tried is in
[`research/reviews/2026-12-27-4102ca8`](../research/reviews/2026-12-27-4102ca8).
