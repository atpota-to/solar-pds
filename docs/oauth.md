# signing in to apps with OAuth

Step 7 of the [build plan](build-plan.md). An app that signs people in with
OAuth never sees a password: it sends the browser to the person's own
server, which says who is asking and for what, and hands the app a session
that can do that and no more. Solar PDS is that server for its own
accounts: the authorization server, which has the page and gives out
tokens, and the resource server, which checks them on every request, are
one program with one address.

> **Status, 23 December 2026.** Built, and checked on one machine: Bluesky's own
> OAuth clients for Node, for browsers (in Chromium) and for Go sign in to
> it, write, refresh and sign out, and an app in Chromium asks for
> [spaces](spaces.md) and uses them. No app on the internet has signed in to
> it, no client's document, permission set or type of space has been fetched
> from a real host, and no board has run it.

## using it

An account needs a password of its own for this, apart from its app
passwords. The first is made at the machine, and later ones on [a page](#settings):

```sh
solarpds password store.db "$did"
```

It is made by the program, four groups of five letters and digits, and
shown once. It is typed on this server's own pages only: at
`https://<hostname>/oauth/authorize`, where an app sends you, and at [the
places](#the-places) that are your own, of which `https://<hostname>/account` is
the first. An app that asks for a password itself is
given an [app password](server.md#signing-in-and-writing), as before; the
server refuses the account password there, and says which of the two is
meant when it is given the wrong one.

| | |
| --- | --- |
| `https://<hostname>/account/apps` | the apps signed in, with that password: what each asked for and was given, when it signed in and last refreshed, and a button to end it |
| `solarpds sessions <store> <did> list`, `revoke <id>`, `revoke-all` | the same from the command line, with all of what an app was given, which the page may cut short |
| `https://<hostname>/account/settings` | a new password, with the old one |
| `solarpds password <store> <did>` again | the same for whoever has lost it: a new password, no [sign-in codes](#sign-in-codes) any more, and every app signed out that was approved here; `--keep-sessions` leaves them. App passwords go on, and what signed in with one: if somebody else had the old password, revoke the ones you do not know |
| `solarpds password <store> <did> remove` | no app can be approved, and those that were are signed out |

After putting back an older copy of a store, make a new password. It is one of
the things to do [then](power.md#after-a-copy-is-put-back).

The proxy in front has to pass on request lines of up to 8,020 bytes, since
a request travels in the page's address (see
[below](#nothing-is-kept-for-a-stranger)). Most are under 1,500. Caddy
2.11 and nginx 1.24 both do as they come, tried with an address of 7,926;
nginx refuses one of 8,180.

## the places

With the account password, in a browser, at this server's own address:

| | |
| --- | --- |
| `/account` | who you are here, all your records as a file to download, and the way to the settings. An account that has moved away, or is about to, has the server it is at or going to |
| `/account/apps` | the apps let in, each with a button that signs it out, and how often each app password is in use |
| `/account/passwords` | the app passwords, each with a button that revokes it, and a form that makes one |
| `/account/settings` | [what can be changed](#settings): the password, codes from an authenticator app, the handle, the birth date, [a page that anybody can open](trying-it.md#a-page-of-your-own), and whether the account is on. For the owner of the box also the line on the front page |
| `/power` | the battery, the panel and what is drawn: the last reading, 24 hours and seven days, from [the readings](power.md#readings-of-the-battery-and-the-panel) |
| `/box` | the machine and the server as they are just now, and everybody who has an account here: whether it is active or where it lives now, when each last wrote, how many apps are signed in, how much room the pictures and videos take |

The last two are for [the owner of the box](power.md#who-sees-them) only, and
anybody else who signs in there is told so. `/`, the front door, is for everybody:
whether writes are open, how full the battery is if [something reports
that](power.md#who-sees-them), what this is, and a link to each page that somebody here has
switched on. Under the server's name it has a line that
[whoever runs it can write](trying-it.md#the-front-page).

**An app password from the page reads private messages only if that is ticked.** Without the
tick the app can neither read nor send them, as with `solarpds app-password` without
`--privileged`. Making one takes the password again, since it is a way in that stays. It is
shown once, and the server's log has a line that says that it was made, with its name and
the account.

**What signs you in on these pages is in the page, and not in the browser.** There is
no cookie. Each page has a ticket that stands for the password: for ten minutes, or
until the server starts again or the password is changed. On Power and The box it is
good for seven days, so that a tab can stay open on them. With one that is older than
ten minutes nothing can be changed, and nothing else be looked at but those two. The
page that you sign in on has the password in it for as long as its tab is there, since
to load it again is to send the form again. So Power and The box have a button, "Keep
open in a tab of its own": that tab never had the password, and the first can be closed.
To sign out is to close the tabs.

Go from one place to another by the list of places, and not by the browser's Back. Each
page is the answer to a form, and none is kept by the browser, so Back can end at an
error of its own. To load that again helps: the browser asks whether it may send the form
once more. The page that you signed in on wants a new code then, if you use sign-in codes.

These pages were looked at in Chromium only, as wide as a computer and as narrow as a
phone. Nobody has tried them on a phone, in another browser, with a screen reader or
with a password manager. One that has a button for changing a password asks
`/.well-known/change-password`, and is led to `/account/settings`.

### settings

Each change on `/account/settings` takes the account password again, so nobody who does not
have it can change anything there with a tab that was left open. A sign-in code is asked for
when you sign in there, and once more only to switch codes off. Two pages are the exception,
the one that shows a new password and the one that shows the key for sign-in codes: for ten
minutes, whoever finds one of them open can have that count. Do not leave them open.

- **A new password.** The page makes it and shows it, and it counts once it has been typed
  back. If the answer is lost on its way, the old one is still good. The apps that were let in
  with the old one are signed out, unless a box is ticked that leaves them. App passwords go
  on, as they do with the command.
- **Switching the account off, and on again.** Off, the account takes no posts, its records and
  pictures are not given out, and relays are told that it is deactivated. Nothing is deleted.
  It is what `solarpds deactivate` and `activate` do, with the same questions asked first: an
  account whose DID names another server, or a key that is not here, is not switched on. Nor
  is one that has no records here and was at another server in the meantime: for that there is
  only the command. One that has some is switched on, and the page says where it was.
- **Another handle.** The server looks whom the new name leads to before it changes anything,
  and refuses one that does not lead to this account. For a `did:plc` it then signs the
  change and sends it to the directory, for which the store has to hold a rotation key of the
  account. For a `did:web` the document that its owner publishes says which it is, and the page
  only names its address. [identity.md](identity.md#another-handle-from-the-page) has more. No
  app can do this: an app password would else be enough to change somebody's public name.
- **The date of birth**, of which apps are told no more than whether the person is over 13, 16
  and 18.
- **[A page of your own](trying-it.md#a-page-of-your-own)** with your posts, for anybody who opens
  its address. There is none until you switch it on.
- **The line on the front page**, for the owner of the box, as [`solarpds
  front-page`](trying-it.md#the-front-page) writes it.

What is not there stays a command at the machine: deleting an account, its keys, and moving it.
None of them can be taken back, or not without a recovery key.

### sign-in codes

With codes on, signing in to the places and letting an app in take six digits from an
authenticator app besides the password. They are switched on in the settings. The page shows a
QR code and the same key to type, and codes count once the app has shown a right one.

- They are the ordinary kind (RFC 6238, SHA-1, six digits, every 30 seconds). The one before and
  the one after the present one count too, and each is good once.
- **They go by the clock.** If the server's clock or the phone's is wrong by more than a minute,
  no code is right. The page then says what time the server has. A machine whose clock stops
  without power, as a Pi's does, has the wrong time after a cut until it has asked for the right one.
- **After five wrong ones no code of that account is looked at for an hour.** Only whoever has the
  password gets as far as the code, so a stranger cannot do that to you. Somebody who has it can.
  Then have a new password made at the machine.
- Switching codes on or off ends every other page of these places that is open. Sign in there again.
- **A lost phone:** `solarpds password <store> <did>` makes a new password and switches the codes
  off. The page's own new password leaves them on.
- **Apps that ask for a password themselves** go on with their app passwords and ask for no code.
  Neither does an app that is signed in already.
- The key is in the store, as it has to be for the server to check a code. Whoever has the store
  or a copy of it has it too. It does not move along to another server.

The codes were checked against the examples in the RFC, and the QR codes with three other
programs. No authenticator app has been tried on a phone.

## what it answers

| path | what |
| --- | --- |
| `/.well-known/oauth-protected-resource`, `/.well-known/oauth-authorization-server` | what this server is and can do, for clients to read before anything else |
| `POST /oauth/par` | an app's request, before the browser is sent anywhere: who it is, what it asks, where to come back to |
| `GET /oauth/authorize`, and its form | the page: who asks, for which account, what for; the account password; Allow and Deny |
| `POST /oauth/token` | tokens for a code, and new tokens for a refresh token |
| `POST /oauth/revoke` | an app signing out |
| `/oauth/jwks` | an empty set of keys. This server signs nothing that anyone else checks |
| `/account`, `/account/apps`, `/account/passwords`, `/account/settings`, `/power`, `/box` | [the places](#the-places). A `GET` is asked for the password, and all else is a form |

What clients see is the reference's (`@atproto/oauth-provider`) unless
[the list below](#where-it-differs-from-the-reference) says otherwise.

An app is what its address says it is. `client_id` is the address of a
JSON document that names the places it may send people back to and the most
it may ask for; the server reads it and shows the host it came from. There
is no list of apps to trust, and the page shows no name or picture an app
chose for itself, because neither proves anything. An app under development
on the same machine has no document: its id begins with
`http://localhost`, and the page says that the server cannot tell who is
asking.

## the page

It is made by the server: one style sheet, no script, no cookie, no picture.
Whatever comes from an app or from a publisher is escaped and has control
and direction characters taken out. The app's id and its scopes are there
whole, and the rest is cut to a length. A permission is written out in
words, with the scope as the app wrote it one press away. A permission set
is headed by its name, with its publisher's title set off by a line beside
it, then what it comes to. What this server does not know is said to be so.

What an app could do in [spaces](spaces.md) comes under headings of its own:
every space you are in, spaces you share with others, your own. The first is
marked as a warning. A line names the spaces and says what the app could do
there: read everything their members put there or only what you did, write your
own records and of which kinds, make spaces, change who is in them, delete them.
Any app that may read there also sees the settings of the spaces you keep
yourself, and who is in them, and the line says that too.
If an app asks to write in spaces that others keep and the account
[has no key for that yet](spaces.md#turning-it-on), the page says so,
because it would seem to be the app that does not work.

The app writes the address the browser opens, and could end it so that the
page opens at the password field, below who is asking. Chromium is told not
to by a header (`Document-Policy: force-load-at-top`), and does not. Other
browsers may not know that header, and have not been tried, so the page
names the app beside the buttons too, and says there not to copy the address
that comes next if that is one on the person's own machine.

If the account is switched off, an app that signs in to it can read what
nobody else can any more, and cannot change the records, but for one thing that
a move needs: with leave for all of it, it can put a copy that it brings in the
place of what the account has in a space, or of who is in one. It can still set
the account's preferences and upload files, if it was given leave for them. The
page says so of the records, and is shown once more if it was not known whose
account it would be until the password was typed.

Every approval takes the password. Nothing in the browser says who was here
before, so there is nothing to steal from it. An app that asks to be let in
without a page is told no: `login_required` if it has a key of its own, and
otherwise `invalid_request` as soon as it asks, as the reference tells it.

## how a session works

An access token is good for 25 minutes and is bound to a key the app holds:
each request carries a proof signed with it (DPoP), for this method, this
address and this token, with a nonce from this server that is good for two
to three minutes. A token on its own is of no use to whoever finds it.

A refresh token gets new ones. It is used once, but not strictly: if the
answer was lost on its way, which happens to a server on Wi-Fi on a
windowsill, asking again with the same one gets another answer. Within a
minute it is the same one again, since an app with two pages open may ask
twice at once. After that it is a new one, and the refresh token in the
answer that was lost is of no more use: if it comes all the same, someone
else may have had that answer. Then, and when a refresh token comes after
its successor has been used, it is taken as stolen and the session ends. The
access token in that answer is good until its own end at the latest.

A token from before that need not be stolen either. An app can refresh twice
within seconds while a refresh it sent before those is still on its way, on a
bad line or at a server with too much to do. So for a minute after two
refreshes in a row, a token that no more than eight have overtaken is answered
503, which an app takes for a passing fault. Nothing is given for it and nothing
changes, and if it comes again after the minute the session ends.
[What this misses, and whom it can hit](#what-is-not-done), is said below.

| | lasts |
| --- | --- |
| a request, from being pushed to Allow | 5 minutes |
| a code | 5 minutes, once |
| an access token | 25 minutes, and never past its session |
| a session of an app with no key of its own, as in a browser | 14 days from signing in |
| a session of an app that proves who it is with a key | 2 years from signing in, and 90 days from its last refresh |

What a session may do is fixed when it is approved. Each method the server
answers itself has a line in one table that says which permission it needs;
one with no line is refused. A method it passes on needs leave to call that
method at that service, whatever it is. Only `getRecord` and `resolveHandle`,
for an account that is not here, go without that, the first only to the services
this server [was told of](server.md#passing-requests-on) and the second to the
AppView, and those are not told who asks. A write is judged before any of it is
written, each record of an `applyWrites` by itself. What is refused is a 403
`ScopeMissingError` that names the scope, as the reference has it.
An OAuth session can never make, list or revoke an app password, change the
account, or get a service token for a method it was not given.

### permission sets

`include:com.example.app.authBasic` stands for a list of permissions its
publisher keeps in their own repo. The server finds the publisher through
DNS and the DID, asks their server for the record with its proof, and
checks the proof itself: every block against its hash, the path through the
tree, and the commit's signature against the key in the publisher's DID
document. So the publisher's server, or anyone between, cannot make a set
say more than its publisher signed. A set may only name collections, methods
and types of space under its own name. What is written in a space of such a type
may be anyone's kind of record.

A set may be 32 KB long, with 64 permissions that come to 16 KB of scopes.
The longest seen in use is seven KB.

The set is looked at when the app asks and again when the person allows it,
from memory for up to an hour. If it is seen to have changed between, the
page is shown again. Afterwards the session keeps what was shown, whatever
becomes of the set; the reference lets a session follow its sets.

### permissions for spaces

`space:com.example.album?authority=*` asks to read and write in every album the
person is in. Only a permission that begins with `space:` gives an app anything
in a space here: `repo:`, `rpc:` and the `transition:` ones do not reach there,
and neither does an [app password](server.md#signing-in-and-writing).

An app can ask to write in spaces of a type without saying which kinds of
record. It then means the ones the type is for, which whoever made up the type
has published in a declaration, a record in their own repo. The server finds and
checks that as it does a permission set, when the app asks and again when the
person allows it. The kinds are on the page under the type's name and are
written into what the app is given, so what the publisher lists later changes
nothing for an app that was let in before. If the declaration cannot be read the
app is told `invalid_scope`. An app that only reads, that says which kinds of
record it means, or that asks for every type needs no declaration, and none is
looked for.

An app that was let in before this server had spaces was given none, and has to
be signed in to again.

## nothing is kept for a stranger

Anyone on the internet may push a request, and a box on a windowsill has an
SD card and a battery. So a request leaves nothing behind:

- **A request is sealed, not stored.** What the reference keeps in a table
  is here handed back to the app inside the `request_uri`, under a MAC with
  a key made when the server started and never written down. A row is
  written only once the right password is given.
- **Nonces** are worked out from the time since the start and another such
  key.
- **What is read from elsewhere** (clients' documents, keys, permission
  sets, types of space) is kept in memory for ten minutes to an hour, up to a
  fixed number and size. If reading one again fails, the copy that was good
  stays in use until its time is up.
- **The log** has the first nine lines in five minutes about servers that
  could not be reached, and then says that it leaves the rest out.
- **Asking elsewhere takes a turn.** A stranger can make the server fetch an
  address of their choosing, once: over HTTPS, port 443, at a public
  address checked before it is connected to and not on this server's own
  IPv6 network, with no redirects, a size limit and twenty seconds for
  everything. Eight such at once, and one more for apps that come with a
  session; one at a time from one network with two waiting, and in five
  minutes no more than thirty, nor any more once they have taken a hundred
  seconds, which comes to two minutes at the most.
  Past that, 429 or 503 with `Retry-After`. If the proxy in front does not
  write `X-Forwarded-For`, everyone looks like one network and shares its
  one turn. [What that leaves](#what-is-not-done) is said below. What spaces
  ask of other servers has turns of its own, so a crowd at the one does not keep
  anyone out of the other.
- **What an app signed with its key** is remembered for a minute or two, so
  that nobody can use it again: 64 for one app and 512 in all. When that is
  full, whoever has the most there loses their oldest, so one stranger with
  many apps cannot keep others from signing in. What comes with somebody's
  session is on a list of its own as well, where it is the account that loses.
- **The proofs that were used** are remembered until their nonce is too old,
  three minutes at the most: 2,048 of one session and 8,192 in all, which are
  224 KiB at the most. Strangers cannot add to them, since the token is looked
  at first. When they are full, the account that has the most there loses its
  oldest, and has to wait (429) for a new one of its own. So one account with
  apps that never rest keeps nobody else's out, however many sessions it has.
  What is forgotten early could be used a second time, by somebody who caught
  the request on its way: once more the same method at the same address, with
  another body if they like, for as long as the nonce is good. That is why it
  is never a proof of an account that has fewer. The account that filled the
  list has only itself to thank. For it to be somebody else, several accounts
  here would have to make requests together, and the one it hits to have made
  more in those minutes than each of them.

Both lists keep a few bytes in place of each name, four of them for whose it is.
They are hashed with a secret that is made at each start, so nobody can look for
the name of an app or an account that would count as another's, and use up that
one's share.

A restart ends requests on their way and changes the nonces, which clients
take in their stride. Sessions are in the store and stay.

The account password is 100 random bits, so it is kept as a plain hash and
there is no limit on tries: guessing it is out of reach, and a lockout
would be a way for a stranger to shut the owner out. [Sign-in codes](#sign-in-codes)
have six digits and so a limit, which is reached only with the right password.

## the clock

Ages are judged by the latest of the machine's clock, the newest post or
event in the store and, for each session by itself, its own last refresh, so
a board that starts with its clock behind does not take an old token for a
new one.

An access token is over as well once it is 25 minutes since its session was
last given one, and the one an app had before it refreshed once it is that
long since it was last given that. This is counted by the time since the
start and not by the clock. One from before those two is over unless the
server remembers giving it less than 25 minutes ago, because a date from
when the clock was ahead comes round.

Proofs are judged by the time since the start alone, through the nonce in
them. While writes are [closed](power.md), because the box is waking,
winding down or asleep, a refresh token or a code that is refused only for
its age is told 503 and not that its session is over, because an app told
that throws the session away.

A clock far *ahead* is not noticed here, though [writes are
closed](server.md#a-clock-that-is-wrong) once the server hears that it is ahead:
an app that refreshes under it is signed out. If something was posted meanwhile,
the time goes on from there once the clock is put right, and over a restart each
session goes on from its own last refresh. The last access token of an app, and
the one before it, are then good for 25 minutes after each start, until the
clock has caught up. If the store was [put back from a copy](store.md), so are
all that the app was given since the copy was made, until it refreshes.

A session that someone signs in to while the clock is behind is dated by the
newest post. If that was a week old, it ends a week early.

Signing in, refreshing and signing out work in every power state, as they
do with app passwords.

## where it differs from the reference

On purpose, each for the reason given:

1. A request is sealed rather than stored, so `request_uri` is 300 to 800
   bytes for most apps where the reference's is 70, and the page's address
   with it. What the app asks for is in it by its places in the list its
   document has, so an app that moves any of that in its list, or takes it
   out, while someone is at the page has to send them again. If the address
   would pass 8,000 bytes, the answer is `invalid_request`; only an app under
   development, with a very long id, has been seen to come to that in a test.
2. ES256 is the only algorithm, the one the specification asks of everyone.
3. The times in a proof are not looked at, only its nonce.
4. A refresh that comes twice within a minute gets its answer again, and
   one whose answer was lost gets another. One that others overtook on its way
   is told to come later. The reference ends the session at each of these. One
   from another key is refused and the session stays.
5. A session keeps the permissions it was approved with, whatever becomes
   of its permission sets and of the types of space it was given.
6. The password is asked for each time.
7. An access token lasts 25 minutes, not an hour. The specification says
   under 30.
8. No `form_post`, which needs a script on the page.
9. A request that is over is a page that says so, not a trip back to the
   app.
10. `transition:generic` does not reach `com.atproto.server.createAccount`,
    nor anything about spaces, here or on another server, nor give a token for
    every method at once of the service that has Bluesky's private messages.
    `transition:chat.bsky` gives that one.
11. JSON with a fraction or a repeated name anywhere in it is refused, in
    clients' documents too, as this project's reader refuses it everywhere.
12. Hosts of clients and publishers have to speak TLS 1.3.
13. What is only missing from a request to `/oauth/token` is
    `invalid_request`. The reference says `invalid_grant` to some of it, and
    a client throws its session away at that.
14. A client may sign out with its refresh token and no proof. The reference
    answers yes to that and leaves the session.
15. An access token from before a refresh is good until its own end. One from
    before two or more is good while the server is sure that it is not too old,
    which is for ten minutes at the least, unless it is started again or its
    clock is put right.
16. An app that has changed its key since someone signed in is told to have
    them sign in again.
17. There are limits the reference does not have, or has higher: 1,024 bytes
    of `state`, 100 scopes in one request, eight permission sets and types of
    space to read for it, and 32 KB for a client's document.
18. Whoever has a session's token may end the session: what a client with a
    key signs to say who it is, is not looked at when it signs out.
19. A `client_id` and a `jwks_uri` may have no port, and the host is written
    in lower case, as DNS has it.
20. `redirect_uri` has to be sent, even by an app that has only one. The port
    of one on the app's own machine is never compared.
21. A type of space is only asked about if that changes what the app may do,
    which is when it would write there. What an app is given for spaces is in
    the words it asked in.
22. Nobody gets a token to tell another server that something has changed in a
    space (`notifyRepoUpdate` and the like). The server says that itself when it
    is so.
23. What is done here with a command or on a page, such as making an app password, is
    a 501 [that names it](server.md#what-is-never-passed-on). The reference
    says that OAuth is not supported for it, which here would send people to
    look for another way to sign in. Listing and revoking app passwords are a 403
    here as there, since an app password may do both, and the words name the page.
24. A request's `code_challenge` is used up for the account that approved it,
    and at the reference for everybody. It can be read in the page's address, so
    anybody with an account here who saw that could have it used up before the
    person whose request it is had typed their password. Where there are several
    accounts and the app named none, the page does not know whose it will be, and
    says that a request was answered already only after the password is typed.
25. An app needs a scope to have another account's record asked of [a service that is
    looked up](server.md#services-that-are-looked-up). The reference asks for none, and
    passes `getRecord` on to whatever server the request names.

And like the reference, looser than the specification:

- `state` may be left out, and one used before is not refused;
- a request may be pushed without a proof, which then binds its key at the
  exchange;
- a native app may be answered at an `https:` address of another site than
  its `client_id`;
- a client's document may leave out `grant_types` and `response_types`, and
  what it signs to say who it is may leave out `exp`;
- `transition:chat.bsky` works without `transition:generic` beside it;
- a request to a method with no token at all is a 401 with no
  `WWW-Authenticate`.

## how it is checked

- **The rules**, [`crates/oauth`](../crates/oauth), have no I/O and no clock.
  They are held to what the reference's own code said to about 1,200
  made-up cases: scopes, permission sets, clients' documents, requests,
  proofs and assertions. They are kept in
  [`tests/vectors/oauth`](../tests/vectors/oauth), with those about spaces in
  [`tests/vectors/spaces`](../tests/vectors/spaces), and each case where the
  two differ is listed with the reason.
- **The server**, over real connections, in `crates/server/tests/oauth*.rs`,
  with a client written for the tests and a stand-in for the rest of the
  internet.
- **Other people's clients.** [`tools/compare-oauth.sh`](../tools/compare-oauth.sh)
  has Bluesky's client libraries sign in: `@atproto/oauth-client-node` as
  an app under development and as apps with a key, `@atproto/oauth-client-browser`
  in Chromium by redirect and by pop-up, and indigo's for Go. In Chromium an
  app asks for spaces as well, and uses them from its page with
  `@atproto/lex-space`. The rest of the internet is played on the same
  machine.
- **The reference PDS itself.** The same script puts 87 requests to it and to
  this server, right ones and wrong ones, and compares the answers. Those
  that differ are in a list with the reason for each
  ([`oauth-oracle.mjs`](../tests/oracles/reference-pds/oauth-oracle.mjs)),
  and one that differs and is not listed fails it.
- **Six reviews**, one after another: the first of all of it, each of the
  others of what had been changed since. They found seventy things, twelve of
  medium weight and the rest low, and five of them had come in with a mend for
  something else. What was found, what held and what nobody tried is in
  [`research/reviews/2026-12-22-2af7278`](../research/reviews/2026-12-22-2af7278).
  The reviewers were AI agents and so was the author. No person has read this
  code yet.

## what it costs

What OAuth added when it came in, measured on 23 December 2026 with
[`tools/budget.py`](../tools/budget.py), on x86-64 but for the size. The memory
varies by a few pages from run to run. The program has changed since: what the
whole of it comes to is in [server.md](server.md#what-it-costs). No board has
run it.

| | before | with OAuth |
| --- | --- | --- |
| the program for 64-bit ARM, one static file | 3,135,104 bytes | 3,443,840 |
| the server's own memory at rest | 344 to 356 KiB | 360 to 372 |
| the same with 16 connections held | 2,896 KiB | 2,960 to 2,976 |
| times a thread wakes in 20 quiet seconds | 0 | 0 |
| crates in the program | 48 | 48 |

The 310 KB are spread over all of it: the pages, the reading of scopes and
clients' documents, permission sets and name servers, and the desk each
have a part, and no crate was added. What is kept in memory is
fetched when somebody signs in, up to 256 KB of clients' documents and as
much each of permission sets and types of space, and goes with a restart. Every
request with a
token costs one more signature check, by `ring`, which was in the program
for TLS and takes a fifth of the time `p256` does.

## what is not done

- **A real sign-in.** See the status above. What is most likely to turn up
  is in how real hosts serve their documents, and in real name servers.
- **A crowd of strangers.** It takes some twenty networks, each with servers
  slow to answer, to hold the eight turns, and while they do nobody can
  sign in to an app this server has not read of in the last ten minutes.
  Apps already signed in go on.
- **A name can point at the home it is asked from.** The server does not know
  its router's public IPv4 address, so a stranger can have it connect there
  on port 443. It gets as far as the TLS handshake, which fails unless the
  router has a certificate for that name.
- **Types of space from a real publisher.** The declarations read so far were
  made up for the tests and served on the same machine.
- **A thief with both the refresh token and its key** who refreshes in the
  same minute as the app, every time, is not noticed at once. Browsers do not
  let the key out; an app that keeps both in a file can lose both. In a model
  of it, the same program run on a copy of that file went unnoticed for
  hours, and one that kept other times for two at the most. One who refreshes
  all the time has the app told to come later, for ten minutes at the most.
  Ending the session at `/account/apps` stops any of them here at once. A token for
  another service, had from `getServiceAuth` before that, is good there until
  it runs out, an hour at most.
- **An answer that is more than a minute late.** An app that is several
  programs with one place for its tokens, as a website can be, may ask again
  while the first answer is still on its way. If that arrives after all and
  is kept in the place of the newer one, the refresh token in it is taken as
  stolen, and people have to sign in to that app again. Giving the same
  tokens for longer than a minute would mend that and hide a thief for
  longer. Two servers over one store, which this program warns of, do the
  same to such an app without any lateness. So does the app itself if it
  refreshes twice within seconds and keeps the older of the two answers because
  that came later.
- **A used code that seems new.** A code that comes a second time within ten
  minutes ends its session, as the first may have been a thief's. With the
  clock before the sign-in, and nothing posted since that, only the session
  says how old the code is. If the last post is later than the clock, the
  session gets older as its app refreshes, so in an app that has hardly been
  used since, a code from days ago can be taken for new in the first ten
  minutes after a start. If the clock is past the last post, because it was
  ahead at the sign-in or has gone back since, the session gets no older by
  being used, and that can happen in the ten minutes after each start and
  each refresh, until the clock comes to the sign-in. Whoever finds such a
  code in a browser's history can sign that person out of that app, and gets
  nothing by it.
- **A used code that seems old.** If the clock is put right, by more than ten
  minutes, between the first time a code comes and the second, the second is
  refused as old and the session goes on. A thief who came first keeps it
  then until it ends by itself, after 14 days for an app without a key, or is
  ended at `/account/apps`. For that they need the app's verifier too, and an app
  that asked without a proof.
- **Signing out of a tab from somewhere else.** Whoever gets at a tab that the owner
  of the box left open, at any of the places, can read Power and The box for seven days
  from when the owner signed in: the ticket is the same in all of them. For ten minutes
  a tab opens the other places as well. The tab that somebody signed in on opens
  everything for as long as it is there, since it has the password. A new account
  password ends all of them, and a start of the server all but that one. No list says
  which tabs there are.
- **Passkeys, and a password of one's own choosing.** The
  password is the one the program made. Beside it there are [codes](#sign-in-codes).
- **Spare codes** for a lost phone. A new password from the machine is the way back in.
- **Email.** `transition:email` is granted and there is no address to give.
- **TLS 1.2 for other hosts**, measured at about 40 KB more.
