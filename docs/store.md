# the store: repos on disk

> **Status, 23 December 2026.** A repo export can be imported into a SQLite
> file, read back record by record, exported again, and written to, one
> commit to a transaction with its firehose event, with memory use that does
> not grow with the repo. What accounts keep in [spaces](spaces.md) is in the
> same file. The [server](server.md) sits on top of it. It has
> run on ARM only under emulation ([targets.md](targets.md)) and never on an
> SD card, and those are the conditions it is meant for.

## what is there

| | |
| --- | --- |
| [`crates/store`](../crates/store) | The SQLite file: its tables, importing a repo, exporting one, and reading records and tree nodes from it |
| [`crates/cli`](../crates/cli) | The `solarpds` command: `import`, `export`, `accounts`, `record` (one record as JSON, the way `getRecord` answers), `identity`, `blobs`, `create-account`, `signing-key`, `write`, `app-password`, `password`, `sessions`, `serve` and more; run it with nothing after it to see them all |
| `CarStream` in [`crates/repo`](../crates/repo) | A CAR reader that takes its input in pieces, so a file never has to be in memory whole |
| [`tools/measure-store.py`](../tools/measure-store.py) | Imports and exports real repos and reports what each step cost |

The tables follow the build plan. There are nineteen, and twelve more once
something is written in a space:

| table | holds | key |
| --- | --- | --- |
| `account` | the DID, the signed commit, the revision, the tree's root, and once the owner gives them the handle and DID document | a small number per account |
| `record` | each record whole, with its CID | account, collection, record key |
| `node` | each tree node | account, CID |
| `record_blob` | which records refer to which blobs, with the type and size each gives | account, blob CID, collection, record key |
| `blob` | the blobs whose bytes are here, and when each came | account, CID |
| `event` | each firehose event, as the frame that is sent | [a number by the clock](#the-numbers-of-events) that only goes up and is never used twice, even after old events are trimmed |
| `app_password` | each account's app passwords, as a SHA-256 of the DID and the password, whether privileged, when made, and the random key its sessions' access tokens carry | account, name |
| `refresh_token` | the refresh tokens given out and not used up, and the token each used one was replaced by | the token's id |
| `secret` | secrets only this server knows, such as what session tokens are signed with, and the keys and first operation of each [new DID](identity.md#a-new-did) whose account is not made yet, which nothing but going on with it can make. Also [what is known of an identity that is on its way](#an-identity-on-its-way), and `front-page`, which is no secret: the line that whoever runs the server [gave its front page](trying-it.md#the-front-page). `page:` and a DID, no secret either, says that this account has switched on [its page](trying-it.md#a-page-of-your-own). What sessions are signed with is let go of when [an account gets new keys](identity.md#changing-a-did-at-the-machine-and-having-it-back) since somebody else may have a copy of the store, and the server makes it anew as it starts | name |
| `preference` | each account's preferences for the app | account |
| `power` | the [power state](power.md) the supervisor last set, and the newest [reading](power.md#readings-of-the-battery-and-the-panel) of the battery and the panel, in one row | none |
| `power_sum` | what the readings come to by the hour and by the day: the battery's last, lowest and highest charge, and what came in and went out, each with the seconds that it was measured over. The newest 840 hours and 3,660 days | hour or day, when it began by the clock on the wall |
| `box_owner` | whose box this is: the account that is [shown](power.md#who-sees-them) those figures, in one row | none |
| `account_password` | the one password an account approves apps with on this server's own page, as a SHA-256 of the DID and the password, and when it was made | account |
| `oauth_session` | each app the owner has approved: whose it is, what it asked for and was given, the key its proofs are signed with, and its times | sixteen random bytes |
| `oauth_challenge` | what each approval of the last day was asked with, so that an account approves a request once | the account's DID and the challenge |
| `module` | which of the parts that bring tables of their own have theirs here, and in which version. Spaces are the only one so far | its name |
| `blob_hold` | the blobs that something other than a public record needs, with the type and size it gives | account, blob CID, module |
| `account_key` | an account's keys besides the one its repo is signed with: so far [the one for spaces](identity.md#the-key-for-spaces) | account, name |

The twelve for spaces are in
[`space/schema.rs`](../crates/store/src/space/schema.rs), with a word on each
column. They have a version of their own and are made in the same transaction
as the first thing that is written in a space, so a store nobody uses them in
never has them. Most have what one account wrote in one space: `space` and
`space_repo` say which there are, `space_record` has each record whole,
`space_state` what their digest is worked out from, `space_op` what changed of
late, and `space_record_blob` the pictures they name. `space_spare` is for
tidying: the rows of a repo that is taken in or let go a piece at a time are
found by it. `space_member`, `space_writer` and `space_listener` are for the
spaces an account here keeps: who is in them, who has written, and which
services are told. So is `space_since`, which is for one that a move brought:
what somebody here wrote in it from the time that is kept there may be missing
from the list of writers that came with it, and is
[judged here](spaces.md#moving-house). `space_revoked` has the credentials of
other hosts that were taken back. There is no tree, no signed commit and no
event in any of them: [spaces.md](spaces.md) has how a repo in a space differs
from a public one.

Two more tables are for moving, and each is made by the first thing that is
written in it. They are in no version, and a program that does not know them
leaves them alone. `elsewhere` has a row for each account and each server it was
at: where its public repo stood there, a mark for each record that both had then,
the commit that was last sent there with the marks of what it had, and a digest of
the preferences that both had. One more row is for the repo that was last taken in
and the preferences that were brought, for as long as it is not known from which
server they came, and for a server that is put back to a copy. The table is what
`move-out` goes by to tell [what was posted
there](identity.md#public-posts-that-only-the-other-server-has) since, and
`move-in` to tell what was never anywhere but here. A mark is eight bytes, the end
of a hash of a record's name and what is in it, so a repo of 100,000 records takes
800 KB for each such list. Nothing is added to it by writing, only by a move, by
`bring-posts` or by looking.

The other, `same_at`, is made by the first [move](identity.md#moving-in-and-out)
of an account that has something in spaces. It has a row for each account and
space: the server that what is here of it was last the same at, and what stood
here and there then, as digests.

Reading or listing records uses the `record` table alone and never touches
the tree. An export is the commit and two table scans. Both tables of
blocks are also indexed by revision, so that an export of what changed since
a revision reads only that.

A blob's bytes are a file, `<store>.blobs/<did>/<cid>`, beside the store, so a
backup is still a copy of files: the store file and the folder
`<store>.blobs`, both, taken after [`solarpds
wind-down`](power.md#the-commands) has moved the write-ahead log into the
file. Copied before that, the file alone lacks what is still in the log.
[Power](power.md#making-a-copy) has how a copy is made, and [what to
do](power.md#after-a-copy-is-put-back) once one is put back.

The file of a blob is on disk before the store says the blob is there: a power
cut can leave a stray file, never a row without one. A blob comes in one of two
ways. One that a record already refers to, as after an import, takes its MIME
type from the record. One for a record about to be written, as the image of a
new post, comes first with the MIME type the caller gives, which for an upload is
[what it begins as](server.md#what-is-put-right), and is not served
until a record refers to it; that record must give it the same type and size. A
blob no record refers to is removed, file and all, the next time the store is
opened an hour or more after it came. So is one whose last record has gone. A
record in a space keeps a blob as a public one does, through `blob_hold`, and
such a blob is not served to everybody. What that record says of the blob is not
gone by, since nobody but the app that wrote it may have seen it: its size
refuses no upload, and its type counts only where the upload's header gives the
same or none. One that is here already stays the type it is.

The store file is made readable and writable by its owner alone, and SQLite
gives its `-wal` and `-shm` files the same mode. A signing key is refused in a
store that other users can read, such as one that an older version made, and so
is a write; `chmod 600` on the three files puts that right. The folder counts
too, since whoever can write in it can put another store in the place of this
one: it has to belong to whoever has the store, or to root, and nobody else may
write in it. If the store is root's, it may be anybody's, as in a container that
runs as root on a folder from outside. A group may write in it if its number is
that of the folder's owner, the store's or root, since on many systems everybody
has a group of their own and has folders made like that. Folders further up are
not looked at. A server does not start on a store that is not closed in this
way, and says what to do.

What is taken out of the store is written over with zeros where it was, if it
was in a page that has something else in it still (`PRAGMA secure_delete =
FAST`). What stays on the disk until something else needs the room:

- a page that is let go as a whole, as those of a record larger than 4 KB are
  and as happens when much is deleted at once;
- the pages as they were before, in the write-ahead log, until that is written
  over. It is emptied when `signing-key` replaces a key, when a key that
  [waited](#an-identity-on-its-way) takes the place of another, and when
  `create-account --forget` gives an account up, so those keys are off the disk at
  once, unless something was reading the store in that moment;
- whatever an older version deleted;
- the blocks that an SD card or an SSD itself puts away and does not write over,
  and every copy that was made of the store.

`ON` would write over the first as well. Measured on 26 December 2026 on x86-64,
that costs 11 per cent more bytes for a post once the event log clears an old
event with each, 4 per cent for a delete in a repo of 2,000 records and nothing
for a post before that; `FAST` costs nothing. On an SD card that is a tenth of
its life, for bytes that whoever has the card finds in its spare blocks anyway.

The pictures of spaces are as private as the store, so an account's folder in
`<store>.blobs` is its owner's alone too. One that others can look into, as
older versions made them, is closed the next time the store is opened, if it
belongs to whoever the store belongs to; one that a command run as root has left
to root is not, since the server might then not get in. `<store>.blobs` itself
is left as it is, and can be a link to a larger disk. A disk that keeps no
modes, such as one formatted as FAT, closes nothing.

A command that is run as root on the store of a server that runs as somebody
else, as `move-in` may be, gives the folders and the pictures that it makes to
whoever the store belongs to, or the server could not read them. What was root's
before stays root's, and so does a folder if the command was cut off just as it
made it. `chown -R` of `<store>.blobs`, or of the folder that it is a link to,
to whoever the server runs as puts that right.

An account's folder can be a link too, and a server that runs as whoever has the
store goes through it to wherever they may go themselves. What runs as somebody
else, as a command that is run as root does, puts nothing through one into a
folder that is not the store owner's: else whoever has the store could have root
make a file where they may make none. That is so where root made the link too,
since it can lead by way of a folder of theirs. And it is so for a server that
runs as root on somebody else's store, as one in a container may: it refuses the
upload, and its log says why. What helps is to run it as whoever has the store.
Giving them the folder that the link leads to helps too, if that was made for
the pictures and for nothing else. It looks once, and only where there is a
`/proc`, so a link that is put there in the moment after is followed. It is
better to run commands as whoever the server runs as, since root goes by what
that one has put beside the store.

A blob is taken in through a scratch file, `.incoming-<process>-<n>-<random>`,
made only where nothing is, and locked while it is written. Opening the store
removes scratch files left by uploads that were cut short, and only those it can
lock: one being written by another process, in another container or not, is left
alone. The finished file goes into place and its row in under the store's write
lock, and an unused blob's row and file go together under the same lock, so the
two cannot cross. A crash part way through removing one can leave a row whose
file is gone; such a row counts as a blob that is not here, so no record can
take it up, and it goes at the next opening. `solarpds power` clears nothing of this
when it opens the store, since it may be run every few minutes, and to look for it took
a tenth of a second of the processor in a store with 200,000 files.

The schema has a version, and a store made by older code is brought up to date
when it is opened, a step at a time, each in a transaction of its own. Version 2
added the indexes on revision; version 3 the handle, the DID document and the
two blob tables, and its upgrade reads every record once to find the blobs it
refers to; version 4 the signing key and the event log; version 5 when each blob
came; version 6 what signing in needs; version 7 the key each app password's
access tokens carry; version 8 whether an account is active; version 9 which
session a refresh token belongs to; version 10 the power state; version 11 what
[OAuth](oauth.md) needs, which is three tables and nothing in the others;
version 12 the last three in the table, which is all that spaces need of the
rest of the store; version 13 two notes about the event log, now that [its
numbers have gaps](#the-numbers-of-events); version 14 a third, how many bytes
it has; version 15 the readings of the battery and the panel, which is two tables and
six columns in `power`; version 16 [the rows for an identity that is on its
way](#an-identity-on-its-way), which need no table but a program that knows them. A
store of a newer version, or with the tables of a part this program
does not know, is refused. An older program that has the store open while a
newer one brings it up to date goes on as it was, and a trigger on `blob` sees
to it that it removes no blob a space needs. Five on `event` keep the notes
about the log right. A program of version 12 still takes a gap between two
numbers for events that were trimmed, so a server left running tells its readers
that they missed something when they have not, and trims events that are not
three days old yet. Start the server anew once the program was replaced.

The tables for spaces have a version of their own, which is 1. A table or an
index can be added to them without a new one: a store that lacks it is given it
when it is opened, and an older program that does not know it opens the store
all the same.

Beside the store is one more file, `<store>.spare`, 16 MiB of nothing in
particular. It is room for a full disk. SQLite cannot take anything out of a
store without writing first, so an app that had filled the disk could not be
signed out: nor could anything else be ended until somebody had found something
to delete. `serve` fills the file up when it starts, if there is room. Whoever
runs one of the commands that end or take away something (`app-password revoke`,
`password`, `sessions revoke`, `deactivate`, `let-in --close`, `let-out --close`,
`wind-down`) on a full disk has it made shorter by 2 MiB by that command, which
then goes on, and does so again if that was not enough. It says how much is left,
also if it ends in an error. A door is closed so if nothing that was signed or
sent at it is on its way: what the directory says of that has to be kept first.
Nothing that an app or somebody at the door can ask for does this.

No app can write in the store before the command that gave the room up, but what the
command leaves of it is anybody's. So the next command gives up 2 MiB more, which is
enough for eight of them, and a server that is started again before there is room
leaves the file as it is. An upload that is on its way does not write in
the store, and may take some of the room first, and so may somebody who reads such
a large repo in a space as is told of below. `wind-down` needs the most, since
what is in the write-ahead log goes into the store's own file: with the log as large
as it was after posts of between 100 bytes and 900 KB, 16 MiB were enough with at
least 10 to spare. A file by that name that does not begin as this one does is
somebody's own, and is never written to or deleted.

`move-in` and `bring-posts` take in what another server sends, which can be more than
the disk has. Each has a file of the same size without a name while it does
that, and does not begin if there is no room for it. So when the disk is full it is they
that stop, and the others who live here have that room again.

What an app asks to be written on a full disk is refused with 503 and
`NotEnoughResources`, "This server has no room left on its disk.", and the log
says so too. The store is whole after that, and what was written before is still
served, but for one thing: a repo in a space with more than 1 MiB of records is
[put in a file first](spaces.md#what-is-bounded) when somebody asks for it whole,
and that is refused in the same way. Signing in is refused as well, since a session
is written down: with OAuth also with 503, and the code that it has for this,
`temporarily_unavailable`. All this
was tried on disks of 40 to 80 MB in memory, and on ones of 90 and 100 MB in a file,
with ext4: one app signed out while it uploaded and wrote, two apps signed out one
after the other while both wrote, and `wind-down` during four uploads, twenty times.
How a real one behaves that is full, such as an SD card, was not.

A store that nobody has open cannot be opened on a full disk, not even to be read,
since SQLite makes two files beside it for that. Commands that end something use the
room for it. Others say that the disk is full, and `serve` does as well. That comes
of a command that was run while the server was stopped: a server that is stopped or
killed leaves the two files.

## an identity on its way

Moving an account, or giving it new keys, takes an operation in the PLC
directory, and whoever sends one may never hear whether it came. So the store
keeps what is needed to go on, in rows of `secret` that are named after the DID.
There are none for most accounts most of the time. Each is a map in canonical
DRISL, and a field that a version of the program does not know stays in it.

| row | holds | goes |
| --- | --- | --- |
| `operation:<did>` | an operation, kept before it is sent, with what made it, whether the account was active and the chain that it followed | once the directory shows that it landed or never can |
| `known:<did>` | the newest chain that the store has seen of the DID, the rotation keys that it is to have, when somebody looked last, what was found of that chain, and the commit that the last import kept | with the account, when it is deleted |
| `next:<did>` | a signing key and a key for spaces that are not in use yet | when the DID names them, whoever had it do so |
| `still:<did>` | that no writes to the account are taken while a door out or `move-out` has it copied, with a place and an end for each | with what it was for |
| `door:<did>` | a door that the owner opened for a move: its terms, its end, and its pass and code as SHA-256 | when it is closed or over, or the account has left; one in also when `solarpds deactivate` ends the account here |
| `going:<did>` | that the account was deleted and not all of it is gone yet | when it is |
| `plc-rotation:<number>` | the store's own rotation keys from before the newest, which is `plc-rotation` | never |
| `served` | the address of the last server on this store and the PLC directory that it asks, for `wake` and `delete-account` | never |

What the directory said is acted on only in a transaction that finds all as it
was when the directory was asked: the same operation, the same door with the same
terms, the same key and status of the account, and no newer chain in `known:`. `Store::before`
gives what there is, and each such transaction takes that along with the
answer. If anything changed it does nothing and says so, and the directory is
asked again.

Of two answers for a DID the later one is told without a clock. If one is the
beginning of the other, it is the older. Where they part, the one whose
operation there was signed by the key that ranks higher is the newer, since only
such a key can undo. A `did:web` has a document and no operations, and of two
documents nobody can tell. So an answer about one counts only if nobody else has
read it since the question.

A DID names this server if it names the signing key that the account has here,
or the one in `next:`. The address is not asked: a server may get another name,
and only who has the key can write. So an account that is active takes no writes
as long as the newest chain in `known:` names another key, and takes them again
as soon as a newer one names its own.

While no writes to an account are taken, the store refuses in the transaction of
the write itself every change that an account which is not active may not make
either: to its repo, its preferences, its repos in spaces and the spaces it
keeps. It is read as ever, and relays are told nothing.

A door has an end, and so has what `move-out` keeps back. Both go by the latest time
that the store knows: the clock's, or that of the newest revision here if it is later. So
while an account here has a revision from the future, time stands still for them, and they
last until `--close`, or until `renew` has been run for that account. After `renew` an
end that was made by that time lies further away than any is made for, and counts as
over.

A program from before these rows does not look at them, and takes writes all the
same. It cannot open a store that has them, since the schema has version 16 at
least by then, but one that still has the store open goes on. So here too the
server is started anew once the program was replaced.

A row that does not read, as when a file is damaged or a later version of the
program wrote it, stops all that is done with its account. `--close --forget`
takes such a row away, and none that can be read.

## an account that is deleted

`solarpds delete-account` takes an account out of the store. It has to be one that is
not active, with no door open for it and nothing on its way.

One short transaction does what others can see. After it nobody is signed in to the
account, its keys, its handle, its document and the rows above are gone, its repo is
empty, and an `#account` event says that it was deleted. If it was the [owner of the
box](power.md#who-sees-them), there is none any more, and the command says so. The rest goes a little at a
time: transactions of a tenth of a second, with a pause between them for anybody else
who writes. A run can be cut off anywhere, and the same command goes on.

- **What there is to clear is read from the schema**: every table with a column `account`,
  and every table with a column `space` for the spaces that are the account's own. A
  table that comes later is cleared without anybody thinking of it.
  [A test](../crates/store/tests/delete.rs) reads the schema as well. It fails for a table
  that it has put nothing in, and looks for the account's number and its DID in every
  table, and for what it wrote in the file itself.
- **Rows go one by one, by their key.** Told to delete those that are among fifty others,
  SQLite reads the whole table each time.
- **The row in `account` stays**, with the status `deleted`. Its number would go to the
  next account otherwise, and with it whatever somebody still has by that number. For
  whoever asks for the account there is none. If the DID comes here again, what is
  left of the old one is cleared first, and it gets the same row and new keys.
- **The last event stays** as long as events do, since relays are told by it.
- **`secure_delete` is on meanwhile**, so what goes is written over in the file. That
  says nothing of a flash card, which writes elsewhere and keeps the old for as long as
  it likes, nor of any copy.
- **The file gets no smaller.** What is free in it is used again by whatever is written
  next.

What the account wrote in a space of somebody else's here goes with it. What others
wrote in a space of the account's own is their own, and stays with them.

## apps signed in with OAuth

What an app may do and how its tokens work is in [oauth.md](oauth.md). What
the store has to do with it:

- **One row for each app approved, and no tokens.** The row begins as the
  code the app is sent back with and becomes the session once the app has
  brought it. A token is made from the row's id and a count, with a key in
  `secret`, so there is none to keep. A refresh is one small update, in the
  same transaction as the decision to allow it.
- **The account password is 100 random bits**, made by the program and shown
  once, so a plain SHA-256 is kept, as for app passwords. It and app
  passwords have different shapes, and neither is taken for the other.
  Making a new one, or removing it, ends the account's sessions in the same
  transaction, unless `--keep-sessions` is given. Killed at 150 random
  moments, `solarpds password` left either the old password and all of its
  sessions or the new one and none.
- **Clearing happens when an app is approved**, and at no other time, since
  nothing here runs on a timer. Codes nobody brought go after ten minutes,
  challenges after a day, and sessions thirty days after they are over.
  Nothing is cleared while writes are closed, or by a clock more than thirty
  days past the newest thing written down. A clock ahead by less can clear
  no session that is not over by the right time too.
- **An account has 200 at the most**, codes included. Past that the ones
  that are over go first, then the longest unused.
- **They are not refused while writes are closed**, like the rest of signing
  in, and an account that is deactivated keeps its password and its apps.

Putting back an older copy of a store brings back the password and the apps of
its time, one signed out since among them. A new password ends them all. It
brings back the spaces of that time too, and who was in them. Both are among
the things to see to [after a copy is put
back](power.md#after-a-copy-is-put-back).

## one write

`Store::write` follows the plan's "one write" closely. In one transaction:
the tree nodes on the way to each changed key are read, the change is made
by the core and checked by running it backwards, the commit is signed with
the key the store holds, the new nodes and records go in and the replaced
ones come out, blob references follow their records, the account's head
moves, and the event is appended, carrying the commit, the new nodes, the
unchanged nodes that prove the change, and the new records. A record must
name its collection as its `$type`, and every blob it refers to must be
here with the type and size the record gives. A commit whose blocks would
come to more than 2,000,000 bytes, the firehose's limit, is refused. An
update to the record already there is left out, since a relay refuses an
update whose record is the one it replaces; if nothing is left, no commit
is made. If the store holds the account's DID document, the key it names
must be the key the store signs with, or the write is refused: a relay
would refuse the commit.

Up to 64 events older than three days are trimmed by each commit, so a
commit's cost stays bounded however long the log was left. Trimming takes
from the front only and stops at the first event young enough to keep, so
one number says all that is gone: that of the newest event trimmed. A reader
that had not come as far as that is told that it missed something, and nobody
else is. A board with no clock of its own starts from the time it last saved,
which can be days behind; events written then used to look days old and were
trimmed from the middle of the log.

Which clock was wrong, the one that stamped an event or the one reading it
now, cannot be told from the stamps alone. A run of events far ahead of
now is either real events seen by a clock that is behind now, or events
from a clock that was once ahead. Events are in the order they happened,
though, so once the first event after such a run is older than the log
keeps, the run is older still and goes. For a clock once ahead, that is
three days after it was put right; for a clock behind now, it is after
that clock has run three days on its own, when the run really is that old.
The look for the end of such a run stops after 1,024 events, so that a
commit's cost stays bounded, and a longer run is left to the count. The log
keeps at most 20,000 events whatever their times say, a few times what
three days of a busy account makes. How many there are is written down too, so
no commit has to count them.

And it keeps at most 256 MiB of them, which is counted in the same way. An event
is 5 KB as a rule, so this is more than twice what 20,000 of them have, and ten
times what 700 posts, likes and deletes a day come to in a week: a relay that was
away for three days finds what it missed. But one event may be 2 MB, and before there
was this bound an app that is let write could have the log keep 20,000 of those,
40 GB, though it deleted each record again. Such an app now pushes out what
others wrote, and a relay that was away meanwhile is told that it missed
something. One commit clears out up to 4 MiB for this, which is more than it can
add, and at most 1,024 events. The file does not get smaller for it: what is
free in it is used again.

After a commit, a server running on the same store is told through its
socket, `<store>.poke` ([server](server.md#the-firehose)).

The plan asks for one sync per commit. Counted with strace on x86-64: a
process making 207 commits made 237 syncs, one for each commit and the rest
for setting up SQLite's write-ahead log and folding it back into the database
now and then. A single `solarpds write` makes 5, since it sets up and folds
the log for one commit; a server writing all day pays that once. A command
that only reads makes none.

The signing key is kept in the store as it is, 33 bytes in the account's row.
Whoever can read the store file can sign as the account, which on the box is its
owner and root. The rotation key is in the store as well, in `secret`, made the
first time that an account here needs one, though the plan was to keep it off
the box. With it goes the say over the identity of every `did:plc` account that
was made here or has moved in. Only commands use it, but the server has the file
open that it is in. A recovery key, which is kept elsewhere and stands before it
in the list, can take back what is done with it for 72 hours. So a stolen box,
or a copy of its store, is not cut off by itself, and there is [something to
do](power.md#if-a-copy-or-the-card-is-lost).

How it is checked: 300 batches of random creates, updates, deletes and
updates to what is already there, against a plain map, every event decoded
and checked as a relay checks it with only the blocks it carries, and then
everything deleted down to the empty tree; refused writes leaving the
account and the log as they were; a diff after real writes; trimming, and
numbers not used again even when the newest event is gone; the log against a
plain list over some 2,000 events, with a clock that stands still, goes back,
is at 1970, a year ahead or past what a number can be, and with the log full;
and the command-line `write` killed with SIGKILL at a random moment 120 times,
each time leaving a whole repo, the tree's nodes and records and nothing else,
and a log whose commits chain to the head. Which of those kills landed inside the
transaction is not known; both outcomes, written and not written, happened
often. A killed process is not a power cut, which can also lose what the
disk had not yet written. That is left to SQLite's own testing until there
is hardware to cut the power of.

## the numbers of events

A relay remembers the number of the last event it read, and asks for what came
after it when it comes back. It remembers that for a host name, and knows
nothing of which store is behind the name. If each store counted from 1, the
events of a new one, or of a copy that was put back, would have numbers that the
relay has read already, and it would take nothing until they had caught up.

So an event's number is the time by the machine's clock, in microseconds since
1970, or one more than the last number if the clock is not past that. What is
written after a copy was put back has a higher number than anything from before,
as long as the clock is right. Numbers never go back in one store, whatever the
clock does. A clock past 2^53 - 1 microseconds, which is in the year 2255, is
not followed: JavaScript cannot tell larger numbers apart. A store from before
version 13 keeps the numbers it has, and the next event is numbered by the clock.
Once a relay has read one of those, going back to the older program and its store
cuts the relay off: that program counts on from the small numbers, and the relay
takes nothing from here until the newer one is back.

There are gaps between the numbers, then, and a gap says nothing. Two things
that used to be told from the numbers are written down: the number of the newest
event trimmed away, and how many events are kept. So is how many bytes these have.
They are three rows in
`sqlite_sequence`, where SQLite keeps the last number it gave out. Every new
event writes that page as it is, so they add none to a commit. Triggers keep
them, and `newest_event`, `next_events` and trimming read them. If the page is
damaged, the `.recover` of SQLite's own shell leaves them out. Opening the store
works out whichever of the four rows is missing from the events there are, and
writes nothing if none is.

It costs a commit no more to write. One new post in a repo of 20,000 wrote
164,794 bytes before and 161,835 after, and with an event trimmed as well
177,435 and 177,024: the mean of 2,000 commits on x86-64, with the write-ahead
log and what is folded back from it. The note of the bytes, which came later,
added nothing: 166,914 bytes with it and 166,916 without, of posts of another
size. It is a little less because an event's row used to go in empty and get its
frame after, and goes in once now. Nothing holds these numbers; they were
measured once.

What the server does with a cursor from another store is in
[server](server.md#the-firehose). Five things still go wrong. What Bluesky's relay
does in the first three was seen on 25 December 2026 with its code in [a closed
network](trying-it.md#what-was-tried-and-what-was-not):

- **A clock that was once far ahead**, and then a copy from before that, or a new
  store. The relay has read a number from the time the clock said, and comes back
  with it. It is turned away with `FutureCursor` until it is that time, and a line
  in the log says so. What is written here meanwhile never gets to it, not even
  once it reads again, since it goes on from the number it has. The way out is
  `solarpds number-past`, below.
- **A clock that was far ahead, and the same store since.** The numbers go on
  from the highest, but so do the revisions of the repos, and Bluesky's relay
  refuses a commit whose revision is more than five minutes ahead of its own
  clock. That is each post written while the clock was further ahead than that,
  and each one written since, until it is within five minutes of the last such
  revision. None of them is taken later. The way out is `solarpds renew`, below,
  which is for the public repo alone, and the server writes [nothing while it
  knows](server.md#a-clock-that-is-wrong) that its clock is ahead.
- **A clock that was a few minutes ahead**, and then a copy from before that. The
  relay reads on, but drops what an account commits, and says nothing, until the
  clock here is past the last revision it has of that account. Those posts do not
  get there later either.
- **What was written after the copy was made is gone here and stays elsewhere.**
  A post from then is still shown by whoever had read it, and an app cannot delete
  it, since it is not here. [There is another
  way](power.md#after-a-copy-is-put-back). A record deleted since is back here and
  stays gone there. Nothing here notices, and nothing puts it right by itself.
- **A clock that is behind when the first events are written** after a copy was
  put back gives them numbers that a relay may have read already, and it does not
  get those. `wake` refuses a clock that is behind the newest thing in the store,
  which in a copy is as old as the copy, so it does not notice. A relay that asks
  while the clock is still behind is turned away as above. See to the time first.

`solarpds number-past <store> <event>` has the next event numbered past that one:
it raises the last number given out, which is all that the server goes by. It may
run beside the server. The relay is then no longer ahead, and reads on from there
once it is asked again. What was written before the command has lower numbers and
stays here. The line in the log has the number, and so has `seq` in the relay's
own `getHostStatus`. Anybody can ask for the firehose with any number and have it
in the log, so only a relay that one has asked is a reason for this. Numbers never
go down again, and the next new store or older copy would then have the same
trouble with every relay. So the command changes nothing for a number that has
been passed already, and refuses 0, what is below it, and what is past 2^52, a
time in the year 2112. The event stream specification wants both: the error for a
number in the future, and a margin above all earlier numbers for a server that
lost them. The command was tried in the same closed network with the relay's code,
after three posts with the clock an hour ahead, for a copy and for a new store.
The two posts that were written before the command stayed here, and the four after
it got out, also past a lost connection and a restart of the server.

`solarpds renew <store> <did>` gives a public repo a revision by the clock
again, if the one it has is more than five minutes ahead of it. It is lower than
the one there was, which a revision otherwise never is. That can be done because
of what a relay remembers. Bluesky's, by its code, refuses a revision from the
future before it writes anything down, so the last it has of the account is from
when the clock was right, and the new one is later than that. A `#sync` event
tells it what the repo is now. What was written meanwhile gets the new revision
as well, so that whoever asks for what is new since an earlier one is given it.
The server says at its start if an account needs this. The command wants
`--trust-clock`, since a clock that is behind looks the same from here, and it
may run beside the server. It is refused as a write is while the account takes
none: what copies the account is closed first, with `let-out <store> <did>
--close`.

It was tried in the closed network, with the relay's code: two posts written
with the clock five years ahead and one after it was right again were refused,
the command was run, and the relay took the `#sync` and every post after it. The
three from before are only told of by that `#sync`. Whoever reads the relay has
to fetch the repo to have them, as the specification says; whether Bluesky's
AppView does is not known here. And whoever took the revisions from the future
all the same, which a reader without such a rule may, takes nothing from this
account until that time has come. No reader is known here to do so.

There is no such way back for what was written in a [space](spaces.md) while the
clock was ahead. It keeps its revision, and what is written in the same repo after
it goes on from there: `solarpds spaces renew` gives it the next one after that, and
is for something else. Until that time has come, a server that runs this program
refuses word of it for a space that it is the host of, and after a week [is told no
more](spaces.md#while-another-server-is-away) until something else is written there.
And `wake` opens writes only [with `--trust-clock`](power.md#the-commands). The
server says at its start if there is something of the kind.

## how an import works

A repo arrives as a CAR file: a commit, tree nodes and records, in any order,
possibly with blocks that belong to nothing. Until the tree has been walked
from the commit, nothing says which block is a node, which is a record, or
what path a record sits at.

1. **Park every block.** The input is read in 64 KiB pieces. Each block is
   checked against its hash and written to a scratch database next to the
   store. The scratch file has no journal, so this is one cheap write per
   block, and it is a file, so a large repo costs disk and not memory.
2. **Check the commit.** It must decode strictly, and its revision must leave
   room for a later one. If the caller gave a DID, a signing key or a latest
   allowed revision, each is checked.
3. **Walk the tree, with the store left alone.** The strict walk from the core
   reads nodes from the scratch file. For each key the path must be valid, the
   record must be there, and the record must be canonical DRISL and a map. Which
   blocks are nodes, which record is at which path and which blobs it names are
   written down in the scratch file too, in the order of the tables they are for.
4. **Put it in its place, in one transaction.** Only now is the write lock taken.
   What the store has of the account is read, and so is whether the repo may take
   the place of one that is here. Then each table is filled by one statement, in
   the order of its key, so that each page is written once.
5. **Commit, and throw the scratch file away.** Blocks the walk never reached
   are dropped with it.

If any check fails, nothing was written, or the transaction is rolled back, and the
store is exactly as it was. An import cut short by a power failure leaves a scratch
file, which is removed the next time the store is opened.

Others who write have to wait for the fourth step alone. With 100,000 made-up records,
17 MB, another writer waited 0.9 s for it on an x86-64 machine on 26 December 2026,
and 1.6 s while the walk was inside the transaction. With 400,000, 70 MB, it was
some 2.5 s of the 9 that the import took. A board may take longer than the five
seconds that a writer waits by itself.

There are three ways in. `import_repo` takes no account that is here already.
`replace_repo` is for `move-in`, which has compared the two repos before.
`bring_repo` is for a tool that [brings one over the
network](identity.md#an-account-that-a-tool-brings), where nobody has:

- The door that it comes through has to be open in the transaction that puts the
  repo in its place, not only before.
- Every record that is here has to be in the one that comes, the same. If not, it is
  refused with how many are not and the path of the first, unless the owner opened
  the door with `--replace-posts`.
- That is not asked if the repo here is as an earlier import left it, the account was
  not active since, and what comes is no older. Nobody writes to an account that is
  not active, so nothing in it is from here, and a post that was deleted at the old
  server between two tries stops nobody.
- Nor is it asked if `move-out` took the repo, just as it is here, to the server that
  the DID names now, that server said that it has it, and what comes is no older.
  Whoever comes home from there has deleted or changed what is missing, and nothing is
  only here. How many records go like that is in the log, as a server that was put back
  to a copy has lost them without anybody's wish. Of a repo that a tool took away
  through a door that is not known, so then it is asked. If the DID names the account's
  key here already, this store was put back to a copy from while the account was away,
  and that it went to any server is enough: whoever brought it home was asked then, [but
  for one case](identity.md#not-done).

The commit is kept as it came, signed by whoever signed it. That is right for
serving a copy of a repo. When an account is made active here, a commit that is
not signed with this store's key for it is signed anew with that: see
[identity](identity.md#account-status).

Three limits keep a hostile file from costing more than its size:

- **A block is at most 2 MiB**, refused from its length prefix before any of
  it is buffered.
- **A tree node holds at most 256 keys.** A key lands on a higher layer one
  time in four, so an honest repo meets this with probability about 1 in
  10^32; the widest real node seen has 41. Without it, one node could claim
  tens of thousands of keys and need tens of megabytes once decoded.
- **What is stored may not pass twice what was sent**, plus a megabyte.
  Records are stored once per path, so a small file that names one large
  record at thousands of paths would otherwise fill the disk.

## how it is checked

- **Round trips on made-up repos.** A repo goes in and comes out with the
  same commit and exactly the same set of blocks, and going round a second
  time changes nothing.
- **Block order does not matter.** Shuffled, with duplicates, with stray
  blocks: the same repo is stored, and the strays do not come back out.
- **A refused import leaves nothing.** A changed block, a missing record, a
  missing node, a missing commit, a truncated file, a root that is not a
  commit, the wrong account, the wrong key, a revision too far ahead, a bad
  path, a record that is not canonical or not a map, a tree that breaks a
  structural rule. After each one the store has no rows and no scratch file,
  and a good import still works afterwards.
- **Two accounts with the same contents.** Every node and record is identical
  between them. Both are stored and both export correctly, which is the case
  that requires the account in the key of `node`.
- **The streaming reader agrees with the in-memory one.** However the input
  is cut, the same blocks come out, and on 30,000 corrupted files the two
  readers accept and refuse the same ones.
- **Seven real repos.** Each was imported with its DID and signing key
  checked, exported, and the export put through `repocheck`. All seven come
  back as the same repo: same commit, same records, nothing left over.
- **The command as a program.** A failed export leaves an existing file
  untouched, a mistyped store path is an error and not a new store, and a
  repo dated in the future has to be asked for.

## what it costs

From `tools/measure-store.py` on the seven real exports, on an x86-64 Linux
container. Peak memory is the whole process as the kernel counted it: our
code, SQLite and its cache, the C library.

| export from | records | file | import peak | written during import | store size | export peak |
| --- | --- | --- | --- | --- | --- | --- |
| atproto.com | 1,906 | 0.8 MiB | 6.8 MiB | 4.7 MiB | 1.5 MiB | 4.5 MiB |
| blacksky.app | 4,357 | 2.2 MiB | 8.0 MiB | 9.5 MiB | 3.1 MiB | 5.8 MiB |
| bsky.app | 13,040 | 4.7 MiB | 7.9 MiB | 20.6 MiB | 7.0 MiB | 5.7 MiB |
| monolith.chadtmiller.com | 27,659 | 21.4 MiB | 8.5 MiB | 97.5 MiB | 33.5 MiB | 6.1 MiB |
| pds.futur.blue | 114,218 | 40.3 MiB | 8.3 MiB | 166.7 MiB | 56.6 MiB | 5.9 MiB |
| cocoon.hailey.at | 180,594 | 65.0 MiB | 8.6 MiB | 268.9 MiB | 91.0 MiB | 6.1 MiB |
| pfrazee.com | 220,262 | 80.6 MiB | 8.1 MiB | 346.3 MiB | 111.9 MiB | 5.6 MiB |

**Memory is flat.** A hundred times the data took at most a quarter more
memory to import, and export stays between 4.5 and 6.1 MiB whatever the
size. The
build plan's target is a 64 MiB peak for the heaviest job. On this platform
the heaviest honest job so far peaks under 9, and the hostile files a
reviewer built to break that are now refused at 11 to 16. The Pi will give
different numbers, and SQLite's cache is set to 2 MiB here, which is a
setting and not a law. It can now be changed, and at 64 KiB the same import
needs under half a megabyte of heap: the table is in
[targets.md](targets.md#what-has-to-fit-in-ram).

**Disk is not cheap.** Two numbers in that table are worse than hoped:

- *The store is 1.4 to 1.6 times the size of the export*, and 1.8 for the
  smallest. For the largest repo, SQLite's own accounting says where it
  goes. The record table is 81.6 MiB for 53.6 MiB of records: each row
  carries 83 bytes of collection name, record key, CID, revision and row
  header, on records that average 243 bytes, and 12% of its pages are
  unused. The node table is 30.2 MiB for 16.9 MiB of nodes, with a third of
  its pages unused, because rows keyed by a hash land all over the table.
- *An import writes about 4.3 times the size of the export*, and since 26 December
  2026, when what the repo is made of went to the scratch file as well, a tenth more:
  5.2 times where it was 4.7, with the made-up repo of `tools/budget.py`. Once into the
  scratch file, once into the write-ahead log, once more when the log is
  folded into the database, and the database is larger than the export to
  begin with. For the largest repo that is 346 MiB sent to storage. On an SD
  card this is the number that decides how long an import takes and what it
  wears.

Neither is a correctness problem, and an import is a rare, heavy job that the
plan already says should wait for spare power. Both have ceilings in
`budgets.toml` so they cannot get worse unnoticed, and the ways to bring them
down are listed below.

**Time,** for orientation only: the largest import took 4.6 seconds here and
its export 0.3.

## what building it turned up

- **Measuring memory from outside gave the wrong answer.** The first version
  of the measuring script asked the kernel for each command's peak memory
  after it exited. Every run came back as 13.9 MiB, from the smallest repo to
  the largest. That figure was the script's own memory at the moment it
  started the command, which the kernel counts towards the child. The
  `solarpds` command now reads its own peak from the kernel as it exits, when
  asked to.
- **Insert order matters more than insert count.** Records are inserted in
  key order because the tree walk yields them that way. Inserting them in the
  order they arrive would scatter writes across the table, and with a 2 MiB
  cache the same pages would be written to the log many times over.
- **SQLite's statement cache is worth its two crates.** Without it every
  lookup of a tree node would parse its SQL again. With it, storage brings
  the dependency count from 27 to 36. Spaces added none.
- **Real records do not all have a `$type`.** The data model says every
  record has one. Of 180,594 records in one long-lived repo, 40 have none,
  written by apps through a server that did not insist. Across all seven
  repos every record is a map, and three have a `$type` that is not their
  collection. So an import requires a map and takes the rest as it finds it.
  This was measured before the rule was written; the first version of the
  rule would have refused a real repo.

## what a second review found

A second AI agent was asked to find bugs in the store without being shown
the first one's conclusions. It confirmed that an import is atomic: it
killed the process at 19 points through an 80 MiB import, filled the disk,
and made the reader panic, and each time the store was either untouched or
complete. It also found about a dozen real faults. Each is fixed and has a
test, apart from two left as they are on purpose and described at the end,
and its own hostile files are now refused.

- **Memory was not bounded for hostile input.** A chain of fat tree nodes
  took 392 MiB on an 18.9 MB file, and 517 MiB on a 25 MB one. The limit of
  256 keys per node is the fix; the same files are now refused at 14 to
  16 MiB.
- **Disk was not bounded either.** One 1 MB record named at 2,000 paths
  turned a 1.2 MB file into a 2.0 GB store. The limit on stored bytes is the
  fix.
- **`solarpds export` could destroy files.** It emptied its output file
  before checking the account existed, and with its arguments swapped it
  emptied the store. It now writes beside the target and moves the result
  into place, and only `import` may create a store.
- **Opening changed files that were not stores.** It switched somebody
  else's database to write-ahead mode before noticing it was not ours, and
  deleted a neighbouring file with the scratch file's name. Now nothing is
  changed until the file is known to be a store.
- **An import could report failure after succeeding.** A count taken after
  the commit could fail for lack of temporary space. Nothing can fail after
  the commit now.
- **Paging through a collection read it from the start each time.** A page
  at the far end of 172,953 records took 21 ms where the first took 24
  microseconds. Each page is now a direct lookup, and a test checks the
  query plan.
- **Two processes did not get along.** A second import into the same store
  failed the moment it tried to write, and two processes creating the same
  new store raced. Writes now take their lock up front and wait their turn.
- **Smaller ones:** a commit named by a raw link, a signature of any length
  when no key was given, records that were not maps, the very last possible
  revision, a store path that looks like a URL, a read interrupted part way.

Two things it raised are left as they are, on purpose. A record may be named
by a raw link, because the spec asks implementations to keep what they find
there. And a record without a `$type` is accepted, for the reason given above.

## what is not done, and what is not known

- **Writes have not met an SD card.** Each commit is one transaction and
  one sync. What that costs on a card, in time and wear, is not known.
- **Blobs come in by hand after an import.** A CAR file does not carry them, so
  an import knows which blobs its records need and holds none. `solarpds blobs`
  takes them in from files. Only [`move-in`](identity.md#moving-in-and-out)
  fetches them from the account's old server.
- **An unused blob's hour is by the clock.** A blob taken in while the clock
  was days behind, and not yet used when the clock is put right, is removed
  at the next opening. Taking it in again puts it back.
- **Scratch files and locks.** On a file system where a lock cannot be
  taken, a scratch file left behind is never removed, rather than risk
  removing one in use. Not tried.
- **No limit on how large a repo may be.** Each block is limited and each
  node is limited, but a file of a great many valid records is taken in full.
  A quota belongs with the server.
- **Nothing on an SD card.** How long a sync takes there, and what 346 MiB of
  writes costs in time and wear, is unknown until the hardware is on the
  bench.
- **Ways to use less disk, none tried.** Importing into an empty store could
  skip the log entirely, which is the common case for a box with one
  account. Storing each collection name once, and working out a record's CID
  from its bytes when asked, would take about 50 of the 83 bytes off each
  record row. Rebuilding the node table in key order after an import would
  fill its pages.
- **SQLite's grammar is whole.** Full-text search, JSON and other parts the
  store never uses are [left out](targets.md#arm-linux). The ones that need
  its grammar made again are not.
- **One connection.** The plan calls for a second, read-only connection so a
  long export never holds up a write. It does not with one either, since it is
  read a piece at a time, and [it goes on past the
  writes](server.md#an-export-while-the-account-writes) in between: what they take
  out is set aside for it, up to 128 KiB. A snapshot held for hours by a slow reader
  would keep the write-ahead log from starting again all that time.
- **Cleaning up after a crash leans on Unix.** Opening a store removes scratch
  files left by imports that were cut short, which are those called
  `<store>.import-<process>-<n>`, `<store>.import-<16 hexadecimal digits>` and,
  from the first versions, `<store>.import`.
  If another process is importing at that moment, its scratch file loses its
  name too. On Linux that does no harm, since an open file stays usable. It
  would on Windows.
- **The sequence floor.** The plan asks that event numbers never go back, even
  after a restore from backup, and has a command raise them. [The clock does
  it](#the-numbers-of-events), and the two commands there are, `number-past` and
  `renew`, are only for a clock that was once ahead. Revisions of the public
  repo go by the clock as well, and those of repos in spaces have [a
  command](spaces.md#after-a-copy-was-put-back). Bluesky's relay code, tried in
  [a closed network](trying-it.md#what-was-tried-and-what-was-not) with an
  account put back from a copy, takes the first commit, and writes a warning in
  its log that it does not follow the last one it had.
- **A clock once far ahead makes OAuth's time jump.** Ages are judged by the
  later of the clock and the newest commit or event. One made with the clock
  a year ahead ends every session approved before it, and those apps have to
  sign in again.
- **Not read by a person.** Every review was by an AI agent, and the counts in
  their reports are their own claims. The review of writes and the firehose is
  in [server.md](server.md#what-a-review-of-writes-and-the-firehose-found).

## running it

```sh
cargo build --release -p solarpds
target/release/solarpds import store.db repo.car --did <did> --key <publicKeyMultibase>
target/release/solarpds accounts store.db
target/release/solarpds record store.db <did> app.bsky.actor.profile self
target/release/solarpds identity store.db did-document.json
target/release/solarpds create-account store.db <did>
target/release/solarpds write store.db <did> create app.bsky.feed.post post.json
target/release/solarpds blobs store.db <did> blobs/*
target/release/solarpds blobs store.db <did> picture.jpg   # before the post that shows it
target/release/solarpds export store.db <did> out.car
```

To measure:

```sh
tools/measure-store.py repo.car <publicKeyMultibase>
```
