# moving an account, and having one back

What to type when an account is to come here, go to another Solar PDS or leave, and
what to do when a machine has died or somebody else has a key. Each part stands for
itself. How it works inside is under [identity](identity.md).

> **Status, 26 December 2026.** The ways on this page were gone through on one
> machine, all but two, with the reference's PDS and its PLC directory, with goat
> 0.2.9, and between Solar PDSs. **None of it has been done on the internet**: not
> with `plc.directory`, not with bsky.social, and on no board. What that leaves open
> is [at the end](#what-was-tried-and-what-was-not). Try it first with an account
> that you could do without.

| what you want | where |
| --- | --- |
| to bring an account here, from Bluesky or any other server | [here](#i-want-to-bring-my-account-here) |
| to go from one Solar PDS to another | [here](#from-one-solar-pds-to-another) |
| to leave for a server of another kind | [here](#away-from-here) |
| to go on after a board or its card has died | [here](#my-board-died) |
| to do something about a key, a card or a password that somebody else has | [here](#somebody-has-my-key) |
| to give the server another name, or the account another handle | [here](#another-name-or-another-handle) |
| to go on with what was cut off, or to call it off | [here](#when-something-stops) |

## before anything

**What an account is.** Everybody knows it by its DID, `did:plc:` and 24 letters,
which never changes. The PLC directory says which server has it, by which handle it
goes and which keys may change that. To move is to copy what there is and then to
have the directory name the new server. Followers and follows go by the DID, and so
they stay.

**A key of your own.** One of the keys that may change the DID is the server's.
Without another one that is yours, whoever loses the machine and every copy of the
store loses the account. So make one, once, on a computer that you trust:

```sh
solarpds plc key recovery.key
```

It writes one line into the file, and prints the half that anybody may see, which
begins with `did:key:`. That half is `<your key>` below, and the same command prints
it again. Copy the line to paper or to a stick, write the DID beside it, and keep it
away from the server. An account that is here already and has none gets one with
`solarpds plc change store.db <did> --recovery-key <your key>`.

**How the commands are written.** What stands in `<…>` is yours to put there.
`solarpds … store.db` is, on a machine set up as in [trying
it](trying-it.md#the-program-its-user-and-the-clock), `sudo -u solarpds solarpds …
/var/lib/solarpds/store.db`. A password is asked for with `--password -`, which
reads one line, so that it is in no list of processes:

```sh
read -rs pw
```

That waits for you to type it, and shows nothing. Typed at the command itself the
password would stand on the screen. The lines that a command prints can be pasted, with
two things to add: `sudo -u solarpds` before `solarpds`, if it is so on your machine, and
where one has `--password -`, `printf '%s\n' "$pw" |` before all of that. What stands in
`<…>` in them is yours to put there.

`solarpds help <command>` shows what a command takes.

Some of the commands show what they are about to do and wait for a `yes`, where nobody
could take it back, or where somebody else has changed the DID and that would go along. For
a script `--yes` says it beforehand.

**A machine that is new** has no store yet, and `solarpds serve` does not start
without one. The first of the commands below makes it. So follow [trying
it](trying-it.md) up to the account, do what is said here in the place of that part,
and go on there with [the server](trying-it.md#the-server) and [the
relay](trying-it.md#the-relay).

**What comes along:**

| | with `move-in` and `move-out` | with a tool of others |
| --- | --- | --- |
| posts, likes, follows, lists, the profile | yes | yes |
| pictures and videos | yes | yes |
| settings and the date of birth | yes, with the account's main password | yes |
| what is in [spaces](spaces.md) | yes, if both servers know of spaces | no |
| passwords and app passwords | no | no |
| the handle | if it is a name of yours. One that is the old server's leads nowhere afterwards, so choose another | the same |

Direct messages are with Bluesky's chat service and at no server.

## I want to bring my account here

Two ways lead here. `move-in` is this program's own and takes everything along. The
other is a tool that you may know from elsewhere, such as goat or PDS MOOver, and is
[further down](#here-with-a-tool). Both need the account's **main password** at the
old server, not an app password, and a code that the old server sends by mail.

First find out which server it is. The part under `services` has its address:

```sh
curl -s https://plc.directory/<did>/data
```

For an account at Bluesky that is a name below `host.bsky.network`, and not
bsky.social.

Then the first run, which only copies. Nothing changes at the old server:

```sh
printf '%s\n' "$pw" | solarpds move-in store.db --from https://old.example.com \
  --handle ann.old.example.com --password - --hostname pds.example.com \
  --recovery-key <your key>
```

It names each step, and ends like this:

```text
did:plc:… is here, deactivated, until the move is finished: 212 blobs copied this time, 0
the records refer to not here
https://old.example.com has been asked to send a code to the account's address by mail.
Finish with:
  solarpds move-in store.db --from https://old.example.com --handle did:plc:… --password -
  --hostname pds.example.com --recovery-key did:key:… --token '<code>'
```

Until then all goes on at the old server. Write nothing there between the two runs:
the second one stops if something is new, and the first is to be run again then.

Before that it shows the handle, the server and the keys that the DID is to have. Look at
the name of the server: with a slip there nobody finds the account.

The second run is that last line, with the code. It has the directory name this
server, and ends with

```text
did:plc:… has moved here: its DID names https://pds.example.com and this store's key for
its repo, and it is active here
it is deactivated at https://old.example.com
```

Then:

1. If the handle was the old server's, give the account another. The server's own
   name does without any DNS record: `solarpds plc change store.db <did> --handle
   pds.example.com`.
2. Start the server if it does not run yet, and [ask the
   relay](trying-it.md#the-relay).
3. Make [app passwords](trying-it.md#the-account) and sign in to the apps again,
   with this server's address.
4. [Make a copy](power.md#making-a-copy) of the store. None from before has this
   account.

### here, with a tool

The server has to be running for this, and to be reached from outside. A tool gets
in only once you have opened a door for the one account:

```sh
solarpds let-in store.db <did> --hostname pds.example.com --recovery-key <your key> \
  --handle pds.example.com
```

It prints a pass, which it shows this once and which is good for a day, and below it
the lines for goat and the words for PDS MOOver, with the pass filled in. For goat:

```text
goat account login -u did:plc:… -p '<password at the old server>'
goat account plc request-token
goat account migrate --pds-host https://pds.example.com --new-handle pds.example.com
  --new-password enve2l-… --new-email any@example.com --plc-token '<code from the old server>'
```

- **The new password is the pass**, in whatever tool. It is no password afterwards:
  make an app password once the account is here.
- The address for mail and the invite code can be anything. There are none here.
- **Give your own key to `let-in`**, and leave the field that a tool may have for
  one empty. A tool takes every other key out of the DID.
- **Write nothing at the old server** from the first line of the tool until its last has
  ended. What an app posts there meanwhile stays there.
- If it stops, run the same line of `goat account migrate` again, with a new code if
  the old one was used. If that says that the account is active here already, only the
  old server is left to be told: sign in there with `goat account login`, and run `goat
  account deactivate`.
- Afterwards look at what `solarpds accounts store.db` says of the account, and in
  the log for what is left to do.

The door closes by itself when its time is over, and stays open until then even if the
account has come. `solarpds let-in store.db <did> --close` closes it at once. Nothing
else ends what a tool can do that has signed in with the pass, not even its own button
for signing out.

## from one Solar PDS to another

This takes all of it along, spaces as well. Nothing is needed but the two machines. The
new one is to be set up [with its service](trying-it.md#the-server) by the second step.

**1. At the new machine**, let the account in and start the server:

```sh
solarpds let-in store.db <did> --hostname new.example.com --recovery-key <your key> \
  --handle new.example.com
sudo systemctl enable --now solarpds
```

`--handle` is for a handle that is the old server's name or below it. One of your
own stays without it. The command prints the line for the old machine.

**2. At the old machine**, run that line, with the path of the store there:

```sh
solarpds move-out store.db <did> --to https://new.example.com --password <the pass> \
  --handle new.example.com
```

If the DID has no key of yours above the server's it asks for a yes first: nobody but
the new server could change the DID afterwards. It says what the DID is to become, sends
the posts and pictures while the account is in use, and then holds writes back for as
long as it sends what has come since, the settings and the spaces:

```text
did:plc:…'s posts are at https://new.example.com, with 212 blobs sent this time
did:plc:… takes no writes here from now on while the last of it is sent. Should this command
be stopped, it takes them again within the hour
what did:plc:… has in 2 spaces is at https://new.example.com too, with 1 blobs
did:plc:… has moved to https://new.example.com: its DID names it, it is active there and not
here
```

**3. At the new one** make app passwords, sign in to the apps with the new address,
[ask the relay](trying-it.md#the-relay) and make a copy of the store. Whose box it is
does not move along, so [name the owner](power.md#who-sees-them) there if you want its
pages.

**4. At the old one** the account is still in the store, not active, and served to
nobody. Look at the new server first and see that all is there. Then this takes it
away for good:

```sh
solarpds delete-account store.db <did>
```

It shows what goes, says whether this store has sent all of it to the server that the
DID names, and asks for a yes. It cannot be taken back. As long as the DID names this
server it refuses. Copies of the store have the account all the same, and what a card has
held can sometimes be read from it after it was deleted. Before you give a board
away, wipe the card.

`move-in` at the new machine is for servers of other kinds. From a Solar PDS it goes
only by a [door out](#away-from-here), with `--without-spaces` and your key.

To go back one day is the same with the two machines the other way round. If
something was written at both, the command stops before it changes anything and
[asks which is to stay](identity.md#public-posts-that-only-the-other-server-has).

## away from here

To a server of another kind there are again two ways. Have a key of your own in the DID
first: without one nobody but the new server could change it afterwards, and `move-out`
asks for a yes before it goes on, which `--yes` gives where the password comes by a pipe.
It asks too if somebody else has changed the DID, and names the rotation keys that go
along: one that is not yours can take the account there as well. It signs with this
store's own key, so no code is needed:

```sh
printf '%s\n' "$pw" | solarpds move-out store.db <did> --to https://new.example.com \
  --password - --email <your mail> --handle ann.new.example.com
```

The password is the one that the account is to have there. `--invite` is for a
server that wants an invite code. If the account is in spaces and the new server
knows nothing of those, the command says so and stops, and `--without-spaces` leaves
them behind.

Whether a server takes accounts in at all is up to whoever runs it, and so is how
large they may be. The reference's PDS takes no repo above 5 MB, which is about
17,000 short posts, likes and follows together, unless `PDS_MAX_REPO_IMPORT_SIZE` is
set there. `move-out` says `413 PayloadTooLarge` then, and nothing has changed.

**With a tool**, open the door out first. It leads to one server and to no other:

```sh
solarpds let-out store.db <did> --to https://new.example.com --handle ann.new.example.com
```

It prints a pass and the lines to run. No mail is ever sent from here: where a tool
tells you to look into yours, `solarpds let-out store.db <did> --code` prints the
code.

- From the first time that the tool signs in with the pass, nothing can be written
  to the account here until it has left or the door is closed.
- **Spaces stay behind.** `move-out` takes them.
- `let-out` wants a key of yours in the DID, above the server's. Whoever has the
  pass and the code has the account, and that key can take it back for 72 hours.
- Each `--code` ends the one before it, also one that you have typed already.

If goat stops halfway, its `account migrate` cannot be run a second time, since the
new server has the account by then. With `<pass>` for the one from `let-out` and
`<new>` for the password that you chose there, this goes on:

```sh
solarpds let-out store.db <did> --code
goat account login -u <did> -p <new> --pds-host https://new.example.com
goat account plc recommended > wish.json
goat account login -u <did> -p <pass> --pds-host https://pds.example.com
goat account plc sign --token '<code>' wish.json > signed.json
goat account login -u <did> -p <new> --pds-host https://new.example.com
goat account plc submit signed.json
goat account activate
goat account login -u <did> -p <pass> --pds-host https://pds.example.com &&
  goat account deactivate
```

The last two are for as long as `solarpds accounts store.db` has the account active here.
If that sign-in is refused, the account has left already, and there is nothing to
deactivate: goat is then still signed in at the new server, and `goat account deactivate`
would switch the account off there. If that has happened, `goat account activate` undoes it.

If it had stopped before the pictures were all there, `goat account missing-blobs`
at the new server names those. Bring them first, each with `goat blob download` here
and `goat blob upload` there.

## my board died

**If you have `account-keys.txt`** from [a board that made its own
account](esp32-c5.md#a-first-account), you have a recovery key, which is the second row
below. `recover` takes that file as it is: write `--key account-keys.txt` where it says
`recovery.key`. The `<did>` is in the file, behind `DID:`. Your posts come back only from a
file of the repo, such as the one that the server's page `/account` lets you download while
it is there. Without one, write `--empty-repo`. If the card still works, `card.py take` has
the store off it with all that is in it, and no recovery key is needed. If the board is
well and somebody else has changed your DID, go to [having an account
back](#having-an-account-back): that has to be within 72 hours.

What can be done goes by what you have.

| you have | then |
| --- | --- |
| a copy of the store | put it on another machine: [after a copy is put back](power.md#after-a-copy-is-put-back). Its keys are those that the DID names, and all that was in it is there again, spaces too |
| no copy, and your recovery key | `recover`, below |
| no copy, no key, and a server that still answers somewhere | nothing to recover: [move](#i-want-to-bring-my-account-here) |
| none of these | the DID cannot be changed by anybody any more. The account is lost |

For `recover` set up the new machine [as far as the account](trying-it.md), with the
same name as before or another, and put these where the user `solarpds` can read
them:

- the file with the key;
- a file of the repo, if you have one: `solarpds export store.db <did> ann.car`
  makes it, and so do other tools for backups. It may be old. What was written after
  it is gone;
- a folder with pictures, if you have one. A copy of `store.db.blobs` will do as it
  is.

```sh
solarpds recover store.db <did> --hostname pds.example.com --key recovery.key \
  --repo ann.car --blobs store-copy.blobs
```

It shows what the DID says and what it is to say, sends one operation that the key
signs, and ends with what is left:

```text
There was no store at store.db. A new one is made.
…
3104 records have come, as the repo was at its revision 3n5l2linlv222.
the operation of `solarpds recover` for did:plc:… has landed. The DID names
https://pds.example.com now.
did:plc:… is active here, and its DID names https://pds.example.com.
Of the files in store-copy.blobs, 212 have come that records name, 0 were here already, and 1
are named by none.
Do now:
  Give the account a password, since it has none any more: …
  Make a copy of the store: no older one has the keys that count now.
  Take recovery.key off this machine: whoever has the key in it can take the account.
```

With no file of the repo, `--empty-repo` begins with nothing, once you have said yes to
that: the DID, the handle and the followers stay, and posts, follows and likes are gone.
If a file turns up later, the same command with `--repo` prints the three lines that put
it in, and what they cost. Add `--handle` if the handle was the old name.

**What does not come back this way** is what was in spaces, the settings and the
date of birth. Only a copy of the store has those.

**For the day that it happens**, have these somewhere else: `recovery.key` with the
DID beside it, and [a copy of the store](power.md#making-a-copy) now and then. If
that is too much, at least the file that `solarpds export` writes. Both the server
and the export can go on at the same time.

## somebody has my key

Find out first whether anything was done with it:

```sh
solarpds plc look store.db
```

For each account it shows the handle, the server and every key, whose each is, what
was done lately, and for how long that can still be undone. The server looks once a
day by itself, and says in its log and in `solarpds accounts store.db` what somebody
has to see to.

| what they have | what to do |
| --- | --- |
| an app password | `solarpds app-password store.db <did> revoke <name>`, which signs out what it signed in |
| the account's password | `solarpds password store.db <did>` makes another, and signs every approved app out |
| the card, the machine or a copy of the store | new keys for all accounts, [below](#new-keys-for-a-store-that-somebody-has), and at once |
| your recovery key | another in its place, [below](#another-recovery-key) |
| the account: the DID names a server that you do not know | [have it back](#having-an-account-back), within 72 hours |

### having an account back

A key can undo what a lower one did, for 72 hours. Yours stands above the server's,
and so you win if you are in time.

```sh
solarpds recover store.db <did> --hostname pds.example.com --key recovery.key
```

It shows what was done and what the DID is to say, and may ask for a yes. If it says
**SOMEBODY HAS A COPY OF THIS STORE**, then the thief signed with this server's own
key. The command has made another by then. Restart the server, and give the other
accounts here new keys as well, as follows.

If the handle is still the thief's, `solarpds plc change store.db <did> --handle
<yours>` sets that right.

### new keys for a store that somebody has

```sh
solarpds plc change store.db --new-keys
```

This makes them and sends nothing, so that there can be a copy that has them: once
they count, no older one can bring an account back. [Make that
copy](power.md#making-a-copy), and then:

```sh
solarpds plc change store.db --new-keys --send
sudo systemctl restart solarpds
```

If keys were waiting from an earlier run, the first of the two says so: whoever has a copy
of the store from since then has those too. Send them, and then do both once more, which
makes others.

Until that has landed it is a race with whoever has the old ones. If an account has
no recovery key both runs refuse to begin, since then only this one machine could
change its DID: give one along with `--recovery-key`, to each of the two. Afterwards
delete the older copies, look at `solarpds app-password store.db <did> list` for
what you did not make, and sign in to the apps anew. What was in the store, spaces and
all, has been read, and nothing takes that back. [If a copy or the card is
lost](power.md#if-a-copy-or-the-card-is-lost) says what each part of it was good for.

A [did:web](#a-didweb) is left as it is by this. For another signing key `solarpds plc key
<key-file>` makes one, its owner publishes the document with that in it, and then
`solarpds identity store.db <document> --any-key` and `solarpds signing-key store.db <did>
<key-file>` have it in use here. Another key for spaces takes a move to another server,
being [deleted here](#from-one-solar-pds-to-another), and coming back: who comes back to a
store which still has the account gets the old keys again.

On a store that has only such accounts the command changes nothing at all, so it ends
nothing of what is signed in: whoever has the copy goes on writing here with an app
password that is in it, though you made it. Before all else [do what ends
that](power.md#if-a-copy-or-the-card-is-lost) for each of them: `solarpds app-password
store.db <did> revoke <name>` for every one that there is, your own too, and `solarpds
sessions store.db <did> revoke-all`.

### another recovery key

On a board the store is on the card: `card.py take` brings it to the computer for this, and `put` takes it
back.

```sh
solarpds plc key new.key
solarpds plc change store.db <did> --drop-key <the old key> \
  --recovery-key <the new key> --key recovery.key
```

`--key` has the old key itself sign that it goes. Nobody can undo that, unless the
command names who can and for how long. If the directory does not say when the DID was
changed, nothing is sent: run it again. Without `--key` the server's own key signs, which
ranks below, and whoever has the old one could undo it for 72 hours. The command asks
before it does that, which is for a key that you have lost and nobody has.

## another name, or another handle

A handle, with the DNS record that the command prints:

```sh
solarpds plc change store.db <did> --handle ann.example.net
```

For another name of the server have it answer under both first: the DNS, the
Caddyfile, and `--hostname` in the service file, then a restart. Then:

```sh
solarpds plc change store.db --hostname new.example.com
```

It asks the new address whether this server is there, and sends nothing for any
account if not. An account whose handle is the old name needs another along, and it
prints the line for that. Keep the old name for a day at least, since others look
only now and then where an account is.

## when something stops

**Run the same command again.** That holds for every one on this page, whatever
stopped it: the line, the power, Ctrl-C, or a directory that did not answer. Each
keeps what it has sent until it knows what became of it, and never sends a second
one in its place. Once a move is made, that command also does the last step, which is
at the other server: one that is stopped just before it leaves the account active at
neither server after `move-out`, and at both after `move-in`.

- `solarpds accounts store.db` says what is under way for each account, and which
  command goes on with it.
- **To call it off** there is `--close`: `solarpds move-out store.db <did> --close`,
  the same with `let-in` and `let-out`, and `solarpds plc change store.db <did>
  --close`. If something was sent, it has the directory take back what it can. Where
  that is refused, `--forget` lets go of it, and says who could still send it. Where
  the move is made already it says that this is too late, and what finishes it.
- **A `move-in` after its first run** has sent nothing. The account is as it was at the
  old server, and there is only a copy of it here, which `solarpds delete-account
  store.db <did>` removes.
- An account whose DID names this server and that is not active here: `solarpds
  activate store.db <did>`, which asks the directory first. But if the store was [put
  back to a copy](power.md#after-a-copy-is-put-back) from while the account was elsewhere,
  the command that it came home by comes first, and brings the rest.
- **The pass of a Solar PDS is refused**: it is good for one move, and for a day. At that
  server `solarpds let-in <store there> <did> --hostname <its name> --new-pass` prints
  another. That also helps where the move is made and only its end is missing.
- **The settings cannot be sent** by `move-out`: it stops, and the account goes on here.
  `--leave-preferences` has it go without them.
- `this account is being copied to another server`, in an app: a move is under way.
  It passes with the move, or an hour after one that was cut off, or with `--close`.
- While [writes are closed](power.md), or the machine's clock is ahead, none of
  these begins.

## a did:web

Its document is on a host of its owner's, and no directory is asked. Each command
here copies all there is, prints the document that has to be published and where,
and stops. Publish it, run the same command again, and it finishes. A tool of others
stops at that point too: publish what `let-in` printed, then activate the account
here and deactivate it at the old server.

## what was tried and what was not

On 26 December 2026, on one machine, each server a process of its own, over plain
HTTP and with the reference's PLC directory:

- **Here with `move-in`** from the reference's PDS 0.7.3: posts, a picture,
  settings, a date of birth, a space of the account's own and a place in one of
  somebody else's, with a recovery key.
- **Here with goat**, by the lines that `let-in` prints, also after a code that was
  wrong. PDS MOOver 1.2.0 was run as the class that its page uses, and not in a
  browser.
- **From one Solar PDS to another** with all of the above, from there to a third by
  `recover` after the second was killed and its store deleted, and from there to the
  first, where the account had been deleted before.
- **From one Solar PDS to another with `move-in`**, by a door out, with a picture
  and without spaces.
- **Away with goat** to the reference's PDS, by the lines that `let-out` prints, and
  by the longer way above after a code that was wrong. **Away with `move-out`** to
  the same is part of `tools/compare-moving.sh`.
- **A thief** with a copy of the store, who moved the account to a server of their
  own: the log of the first server said so when it started, `recover` had the
  account back, new keys went to the other account, and the copy could do nothing
  after that.
- **A larger account**, of 20,200 posts and 200 pictures: from one Solar PDS to
  another in two seconds, to the reference's in five and here again in one, all on
  one fast disk. Neither server had more than 17 MB of memory at any time.
- **Another recovery key, another handle**, a recovery key for an account that was
  made without, and an account ended and deleted for good.

Tests go on from there, with answers that are lost and commands that are killed:
[how it is checked](identity.md#how-it-is-checked).

Not tried:

- **The internet**: `plc.directory`, bsky.social or any other server that people
  use, TLS between two of these, a code that came by mail, a relay and an app that
  see an account arrive. What bsky.social wants of whoever leaves it is what its
  published code asks for.
- **A board**, a slow card, a home line, all of which make a large account take far
  longer.
- **`plc change --hostname`** between two real names: the tests give it a stand-in
  for the new address.
- **A `did:web`** from end to end: its document is read only over HTTPS, and there
  were stand-ins for that.
- **Any PDS but the reference's** at the other end, and goat at any other version.
