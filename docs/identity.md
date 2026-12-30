# identity

What to type to move an account, or to have one back, is under [moving an account, and
having one back](moving.md). This page has how it works.

> **Status, 26 December 2026.** Step 5 of the [build plan](build-plan.md)
> has met its check on this machine: an account that is in two
> [spaces](spaces.md) moved from the reference PDS to Solar PDS and back, with
> the reference PLC directory between them (`tools/compare-moving.sh`). Since then
> an account can go from one Solar PDS to another, tools of others can bring one here
> and take one away, and what a DID says can be changed, or had back, at the machine.
> None of it has met the real PLC directory or a real PDS over the internet.

## what a did:plc is

Almost every atproto account is a `did:plc`. The PLC directory,
`plc.directory`, keeps each one as a chain of signed operations. The first,
the genesis operation, names the DID: `did:plc:` and the first 24 letters of
the lowercase base32 SHA-256 of its DRISL encoding, signature included.
Each later operation names the one before by its CID and is signed by one of
the rotation keys the one before lists, the most powerful first. An
operation says the DID's rotation keys, its other keys (`atproto` signs its
repo, and `atproto_kem` is [for spaces](#the-key-for-spaces)), its other
names (`at://` and its handle, first) and its services
(`atproto_pds` is where it is hosted). A tombstone ends the chain.

This is what moving an account between servers comes down to: an operation
that names the new server and the account's new keys there, signed by a
rotation key.

## what is built

[`crates/repo/src/plc.rs`](../crates/repo/src/plc.rs), in the core, so that
it needs no operating system:

| | |
| --- | --- |
| `State` and `State::operation` | what a DID is, and the unsigned operation that makes it so, after a given CID or as a genesis |
| `sign`, `tombstone` | a signature over an operation's DRISL encoding, without `sig`, with any key the core can sign with; a tombstone after a given CID |
| `did_for_genesis`, `cid` | the DID a genesis operation makes; the CID the next operation names |
| `check_log` | a chain as the directory gives it at `/<did>/log`: the first hashes to the DID and names no `prev`, each later one names the one before and is signed by one of its rotation keys, nothing follows a tombstone. It also reads the legacy `create` form some early DIDs began with, as the reference reads it |
| `document` | the DID document a state describes, as the directory serves it |

`check_log` checks a chain and does not judge between rival operations. The
directory does that: a rotation key higher in the list may undo an
operation signed by a lower one within 72 hours, and the directory's log
leaves out what was undone. A chain taken from it is the one that stands.

Signatures must be low-S, as atproto requires and the reference's library
requires for these.

The store keeps one rotation key for all its accounts, made the first time it is
needed, as the reference PDS keeps one for the whole server
(`Store::plc_rotation_key`); it is never given out of a store whose files others can
read. The store can make a new one, and then keeps those from before as well, since a
DID may still list one of them.
[`crates/server/src/plc_directory.rs`](../crates/server/src/plc_directory.rs) asks the
directory for a DID's operations and checks them whole before believing them, and
sends it new ones. [`crates/server/src/identity.rs`](../crates/server/src/identity.rs)
and the files under [`identity/`](../crates/server/src/identity) have what is done
with that: whether a DID names this server and this store's key, what its next
operation is to be, and what is done with that one until it is known what became of
it, which is [below](#an-operation-on-its-way). The commands and the server share it,
so it prints nothing: whoever asks says where its words go and how it waits.

The command line:

```text
solarpds create-account <store> --handle <handle> --hostname <name> [--plc <url>]
                        [--recovery-key <did:key>]... [--any-handle]
solarpds create-account <store> --forget <did>
solarpds create-account <store> <did> [--key <key-file>] [--spaces-key <key-file>]
solarpds activate <store> <did> [--without-asking] [--plc <url>]
solarpds announce <store> <did> [--plc <url>]
solarpds deactivate <store> <did>
solarpds delete-account <store> <did> [--still-named-here] [--forget] [--yes] [--plc <url>]
solarpds spaces on <store> <did> [--plc <url>]
solarpds plc check <did> <log.json|->
solarpds plc genesis <key-file> --handle <handle> --pds <url>
                     [--signing-key <did:key>] [--rotation-key <did:key>]...
                     [--spaces-key <key-file>]
solarpds plc key <key-file>
solarpds plc look <store> [<did>] [--plc <url>]
solarpds plc change <store> [<did>] [--hostname <name>] [--handle <handle>]
                    [--recovery-key <did:key>]... [--drop-key <did:key>]...
                    [--new-keys [--send | --no-copy]] [--without-recovery-key]
                    [--key <key-file>] [--yes] [--plc <url>]
solarpds plc change <store> [<did>] --close [--forget] [--key <key-file>] [--plc <url>]
solarpds recover <store> <did> --hostname <name> [--key <key-file>] [--handle <handle>]
                 [--repo <file.car>] [--empty-repo] [--blobs <folder>]
                 [--recovery-key <did:key>]... [--yes] [--plc <url>]
```

What nobody could take back is shown first and takes a yes: that an account is deleted,
that one leaves with no key of its owner's above the store's, that a key goes that ranks
above the one that signs, that an account begins without a repo. `--yes` gives it
beforehand, for a script.

`create-account` with a handle and this server's host name makes an account
with a new `did:plc`. Its first operation names the handle, the server at
`https://<hostname>`, a new key for the repo, which is not the rotation key,
and another for spaces; lists any `--recovery-key`s, the owner's own, ahead of
the store's rotation key, which signs it; and goes to the directory, `--plc`
or `https://plc.directory`. The account is made only once the directory gives
the operation back and it checks. With a recovery key, the owner can take the
account back from this server without it; with none, only the store's key can
move it. What keeps this safe to stop and to run again is under
[a new DID](#a-new-did).

Given a DID instead, `create-account` makes an account for one that is there
already or that somebody else will publish, such as a `did:web`. It makes both
keys, or takes them from files, and prints the public half of each, which the
DID document has to name.

`plc check` checks a DID's chain from a file or standard input and prints
the document. With network access to the directory,
`curl https://plc.directory/<did>/log | solarpds plc check <did> -` checks a
DID's whole history before its document is believed. `plc genesis` makes a
new DID's first operation and prints the DID and the operation; it sends
nothing. With `--spaces-key` it names a key for spaces as well. The file is
made if it is not there, readable by its owner alone, and is then the one to
give to `create-account`. Without it the operation names none, and the
command says so.

## an operation on its way

Whoever sends an operation to the directory may never hear whether it came. So
one that moves an account, or changes what its DID says, is kept in the
[store](store.md#an-identity-on-its-way) before it is sent, and stays there until
the directory's own operations show what became of it. `Settling` does this, for
the commands and for the server: `move-in` and `move-out`, `let-in` and `let-out`,
`plc change`, `recover`, `activate`, `announce` and `spaces on` go by it.

- **What is here is read first, then the directory is asked, and then the store
  does what follows if nothing has changed since.** If something has, it is all
  asked anew, three times at most. Nothing is held while the directory is asked,
  so a server goes on answering. A server uses an answer again for a minute where
  others can have it ask, unless something was sent since or a tool brings an operation:
  the old server signs that on what the directory says just then.
- **An answer to the sending is not what became of it.** The DID is read back, five
  times within some seconds, and only its operations count. A yes, a no that comes to an
  operation sent twice, and silence are all the same.
- **What is sent again is the same bytes.** They can land once at the most.
- **A no is final in one case**: the first sending of a change of handle or the
  like, which names no new key and is not shown by the directory after that.
  Should it come after all, a handle is another than was thought. There is one
  exception: if a key below ours changed the DID in between, and the account was
  given new keys after that, all of it is undone, and `recover` has the DID back.
  After a no to an operation that has the account leave, it is taken back.
- **Taking back** sends another operation in its place. It follows the same one and is
  signed by the same key, so the directory can take only one of the two. It says what the
  DID said before, or what it says now if somebody else changed it since and its keys are
  what they were. Then it is said what that is, and that it stays. Of other keys nobody
  here knows whose they are: those go, and it is said that this undoes what was done with
  the DID meanwhile. Once the directory shows it, the first can never land, and the account
  is as it was. An operation that has the account arrive is somebody else's to send, so it
  is only let go of. Nor does anything have to be sent if the owner says with
  `--close --forget` that it is to go: whoever has it can still send it then.
- **One that is overtaken** by an operation of a lower key can still undo it for 72
  hours. How long ago an operation came is only asked then, with `/log/audit`, and
  told by the clock of the directory's own answer. An hour more is waited.

A look compares what the DID says with what is here and writes down the first of these
that is so: the DID names this server, which has no key for the account; it was ended;
it names another key while the account is active, which stops its writes; it names
this server, and the account is not active; it was changed by an operation that this
store knows nothing of, and whether that gave it other rotation keys. That it names this
server by another address comes last, and is said beside such a change too. An account
that has just come here is not told of one: a tool or its old server sent the operation,
as was wanted. A command that reads the DID before the look does writes such a change
down in its place, since what it has read is known from then on. It stays until the DID
changes again. Of an account that was deleted here it is only asked whether its DID names
this server. Who looks, and when, is under
[looking at the identities](server.md#looking-at-the-identities).

`crates/server/tests/identity_trails.rs` runs all of this in random orders: the
commands one after the other and one inside another, cut off anywhere, with
answers that are late, lost or come twice, while other people with keys to the DID do
what they like. After each step what was said has to be so, and at the end the
owner has to get out of whatever is left.

## changing a DID at the machine, and having it back

Who may change a DID is a list of five rotation keys at the most. The highest is
the first. A key can undo what a lower one did, for 72 hours, and nobody can undo
what the first did. So the store's own key stands last, below those that the owner
keeps somewhere else, and each command here is made so that it stays that way.

`plc change` takes the DID as it is by then and changes in it only what was asked for.
A recovery key that is given goes above the store's and below the owner's others. Nothing
is sent for any account before all is found to be possible for each: of several, half
would be at another address. It refuses to leave an account with no key above the
store's, and to sign with a key that ranks below the store's, since whoever has the
store could undo that. If a key goes that ranks above the one that signs, whoever has it
can undo that too, so it asks for a yes first, and names the way round it: to sign with
that very key.

That alone is not enough. A key can undo what a lower one signed within the 72 hours, and
with it all that came after, so also the change that took it out. So a change by which a
key goes that could do that need not follow the last operation. Of those that its own key
can follow it takes the one after which the key that goes can do something for the shortest
time, and next those that went earlier. It says all that the DID says by then, and so undoes
only the signatures of the lower keys. Nobody can get behind it after that but by a key that
ranks above the one that signed. Where there is one, or the first of these operations is
within an hour of the 72, the run says who can still undo it and for how long, and so does
`plc look` of each operation. If the directory does not say when the operations came, such
a change is not sent: the key that goes signs its own end only once, and there is no second
try. A run that was cut off goes on after the operation that the first one followed, whatever
somebody with a lower key has done since. Before `--hostname` it asks the new address whether
this very server answers there and has the account.

**New keys** are for a store that somebody else may have a copy of. With `--new-keys`
the store gets another rotation key and each account another signing key and another
one for spaces. They wait in `next:` and nothing is sent, so that a copy of the store can
be made that has them. Another run without `--send` makes no others while they wait, and
says that whoever has a copy from since then has them too. `--send` has the DID name them.
The secrets that a server signs its sessions with go right before that, so that a run that
is cut off leaves none of the old ones. Whoever has the old store can sign nothing after
that. Until then it is a race, and if they were first it is for `recover`.

`recover` is for an account that its DID does not have here, or that somebody else has
given other rotation keys. It asks nobody but the directory. What it does, in order:

1. It finds the operation to follow: the last one that lists the key which is given, or a
   key of the store's, and whose later ones that key can still undo. Those are read from
   the directory's `/log/audit`, with their age by the directory's own clock. If the owner
   did something in between with a key as high, that stays. If the key can undo nothing and
   is not listed any more, it says why, and which keys still count. If the directory does
   not say when an operation came, it says that, and not that it is too late.
2. It shows what is undone, who did it with which key and who could undo this. It asks for
   a yes if a rotation key goes that may be the owner's: any but this store's and, where
   none of those is listed, the last one, which is the old server's. It asks as well if the
   DID still names the key here and only the rotation keys are others than the store knew,
   or than they were when the key that is given was the highest: then the owner may have
   done it. A look may have seen all of that since, and does not count there. And it asks
   where the account is to begin without a repo.
3. If something was signed with one of the store's own keys and not here, somebody has a
   copy of the store. That is whatever is undone, and whatever came after all was last well,
   if the account is still active: this store makes one inactive before it signs that it
   leaves. All was well while the DID named the key here and had the rotation keys that the
   store knows it is to have, all of them and no others, in that order, whatever a look has
   seen since. If the store knows of none, it was well while there was none but this store's
   and those that are given. The store gets another rotation key and other secrets, and the
   account new keys, all in the one operation. Keys that waited for `--new-keys --send`,
   of this account or another, are let go of: they are in every copy made since. Only those
   stay that an operation on its way names, since that may land, and then it is said how the
   account comes by others.
4. The repo comes from a file. It has to be this account's, signed by a key that the DID has
   named, and no older than what is here. Its pictures come from a folder, which may be a
   copy of the one beside a store.
5. The operation goes as every other. The account is active once the directory shows it.

On a machine that has no store yet it makes one, if it was given a key. If there is
nothing to recover, it says so, and whether the last operation was signed with the store's
own key and not known here. Then `plc change --new-keys` is what is needed.

`plc change` asks for a yes too while somebody else's change of the DID has not been seen
to: what it sends goes on top of that, and the word of it ends there. If the rotation keys
are others, they are named. An owner who has put one there with another tool gives that very
one with `--recovery-key`: nothing has to be sent, and with the yes the keys are taken to be
right. Whatever else the DID names, such as the service and the key of a labeler, is shown
with the change and by `plc look`: whoever has those can act for the account, and a former
server can have put them there. If somebody else changes the DID after the question and
before the operation is made, the run stops and says so, and the next one asks. So does
`move-out`. New keys go all the same where the rotation keys are what they were, being the
answer to it.

For a `did:web` it prints the document that its owner has to publish, and goes on once
that is there.

`activate` asks the directory too. An account is made active only if its DID names the key
that it has here and lists one of the store's, and if a repo has come for it.
`--without-asking` goes by the document in the store, for a machine without a network.

### another handle from the page

Whoever has the account password can give a `did:plc` another handle at
[`/account/settings`](oauth.md#settings). The operation is made and sent as `plc change
--handle` makes and sends it, and either goes on with what the other has begun. The page
asks nobody anything, so it refuses where the command would ask:

- The handle does not lead to this DID yet, by DNS or by its own website. One below the
  server's name need not, since the server answers for it.
- Another account here has it, or has asked for it and the directory has not taken that yet.
- Somebody else changed the DID since this server last did or saw it. A new handle would go on
  top of that, and nothing would tell of it afterwards.
- Somebody else changed the DID by a key that ranks below this server's, while an earlier
  change from here was still on its way. To send that again would undo theirs.
- An operation of another command, such as `spaces on`, is on its way to the directory.
- The store has no rotation key that the DID names, or the DID names another server.

The page says which it is. If somebody else changed the DID, it also says how the command is
typed. For a handle that leads nowhere yet it says which record is missing, where the command
prints that and goes on.

If the directory cannot be read, or says no to the operation when it is first sent, nothing is
changed and nothing is kept, and the page says why. If its answer is lost, or it does not show
the operation yet, or says no to one that was sent before, the page says that it is not done
yet. The operation is then kept, and pressing the same button again goes on with it. Another
handle, or switching the account on, goes on with that one first, and is refused as long as it
is on its way. So is the same handle for another account here. The log names the account and the
command that takes it back.

## a new DID

A DID that the directory has taken is public for good, and without its keys it
is of no use to anybody. So `create-account --handle` keeps everything the
account needs before it sends anything: the DID, its signed first operation, the
key for the repo, the key for spaces, the handle, the host name and the
directory. They are in the store's `secret` table, on the disk, and go in the
moment that the account is made, in the same transaction.

Whenever a run is stopped, the very same command goes on with it:

- It asks the directory for the DID. If the directory has it, the account is made
  and nothing is sent. If not, the same operation is sent again.
- There is never a second DID for a handle that has one begun, also with several
  runs at once. Only `--forget` while a run is at work can lead to two, if another
  is begun before that run puts its own back. Then the command does nothing, and
  names both with the way to give each up.
- After sending, the directory is asked up to five times over about eight
  seconds, and longer if it does not answer, since it may show a new DID a little
  late. A 404 and no answer at all count alike. After that the command stops, says
  what is public and that nothing is lost, and is to be run again. The moves wait
  for the directory in the same way, with half a minute for each answer where this
  has ten seconds.
- If the operation did not go out, as where there is no line, then nothing was
  published. What was kept is forgotten, and a command that is put right starts
  afresh. Only the run that began it does that, and only if no other run went on
  with it meanwhile.
- If the directory refused the operation, what was kept stays. Something in
  between may have sent it twice, and then the first of the two was taken. The
  command prints the way to go on with it and the way to give it up.
- With another host name, directory or recovery key than the first time, the
  command does nothing and says what is begun, with the command that goes on with
  it and the one that gives it up. Two handles can each have one begun, and each
  run names the others.
- Once the account is here, the command says so and makes nothing. It ends with an
  error then, as nothing was made.

`create-account <store> --forget <did>` gives up one that was begun. Its keys are
deleted. If the directory has the DID, it goes on saying that the DID is at this
server, where nothing answers for it. Like the rest, this is refused while
[writes are closed](power.md). A run that has sent the operation, and ends without
having made the account, puts back what was given up meanwhile and says so: the
DID may be public, and nobody else has its keys. It does so while writes are
closed as well. If other users can read the store's files by then, it does not,
and says that the keys are gone. If nothing went out, the run that began it puts
nothing back. A later one that could not send it does, as the one before may have.

As long as a DID is begun, nothing else makes an account of it here:
`create-account <store> <did>`, `import` and `move-in` refuse it, since the
account would have another key than the one the directory names. If what is kept
of one does not read, as in a damaged store, that one alone cannot be gone on
with. Each run names it, and `--forget` takes it away.

Before a new DID is made, the command looks whom the handle leads to now, as other
servers do: in the DNS TXT records of `_atproto.<handle>`, and then at
`https://<handle>/.well-known/atproto-did`. If it leads to a DID, the command
stops before anything is made, since the handle would be in the new DID's history
for good and nobody would take it for the new account's. `--any-handle` goes on
all the same, for a handle that is to change hands. If it leads nowhere, the
command goes on, and says at the end which DNS record is needed.

It leads nowhere if there is no record and nobody has the page: the name has no
address, the connection is refused, or the answer is 404 or 410. Whatever else
goes wrong counts as not found out: name servers that cannot say, an address at
home, a certificate or a kind of TLS that this program does not take, no answer in
ten seconds, any other status. A redirect at that address is not followed, and
counts so as well. The command then says what it could not find out, and goes on.
It does not stop there, because a machine at home often cannot reach its own
public address: whoever has to pass `--any-handle` every time is no longer asked
anything by it, and a handle can be changed later, which a DID cannot. Where the
handle is the server's own name, nothing is said of a page that cannot be had: it
is this server that will give it, and it is not running yet as a rule.

This is done with `https://plc.directory` alone. Any other directory is for trying
things out, and knows nothing of public names, so there no name is looked up.

## the key for spaces

An account that shares what it writes in [spaces](spaces.md) needs one more key
in its DID document, `#atproto_kem`. It is a P-256 key and never the one the
repo is signed with, and the store keeps the secret half. What it is for, what
works without it, which accounts lack it and what to do about that are under
[turning it on](spaces.md#turning-it-on).

`solarpds spaces on` asks the directory what the DID is, makes the key and
keeps it before anybody hears of it, and sends one operation that adds the key and
changes nothing else, [as every other is sent](#an-operation-on-its-way). Then it keeps
the new document, and
an `#identity` event on the firehose tells relays to look again. After a run
that was cut short the next one goes on from there.

For a `did:web` it prints what to add to `verificationMethod` in the document,
and then how to give that to the store:

```json
{
  "id": "did:web:example.com#atproto_kem",
  "type": "Multikey",
  "controller": "did:web:example.com",
  "publicKeyMultibase": "z…"
}
```

`solarpds identity`, which takes that document, says whether the account's
spaces are on. The key printed is the same each time, so what was published
once stays right.

## account status

An account is active, or deactivated: as when it has moved away, or is
being moved in and is not yet ready. The store keeps which.
`solarpds deactivate <store> <did>` and `solarpds activate <store> <did>`
change it, as does the page at [`/account/settings`](oauth.md#settings), and the firehose tells relays, as the reference tells them: an
`#account` event when an account is deactivated, and on activation an
`#account` event, an `#identity` event and a `#sync` event carrying the
signed commit, so that a relay that has never seen the repo can start from
it. A commit that another server signed, as an account that comes here has it,
is signed anew then with the account's key here, over the same tree and at the
next revision: only that key is in the DID document by now, for relays and for
the next server to check it by. Activation is refused while the DID names another key
than the one the store signs with, since relays would refuse the repo.

`solarpds announce <store> <did>` has relays told the same three things again of an
account that is active, for when they have an old handle for it, think that it is not
active, or miss what it wrote last. It asks the directory first, as `activate` does, and
takes over the handle and the document that the DID has now: if they are new here, that
is one more `#identity` event before the three. A server that runs on the store sends the
events at once. A relay that has never read here is [as a rule](server.md#asking-relays)
only sent what is written after it has come, so that one is asked first. Nothing in the
repo changes, and only a commit that is not signed with the account's key here is signed
anew. It is refused, and nothing is told,

- if the account is not active here: `solarpds activate` tells relays as well;
- if its DID names another key than the store signs with, no server, or another server
  than the one that ran on this store last, since relays take nothing of it from here
  then. Before any has run on it, nothing here knows by what name one will, and any
  server that the DID names will do;
- while an operation of its DID is on its way, `move-out` is copying the account, or
  writes are closed, and where the directory cannot be asked.

If the DID names no handle, or something that cannot be one, relays are told all the
same. The account keeps the handle that it has here, but whoever hears of it looks the
DID up and finds none, and the command says so and what to do. The command is for when
something is wrong, and not for a timer: each run has every relay that reads here, and
whoever reads from those, look the DID up again.

What a relay does with it was tried with Bluesky's relay code in a closed network, on 28
December 2026. It forgets what it knew of the DID, looks it up again, and passes on that
there is something new to look up, and that the account is active. It never says what the
handle is: that is for each app to look up. Where the repo stands, it passes on only if
that is newer than what it has. So one that had missed the newest revision, or knew
nothing of the account, had it afterwards, and passed that on. One that has everything
passes on no more than the first two, and so an app that has lost a post on the way from
there does not get it by this. One that had never read here got nothing of a run before it
was asked, and all of it from the next. No relay on the internet was told, and no AppView.

A deactivated account, as in the reference: `getRepoStatus` and `listRepos`
say `active: false` and `status: deactivated`; the sync calls and
`describeRepo` answer `RepoDeactivated`, except that the account's own
access token may still read its repo; its records are not found and its
handle does not resolve here; it may sign in, and a session says it is not
active, since whatever is moving it needs one; and its writes are refused,
401 `AccountDeactivated`. Checked by
[`crates/store/tests/writes.rs`](../crates/store/tests/writes.rs),
[`crates/server/tests/deactivated.rs`](../crates/server/tests/deactivated.rs)
and `review11_deactivated_answers.rs`, the last against what the reference
PDS answered when the review of 53edacf ran it.

`solarpds delete-account <store> <did>` takes a deactivated account out of the store
for good, as [described there](store.md#an-account-that-is-deleted). First it settles
what is on its way for the DID, and then it asks the directory. It refuses

- while a door is open for the account, or an operation is on its way still:
  `--forget` lets go of that one, and whoever has it can send it all the same;
- while the DID names the account's key here, or the directory cannot be asked:
  nobody could write to the account anywhere once it is gone. With
  `--still-named-here` nobody is asked.

Then it shows how much there is of the account, which server the DID names, and whether
all of its posts were sent there from here as far as the store knows, and asks for a yes.

The directory is the one that the server on the store went by last, unless `--plc`
names another. Where none of the DID's operations ever named the account here, or
somebody used a door in for it, the command says that its old server may have signed
one that does. That one can be sent at any time, and then the DID names a server that
has nothing of the account.

## an account that a tool brings

A tool that moves an account here, such as goat or PDS MOOver, asks this server for
what the reference answers to it. The methods are there only for whoever has the pass
of [a door](store.md#an-identity-on-its-way) that `solarpds let-in` opened, for one
account and a time. This is in
[`crates/server/src/moving/coming.rs`](../crates/server/src/moving/coming.rs).

| call | what it does here |
| --- | --- |
| `createAccount` | makes the account, not active and with keys of its own, and gives a session of the door. It takes the pass as the password, and a service token that the key in the DID signed. A second call gives another session |
| `importRepo` | puts the repo that is sent in the place of the one here |
| `listMissingBlobs`, `uploadBlob` | which files the records name that are not here, page by page; and one that is brought |
| `getPreferences`, `putPreferences` | as for an app, and the birth date with them if the tool has it |
| `checkAccountStatus` | how much is here, and whether the DID names this server. A tool reads from the number of records whether it has to begin with the repo |
| `getRecommendedDidCredentials` | the whole of what the DID is to be: as it is, with this server's part put in |
| `submitPlcOperation` | sends the operation that the old server signed. The same one again, once it has landed, is a yes: a tool may not have heard the first |
| `activateAccount` | has the account active if its DID says that it is here |

What holds:

- **The pass is looked at first.** Without it there is one answer, whether there is a
  door or an account and whatever else is wrong with the request.
- **The pass alone brings nothing.** The account is made for whoever has a token by the
  key that the DID names as well, which is the old server's to sign. The old server
  alone brings nothing either.
- **Only the account's own repo is taken**: of that DID, signed by the key that it names
  or one that its operations named before, and no more than some minutes from the
  future. An account that came from somewhere before and has not written since is still
  signed by the server before the last. What the import then does is in
  [the store's page](store.md#how-an-import-works).
- **An operation is held against what this server would have.** It has to name this
  server's address, this store's keys for the account and its rotation key, and no
  other rotation key but those that the owner gave to `let-in`. What does not is refused
  with what is wrong, before it goes anywhere. The handle is not looked at: an account
  whose DID has another one than it was to come with has none here until its owner gives
  it one.
- **It is sent only once all is here**: a repo, and every file that its records name,
  unless the owner opened the door with `--leave-missing-blobs`. An operation cannot be
  taken back by the old server, and what has not been copied by then may be gone.
- **It is kept before it is sent**, as [every other](#an-operation-on-its-way). A tool
  that hears nothing asks again, begins again, or goes on with `activateAccount`; each
  of them ends with the account active, or with why not.
- **Only the DID makes an account active.** `activateAccount` asks the directory itself,
  whatever was heard a moment before. So an account that was sent past this
  server, by a tool that asks the directory itself, is active with that call too.

What the owner has to see to stands in the log once the account is active: that it did
not get its handle, and why, that the DID does not name the key for its spaces, and
every rotation key that is neither this store's nor given to `let-in`. The tool is told
none of that, since none shows it. The commands say the same in the same words, each
after `SEE TO THIS`.

A `did:web` has no operations. `submitPlcOperation` refuses with the document that the
owner has to publish, and where. Once that is there, `activateAccount` does the rest. All
else of the document stays as it was.

One repo is taken in at a time, and a second is told to come back. Everybody else is
answered meanwhile: [limits](server.md#limits) has what it takes.

## moving in and out

Moving an account is the migration the reference describes, done by the
command line on both ends that are this server's own. What the account has in
[spaces](spaces.md) goes with it: the policy, the members and the writers of
those it keeps, its own repo in each it is in, and the pictures and files those
name.

```text
solarpds move-in <store> --from <pds url> --handle <handle> --password <password|->
                 --hostname <name> [--plc <url>] [--recovery-key <did:key>]...
                 [--token <code>] [--leave-missing-blobs] [--replace-posts]
                 [--without-spaces] [--leave-space <space>]...
                 [--replace-space <space>]... [--allow-http]
solarpds move-out <store> <did> --to <pds url> --password <password|-> [--handle <handle>]
                  [--email <email>] [--invite <code>] [--plc <url>] [--replace-posts]
                  [--replace-preferences | --leave-preferences] [--without-spaces]
                  [--leave-space <space>]... [--replace-space <space>]...
                  [--let-go <space>]... [--leave-missing-blobs]
                  [--address-in-did <url>] [--allow-http] [--yes]
solarpds move-out <store> <did> --close [--forget]
solarpds bring-posts <store> <did> --from <pds url> --password <password|-> [--all]
                     [--allow-http]
```

A password given as `-` is read from the first line of standard input,
which keeps it out of the shell's history and the list of processes, for
instance with `read -rs pw; printf '%s\n' "$pw" | solarpds move-in ...
--password -`.
The program holds it in memory until it ends, since many pictures can take
longer than a session at the other server lasts, which is then begun again.

What the two have in common:

- Every operation goes [one way](store.md#an-identity-on-its-way): it is in the store
  before it is sent, the account is active or not by what the directory has, and the
  same command goes on from wherever it was cut short.
- The other server is asked with TLS, unless it is on this machine or a home network.
  `--allow-http` is for one that is elsewhere and has none. An address is a name or a
  number and nothing else, in what is typed and in what the DID names, and what another
  server writes is shown with control characters, and those that nobody sees or that turn
  a line round, written out. If one of them is in what a new server would have the DID
  say, that is not signed.
- Every answer has a time to come in: a small one five minutes in all, and a large one
  two minutes for each 64 KiB. Sending a repo takes as long as it takes, and the other
  server then has five minutes to take it in before it says something. A server that
  answers 429 and says when it may be asked again is asked again
  then, up to an hour in all for one run. If it does not say when, the run ends, and in
  neither case does what it was asked for count as missing.
- Before a repo or a file is taken in, as much room is held as the store keeps for the
  commands that take away ([`spare.rs`](../crates/store/src/spare.rs)), and is let go of
  at the end. An account that is larger than the disk stops the run, and whoever else lives
  here can go on writing. The library that the program is made of cannot ask how much is
  free, so it is not said beforehand.

`move-in` runs twice. The first run signs in to the old server with the account's
password; a full password, since an app password may not change an identity. One that
the old server's answer shows to be an app's is refused before anything is copied. It copies
the repo straight from the connection into the store, checked whole and against the
key the DID names, or one of the last sixteen it named before, since a server that
takes a repo in need not sign it before something is written; then each blob the
records name, asked for by its CID and taken in as it comes; then what the account has
in spaces, with the blobs those records name; then the preferences, the birth date
included. A birth date that is here already stays if none comes, as where `solarpds
birth-date` was given one between two runs or where the other server does not show it;
one that comes takes its place. The run says either, and never a date. It
also says how many records the repo has and when it was last written to, by its own
word. The repo in a space of the account's own is in a file beside the store, whole
and checked, before the policy and the members are taken in: a space whose repo cannot
be had is left here as it was. That takes room for the repo twice for a while. If
there is room for it only once, the run stops between the two and says so, and the
same command goes on once there is more. The account is here, deactivated, with a new
signing key. If it was here before, its password, its app passwords and the apps that
were signed in then are gone: whoever had them may have been why it left. Last, the
old server is asked to email the account a code, and the run says how many blobs the
records refer to are still not here, which of the DID's rotation keys the move will
not keep, what handle, server and keys the DID is to have, and the command that finishes
it, with all that this one was told but for the password. Like `let-in` and `recover`, it
says so if the server on this store has gone by another address than `--hostname` so
far: with a slip there the DID would name a server that is not there. If a space could not be copied, the run names it and asks for no code.
Run again without `--token`, it carries on where it left off: blobs already here are
not fetched again, and a repo older than the old server's, as an account that moved
away from here and was written to since leaves behind, is copied again in place of the
old one. A repo here newer than the old server's is refused rather than copied over,
unless `--replace-posts` is given. So is an older one with records in it that are not
there and are not known to have been there: the run names them. That another server had
them does not count, since that one may be gone, and what is here the last of it. So
whoever went by a third server, or left with another program than `move-out`, is asked
once if something was deleted or changed since, and whoever went there and came back is
not. After a copy of the store was put back there may be some among them that were sent
there later, and that their owner has deleted or changed there.

A move while the directory names this server is refused too: then
either a move here was not finished, which running the second half again does, with
any word for the code by then, or the account here is the one that counts and is to be
activated. The run gives the command that finishes the move, which does no harm in the
second case: what was changed here since stays. Such a command leaves a space as it is
if it was changed here, so `--replace-space` does nothing in it, and the run says so.
How to have what the other server has of it afterwards is [told
below](#a-space-that-both-servers-have-something-of). If the account was at several
servers before, the directory's log says which was the last. If it has another address
for that one than `--from`, the run says so and gives the command that begins again
with it, since what was written there is there still. What was said of spaces with
`--leave-space` or `--without-spaces` is not in that command, and is to be said again
if it holds for that server too. A server that is one of many behind one address is in
the log by its own, so both may be the same, and only whoever is moving can tell.
Bytes the old server gives back for a blob that are not that blob, and a blob it will
not give, are said and passed over, and the rest still come.

The second run, with `--token` and the code, refuses if anything has been
written to the old server since the copy, which would be lost, or if a blob the
records refer to is not here, unless `--leave-missing-blobs` is given for one
the old server has lost for good. It asks the old server for its list of the
account's spaces once more, and refuses in the same way if one has been written
to, made or deleted since; who has been added to a space or taken out of it
meanwhile is copied again and stops nothing. Then it has the old server sign the
operation that names this server at `https://<hostname>`, this store's rotation
key after any `--recovery-key`s, the new signing key and a new key for spaces,
and keeps the rest of the DID as it was; checks that operation follows the chain
and says what was asked; keeps it, and sends it to the directory. In the step in which
the store notes that the directory has it, it keeps the new document and activates
the account. Then the run copies once more what has changed in the spaces there, and
deactivates the account there. It says until when somebody with a key that stood above
the one that signed can undo the move: 72 hours after the directory took it. If the
preferences were changed there since the first run, and not here, it brings those as
well, and so it does if the first run could not copy them. If they were changed at both,
those here stay, and it says so.

If only that last cannot be done, the run says that the move is made and what is
left. As long as the old server says that the account is active there too, either run
looks there once more for what was changed, leaves what was changed here since as it
is, and deactivates the account there. So it is where a server that runs with this store
has seen by itself that the directory took the operation. If writes are closed here by
then, the old server is not told yet: what could not be taken in is still to be had
there. Nor is it told if somebody has the DID name another address by then with this
store's key: the run says which, and the command that has it name this server. If the
directory gives no
answer, the run says to run the same command again: once the directory names
this server with this store's key for the repo, that finishes the move whatever
else has happened, and says what the old server took since the copy and which
blobs are missing. It also says which rotation keys the identity has that are
neither this store's nor given with `--recovery-key`. The old server signed that
operation, and one that means harm can have sent it itself with a key of its own
in it: whoever holds such a key can change the identity. If the directory's log
has another address than `--from` for the last server and the account was at
others before, the run names it: an account may be active there still.

Finishing needs no answer from the old server. If it has none and `--handle` is
the account's DID, the move is finished without it, and the same command
deactivates the account there once it is back. Whatever was written in spaces
there since the copy is left behind then, so if that server is only asleep it is
better to wait. If the account was at several servers, and the last has another
address in the log, the move is not finished by itself in that case. The run
says what to do if the two are one server and what if they are not.

If the old server does not let the account in, nobody has said whose move it is,
and anybody can have any name put into the directory. So nothing is done then
for a name: the run says which accounts it may be, and to give the DID of the
right one for `--handle`. Those are the ones that are deactivated here though
the directory names this server for them, and that go by the name there, or
whose move is not finished by the document that is kept here if nobody goes by
it. The commands that `move-in` prints in such a case have the DID in them and
none of the identity's keys, and a run that was given a DID goes no further with
a session for another. If the old server does let the account in, its word is
taken for whose the name is, but not to finish a move once more for an account
that lives here by the document that is kept here: whoever runs this server may
have deactivated it on purpose. That run asks for the DID as well, and says so.
The same goes for an account that has come here twice and whose last server has
another address in the log.

What an app writes at the old server after it was last looked at, and before
the account is deactivated there, is not brought along. For the public repo that
look is before the operation is signed, and for spaces it is after the directory
has it, right after the account is active here.

Other servers tell the old one who has written in the account's spaces until
they learn that it has moved. What the old server was told before that last look
comes along with it. Somebody it is told of later is on the list of writers here
once they write again.

`move-out` needs no code, since the store's own rotation key signs the move. It
makes the account on the new server with a token signed by the account's key,
which shows the account is the DID's, or signs in there if the account is there
already, as when moving back. The repo that it sends takes the place of the one
there, so it stops, before anything changes, if posts were written there that are
[not here](#public-posts-that-only-the-other-server-has). It does not go at all to
a server where the account is still active, as after a move home whose last step
failed: an app may be writing there at that moment. The run says so and changes
nothing. If the account is in a space it stops before anything here changes if
that server is from before spaces, or if the password is one made for an app,
which may not bring them in.
A server from before spaces usually says so before the account is made there; if
not, the account stays there, deactivated, the run says so, and the next one
finds it. It stops as well if it cannot tell [what is to become of a
space](#a-space-that-both-servers-have-something-of), or if blobs that the records name
are not here and `--leave-missing-blobs` is not given.

The new server says what the DID is to name. Its address has to be the one of `--to`,
or the one of `--address-in-did` if it goes by another than it is asked at. The name that
it has for itself is only asked about if it is the `did:web` of another host than
`--to`. Its rotation keys take the place of this store's, so whoever stood above this
server stands above the new one, and the DID has five at most. If nobody did, the new
server alone can change the DID from then on, and the run asks for a yes before it asks
for anything there. It asks as well if somebody else has changed the DID, as `plc change`
does: that goes along, and nothing at the new server tells of it. So does `let-out` before
it opens a door. What the DID says and the new server says nothing of stays: other names,
services and keys. What the new server adds is named before anything is signed, and so are
the rotation keys that stay. A handle that is this server's name or below it cannot go
along, so `--handle` has to give another.

The repo goes first, written to a file beside the store and sent from it, and the blobs
that the new server says it is missing, while the account is in use. Then the store
holds back writes to the account for this run (`still:`), an hour at a time, and what
was written since goes, with the preferences and each space, of which what the new server
has is compared with what was sent. The transaction that keeps the operation makes the
account inactive, and does neither if the writes are held back for another run by then,
or if the repo or the preferences are not the ones that were sent: then those are sent
once more. So no write that an app was told is kept stays behind, and a run that is
killed at any moment before that leaves the account in use, with writes held back for an
hour at most.

Then the operation is sent, and the account is activated at the new server once the
directory has it.

Only then does this store let go of the account's own spaces: of each that the
new server has, if what is here of it has been there as it is. One of which that
is not so is named and stays here, and the command ends with 1; `--let-go
<space>` lets go of it all the same. What others on this server had written in
these spaces is told to the new one from then on, and so is what they write
later, whether or not a space is let go of.

A space that the account had deleted here is deleted at the new server too if
that has it from before, and has not changed it since. A run that only finishes
a move cannot tell by then whether it was made again there, so it names the
space and leaves it.

If the directory refuses the operation, another that changes nothing takes its place,
so that whoever has seen the refused one can never send it later, and with that the
account is active here again. If nothing tells whether the operation was taken, the
account stays inactive here, so that it is never active in two places, and the operation
is kept: the same command sends the same one again and goes on once it is known.
`move-out <store> <did> --close` takes it back instead, by the same operation that
changes nothing. If the directory refuses that one too, `--forget` with it lets go of
the operation here, and says that whoever has it can still send it. If the DID names
another server than `--to` by the time that it has left, as when somebody with a key of
its own changed it since, the run says so and activates nothing.

Running the command again once the DID names the new server only finishes the move.
`--to` may then be another address than the directory names, if the server there says of
the account what the directory does, its own address and its key. If
the account is not active there, what is there is held against what is here each time, and
what that server lacks is sent first, as after it was [put back to a
copy](power.md#after-a-copy-is-put-back). A public post that it still has and that has been
deleted since goes with that. It counts for spaces and their pictures too.
One thing is not seen: a copy that was made there while the pictures of a space were on
their way has every record that names them, and looks as if it had them as well. They
are here until the account is deleted here.
Of a space of its own that was let go of here, what the account wrote in it goes if that
server has the space from before; if it does not, the run names it. If both have
something that the other has not, or other settings, it stops before it changes anything
and asks. So it does over a public record that is only there, if it is not known that it
was here once. If the account is active there, nothing is sent, and the public records that
are only here, or are otherwise there, are named. The settings and the spaces are not
looked at then.

What the account wrote in spaces stays in this store after it has moved, as its
public repo does. Nobody is served it. [`delete-account`](#account-status) takes it
away with the rest of the account, but not from the copies made of the store. The
last lines of `move-out` say so.

With `--without-spaces` either command leaves what is in spaces where it is.
After `move-in` that is at the old server, where nobody can read it once the
account is deactivated there. What is here all the same, from when the account
left or from an earlier run, is the account's again, and the first few such
spaces are named. After `move-out` it is still in this store. It is also the
way to move to a server from before spaces. Coming from one needs nothing:
`move-in` says that there are none to bring.

### public posts that only the other server has

An app that was signed in to the account at another server can go on writing
there after the account has left, if it is made active there again or never
heard that it moved. `move-out` to there would put the repo from here in the
place of all that. So it looks first. For each server [the store](store.md)
keeps where the repo stood there when that was last known, and a mark of each
record that both had then. If the repo there still stands so, nothing was written
since, and the move goes on. If not, `move-out` fetches it, and what it has got
new since, and holds that against what is here and against the marks. That takes
room beside the store for as long as it looks, for the whole repo.

It stops if there are records that were written or changed there, or deleted
there and are still here. It says how many of each and names the first five.
Nothing has been changed by then at either server. What was only written, changed
or deleted here is no reason to stop, so whoever writes where the account is, and
goes back and forth, is asked nothing.

Where it cannot tell whether a record was written here or deleted there, it names
that too, and goes on: the record is public there again after the move. Whoever
wants it gone deletes it in an app, here before the move or there after it.

`bring-posts <store> <did> --from <pds url> --password -` fetches here
what was written there and is not here, and what was changed there and not here,
with the pictures, as new commits of the account's. The account has to be active
here, and nothing changes at the other server. A record that this one does not
take, or whose picture cannot be had, is named and left. It never deletes, and
where a record was changed at both it takes neither side. It names those, for
their owner to change or delete here in an app. Then `move-out` goes on.
`--replace-posts` has it go on without looking.

Some of it cannot be told:

- Of a server that nothing is kept of, as after a move by a version from before
  this, or by a tool, every record that is there and not here as it is there
  makes it stop. A record that is only there may have been deleted here, so
  `bring-posts` takes those only with `--all`. Those that are only here are named.
- A server may not say what is new since a revision, or say it wrongly after it
  was put back to a copy. What both once had is known all the same. A record that
  is only there and has no mark is named, and `bring-posts` takes it with `--all`.
  It is the same with one that says to the byte what another there says, which the
  reference stores once and does not call new.
- What a server lost by being put back to a copy passes for deleted there, if it
  was written to after that. So it does for `move-in`, which then replaces what is here
  without a question and says how many records are gone. `solarpds export` before the
  first run keeps them.
- A record that was changed there and changed back, or deleted and written again
  just as it was, counts as not touched. If it is not here any more, it is gone
  there too after the move, and nothing is said of it.
- What was deleted there is only seen where the record here is as it was. If it
  was changed here since, the one from here goes there.
- A run that was cut off has not noted all that it did. If the answer to the repo
  that was sent never came, or on the way home the old server did not say which one
  it is, a record that was deleted there after that is named as one that may have
  been, but for a repo that was sent if nothing at all is there by then: it is taken
  not to have arrived. What `bring-posts` had fetched when it was cut off, and was
  deleted here before the next run, that run fetches again.
- If the account went on from there to a third server by another program and came
  home from that one, this store never knew that what was written there in between
  was there. That it was deleted there since is not seen, and it is public there
  again after the next move to there.
- A record that was put back here to what that server once had is not among those
  that `move-in` stops for.
- If nothing at all is left there, the account may have been made anew at that
  server. So that stops nothing either, and what was there is named.

Whether the repo there is signed as it should be is not looked at. It is the
other server's word, to somebody who has just signed in to it.

The preferences go by the same rule, as a whole: those from here are sent if
those there are as they last were at both, and those there stay if only they were
changed, or all deleted. If both were, or it is not known, `move-out` asks for
`--replace-preferences` or `--leave-preferences`, before it changes anything. It
does so too if that server does not say, asked three times, what it has. An account
that the run has just made there has none that anybody set, so it is sent those
from here whatever that server says. If that server does not take them the move stops
there, and goes on without them with `--leave-preferences`. `bring-posts` leaves them
alone.
A server that adds how old somebody is to what it gives out has not changed them
by that, and nor has a birthday. A birth date that was given here with `solarpds
birth-date`, or taken out, is a change like any other, and goes along.

### a space that both servers have something of

An account that comes home, or goes back to where it was, can find something of
its spaces from before. For each space [the store](store.md) keeps with which
server it was last the same, and what stood here and there at that time. Both
commands look at what is here, at what is there and at that, and decide before
they change anything of the space:

- What only the other server has changed since is taken by `move-in`, and left
  there by `move-out`. That it is gone there is such a change, so `move-in`
  deletes here what was deleted there, and says so.
- What only this one has changed stays here with `move-in`, and is sent with
  `move-out`. One that was deleted here stays deleted, and is deleted there. What
  is here is also sent where the new server has nothing of the space, for
  whatever reason: the account is here, and so is the space.
- One that was deleted there and changed here since stays here. `move-in` names
  it and goes on: what was written here is nowhere else.
- If both have changed it, or it is not known that it ever was the same, nobody
  guesses. The space is named, with what each has of it, when that was last
  changed or copied there and how to have which, nothing of it is changed, and
  the move stops before anything is final. `move-out` stops before the account
  is deactivated here, and changes nothing at either server. Only one that has
  the same policy and members as the other, and no repo of the account's in it,
  gives way to that without a question.

What the new server has from before of a space that is not here stays there as it
is. `move-out` names it, since it is the account's again from then on.

Whether something was changed is told by the digest of what the account wrote,
and by one of the policy and the members. Which revision is the later tells
nothing: two servers that do not know of each other each count on.

What the other server has can be just as it once was and still have been changed
in between. A later revision than it had there then says so: what was changed
here may have been there as well, and have been taken back there since. So that
is asked about too, if what is here is not the same. Where the space was last
the same as at some third server, a later revision at the one that is asked than
here says as much.

Two such changes are not seen. What is here can be as it once was too, and
nothing is kept of that: if a record was written here and deleted again, and the
other server was given it in between, as by a first run that was never finished,
`move-out` leaves it there. And if a deletion at the other server has brought it
back to just what this store knows from some third server, that is taken for old
if there was a change here since.

The policy and the members have no revision to tell it by, so `move-in` asks
whenever they were changed here since. `move-out` does not, and sends them as
they are here. That lets somebody in again who was let in here and was taken out
at the new server, if the account came back from there with a tool that knows of
no spaces, or with that space left there.

`--replace-space <space>` has what the account has where it is take the place of
what the server it goes to has, also where that is nothing, and in a space of
its own the policy and the members go with it. `--leave-space <space>` leaves
one space as it is at both, which is also for one that cannot be copied, so that
it does not keep the others. If an earlier run had stopped part way in that
space, what is left where the account goes can be the new policy and members
over what was written there before: whoever was let in since can then read what
had been deleted before they came. The run that stops says so. Both commands say
so again when they leave such a space, also with `--without-spaces`, but for one
that `move-out` was given `--replace-space` for and that this server knew
nothing of at the other. Both flags may be given more than once. The second run
of `move-in` needs `--leave-space` as well, and no `--replace-space` once the
space has been copied.

A run that finishes a move once more, as after a store was put back to a copy,
leaves `--replace-space` out. What the other server has of a space that was
changed here is still to be had after that, by a `move-out` to there with
`--leave-space` for it and a `move-in` with `--replace-space`. Those are two
whole moves. The first asks about [what was posted
there](#public-posts-that-only-the-other-server-has) and is not here, and
`bring-posts` fetches that before. Look first whether the account is
still there and still has the space. If not, `move-out` makes the account anew,
and `--replace-space` then deletes the space here.

What is here is only taken for old if it was the same at the very server that is
asked, and if that is the one the directory names. If the account has been on to
another server since, that one may never have been given what is here. It is
believed when it has something of a space that is not here, and otherwise the
space is named. Nothing is taken for gone because a list leaves it out: the
server is asked for each space by its name, and has to answer that there is no
such space, or no repo of the account's in it. A space that its list leaves out
and that it has is a fault of that server's, and stops the move.

A space of the account's own that went on to another server from the one that is
asked is not there any more, and what was written in it is. It was not deleted
then: `move-in` leaves what is here of it as it is, and says so, and `move-out`
asks before one of that name takes the place of what is left there.

A server that was itself put back to a copy from before a space was made also
answers that there is no such space. So one of the account's own is only deleted
here if the server says that it was deleted there, as it says to those who
follow a space. Otherwise the space stays here, and is named. If the space is
there and no repo of the account's is, although there was something in one, the
copy may be from before the first record, and the run asks: a repo that was
emptied would still be there. Of what the account wrote in somebody else's space
no server says that, and it goes here when it is gone there. That is named too.
And once something was written there again, after the server was put back,
nothing tells that from a change like any other: what it had lost is taken for
deleted.

Once the directory names this server it is not the old one that says what the
account has. A run of `move-in` that only finishes the move brings what was
written there since the copy, deletes nothing here, and names what is gone
there. So does the last look of the run that makes it. Where all that the
account wrote in a space of its own is gone there, that is still here, and so
are the policy and the members it was copied with: whoever was let in there
since would read it. If those were changed there the run says so, for the owner
to look at who is in the space.

A space that somebody else here keeps stays as it is, but for what this account
wrote in it.

Of a space of its own that went along and did not come back, what the account
wrote in it is still here, without the space. If the account makes one of that
name again, that begins empty: whoever is let in to it was not to read what was
written for others. What is here of the old one is deleted then, and no app says
so. Both runs of `move-in` name each such space, with the command that keeps in a
file what is here of it.

Only one move of an account may be under way at a time. Two runs at once are
kept from making it active at both servers: of two runs of `move-out` the later one
has the writes held back for itself, and the earlier one can keep no operation after
that and ends. But a run that was held up goes on sending what it had begun to send, to
an account that may be in use by then.

A handle another account here holds is refused before anything is sent to
the directory, by `create-account`, `move-in` and `move-out` alike: once an
operation is in the directory it cannot be taken back.

Repos and blobs go through as they come, not held in memory: the outbound
client hands an answer's body to the store as a reader, and sends a body
from a file.

A `did:web` has no operations: its document is on its owner's own host. Both commands
bring all that is to come along, print the whole document that is to be there and its
address, and end. Run again once it is published, they read it and finish: `move-in`
with the account active here, `move-out` with it active there. `move-out` holds writes
back for an hour from when it ends. What is written later than that goes along only if
the command is run once more before the document is published.

## signing an account away

A tool that takes an account from here to another server, such as goat, asks this
server to sign the operation that names the other one. Whoever holds a signed
operation has the account. So `solarpds let-out` opens
[a door](store.md#an-identity-on-its-way) to one server first, and what is signed
takes the pass of that door and a code that is printed at the machine. This is in
[`crates/server/src/moving/going.rs`](../crates/server/src/moving/going.rs), and what
may be asked for in [`going/wish.rs`](../crates/server/src/moving/going/wish.rs).

- **The server writes the operation, and the request is a wish.** From the request
  come the new server's keys, the handle if the owner gave none to `let-out`, and
  the spelling of the address. All else is what the DID says at that moment: other
  names, services and keys in it stay, and what a request says of those is not
  taken up.
- **It names the server that the door leads to, or it is not signed.** The address
  is held against the one that the owner gave, and never the other way round. The
  refusal says what was asked for.
- **No key of this server goes along.** That is its rotation keys, old ones too, the
  account's key and the one for spaces, and those that wait to be the account's. A
  rotation key among them is refused, since the tool may count on it; a key for
  spaces of ours is left out, since a server that knows nothing of spaces has the
  tool send what was there.
- **Whoever could undo what this server did still can.** The rotation keys that stood
  above ours stay above all others, the new ones come in the place of ours, three at
  most, and those from below follow. The order of the request is taken only if it
  keeps to that. Without a key above ours that stays, nothing is signed.
- **A code is good for one operation.** It is used up, the operation is kept and the
  account made inactive in one transaction, and only then does the tool get the
  operation. The same request with the same code is given the same bytes again, as
  after a lost answer, and any other is refused. So is a new code for something else:
  while an operation is out, it is given that one or nothing.
- **What was said of the door is part of it.** The owner may say something else of a
  door that is open. A signature that was begun before that finds other terms in the
  store than it went by, and begins anew.

The account is inactive from the signature on, and nothing hangs on the tool saying
that it is done. Whoever asks next what became of the operation, mostly the tool with
`deactivateAccount`, does what follows once the directory shows it: the door is closed
and everybody is signed out. If something else came in its place in the directory, the operation can
never land any more. Then the account is active here again, and the door is over.
`deactivateAccount` refuses as long as the DID names this server and nothing was
signed: a tool that asks for it too early would leave an account that is active
nowhere.

A `did:web` has no operations. A door for one gives a token, the repo and the rest, and
the refusal to sign has the document that its owner has to publish. The look at
`deactivateAccount` then finds the other key in it.

## how it is checked

- **Against the reference library.**
  [`tools/compare-plc.sh`](../tools/compare-plc.sh) has `@did-plc/lib`
  1.0.0 make thirteen chains: a genesis alone, five operations with keys on
  both curves, one ended by a tombstone, one beginning with the legacy
  form, and nine tampered with or out of order. `solarpds plc check` comes
  to the same end on all thirteen: the same document, the tombstone, or a
  refusal. Then `solarpds plc genesis` makes a genesis operation, and the
  reference takes it and, from the same key, handle and PDS, makes the same
  operation and DID byte for byte. Signing is deterministic on both sides
  (RFC 6979), which is what makes that comparison possible.
- **Who can undo what, against the reference directory.** The same script has `plc change`,
  `recover`, `activate` and `spaces on` change DIDs at `@did-plc/server` while somebody
  else changes them too, with the store's key, with one of the owner's, with the same key
  and with a higher one, 71 and 73 hours before
  ([`plc-recover.mjs`](../tests/oracles/reference-ts/plc-recover.mjs)). What the commands do
  it takes, and what they say that nobody can do any more it refuses. The same and more is in
  [`plc_change.rs`](../crates/cli/tests/plc_change.rs),
  [`recovering.rs`](../crates/cli/tests/recovering.rs),
  [`activating.rs`](../crates/cli/tests/activating.rs) and
  [`plc_key_and_look.rs`](../crates/cli/tests/plc_key_and_look.rs), against the directory of
  the tests, which gives the same answers as that one.
- **Against the directory.** The chains of five real DIDs, as
  `plc.directory/<did>/log` gave them on 1 December 2026, check, and give
  the documents the directory serves for them. Three of the five, early
  personal accounts, begin with the legacy form. The three kept as test
  data in [`crates/repo/tests/data/plc`](../crates/repo/tests/data/plc) are
  Bluesky's own services: its moderation service, `bsky.app` and
  `safety.bsky.app`.
- [`crates/repo/tests/plc.rs`](../crates/repo/tests/plc.rs) checks those
  chains, their shorter beginnings, the same chains named for the wrong DID
  or reordered, and chains made here, changed, ended and tampered with.
- **Moving, against the reference PDS.** [`tools/compare-moving.sh`](../tools/compare-moving.sh)
  runs `@atproto/pds` 0.7.3 and `@did-plc/server` 0.0.1 on this machine.
  The reference PDS makes an account and writes two posts, one with an
  image, and preferences, and the account keeps one space and writes in
  another; `move-in` brings it here, with the code the
  reference would have emailed read from its database, and the commit
  arrives unchanged, with its image; a post is written here; `move-out`
  takes it back, and the reference then holds all three posts. A post is
  written on the reference and `move-in` brings the account here again,
  over the copy moving out left behind, with all four posts. At each end
  the directory names the right server and keys, the account is active
  on one side and deactivated on the other, and its repos in the two spaces
  have the digests they had where they came from. Then it goes back and comes
  here once more, with something of both spaces at both ends and nothing asked;
  its own space and its records in the other, deleted on the reference in
  between, are deleted here.
- **Moving, between Solar PDSs.**
  [`move_between.rs`](../crates/cli/tests/move_between.rs) runs `solarpds serve` for each
  server, with the tests' directory between them. An account with posts, pictures,
  preferences, a space of its own with members at both and elsewhere, and repos in spaces
  of others goes to another with `let-in` there and `move-out` here; goes back to the first
  with what it wrote at the second; and goes round three of them and is home again. After
  each step it is active at one of them alone, and that one has all of it.
  `tools/compare-spaces.sh solar solar` moves one as well, and asks both servers and those
  who stayed about its spaces before and after, as it asks two references.
- **By hand, as processes**, on 26 December 2026: the ways that [moving](moving.md) has,
  with the lines that the commands print, the server started and killed in between, and a
  thief with a copy of the store.
- **`move-out` as a whole.** [`move_out_held.rs`](../crates/cli/tests/move_out_held.rs)
  writes to the account while it is sent, begins a second run in the middle of a first,
  and has the directory refuse, be silent, and refuse what takes the move back.
  [`move_out_signed.rs`](../crates/cli/tests/move_out_signed.rs) holds what a DID says
  after a move, which addresses are taken, and how a server that wants to be asked later
  is waited for.
- **Leaving by a tool, for the reference PDS.**
  [`tools/compare-leaving.sh`](../tools/compare-leaving.sh) opens a door with `let-out`
  and makes the calls that goat makes, in its order: the repo, the preferences and an
  image are at the reference after that, it is active there and not here, and nobody is
  signed in here. On the way it asks for another server, for a key of this one, with an
  old code, and for something else with a code that was used, and gets none of it. With
  `GOAT` set to the program it has goat do the same by the lines that `let-out`
  prints. That was done on 26 December 2026 with goat, and by hand with the class that
  PDS MOOver's page runs, both on this machine; not in CI, which has neither.
- [`going/tests.rs`](../crates/server/src/moving/going/tests.rs) has the attacks: another
  address, another key, ours kept, the code of another door, an old one, one that was
  used, two requests at once, a clock that is put back, terms that change in between.
  [`going/tests/wishes.rs`](../crates/server/src/moving/going/tests/wishes.rs) holds three
  thousand random wishes against the rules, written down a second time in another way,
  and has the directory of the tests take sixty of the operations, which the owner's key
  can undo there and none below it.
- [`crates/cli/tests/moving_safely.rs`](../crates/cli/tests/moving_safely.rs)
  and the `review11_move_*` tests run the moves against stand-ins for the
  directory and the other PDS: a first run cut short in the blobs, bytes
  that are not the blob asked for, an account moved back in, a write while
  `move-out` runs, and a `move-out` the new server stops.
  [`space_move_in.rs`](../crates/cli/tests/space_move_in.rs) and
  [`space_move_out.rs`](../crates/cli/tests/space_move_out.rs) do the same for
  spaces: runs killed at several points and started again, an old server that
  lies about what is in them, and one from before spaces.
  [`space_move_back.rs`](../crates/cli/tests/space_move_back.rs) and the
  `review32_home_*` tests have something at both ends, and
  [`review32_home_history.rs`](../crates/cli/tests/review32_home_history.rs)
  takes an account back and forth at random, with writes at both servers, copies
  put by and runs without the spaces, and holds that nothing is lost or replaced
  that nobody asked about.
- **What was posted at the other server.**
  [`move_posts.rs`](../crates/cli/tests/move_posts.rs) has posts written, changed
  and deleted at both, and answers that are lost, late or make no sense.
  [`move_posts_history.rs`](../crates/cli/tests/move_posts_history.rs) takes an
  account back and forth at random between two servers, with the commands as they
  are and requests that fail, and
  [`crates/store/tests/elsewhere.rs`](../crates/store/tests/elsewhere.rs)
  does it with the comparison alone, against a model that knows who wrote what.
  They hold that nothing written there is lost without a word, but for what is
  listed [above](#public-posts-that-only-the-other-server-has). The `review36_*`
  tests are what reviewers found.
- [`crates/cli/tests/spaces_on.rs`](../crates/cli/tests/spaces_on.rs) switches
  spaces on against a stand-in directory that fails, lies, loses its answer or
  has been written to by somebody else meanwhile.
- **Against the reference directory.** `tools/compare-plc.sh` also runs
  `@did-plc/server` 0.0.1, the reference directory, with its in-memory
  database, and makes two accounts with new DIDs against it, one with a
  recovery key: it takes both first operations, checking them with the same
  library plc.directory uses, and gives back the rotation keys and PDS made
  here. A third account is made through something that loses the directory's
  answer and says six times that there is no such DID: the first run gives up, the
  second sends the same operation again, which the directory refuses since it has
  it, and finishes with the same DID.
- **An account that a tool brings.**
  [`crates/cli/tests/coming_in.rs`](../crates/cli/tests/coming_in.rs) goes the way of goat
  against the server as a process, with a second one as the old server: once whole, then
  stopped after every step, the server killed before and after it sends the operation,
  with a directory that loses its answer, says it late or refuses, with every call twice
  and two tools at once. Each time the same tool, begun again, ends with the account
  active here, and once.
  [`coming_in_refused.rs`](../crates/cli/tests/coming_in_refused.rs) has those who have no
  right to it: the pass without the old server, a key from before, another's repo, one
  that is cut short, older or only a part, and operations with a key or a server that is
  not to be there.
  On 26 December 2026 goat 0.2.9 and the class that the page of PDS MOOver 1.2.0 runs
  each took an account from the reference PDS to here, with the reference directory, by
  the lines that `let-in` prints, once at a go and once after a first run that failed at
  the code. That was done by hand, on one machine and without TLS. A `did:web` was not
  taken by either: its document is read only over HTTPS, and there are stand-ins for that
  in [`coming_tests.rs`](../crates/server/src/moving/coming_tests.rs).
- **The directory that the tests have.** The tests of moving, of new accounts and of
  switching spaces on have a PLC directory of their own,
  [`tools/testkit/src/plc.rs`](../tools/testkit/src/plc.rs). It judges an operation as
  the reference directory does, by its signature, by what it follows, and, if it
  undoes others, by the rank of the key and the 72 hours, and refuses with the same
  status and words. A test can move its clock on. `tools/compare-plc.sh` puts some two
  thousand requests to both: forty DIDs with random histories, good operations and bad
  ones, and every way that was thought of to put one together wrongly. They answer the
  same but for what the file lists at its top.
- **A new DID, stopped anywhere.**
  [`crates/cli/tests/create_account.rs`](../crates/cli/tests/create_account.rs)
  kills the command at each step that a stand-in directory sees, twice over, and at
  180 instants spread over a run, and runs four at once. The store has the keys of
  every DID that the directory has each time, and the same command ends with one
  DID and its account. The tests beside
  [`crates/cli/src/creating.rs`](../crates/cli/src/creating.rs) have directories
  that lag, lose an answer, refuse, or give back something else, and names of the
  test's own for whom a handle leads to. A killed process is not a power cut: that
  what is kept is on the disk before anything is sent rests on SQLite's
  `synchronous=FULL`, and was not tried by cutting the power. The look-up in the
  DNS was tried by hand with a name server of its own in a network with nothing
  else in it; the page over HTTPS with stand-ins, and with this server's own in
  [a closed network](trying-it.md#what-was-tried-and-what-was-not); neither on real
  names, as no test asks the internet.

## not done

- **The real directory.** Nothing here has reached plc.directory over TLS,
  since this session's network intercepts TLS with a certificate authority
  the program does not trust; the reference directory has been reached on
  this machine over plain HTTP.
- **Moving to or from a real server.** Only the reference PDS and other Solar PDSs on
  this machine have been tried, with the commands, goat and what PDS MOOver runs. A
  real move goes over HTTPS to a real PDS and the real directory, with a real email
  code. [What was tried](moving.md#what-was-tried-and-what-was-not) has the list.
- **Leaving by a tool with what is in spaces.** No tool knows of them. `move-out` takes
  them along.
- **Going on with goat** after its `account migrate` stopped on the way out: it begins by
  making the account at the new server, which has it by then. The steps one by one [go
  on](moving.md#away-from-here).
- **Asking once more after a door has refused.** If a tool sends the operation to the
  directory itself then, the DID names this server as after a move whose owner was asked.
  So a repo that comes through a door which is opened after that takes the place of what is
  here, if that was at any other server once, and only the log says how much is gone. Until
  then `solarpds activate` has the account in use with what is here.
- **Following a repo that went back.** `move-in --replace-posts` can put an older
  repo in the place of a newer one. Its records keep the older revision, so
  whoever then asks `getRepo` for what is new since the newer one is not given
  them, and has to read the whole repo once.
- **Keeping the documents of the accounts here up to date** by itself.
  `create-account`, `spaces on`, `plc change`, `recover`, `activate`, `announce` and the
  moves keep what the directory gives them, and any other change is given to the store
  with `solarpds identity`. The server looks at the operations of its accounts once a day,
  but only for what somebody has to see to.
  The documents of other people are looked up where spaces and
  [OAuth](oauth.md) need them and for [services that apps
  name](server.md#services-that-are-looked-up), `did:web` among them.
