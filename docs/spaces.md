# spaces

Most of what an account writes on atproto is public: this server gives it
to whoever asks. A space is a place for what is not. One account keeps it
and decides who is let in, and what people write in it is given only to
those: a group chat, an album for a few, a forum for its members, or a
drawer of one's own for drafts and bookmarks. Solar PDS keeps what its
accounts write in anybody's spaces, and is the host of the spaces they keep
themselves.

> **Status, 24 December 2026.** Built in two days by AI agents, and compared on
> one machine with the reference PDS (`@atproto/pds` 0.7.3) and its published
> clients, with the rest of the internet played by a stand-in. No real host,
> app, board or person has tried it, and no person has read the code. The
> protocol, atproto's
> [proposal 0016](https://github.com/bluesky-social/proposals/tree/main/0016-permissioned-data),
> is not final either: its text of 1 December 2026 describes a "beta
> release", which "is intended for production use but has seen limited
> deployment", and says that details may still change. What is missing is
> under [what is not done](#what-is-not-done).

## what a space is

A space has a name made of three things: the DID of the account that keeps
it, which is called its authority; a type, which says what kind of thing it
is and comes from whoever made the app; and a key, which tells it from the
authority's other spaces of that type.

```text
at:space/did:web:forum.example.com/com.example.group/general
```

What is written in it is not all in one place. What you write is kept by
your own server, in a repo for that space alone, apart from your public one.
What somebody else writes is kept by theirs. The authority's server is the
space's host. It has the rule that says who may read and write, and a list
of who has written, but not what they wrote.

So an app that shows a space asks the host to be let in, gets the list of
those who wrote, and fetches from each of their servers what they wrote.
If the authority deletes the space, its own records in it go with it, and
what the others wrote stays with each of them. It is still there if a space of
the same type and key is made again, since the name is all that tells one space
from another. Whoever is let in to the new one can then have from their servers
what they wrote in the old one, here and elsewhere, if they know whom to ask
about. So take another key for a space that is for other people.

## who can read what

Private means here that others are kept out. It does not mean encrypted. The
proposal says so itself: spaces "provide access control, not
confidentiality".

| who | what they can read |
| --- | --- |
| an app you approved for it | what the page said when you approved it: what you wrote in the space, or what everybody did, and, of a space you keep, who is in it |
| whoever the authority lets in | everything everybody wrote there, through an app |
| whoever has this machine, its SD card or a copy of the store | everything its accounts wrote in spaces, and who is in the spaces they keep. Nothing is encrypted on the disk |
| whoever runs the server that hosts a space | everything in it, if they want to: the key that signs people in to the space is on that server |
| whoever runs a proxy or a tunnel in front of a server, if TLS ends there | whatever passes through it |

An app that was let in has a copy of what it read, and shows it to whom it
likes. For a space kept here, being let in is good for ten minutes at a time.
Somebody who is taken off the list is refused the next time, and until then
what they have still opens the space. What they read before stays with them.

Deleting a record takes what it said out of everything the server answers. The
log of changes, from which an app catches up, still says that it was there: its
collection, its key, when it was deleted and the digest of what it said, by
which somebody who guesses that can tell that they are right. Whoever may read
the space can have that log, those who came later as well. Where the list of
members is published it says in the same way who was taken off. A change goes from
the log after thirty days, or sooner if 4,096 others come after it. But it goes
only when something is written in the same repo again, and with each write go 64
old ones and as many more as are written. So of hundreds that were deleted at once
the last go some writes later than the first, and while nothing is written none
do. The file
on the disk may have its bytes, or some of them, until something else is written
over them: [the store](store.md#what-is-there) says which.

What others learn without being let in:

- Relays, Bluesky and whoever else follows the public stream learn nothing.
  What happens in a space is never put on it, and no request about a space
  is handed to Bluesky's AppView.
- The PLC directory's public log says that an account has a key for spaces,
  and since when. It names no space. The directory also sees which DIDs this
  server looks up there, and those of the people it deals with in spaces are
  among them.
- An app that somebody here signed in to, and that may ask [services of its own
  choice](server.md#services-that-are-looked-up), can find out whether a DID has been
  looked up here in the last ten minutes, since what was read is kept for all. It is
  not told whether that was for a space, nor for whom.
- The host of a space that you write in is told your DID, that your repo in
  it has changed, at what time, and a digest of what is in it. It is not told
  what you wrote.
- A stranger who asks after a space gets the same answer, `SpaceNotFound`,
  whether there is none, it is a personal one or they are not let in. Three
  things tell more. For thirty days at the least after a space for others is
  deleted, whoever asks is told that it was. A space that an app decides for is
  slower to refuse than one that does not exist, since the app is asked. And
  somebody who has written in such a space, and whom its app has put out since,
  may go on sending word of writes there for longer than a stranger may, before
  they are told to wait.
- This server's own log names the space and the account when another server
  will not take word of a change.

A picture that only records in spaces name is given only to those who may
read such a record. If a public record of yours names the same picture, it is
public. An app that may post for you can also learn whether you have a certain
picture here, though you let it into no space: a post that names one that you
have not is refused. For that it has to know the picture's CID, which is made
from the picture, so mostly it has a copy. And an app that you have done no more
than sign in to can learn whether you have a record in a space, if it knows the
space's name, the collection and the record's key: see
[13 below](#where-it-differs-from-the-reference).

What you write in a space is not signed as a public post is. Whoever reads
it from your server can tell that it is yours, and has nothing with which to
prove that to anybody else.

## turning it on

An account needs a key of its own for spaces, with which readers check that
an answer comes from its server, and its public identity has to name that
key. `create-account --handle` sees to both, and so does `move-in`: such an
account has spaces from the start. One made before this server had spaces has
to be given the key once:

```sh
solarpds spaces on store.db "$did"
```

It makes the key, keeps it in the store, and has the PLC directory add it to
the DID under the name `atproto_kem`, in one operation that changes nothing
else. The directory keeps every operation for ever and shows it to anybody.
Run again, the command finds that all is done and sends nothing.

It changes nothing if a `did:plc` names another key for signing the public
repo than the one this store has: the account has then moved away, or has not
finished moving in. In two cases it cannot do all of it, says what is left and
ends with 1:

- A `did:web` is a file on a website of yours. The command makes the key and
  prints the entry to add under `verificationMethod`. Put it in, save the
  published `did.json` to a file, and run `solarpds identity <store> <file>`.
- A `did:plc` whose rotation keys this store has none of can be changed only
  by whoever holds one. The command prints the keys that can and what has to
  be added. Once it is there, run it again.

[Identity](identity.md#the-key-for-spaces) has the steps of it one by one.

As long as an active account does not have it, `serve` says so in one line
when it starts, after `listening on`, with the command to run.
`solarpds spaces list <store>` says it for each account.

Without the key an app can still keep a space for the account alone: make
one, write in it and read it. What is refused is writing in anybody else's
space, keeping a space that others can read, either of them by an archive as
well, and letting another service read even a personal one. An account that is
switched off can bring any archive, since a move needs that. Taking out what
was written always works. The app
is told `InvalidRequest`, with a sentence that names the command, and the
log has it once for each account.

## what an app has to be allowed

An app has to ask for spaces and be approved for them. It says which type of
space, whose, and what it wants to do there: read what you wrote, read
everything, write, or make and look after spaces.
[The page](oauth.md#the-page) says it in words, and an app that asks to
reach every space you are in is shown with a warning, under a heading of its
own.

Nothing else reaches into a space. An app that was allowed all of your
public posts, or has `transition:generic`, has no part in them. Nor has one
that signs in with an app password, privileged or not. An app that keeps
things in spaces has to sign in with [OAuth](oauth.md).

An app may ask to write in a type of space without saying what. It then gets
what the type's publisher had listed when you approved it, and no more if the
list grows later. [How the list is found](oauth.md#permissions-for-spaces) is
told with the rest of what an app can ask for.

## the two parts it plays

### keeping what an account writes

Writing in a space does not ask whether there is such a space or whether you
are in it, except for one of the account's own, which has to be there. The
record is kept, the app is told that it was written, and the space's host is
told. Whether it counts is for the host to say. If it says no, the account
is not on the list of those who wrote there, and an app that goes by that
list does not find the record. It stays in the account's repo all the same.
If the account is let in later, what it wrote before is heard of with the
next thing it writes.

### being the host of a space

The authority chooses who decides, in what the protocol calls the space's
policy:

| kind | who may read and write |
| --- | --- |
| personal | the authority, and nobody else |
| a list of members | those on it, each of whom may read, write or both. The space can also be opened to everybody for reading or for writing (`publicRead`, `publicWrite`), and can name the only apps that may read it (`allowedApps`) |
| managed | whoever an app says, which is asked each time. Nothing it says is kept |

The authority may always do both. Somebody on the list who may not write is
kept out even where everybody else may. A space open to everybody for
reading is read by whoever asks, without saying who they are. Changing from
a list to another kind ends the list.

The rule and the list can be published to those inside. They are then records
of the authority in the space, which only its server writes.

Three words come up in what follows. A writer is an account whose repo has
something in the space. A listener is a service, mostly an app that keeps a
copy, which asked to be told of changes; it is asked back at its own address
before it is put on the list, so that nobody can have this server write to a
third. The managing app is the one that decides for a managed space. If it
does not answer, whoever asks is told that it did not, and not that they may
not come in.

## how others hear of a write

What a space's host has still to be told is on the disk with the write
itself, so that stopping the server loses none of it. A thread tells it and
ends when there is nothing left to tell. That a host has heard is written down
at once, for the commands as well as the server to go by. It is not waited for
until it is on the disk, which it is with the next write. The host is told once
more only if the power is cut before that, if the disk is full, or if the server
is stopped at that very moment.

The host of the space is told first. When an account that has nothing in a
space hosted elsewhere writes there, the app waits for that, for three seconds
at the most, because it may ask the host right after whether the account is in.
With sixteen waiting like that the next is answered at once.
Other writes are answered at once. The host then tells the listeners: at
once if the space was quiet, and otherwise together, one round in two
seconds.

A listener that cannot be reached is not told the same thing later. If it
misses two in a row it is left alone for a minute, and for longer if that goes
on, up to an hour. Each message says
which one it follows, so a listener sees the gap and reads what it has not
got. Only word that a space was deleted, or that its registration has ended,
is kept for it, for three days at the least.

### while another server is away

A host that does not answer is tried again within a minute, and then after
waits that grow to an hour, or when it says, up to six hours. What somebody
writes meanwhile is tried within seconds of a first failure and within a minute
of a later one, unless the host asked for longer.

A host that answers 401 is told again too, since either clock may be minutes
wrong, and so is one that says the write is from too far ahead. After a 403 it
is asked once more, a minute later, and the second is final. A server that sends
elsewhere, or does not know the call, has not heard: it is told with the
account's next write in that space, or when this server next starts. Any other
refusal is a host's last word on that write. A host that does answer is not left
alone as a whole. Each write it would not take waits by itself, so one that
answers 401 to sixty of them is told of each once or twice an hour.

After seven days of that, and eight tries at the least, a host is left alone
until the account writes in that space again. The tries are counted for what
each account wrote in each space, and a host that does not answer is tried with
one of these at a time. So one that is owed sixty is tried for about two weeks.

Nobody is given up on in the first hour after this server starts or wakes: a box
that was off for a week has not tried for a week, and may be there before its
router is. The days that it was off do count towards the seven, though. A host
that comes back later than that hour may hear only with the account's next write
in that space. Reading and writing here go on meanwhile. `solarpds spaces list`
shows who has still to hear of what.

### while this one sleeps

What its accounts wrote cannot be read while the box is off, and the spaces it
hosts let nobody in. The proxy or tunnel in front should answer 503 then: the
reference tries again after that, for a day, and does not after the 530 that
a tunnel gives for a machine that is off.

The reference's own client library, reading all of a space, passes over a
member whose repo is gone and stops at any other error. So one member's
sleeping box can keep an app that reads that way from showing the space.

After it starts or wakes, the server says what it still had to say, and asks
each writer elsewhere that wrote in its spaces in the last thirty days what
they have now, one after another. Those on the list of the space come first, so
that they do not wait for strangers, of whom there can be thousands where anybody
may write. After a second nap within an hour it waits
until that hour is over. A box is often there before the network is, so those
who could not be reached, up to 128 of them, are asked again after a minute, and
then after waits that grow to an hour, for a day. A server that did not answer
once is given two seconds before it is asked for the next of its writers, and
only if it fails again are the rest of them taken not to be reached.

Somebody on a space's list who has not written yet may have written for the
first time meanwhile. Of those with a repo elsewhere up to 64 are asked as well,
before any strangers, and others each time. Their servers, and the directory
their DIDs are looked up in, learn by it that this server wants to know of them,
and their servers also in which space. What anybody else on the list wrote first
during a sleep is heard of with the next thing they write. Whoever was taken off
the list of those who write, and may still write, is asked with them. Only what
they wrote after that counts.

The same is asked when an account becomes active here, as at the end of a move
or after `solarpds activate`: a server that told of a write meanwhile was turned
away. That is so once an hour at the most.

What the [power states](power.md#the-states) mean for spaces:

| | |
| --- | --- |
| thrifty | one other server is told at a time |
| winding down, asleep | writes are answered 503, and so is a new listener. Nobody is told anything. Reading goes on for as long as the process runs, and people are let in |
| waking | whatever makes or checks a token is answered 503 too, since the clock may be wrong |

## the commands

All of them can be run while the server is running, which sees at once what
they did. `on`, `import` and `renew` refuse while writes are closed, as they
are from `wind-down` until [`wake`](power.md#the-commands). They end with 0 if
they did what was asked and with 1 if not, with the reason; `check` has a
third.

| command | what it does |
| --- | --- |
| `solarpds spaces on <store> <did> [--plc <url>]` | [turns them on](#turning-it-on) |
| `solarpds spaces list <store> [<did>]` | each account and the spaces it has written in or keeps: how many records and bytes, what kind of space, how many members and writers, and who has still to hear. Of an account that has moved away, what it left here |
| `solarpds spaces export <store> <did> <space> <out.star>` | writes what one account has in one space to a file that only you can read. Pictures are not in it, and it says where they are. Nor are the rule and the members of a space the account keeps |
| `solarpds spaces import <store> <did> <space> <in.star> [--replace]` | takes such a file in. If there are records there already it refuses, unless `--replace` is given. A space of the account's own has to be made first, with its app |
| `solarpds spaces check <store>` | works out again what every repo in a space should come to. 0: all is whole. 1: something is damaged, or the check could not be finished. 2: nothing is damaged, and pictures or other files are missing |
| `solarpds spaces renew <store> [--trust-clock]` | for a store put back from a copy, as below |

There is no command that writes a record in a space. That is for apps.

### after a copy was put back

Those who follow an account's repo in a space remember how far they have
read. A store put back from a copy is behind that, and they would take
nothing new from it until it had passed where they were. Nothing notices by
itself that a copy was put back.

`solarpds spaces renew <store> --trust-clock` gives everything in spaces a new
revision by the machine's clock, and everybody then reads all of it from here
once more. Only what accounts that are not active here have written stays at the
revision it has, which tells that it is older than what they took along. If the
clock is ahead, nobody takes anything from here until that time has come, so
without the flag the command shows the time it would go by and changes nothing.
Nor does it help after a clock that was ahead: what is ahead goes on from where it
is. [Nothing brings that back](store.md#the-numbers-of-events).

It does not put right who is in the spaces kept here, which is as it was on the
day of the copy. That is another of the steps, and
[power](power.md#after-a-copy-is-put-back) has them in order.

## moving house

`move-in` and `move-out` take spaces along: what the account wrote in each,
with its pictures, and for those it keeps, the rule, the members and the
writers. The account gets a new key for spaces at the new server, and people
who stayed go on writing in its spaces without doing anything.

The list of who has written in a space that the account keeps is copied last,
right before the account is activated here, and until then the old server is the
host. Whoever that server had refused or taken off the list by the time of the
copy stays off it until they write again. Whoever it takes off in the moment
between the copy and the end of the move is on the list here, and has to be taken
off once more. What people with an account here wrote after the copy was made is
judged here, by the rule and the members that came with it.

Somebody who was taken off the list stays off it wherever the space goes, until
they write again. The copy that this server gives out of a space names those who
were taken off, and when, and there is room in it for 400 to 500, the latest first.
It is a field of this program's own, which the reference does not know and passes
over. The reference's copy has only those who are on the list. So `move-in` also
asks the old server for the list as it gives it to whoever follows the space, and
there it says who was taken off. And whoever was taken off here this server
remembers when the space has gone, for when it comes home. Word of a write that
comes late, from before somebody was taken off, does not bring them back either.

The old server's list cannot always be had. It refuses where the policy names the
apps that may read, and a server can be ill: `move-in` asks up to three times and
then goes on without it. If the copy does not say either who was taken off,
`move-in` says so, and why. Then a move can still put somebody back on the list
who was taken off there and has written nothing since, and they have to be taken
off once more. It takes somebody whom the rule still lets write, and one of these:

- They have an account here, and this server still had to tell the old one of
  something they or others here had written, or the space had stayed here since
  the keeper was here last, as with `--leave-space`. All that was written here
  from then on is judged here.
- They are on the list of members and live at another server. This one asks theirs
  whether they have written, as it does with each member it has not heard of.
- It was an app that brought the copy, from the reference. An app does not ask for
  the list, and does not say when the copy was made. So everything here that is
  newer than the newest write in it is judged here.

Some cases have nothing to do with that. Whoever moves house themselves, or has
their server put back to a copy, may get a new revision for what they wrote, and
that passes for something new. If more than 400 were taken off, the earliest of
them may not be named. And the reference takes in no word of who was taken off
before the space came to it. They are not on its list all the same, but if another
server tells it late of something they wrote before, it takes that. And the server
that the space goes to from there does not hear of them either. If it is not the one
that took them off, it can let them in again when it asks the servers of the members
what they have written.

Whether somebody has written again is told by the time that their own server puts on
it. If its clock is behind the one of the server that took them off, or that one is
ahead, what they write soon after passes for something older. They are off the list
then until they write once more after the two clocks have passed that moment.

If what the other server has of the space is to stay there, as with
`--leave-space`, nothing is changed of its list. `move-out` then names all who were
taken off here. Whoever was only refused by the rule here is told of there, where
the rule may be another.

If a space cannot be brought, the move stops before anything is final and
names it. It also stops:

- if an account that has spaces is to go to a server that knows of none.
  `--without-spaces` moves without them and leaves them where they are, where
  nobody can read them once the account has moved. The server that the account
  goes to may have some of them from before, so it is still told of what others
  here write in those the account keeps;
- if the server that the account goes to has something of a space from before,
  and it is not known which of the two is to stay. `--replace-space` then has
  what goes along take the place of the other.

`--leave-space` leaves a single space as it is at both, such as one with a
record nested more than 32 deep, which is more than is taken here.

After `move-out` a copy of what the account wrote stays in the store. If the
account comes back and makes a space of its own again that it had taken along,
that begins empty: the copy is deleted then, so that nobody new is let in to what
was written for others. The commands, and what a move can lose, are in
[identity](identity.md#moving-in-and-out).

## what it answers

For whoever writes an app or another server. There are 29 methods: those of
`com.atproto.space.*` and `com.atproto.memberspace.*` that a PDS answers for
its accounts and for the spaces they keep. They are one table, `METHODS`
in [`space.rs`](../crates/server/src/space.rs), with who may ask each. What
they say is what the reference says, but for
[the list below](#where-it-differs-from-the-reference).

- An app that lacks a permission gets a 403 `ScopeMissingError` that names
  the one it needed, as [with every other method](oauth.md#how-a-session-works).
- A name under `com.atproto.space.`, `memberspace.`, `managedspace.` or
  `personalspace.` that is not served is a 501 `MethodNotImplemented`, and is
  passed on only if `atproto-proxy` names a service this server knows. What one
  server tells another of a space, `notifyRepoUpdate`, `notifySpaceUpdate` and
  `notifyCredentialsRevoked`, is never passed on, in whatever capitals: whoever is
  told would take it for this server's word.
- 503 means that the same request may be good later: this server is waking,
  has its writes closed or is busy, a DID could not be looked up just now, or
  one server that had to be asked took so long that the next had no time left.
  Word of a write in a space whose keeper's account is not active here, as one
  that is moving away is, gets it too: said again later, it goes to where the
  account is by then.
  A managing app that gives no answer is a 502 `UpstreamFailure` for whoever
  asks to be let in, and a 503 for a server that brings word of a write.
- After a 401 the reference's client throws its credential away and asks for
  a new one. So what may be good a moment later is a 503 and not a 401.
- Every answer is `Cache-Control: private, no-store`.
- A reader with a credential has to ask for a MAC wherever the lexicon has
  one. `InvalidSpaceMac` says that it was not asked for, or wrongly.
- What this server asks of others goes to port 443 over TLS 1.3, at public
  addresses. That holds for a listener's address, a managing app and an app
  that proves which one it is.

A credential is taken back by `notifyCredentialsRevoked`, which this server
honours when it hears it and never sends. It holds for every repo of the space
here, whichever account it was sent to. Where nobody here has a repo in the
space yet it is only remembered until the server stops, since anybody can say
so of a space of their own. A 200 means that all of them are refused from now
on, and a 429 that there was no room for some.

## what is bounded

A box at home has little room, and anybody on the internet may ask it
something. What goes over a bound is refused with a reason, unless the table
says otherwise. The times in which things are told are
[above](#how-others-hear-of-a-write).

| what | how much | where |
| --- | --- | --- |
| a record | 1 MiB, though a request can bring no more than its body holds | `MAX_SPACE_RECORD`, [`store/src/space/repo.rs`](../crates/store/src/space/repo.rs) |
| writes in one commit | 200 | `MAX_SPACE_WRITES`, the same |
| spaces an account has written in whose hosts have never taken word of it | 256 | `MAX_UNHEARD`, the same |
| the body of a write; of anything else | 1,000,000 bytes; 64 KiB | `MAX_WRITE_BODY`, `MAX_SMALL_BODY`, [`server/src/respond/procedure.rs`](../crates/server/src/respond/procedure.rs) |
| spaces an account keeps, deleted ones not counted | 256 | `MAX_SPACES`, [`store/src/space/host.rs`](../crates/store/src/space/host.rs) |
| members of a space | 10,000 | `MAX_MEMBERS`, [`store/src/space/members.rs`](../crates/store/src/space/members.rs) |
| members put or removed in one request | 100 | `MOST_AT_ONCE`, [`server/src/space/host.rs`](../crates/server/src/space/host.rs) |
| the names of the only apps that may read a space, together | 60,000 bytes | `MAX_APPS_LEN`, [`space/src/policy.rs`](../crates/space/src/policy.rs) |
| writers of a space; those of them who are not on its list | 10,000; 9,000 | `MAX_WRITERS`, `MAX_UNLISTED_WRITERS`, [`store/src/space/writers.rs`](../crates/store/src/space/writers.rs) |
| how far ahead of the clock another server's revision may be | 5 minutes | `AHEAD_MICROS`, the same |
| listeners of a space; those who did not say who they are; those of one account or network | 64; 48; 4 | `MAX_LISTENERS`, `MAX_LISTENERS_UNNAMED`, `MAX_LISTENERS_EACH`, [`store/src/space/listeners.rs`](../crates/store/src/space/listeners.rs) |
| changes to a repo that a reader can catch up on without reading all of it | 4,096, or 30 days | `KEEP_OPS`, `KEEP_OPS_MICROS`, [`store/src/space/oplog.rs`](../crates/store/src/space/oplog.rs) |
| a page of a list, which then says where the next begins | about 256 KiB, or one record if that is longer | `PAGE_BYTES`, [`server/src/space/page.rs`](../crates/server/src/space/page.rs) |
| repos of more than 1 MiB asked for whole with a credential, together, in an hour, from one network | 1 GiB, and those that are being made when that is reached | `ARCHIVES_HOUR`, [`server/src/space/memory.rs`](../crates/server/src/space/memory.rs) |
| an archive of a repo taken in; of a space's rule and people | 128 MiB; 4 MiB | `MAX_REPO`, `MAX_META`, [`server/src/space.rs`](../crates/server/src/space.rs) |
| archives taken in at once; for one account | 4; 2 | `MOST`, `MOST_EACH`, [`server/src/space/moving.rs`](../crates/server/src/space/moving.rs) |
| a token that asks to be let in: how long it may last | 10 minutes | `MAX_DELEGATION_SECS`, [`space/src/tokens.rs`](../crates/space/src/tokens.rs) |
| a credential from another host: the same | an hour | `MAX_CREDENTIAL_SECS`, the same |
| tokens of those who asked to be let in, remembered as used; of one account; of one app | 4,096; 128; 1,024 | `MOST_ONCE`, `MOST_OF_ACCOUNT`, `MOST_OF_APP`, [`server/src/space/memory.rs`](../crates/server/src/space/memory.rs) |
| how long a managing app or a listener has to answer | 10 seconds | `PATIENCE`, [`server/src/space/managed.rs`](../crates/server/src/space/managed.rs) and [`sync.rs`](../crates/server/src/space/sync.rs) |
| notices from one account elsewhere, in an hour; in a day | 1,500; 10,000 | `ISSUER_HOUR`, `ISSUER_DAY`, [`server/src/space/memory.rs`](../crates/server/src/space/memory.rs) |
| notices of one space in an hour from strangers, who are on no list and have not written there; from one of them, whatever spaces it names; from one network | 600; 60; 300 | `SPACE_HOUR`, `STRANGER_HOUR`, `NETWORK_HOUR`, the same |
| the same from all who write there and are on no list; over that, from each | 6,000; 60 | `WRITERS_HOUR`, `STRANGER_HOUR`, the same |
| credentials of a space taken back at once; in one notice | 1,000; 100 | `MAX_REVOKED`, [`store/src/space/revoked.rs`](../crates/store/src/space/revoked.rs); `MOST_AT_ONCE`, [`server/src/space/notify.rs`](../crates/server/src/space/notify.rs) |
| the same for spaces that nobody here has a repo in; from one authority | 1,000; 200 | `MOST_AHEAD`, `MOST_AHEAD_OF_ONE`, [`server/src/space/memory.rs`](../crates/server/src/space/memory.rs) |
| questions to other servers at once for people who ask; of those, for strangers; in five minutes, for one person who is known in the space, at one network, or for all strangers of one network | 6; 4; 30 | `FOR_SPACES`, [`server/src/oauth/outside.rs`](../crates/server/src/oauth/outside.rs) |
| the same to the PLC directory, for anybody | 4; 4; 300 | `FOR_PLC`, the same |
| questions to the apps that manage spaces at once; to one app; there for strangers; there for one person or network, while four more wait; in five minutes, for one person at one network, or for all strangers of one network | 6; 5; 2; 1; 300 | `FOR_APPS`, the same |
| other servers told at once | 3 | `SENDERS`, the same |
| writes that wait until the space's host has been told | 16 | `MOST_WAITING`, [`server/src/space/notifier.rs`](../crates/server/src/space/notifier.rs) |

Some of these bounds are for strangers. A stranger is whoever is not known in
the space that is asked about. Known is who has an account here, is on the
space's list or was let write in it by its app, once they have shown that they
are who they say; where an app lets anybody write, that is whoever has. What
happens when there is too much of something:

- **Notices.** No stranger alone takes all the room that strangers have. Ten of
  them, at two networks, can: then nobody new is heard of in that one space for
  the rest of the hour. Whoever is on its list, or writes there already, is
  heard all the same. What is sent about one space, be it here or not, takes no
  room from another.
- **Questions to other servers**, such as who somebody is or which app is
  asking. Strangers with slow servers can take up all those that strangers have.
  The other two are kept for whoever is known in the space, and how many each of
  them may have is counted apart. Finding out who somebody with a `did:web` is,
  if that was not looked up lately, is a stranger's question still, so somebody
  who is known may have to come again.

  Each person has one such question under way at a time. So while the address of
  one of their apps hangs, their next app is told to come again, for about two
  minutes in five at the most if the one that hangs asks from one network.

  While strangers take up all of theirs, two people who are known can take up
  those two as well, for as long as they go on: each has to ask from three
  networks or more, and to name addresses that hang. Somebody else who is known
  has to come again then, if their app is new here or wants to be told of changes
  for the first time. Apps that are told already stay so, and nothing is lost.
- **Questions to the apps that manage spaces.** An app that hangs takes up no
  more than its part of them, so people are asked about at the next app all the
  same, and only those who are asked about at the one that hangs wait for one
  another. Two such apps can take up all of them, but only while several people
  who are known there keep on asking. Whoever asks about many spaces of one app
  at the same moment has five of them seen to, one after another, and is told to
  come back for the rest: it is best to ask for one after another.
- **Listeners.** While all 64 of a space are live, no stranger's is added. One
  of somebody known in the space takes the place of a stranger's: of whichever
  stranger has the most, the one that ends first. An app has one listener for all
  of its people, and that counts as whoever's it was made for. If that was a
  stranger it may have to make way though members use the app too. The app has a
  listener again when it next asks for a member, ten minutes later at the most
  while a member uses it. One that has lapsed passes to the next person the app
  asks for, if whoever it was made for has four others. Somebody who is not let in
  takes away only the listener that was made for them. If that was made for
  another of the app's people it stays, and ends when the app stops asking for
  them. Listeners made for those who did not say who they are cannot be told
  apart, and any of them who is refused takes away the one they ask with.

  Those made for strangers are told one at a time, after the others and beside
  them, however quick they were the last time. So a crowd of them that takes its
  time does not hold up the app of a member. For all spaces together 128 of them
  can have something waiting for them, of the 256 listeners who can. Whoever there
  is no room for sees that they have missed something. An app whose listener was
  made for a stranger is told with those of members all the same once it has asked
  for a member, for the ten minutes that this is good for. When this server
  starts anew it does not know that until the app next asks for one.
- **Credentials taken back** for spaces nobody here has a repo in. When 1,000 are
  remembered and another authority takes one back, the oldest is forgotten of
  whichever authority has the most.
- **Tokens that ask to be let in.** One is used up when somebody is let in by it,
  and not when they are refused. When more are used than are remembered, the
  oldest of strangers' are forgotten first, and one of those could be used again
  until it ends.

- **Large repos.** One of more than 1 MiB of records that is asked for whole is
  put in a file beside the store before it is sent, and shares the few places for
  long answers. In a space that anybody may read, anybody may ask. So all who ask
  for the same repo while somebody is being sent it get the same file, which is
  gone with the last of them, and a `HEAD` makes none. The bound in the table is
  on what is written for one network, since a credential does not say who has it.
  Whoever is over it is told 429 and when to come back. Until then they can have
  what is new from `listRepoOps`, or every record page by page. A try that is cut
  off counts in full, and the next one begins from the start. So whoever takes less
  than some [80 KiB in a second](server.md#limits) does better page by page.
  Somebody with many networks has as much for each. All those of whom this server
  cannot tell where they ask from, because a proxy in front does not say or they
  are in its own network, are one network. An account's own apps are not counted,
  since a move reads all that the account has as one of them. So an app that may
  only read what its person wrote can have the disk written to for as long as it is
  signed in.

  Such a file needs as much room beside the store as the repo is long. On a full
  disk there is none, and the repo is refused with 503 until there is.

How much an account's own apps write is bounded [by the hour and the
day](server.md#how-much-may-be-written), as for public posts. A record in a space
takes as many points and bytes as a public one, from as many again that are for
spaces alone. `clearRecords` and `removeWriter` take one point, `putMembers` two
for each person and `removeMembers` one for each, as at the reference. Making,
changing and deleting a space is counted neither there nor here. Nor is what comes
as an archive with `importRepo`, since that is how a move brings it, and nothing
tells a move from another app. So an app that may make, change and delete every
record in a space can bring up to 128 MiB for it at a time, as often as it likes,
and one that may do so in every space can fill the disk like that.

## where it differs from the reference

On purpose, these are the ones an app or a person may notice:

1. An app password is told 400 `InvalidToken` by every method but
   `authorizeSpaceSync`, which does not look at it. The reference says 401 for
   three of them, at which an app gets itself a new session and asks the same
   again.
2. No app is given a service token with which it could tell a host of writes
   in the server's name.
3. A DID that cannot be looked up just now is a 503, where the reference
   refuses what it was given. A signature that fits no known key has the DID's
   document read again, once a minute at the most. One that comes in between is
   a 503 as well, unless it says that it was made before the known key was
   read. What was known of a DID goes on being good for a day while the
   directory or their server does not answer, and for an hour while others
   have taken every turn to ask. Whoever's own network has asked too much is
   told 429, and so is everybody else behind the same address, for five
   minutes at the most.
4. Word of a write from somebody who may not write in the space is refused
   with `SpaceNotFound`, so that they do not learn which spaces an account
   keeps. Whoever asks after a personal space that is deleted hears the same.
5. A token to be let in that is dated ahead, or lasts longer than it may, is
   refused.
6. A name for spaces that is not served is [never handed to the
   AppView](#what-it-answers).
7. A body that is no JSON is `InvalidRequest`, and one that is too large a 413
   `PayloadTooLarge`. A packed (`Content-Encoding`) body is a 415.
8. A scope is given back in the words it was asked for.
9. After a sleep this server asks the writers what they have. The reference
   waits to be told.
10. When an account leaves with a space, this server stops being its host at
    once and tells the new one what people here write. The reference goes on
    taking it for its own. It is the same for any account that is here and not
    active, as one half moved in: what people here write in its spaces is told
    to the server its document names, and judged here once it is active.
11. A space taken in from an archive keeps its authority among the writers.
12. An app that signs in without a key is known by one in its document's
    `jwks`, and not by one at its `jwks_uri`, which is asked for an app that
    signs in with `private_key_jwt` alone.
13. An app that may take nothing out of a space is told so by `clearRecords`
    whether or not there is anything. The reference says 200 where there is
    nothing, and so tells the app where the person has written. `putRecord`
    still tells it a little, as the reference does: the refusal names the leave
    that is lacking, which is to change a record where there is one with that
    key and to make one where there is none. An app reads there what to ask for.
14. Somebody who is not let in takes away the listener their app asked with only
    if it was made for them. The reference takes it away whoever it is for.
15. Most of the bounds above are this server's own.

[`kept.mjs`](../tests/oracles/spaces/kept.mjs) has every difference that the
comparison met, with the reason, and the comparison fails if one of them is
no longer so. The bounds, the 415 and whose listener a refusal takes away are not
in it.

## how it is built

For whoever changes it. Each file's own first lines say more.

- The rules are in [`crates/space`](../crates/space), with no I/O and no
  clock: the digest of a repo (LtHash over BLAKE3), commits, STAR archives,
  tokens and signatures, the key exchange and the MAC, and who may do what
  under each kind of rule (`policy.rs`). Names of spaces are in
  [`crates/syntax`](../crates/syntax/src/space.rs).
- The tables are in [`crates/store/src/space`](../crates/store/src/space),
  with `schema.rs` to begin at. They are made by the first write, so a store
  that never has a space has none of them. `repo.rs` writes records;
  `host.rs`, `members.rs`, `writers.rs` and `listeners.rs` are the host's;
  `told.rs` has what is owed to others; `import.rs`, `archive.rs`, `meta.rs` and
  `same.rs` are for moving.
- The methods are in
  [`crates/server/src/space`](../crates/server/src/space). `caller.rs` checks
  what a stranger brought, `permit.rs` what an app was allowed, `writes.rs`,
  `reads.rs` and `whole.rs` are a repo written and read, `host.rs`, `sync.rs`
  and `managed.rs` are the host's part, and `notify.rs` hears from other
  servers. No method holds the store while it waits for a body or another
  server.
- The thread that tells others is `notifier.rs` and the folder beside it.
  `desk.rs` decides what is next, `sending.rs` sends and judges the answer,
  `hosts.rs` says whom to leave alone and for how long, and `asking.rs` asks
  the writers after a sleep.
- What an app may do is
  [`crates/oauth/src/scope/space.rs`](../crates/oauth/src/scope/space.rs),
  the words on the page are `scope/words/spaces.rs`, and what a type of space
  declares is `space_type.rs`.
- The commands are [`crates/cli/src/spaces.rs`](../crates/cli/src/spaces.rs),
  with `spaces/on.rs`; moving is `moving/arriving.rs` and
  `moving/leaving.rs`, and what becomes of a space that both servers have
  something of is decided in `moving/same.rs`.

## how it is checked

- The rules are held to what the reference's own code gave for made-up cases,
  and to the published test vectors of BLAKE3 and HPKE. They are in
  [`tests/vectors/spaces`](../tests/vectors/spaces), with the scripts that
  made them.
- Tests in `crates/store/tests/space_*.rs` write at random beside a plain
  model of a space and compare, and kill the program in the middle of a write
  and look at what is left. Those in `crates/server/tests/space_*.rs` run
  whole servers that find each other by name, and those in
  `crates/cli/tests/space*.rs` the commands and moves that are cut short. One
  that is run by hand has a program from before spaces go on running beside
  this one on the same store.
- [`tools/compare-spaces.sh`](../tools/compare-spaces.sh) asks this server
  and the reference the same things, each alone and each about the other's
  spaces, and holds all of it to what the reference says to itself. It has
  the published client library, `@atproto/lex-space`, in two versions, a
  service that keeps a copy, a managing app, a server that is down, a night
  asleep, a move, and simcluster.net's own client document and scopes. The
  [list of what is asked](../tests/oracles/spaces/README.md) says what is
  left out.
- [`tools/compare-oauth.sh`](../tools/compare-oauth.sh) has an app in Chromium
  ask for spaces, be approved on the page, make one, write in it and read it
  back. [`tools/compare-moving.sh`](../tools/compare-moving.sh) takes an
  account with two spaces from the reference PDS to here, back, here again,
  and once more each way.
- **Twelve reviews**, one after another: the first of all of it, each of the
  others of what had been changed since. They found 162 things, 58 of medium
  weight and the rest low, and more than half of them in moving accounts.
  Nearly every round found something that had come in with a mend of the round
  before.
  What was found, what held, what is known and left as it is and what nobody
  tried is in
  [`research/reviews/2026-12-24-5e56bf4`](../research/reviews/2026-12-24-5e56bf4).
  What a move does with public posts and with who was taken off a list was
  changed after that, and read three times more:
  [`research/reviews/2026-12-24-8dd0fa0`](../research/reviews/2026-12-24-8dd0fa0).
  The reviewers were AI agents and so were the authors.

The comparison on 24 December 2026, in answers, with the change that has whoever
was taken off a list named in the copy of a space. That made one more answer
different on purpose. The last row is of the day before, and has nothing of this
program in it:

| who hosts, who visits | the same | refused the same, in other words | different on purpose | wrong |
| --- | --- | --- | --- | --- |
| Solar and the reference, either way round | 1,849 | 161 | 58 | 0 |
| Solar and Solar | 1,590 | 322 | 106 | 0 |
| the reference and the reference | 2,068 | 0 | 0 | 0 |

What nobody has tried: a real host over the internet, the real PLC directory,
an app that people use, a person at the page, an ARM board with an SD card.
ARM was emulated. The comparison says nothing of accounts whose spaces are not
on, nor of the bounds on how often somebody may ask; only this project's own
tests do.

## what it costs

Measured on 24 December 2026 on x86-64, with nothing else running, but for
the size, which is that of the program for 64-bit ARM. No board has run it.
The program before is that of `ac1bf6c`, the last without spaces, and this one
is `f91b9e4`. Each was measured four times, one after the other in turn.

| a server that has no spaces | before | with this |
| --- | --- | --- |
| the program, one static file | 3,443,840 bytes | 3,191,880 |
| memory at rest | 2,956 to 2,980 KiB | 3,148 to 3,176 |
| of that, the server's own | 356 to 380 | 356 to 384 |
| memory with 16 connections held | 5,584 to 5,608 | 5,864 to 5,896 |
| of that, the server's own | 2,956 to 2,980 | 2,948 to 2,980 |
| times a thread wakes in 20 quiet seconds | 0 | 0 |
| crates in the program | 48 | 48 |

Spaces made the program 734,464 bytes larger, and what the reviews had changed
another 115,840. It is smaller all the same because parts of SQLite it does not
use, the tables for unwinding and some speed outside the loops over a repo were
taken out at the same time. What was changed in moving after `f91b9e4`, most of
it for public posts, has added 67,200 since. The memory that is not the server's
own is [the program's file](server.md#what-it-costs).

A server that uses them, with one space and 20 listeners on other servers
([`tools/measure-spaces.sh`](../tools/measure-spaces.sh)):

| | memory | of that, its own |
| --- | --- | --- |
| started, and every member asked for | 3,532 KiB | 448 |
| 20 listen | 3,636 | 472 |
| 16 connections, each having had a page and an archive | 4,496 | 1,096 |
| as the last of 200 writes is told | 4,644 | 1,244 |
| at rest again | 4,092 | 692 |

The 200 writes took 0.76 seconds, and everybody had heard of all of them 0.05
seconds later, in 60 requests. At rest no thread woke in a minute.

A repo of 10,000 records, 3.66 MB, goes out whole in 14 to 17 ms and comes in
in 258 to 348 ms, and the server had 6,316 KiB at the most.

| on the disk | bytes |
| --- | --- |
| the tables, once, with the first space | 86,016 |
| a repo in a space, with one small record | 4,628 |
| each further record of 80 bytes | 245 |
| a space kept here | 205 |
| a listener | 202 |
| a writer | 157 |
| a member | 46 |

## what is not done

- Trying it: see the end of [how it is checked](#how-it-is-checked).
- Sending `notifyCredentialsRevoked`, with which other servers would stop
  honouring what somebody taken off a list still has.
- `com.atproto.server.reserveKemKey`, for whoever makes accounts from outside.
  Here they are made at the command line.
- Handles on the approval page. Whoever keeps a space is named there by their
  DID. The title a publisher gave to a type is shown only when the type's
  list was read, which is when an app wants to write and does not say what.
- Listeners and managing apps on another port than 443 or without TLS 1.3.
- Taking down one record without deleting it, for whoever runs the server.
- A command to save or bring back the rule and the members of one space. They
  are in a copy of the whole store, and move with the account.
- `spaces check` looks at whether a picture is there and how long it is, and
  not at what is in it.
- Moving with a tool of others, such as goat, with what is in spaces: it stays
  behind. [`move-out`](moving.md) takes it along, also to another Solar PDS.
