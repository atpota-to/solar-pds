# power

Step 6 of the [build plan](build-plan.md) is the solar part: the box runs
from a battery a panel charges, and goes through the five power states the
[feasibility study](feasibility.md#five-power-states-with-a-gap-between-sleeping-and-waking)
sets out. This page is the server's part of that. The supervisor
microcontroller that reads the battery, cuts the Pi's power and drives the
e-ink screen is not built, and nor is the front door's reply while the box
sleeps; both need hardware or an account this work has not had. What is
built is what the supervisor, or a script standing in for it, tells the
server, and what the server does about it.

A server on the wall needs none of that, and says awake unless somebody closes writes by
hand, as for a copy. What it needs from this page is [making a copy](#making-a-copy), and
what to do [after one is put back](#after-a-copy-is-put-back).

## the states

| state | writes | what else |
| --- | --- | --- |
| awake | open | everything as it always was |
| thrifty | open | exports and videos, the answers that can hold a connection for a long time, one at a time instead of four; [a page of somebody's own](trying-it.md#a-page-of-your-own) loads no pictures, in this state and in all below, though its feed names them |
| winding down | closed: 503 with `Retry-After` | the write-ahead log is moved into the database file, so that the file alone holds the store when the power goes |
| asleep | closed: 503 with `Retry-After` | wound down: the store is checkpointed and the power can go; nothing runs once it has, and the store says asleep when it starts again |
| waking | closed: 503 with `Retry-After` | until the wake checklist passes |

A store that has never been told is awake, so a server with no supervisor
behaves as it did before. The state is kept in the store (schema version
10), so the server and the command line, two processes, agree on it; the
server reads it as each write or long answer comes in, and nothing in it
wakes on a timer. So exports and videos that began while awake go on to their
end when the box becomes thrifty, up to four of them. Until the last is done a
new one is told 503, unless the reader of one has stopped. With the state goes
the kernel's name for the boot of the machine it was set in
(`/proc/sys/kernel/random/boot_id`), so that a state left from before the
machine last started is told from one set since.

A write refused while writes are closed is turned away before anything of it is
read: no token checked, no body taken in. Writes are `createRecord`,
`putRecord`, `deleteRecord`, `applyWrites`, `uploadBlob`, `putPreferences` and
those of [spaces](#spaces-while-a-box-sleeps). Signing in, refreshing and
signing out are not refused, so that the app stays signed in through a night, and
nor is [revoking an app password](server.md#what-one-app-password-can-do-to-another);
reading and the firehose go on as long as the server runs. The refusal is
`ServiceUnavailable` with `Retry-After` set to what the supervisor gave, or
when it gave nothing an hour while winding down or asleep and a minute while
waking.

The store refuses too, inside the transaction of every change to a repo or
what goes with it: records, uploads, preferences, imports, activation,
identities, new accounts and signing keys. So a write whose body was still
arriving when winding down began is refused when it comes to be kept, and
so is one from the command line (`write`, `import`, `move-in` and the
rest): once `wind-down` has closed writes, no repo changes, and a change
that began before is finished, and checkpointed, first. What goes with
signing in, and the battery's readings, are still kept, and are synced
like everything else. A write the store refuses this way is told 503 with
`Retry-After`, as one turned away at its head is. So is a write to an account that
takes none [while a copy of it is taken elsewhere](store.md#an-identity-on-its-way),
though the server is awake: it is told when that is over, an hour at most, or five
minutes if nobody knows.

`create-account`, `move-in` and `move-out` look before they send anything
to the PLC directory, and refuse while writes are closed, as an operation
in the directory cannot be taken back. A wind-down can still begin while
the directory answers. `create-account` then keeps the account it has
published whatever the state, as nothing answers for a DID in the directory
until its account is here, and puts its keys back if they were given up while
it ran. The store takes no other change of that kind while writes are closed.
If it is stopped before the account is made, its keys are in the store, and the
same command goes on [once writes are open](identity.md#a-new-did). `move-in --token`
leaves the directory naming this server with the account not yet active
here; running it again once writes are open finishes the move. `move-out`
too: if writes close between what it sends to the directory and the answer to
that, the DID names the new server and the account may be active nowhere until
they are open and the same command has run again.

How full the battery is, what comes in from the panel and what is drawn can be kept
beside the state, as something else [read it](#readings-of-the-battery-and-the-panel).
How full it is, everybody can see, and the rest [the owner](#who-sees-them). It changes
nothing by itself: the thresholds are the supervisor's to hold.

## the commands

```text
solarpds power <store> [awake|thrifty] [--battery <percent>] [--sun <watts>] [--draw <watts>]
               [--for <seconds>] [--capacity <watt-hours>] [--zone <+0100>]
solarpds power <store> -
solarpds owner <store> [<handle or DID> | --nobody]
solarpds wind-down <store> [--retry-after <seconds>]
solarpds wake <store> [--crawl <relay>]... [--hostname <name>] [--trust-clock]
solarpds copy <store> <folder>
solarpds serve <store> --hostname <name> --waking ...
solarpds serve <store> --hostname <name> --copy-to <folder> ...
```

`serve --waking` starts the server with writes closed, in the waking
state, until `wake` passes; unless writes were opened since the machine
last booted, as when the server is started again after a crash or an
upgrade, when it leaves them open. It closes them under the lock that it
looks under, so what a `wake` at the same moment has opened stays open. The
boot is told by the name the kernel gives it
(`/proc/sys/kernel/random/boot_id`), kept with the state; where there is none,
every start closes writes.

`power` shows the state and the last reading, keeps [a
reading](#readings-of-the-battery-and-the-panel) that it is given, and moves between
awake and thrifty, where writes are open. It does not open writes that are
closed: only `wake` does that. It looks at the state and sets it under one
lock, so a `wind-down` at the same moment stands, and it keeps the boot
writes were opened in, so that moving to thrifty does not make a state left
from an earlier boot look new. On a store never told, it keeps no boot:
`wake` has not opened writes in this one.

`wind-down` closes writes. If another program is writing to the store at that moment, as
while a repo is imported, it says so and waits, for a minute at most. After that it
fails, and writes are open still. Then it checkpoints the write-ahead log. Each try
waits a tenth of a second at most behind a write or a reader, such as an
export, which keeps part of the log in use, so that it holds up nothing
else for long; it tries for ten seconds. Then it sets the state to asleep,
if nothing has changed it meanwhile, and empties the log again of that
write and any sign-ins since. It looks at the state once more, and says
the power can go only if it is still the asleep it set. If another command
changed the state at either look (a `wake` that opened writes, a
`serve --waking`, a second `wind-down`), it says so and fails, and does
not say the power can go. If the log cannot be emptied the first time, it
says so and fails, and the state stays winding down: what is in the log is
safe in it, since every commit is synced, so the store is whole either way
and only takes longer to open; running `wind-down` again finishes it. If
it cannot be emptied the second time, it says so, and that the power can
go, for the same reason. While it runs it holds a lock on a file beside the
store (`<store>.wind-down`), and `wake` does not open from asleep while the
lock is held; a second `wind-down` waits for the first. Once it has said the
power can go and stopped, a `wake` opens writes: only the supervisor can
keep `wake` from running between then and the power going.

`wake` is the wake checklist, from the feasibility study, as far as the
server's part goes:

1. Writes are closed (the state is waking) if they were open.
2. The clock is no earlier than the newest commit, the last firehose event or
   the newest revision in a space in the store. Every commit's revision is its
   time, those of repos in spaces and of the spaces kept here too, and revisions
   and event times must only go up; a board with no battery-backed clock that has not
   yet been told the time is behind them. This catches a clock that is behind,
   not one that is wrong and ahead of the newest commit, which the server finds
   out only [once somebody has answered it](server.md#a-clock-that-is-wrong). So
   `wake` belongs
   after the system has the time from a real-time clock or NTP, for instance
   after `systemd-time-wait-sync`. On Raspberry Pi OS, fake-hwclock restores
   at boot the time it saved at shutdown, which is already past every commit,
   so the check is unlikely to fire there; it matters on a board that boots at
   1970. A store whose newest time ran ahead of the true one, after a clock
   that was wrong, keeps writes closed until the clock passes it, or until
   `wake --trust-clock`, which says so and goes on: revisions then follow on
   from the newest one, and relays take none of them until [`solarpds
   renew`](store.md#the-numbers-of-events) has been run for the account. After
   that `wake` opens without it, unless something was written in a
   [space](spaces.md) while the clock was ahead. Nothing brings that back, so `wake`
   needs the flag until the day it is dated has come, also where [a
   service](#with-systemd) runs it in each boot. With the flag there, nothing stops
   writes on a clock that is behind, so take it out again after that day.
3. SQLite's quick check of the whole file finds nothing wrong. Opening the
   store has already replayed the write-ahead log.
4. The identities of the accounts are [looked
   at](server.md#looking-at-the-identities), all of them within ten seconds, so that a
   store that was put back from a copy takes nothing for an account that has moved
   since. Without an answer writes open all the same, and `wake` says so.
5. Writes open: the state is awake. This is done from waking; from asleep,
   as `wind-down` leaves a box it has finished with, if it was asleep when
   `wake` began and no `wind-down` was still running then (a wind-down that
   runs while `wake` does stands, and `wake` says to run it again if the
   power is to stay); and from a winding
   down left by an earlier boot, as a box whose power went before it
   finished leaves it. Not from a winding down set in this boot: that one
   is under way, or was stopped part way, and `wake` says to run
   `wind-down` again first. Uploads waiting for the post they were made for
   get a fresh hour, since theirs may have run out while the box slept;
   none are cleared while writes are closed, nor when the store is opened
   with a state that may be left from an earlier boot, when the clock may
   not yet be right: one from another boot, one with no boot, or any on a
   machine whose kernel names none. The hourly clearing makes up for it
   once writes are open.
   What was on its way for an account's identity is settled then.
6. Each relay given with `--crawl` is asked to read the server again,
   under `--hostname`, so that relays that marked it gone while it slept
   come back from their cursors. Asked after writes open, so that a relay
   slow to answer, or not there, keeps nothing closed. This asks once. A server
   running with [`serve --crawl`](server.md#asking-relays) asks nothing while
   writes are closed. It hears that they are open, asks for what became due
   meanwhile, and goes on until the relay says yes. A relay named to both can be
   asked twice.

If the clock or the quick check fails, `wake` says why, writes stay
closed, and it can be run again. The study's checklist serves reads only
after the store is checked; here reads are served from when the server
starts, as the checks do not touch what is read.

## readings of the battery and the panel

Whatever can run a command can tell the server how the battery is. [Reading a
battery](battery.md) has a helper for Anker SOLIX power stations and a script for
anything else. None of it is needed: a server that is told nothing shows nothing.

```sh
solarpds power store.db --battery 72 --sun 7.7 --draw 4.1 --for 300 --zone "$(date +%z)"
solarpds power store.db
```

```text
awake: writes open, since 2026-12-14T09:20:11.000Z
battery 72%, sun 7.7 W, draw 4.1 W, read 2 min ago (2026-12-26T13:40:05.210Z)
```

| flag | what |
| --- | --- |
| `--battery` | how full it is, a whole percentage. [Everybody sees this one](#who-sees-them) |
| `--sun`, `--draw` | what comes in from the panel and what goes out, in watts, with up to three places after the point |
| `--for` | over how many seconds the two are the mean, an hour at most |
| `--zone` | how far the clock on the wall is from UTC, as `date +%z` writes it, for the hours and days. Kept until another is given |
| `--capacity` | how much the battery holds when it is full, in watt-hours. Given once; 0 forgets it |

The battery of an old laptop, and a smart plug, here a Shelly of the second generation or
later. [A script and a timer](battery.md#something-else-than-an-anker) have either run
every five minutes:

```sh
solarpds power store.db --battery "$(cat /sys/class/power_supply/BAT0/capacity)"
solarpds power store.db --draw "$(curl -sm 10 'http://192.168.1.50/rpc/Switch.GetStatus?id=0' |
  grep -o '"apower":[0-9.]*' | cut -d: -f2)"
```

**A reading is the mean since the one before.** With `--for` it speaks for as many
seconds as it says, but for none that the one before spoke for. Without, it speaks for
the time since that one, if that is no more than 40 minutes and the machine was not
started meanwhile, and otherwise for none. So what nobody measured is a gap in the
hours, and never a guess. A reader that measures now and then, and not all the time,
does best without `--for`.

**What a reading leaves out is not known**, but for the capacity and the zone, which
stay. So one thing only can report. If two do, each takes away what the other said.

What is kept is the last reading, what they come to by the hour for the last 840 hours
that have any, which is five weeks, and by the day for 3,660 days, ten years. Older ones
go as new ones come. Nothing wakes the server for it: it looks when a page is asked for.
Readings are taken while writes are closed too, and not on a full disk: there the state
cannot be set to thrifty either, and of all these only `wind-down` [has
room](store.md#what-is-there). The Power page shows the last 24 hours and seven days. The
rest is kept for later, and nothing shows it yet.

**How long the battery would last** is said by how it fell, and not by what it holds and
what is drawn, since a battery uses some itself that no figure here has. It goes by the
last hours in which nothing came in, as a rule those of last night. If the battery fell
faster in the last two to four whole hours, as under a grey sky with more drawn than by
night, it goes by those, until the battery is fuller again. So an hour with a kettle in it
makes the time shorter for up to four hours. Less than five points of a hundred are too
little to say anything by, and then nothing is said.

On a disk with ext4 here, x86-64, each reading wrote between 40 and 70 KB while a server
had the store open, so one every five minutes comes to 12 to 20 MB a day. Without one it
was some 100 KB, since the command then empties the store's log each time as it ends. An
SD card was not measured.

With `-` in the place of the flags, the same words come on standard input, 500 bytes at
the most. This is what a program that is trusted with less than the store is given, as
the socket in [reading a battery](battery.md) does: figures are taken from it and
nothing else, no state and no other store, and one that comes less than a minute after
the last is refused before anything is written. It says nothing when all is well.

### who sees them

**How full the battery is, everybody can see**, for a day after it was read: in the bar at
the top of the server's own pages, but for the one that asks whether an app may be let in, on
its front page and at [the status endpoint](#the-status-endpoint).

Whoever looks every few minutes for some weeks can work out about where the panel stands.
When the battery begins to fill in the morning and when it stops says the time zone, and the
place to some hundreds of kilometres. How fast it fills from one hour to the next says when
clouds went over, and weather records say where they did. In 2017 two researchers [found
where solar panels stood that way](https://par.nsf.gov/biblio/10062543), from the power that
came out of them in each hour, to within some 5 km on average, as their abstract has it. The
charge of a small battery in whole percentages says less than that. In a simulation of four
weeks half of the guesses were within 25 to 105 km of the panel, by the size of the clouds and
how good the weather records were, and within 75 to 135 km where the battery was full by noon.
The clouds in it were made up, so that is a rough size and no more. It has not been tried with
a real battery here.

It shows as well when the battery is nearly empty, and so when the server may be about to go.
If other things hang on the same battery, it shows when they are switched on, and so when
somebody is at home. A battery that the wall keeps full, as a laptop's is, shows when the
power was cut, and many power companies publish when and where that was.

There is no switch for it. Whoever wants none of that known leaves `--battery` out of the
readings, and then the Power page has no charge either, nor how long it would last. The
[helper for Anker stations](battery.md) always says it, so whoever wants that cannot use the
helper as it is. A reading without a charge takes the last one away: after `--battery 50` to
try it, `--draw 4` does.

**The rest is for one account**, that `solarpds owner` names, on the pages Power and The box
of [this server's own pages](oauth.md#the-places): what comes in and what is drawn, what the
battery holds, the hours and the days, and the time zone. The first account that
`create-account` or `move-in` brings into an empty store is named by itself, and the command
says so. After `move-out`, `let-in` or `recover` it is named with `solarpds owner`. The same
goes for a `move-in` that was cut off and that the server or a second run brought to its end;
that run says so. As long as nobody is named, nobody sees those pages. Everybody else who has
an account here is told that they are not for them.

```sh
solarpds owner store.db alice.example.com
solarpds owner store.db
solarpds owner store.db --nobody
```

The second says who it is. An account that moves away stays the owner, but its password
ends with the move, so the two pages open for nobody until `solarpds password` gives it
another or another account is named. If it is deleted here, the box has no owner any more.

What comes in from the sun, in watts, says more closely than the charge where the panel
stands, which is why it stays one account's. If the name of the server leads to a line at
home, the address alone tells the town, more or less. Behind a tunnel or a proxy it does not,
and then the charge is the better clue.

## making a copy

A copy of the store is its file and, once somebody here has a picture or another
file, the folder `<store>.blobs`. The server can make one a day by itself, and go on
reading and writing meanwhile:

```sh
solarpds serve store.db --hostname pds.example.com --copy-to /mnt/copies
```

`/mnt/copies` is a folder on another disk or a USB stick. It then has `store.db` and
`store.db.blobs`. A picture that is there already is not copied again. The new file takes the
place of the one from before only once all of it is written, so the folder has a whole copy
at any moment, whatever is unplugged or cut off, except before the first is done.
[The box](#who-sees-them) says when the last was made, and what kept the next from being
made if something did. The same goes to the log once.

A copy is replaced only if this store made it itself, which it knows by a list of when it made
each one. The same store from before, on a spare card or put back from an older copy, does not
have the newer copy in its list, and that one is left as it is: it may be the only place where
what was written since still is. The server says so and makes none until that file is moved
away, or it is given another folder. The same goes for a copy with a `-wal` or `-journal` file
beside it, as one has that a server was started on, and for a folder where only
`store.db.blobs` is left, if there are pictures in it that this store does not have. Move all
of it together, `-wal` and `-journal` with the file: what was written last may be only there.

- **When.** A day after the last one, beside the first request from then on, and once a week
  while power is `thrifty`. None is begun while the store is asleep, and one that is under way
  is given up when `wind-down` closes writes. If one fails it is tried again in an hour.
- **A picture that is missing or damaged here** and that the copy does not have yet does not
  keep the rest from being copied, and is named in the log and on The box. One that the copy
  has already is not looked at here again, so nothing says if it is lost here later.
- **One at a time.** The folder is locked while a copy is made in it, and a second one is
  refused meanwhile. A network share that knows no locks is used without.
- **One copy, and not one for each day.** What somebody deleted yesterday is not in today's.
  Two sticks that take turns give an older one: the server makes a new copy on whichever is
  there, if that one's is a day old.
- **The first copy is not made on the store's own disk, nor on the system's**, since that is
  what a stick that is not mounted looks like, and the copies would fill the disk they are to
  guard against. If it is meant all the same, `solarpds copy` makes the first, and the server
  goes on from there.
- **Anybody who has the copy has the accounts.** Nothing in it is encrypted: it has the keys
  of all of them. Keep the stick where nobody else can read it.
- **A stick with FAT32 or exFAT** keeps no word of who may read a file. Mount it for the server
  alone, with `uid=solarpds,gid=solarpds,umask=077`. The box says so if others can read the copy.
  FAT32 also has no file of 4 GiB or more, which is a matter for the store's own file once an
  account is very large, and its folders have room for about 10,900 pictures and videos of
  one account: with more than that no copy is made, and the reason given is that no space is
  left. exFAT and ext4 have neither limit. Whether the store is on such a file system is another question, and it
  should not be.

`solarpds copy store.db /mnt/copies` makes the same copy at once, whether a server runs or
not. Do that after every `create-account` and every `move-in`: the account is in no copy from
before, and neither is the key that signs for it.

Under systemd, as in [trying it](trying-it.md#keeping-it-running), the server runs as the user
`solarpds`, and a new disk with ext4 belongs to root. Give that user the folder once the disk is
mounted, since the folder below it is another one:

```sh
sudo install -d -m 700 -o solarpds -g solarpds /mnt/copies
```

A stick with FAT32 or exFAT has no owners, and the options above do it instead.

The server may also write in its own folder only. With `sudo systemctl edit solarpds` it is given the other one. Take the line
`ExecStart=/usr/local/bin/…` from `systemctl cat solarpds` and put `--copy-to` behind it:

```ini
[Service]
ReadWritePaths=-/mnt/copies
ExecStart=
ExecStart=/usr/local/bin/solarpds serve /var/lib/solarpds/store.db --hostname pds.example.com --listen 127.0.0.1:583 --crawl bsky.network --copy-to /mnt/copies
```

The hyphen lets the server start when the folder is not there. Mount the stick before the server
starts. It was not tried what the server sees of one that is mounted later under these rules, nor
were they tried with a real stick: `sudo systemctl restart solarpds` after mounting it leaves no doubt.

### by hand

What follows needs nothing but `cp`, and makes a copy for each day. Both parts are copied while
the store is asleep. The server can go on running: it answers whoever reads, and tells whoever
writes to come back later.

```sh
solarpds wind-down store.db
sudo mkdir -p /mnt/copies
sudo mkdir -m 700 /mnt/copies/2026-12-24
sudo cp store.db /mnt/copies/2026-12-24/
sudo cp -rL store.db.blobs /mnt/copies/2026-12-24/
solarpds wake store.db
sudo ls -l /mnt/copies/2026-12-24
```

The last line shows the copy: a file as large as the store, and the folder if there is one.

On a machine set up as in [trying
it](trying-it.md#the-program-its-user-and-the-clock) the two of `solarpds` begin with `sudo
-u solarpds`, and `store.db` is `/var/lib/solarpds/store.db` in all of them.

Copy once `wind-down` has said that the store is checkpointed, and run it again
if it has not. `wake` is needed whether the copying went well or not: nobody can
write here until it has passed. With `-L` what is behind a link is copied too, if
the folder is one. A copy that is made over the last one leaves none if the power
fails meanwhile, and so each has a folder of its own here.

Nothing in a copy is encrypted. It has what everybody here wrote in spaces, the
keys that sign for the accounts here, and the key that can change their
identities, so keep it where nobody else can read it.

`store.db.spare` need not be in a copy: it is [room for a full
disk](store.md#what-is-there), and the server makes another.

Make a new one after every `create-account` and every `move-in`: the account is
in none from before, and neither is the key that signs for it.

## after a copy is put back

A copy is asleep, however it was made, and older than what others have read from the box
since. Put back the latest there is.

An account that has come here since, and was never here before, is not in it,
though its identity names this server, and is active nowhere. The server it came
from still has it as it left, deactivated, and makes it active only once the
identity names that server again. With your recovery key, and a file of the repo,
[`recover`](moving.md#my-board-died) has it back here instead.

Stop the server, and put the file and the folder where they were. See that
nothing of the old store is left beside them: its `-wal` and `-shm` files are the
ones to look for, with `sudo ls` where the folder is closed to you, since a `*` of
yours finds nothing there. An older file with a newer `-wal` beside it is read as a
mix of the two times, and nothing need notice. Both have to belong to whoever the
server runs as, and the file has to be closed to everybody else (`chmod 600`).
In a copy that `--copy-to` or `copy` made, the folders in `<store>.blobs` are called by
letters and digits and not by DIDs, whose colons a FAT stick does not take. They get their
names back when the store is opened. Then:

1. `wake`, once the machine has the right time.
2. `solarpds spaces check`, which says whether everything in spaces came
   through whole.
3. For each account that has moved away since the copy was made and has not come
   home, `solarpds deactivate`, and then the `move-out` that it left by once more.
   It is active here again as it was then, and what others here write in the spaces
   it keeps goes no further than this server. If a space of its own was changed at
   the new server since, the command says that it is not let go of here, and with
   which `--let-go` it is. What is at the new server stays as it is. If the line from
   then had `--replace-posts` or `--replace-preferences` in it, leave them out now: they
   answered what was there on that day, and if the account is not active there, what was
   written since would go without a question. The run asks where it has to.

   Where the new server is a Solar PDS, the pass from then is spent. `solarpds let-in
   <store> <did> --hostname <its name>` at that one gives another, which is only good
   for this.

   An account that has moved away since and has come home again as well is in use
   here already, as it was on the day of the copy, and there is nothing to do for
   it in this step. What it wrote while it was away is at the other server, and not
   here.

   An account that was away when the copy was made, and has come home since, is
   in it as it was when it left, deactivated, and is active nowhere. The first
   run of the `move-in` that it came by prints the command that finishes its
   move once more, with what it has in spaces at the other server. A space that
   was changed here as well, by the copy, stays as it is in the copy, and the
   run names it. If the other server does not let it in, that run asks for its
   DID first. If it has no account there any more, the command says what to do
   instead. If that server is gone, it finishes the move without what was
   written there. It does the same if that server is only asleep, and nothing
   brings the rest afterwards, so wait until it answers. If the directory has
   another address for that server than the one that was given, the run says
   what to do if the two are one server, and what if not. If it came here more
   than once, the `move-in` that counts is the last one. With the address of an
   earlier server the first run names the last by the directory's log.

   If it came home by the `move-out` of another Solar PDS, and also if such a
   `move-out` to here was not done when the copy was made, that command brings the
   rest: `solarpds let-in` here gives another pass, and with it the same `move-out` runs
   once more at the other machine. It says that it finishes the move, sends what is
   newer than the copy, takes out of the public posts what was deleted since, asks where
   it cannot tell, and makes the account active here.
   If it is stopped halfway, the same line goes on. Do that before anything is
   deleted there, and not `solarpds activate`, which makes it active as it is in the
   copy. `plc look`, the log and `accounts` name both, as they cannot tell which it
   is. If it was made active already, the same `move-out` changes nothing. It names the
   public posts that are only at the other machine, or not here as they are there, and
   the line that brings those that are missing here. One that was changed there and is
   here as it was before is left to its owner. It says nothing of the settings, nor of
   what the account wrote in spaces: `solarpds spaces export` there and `solarpds
   spaces import` here [take that along](spaces.md#the-commands), a space at a time. A space of its own that was let go of at both by then does not come back.
   The run that finishes the move names it, with the way to what the account wrote in
   it.

   That run can also end with a refusal of this server, which says how many records are
   here that are not in what comes. Then the account had left here with another program
   than `move-out`, and something was deleted or changed while it was away: nothing in the
   copy tells that another server ever had these. Nothing is gone yet. If they may go, the
   `let-in` that the answer names, with `--replace-posts`, allows it, and the same
   `move-out` goes on. `solarpds export` here keeps them in a file before that.

   What either of these two posted in public while it was away is still at the
   other server, and `solarpds bring-posts` [fetches
   it](identity.md#public-posts-that-only-the-other-server-has) once the account is
   active here. If the copy is from before the account first went there, that takes
   `--all`, which also brings back what was deleted here since. A preference that
   was changed there is not brought by anything.
4. `solarpds spaces renew --trust-clock`. Without it, those who follow the
   accounts here in spaces take nothing new from this server. It names the third
   step once more, for whoever has not done it. It changes nothing but the
   revisions, which are of that day from then on. If a move asks one day [which
   of two is to stay](identity.md#a-space-that-both-servers-have-something-of),
   what was written at the other server since the copy was made is later than
   what is here from the copy all the same.
5. A new [account password](oauth.md#using-it) for each account that has one,
   since the copy still has apps in it that were signed out of later. An app
   password that was revoked later is back too, and has to be revoked again.
6. Start the server, and look at the spaces the accounts here keep, each of
   which is as it was on the day of the copy. Somebody who was taken off the
   list since is on it again, a space that was deleted since is there again, a
   rule that was made stricter since is the older one, and a record deleted
   since is back, there and in anybody else's space. `solarpds spaces list` says
   which spaces there are and how many members each has. There is no command
   that puts the rest right: that is done with the app each space is for. Until
   it is done, the older list and the older rule say who is let in.

On a store nobody has used spaces on, the second looks at 0 repos, the fourth
says that there is nothing to renew, and there is nothing for the sixth to look
at. Why the fourth is needed is in
[spaces](spaces.md#after-a-copy-was-put-back).

The copy also has the [readings of its day](#readings-of-the-battery-and-the-panel),
and the account that was the box's owner then. If that has changed since, `solarpds
owner` names the right one again.

Nor does the copy know of recovery keys that you changed with `plc change` since. The log
and `accounts` say then that the DID has other rotation keys than before, and name
`recover`. That is not for this: it would take the new keys out again, and says that
somebody has a copy of the store. If `solarpds plc look` shows the keys that you chose,
`solarpds plc change <store> <did> --recovery-key <did:key>` with one of them says that
they are right. It asks first and sends nothing, and the word of it ends there.

The public repo needs no such step. Its events are [numbered by the
clock](store.md#the-numbers-of-events), so a relay takes what is written from now
on, if the machine had the right time at the first step. There are two cases in
which it does not, both from a clock that was once ahead while a relay read, with
a copy from before that:

- By more than five minutes: the relay is turned away, and the server's log has a
  line with `FutureCursor` and the number that the relay stands at. What is
  written here from then on never gets to it, also not once it is that time. If it
  is a relay you have asked, and the clock is right, run `solarpds number-past
  <store> <number>` and ask the relay again, with `solarpds request-crawl`. It
  takes what is written after that command. So look at the log soon after the
  server has started, and [read what the command
  does](store.md#the-numbers-of-events) first.
- By a few minutes: the relay reads on, but leaves out what an account writes until
  the clock is past the last revision it had of it. Those posts do not get there
  later. Nothing here says so, and after those minutes it is over.

What was posted in public after the copy was made is lost here, and others go on
showing it. An app cannot delete it, since it is not here, and nothing here does it
by itself. What there is to do goes by the post's address, the last part of which
is its record key: write any post under that key, and delete it.

```sh
echo '{"$type":"app.bsky.feed.post","text":"","createdAt":"2026-12-25T00:00:00.000Z"}' > /tmp/any.json
solarpds write store.db <did> create app.bsky.feed.post <record key> /tmp/any.json
solarpds write store.db <did> delete app.bsky.feed.post <record key>
```

Both go out to whoever reads this server, and the first can be seen until the
second has arrived. That the two are written and sent was tried. Whether Bluesky's
AppView then takes the old post down was not. A post that was deleted since the
copy is back here and stays gone elsewhere.

## spaces while a box sleeps

What the accounts here wrote in [spaces](spaces.md) nobody can read while the
box is off, and nobody is let in to the spaces they keep. Nothing that was
written is lost. What others see meanwhile, what each state above means for
spaces, and what the server does once writes are open again are in
[spaces](spaces.md#while-this-one-sleeps). All of it was tried with the clock
moved by a test, and not over a real night.

## if a copy or the card is lost

Whoever has the card, or a copy of the store, has all that is in it: what the
accounts here wrote in [spaces](spaces.md), what they told their apps, such as a
date of birth, and every key. No password is in it, only what one is checked
against, and those that the program makes are too long to be found out from
that. Nothing of it can be taken back. What can still be done with it, and what
puts an end to that:

| what they have | what it lets them do | what ends it |
| --- | --- | --- |
| what the signed-in apps are known by | read and write here as the account | signing them all out |
| the key that an account signs with | pass for the account at Bluesky's services, its direct messages included, and send files to this server | a [new key](moving.md#new-keys-for-a-store-that-somebody-has) |
| the key for spaces | answer for the account's server in spaces | a new key |
| the rotation key | give the identity to another server, or to other keys, for good | a new key. What was done already, only your recovery key, and only for 72 hours |

So do these at once, for each account that `solarpds accounts store.db` names.
If the machine is gone too, put the latest copy on another one first, [as
above](#after-a-copy-is-put-back). All of them may be done while the server
runs, and [on a full disk](store.md#what-is-there) as well.

```sh
solarpds app-password store.db <did> list
solarpds app-password store.db <did> revoke <name>
solarpds sessions store.db <did> revoke-all
solarpds password store.db <did>
solarpds plc look store.db <did>
```

The second is for every name that the first one shows, and then each app is
given a new one. The fourth is only for an account that has a password. The last
shows where the identity leads, whose each of its keys is, and what was done with
it lately. If somebody has changed it, you have 72 hours from then to [have the
account back](moving.md#having-an-account-back) with your recovery key.

If a door was open when the copy was made, for [a tool that moves the
account](moving.md#here-with-a-tool), `solarpds let-in store.db <did> --close` ends that
as well. Signing everything out does not.

That leaves the keys. [`plc change --new-keys`](moving.md#new-keys-for-a-store-that-somebody-has)
makes new ones for every `did:plc` account and for the store, in two steps, with a copy
between them. It leaves a `did:web` as it is, and does nothing on a store that has no
other accounts. How one of those gets another key is told there as well.

The best time for all this is before. A copy that somebody has encrypted, with a
password that is kept elsewhere, is of no use to whoever finds it. The program
does not do that: it leaves a copy as [it is](#making-a-copy).

## the status endpoint

`GET /xrpc/_status` answers anyone, for the front door, a status page or
the e-ink screen:

```json
{"state":"winding-down","writes":false,"since":"2027-01-15T08:00:00.000Z","battery":14,"batteryReadAt":"2027-01-15T07:56:12.000Z"}
```

`since` is there once a state has been set, and says since when it has been so: a
supervisor that says `awake` every quarter of an hour does not move it.

`battery` is how full the battery is, in whole percent, and `batteryReadAt` when that was
read, by this server's clock. Both are there if something [reports a
charge](#readings-of-the-battery-and-the-panel), and neither once that is a day old, or if it
is more than a minute later than the clock. So look at the time as well: a box that has just
woken gives the charge of last night until something reads it again. The page of another site
can ask for all of this too.

The charge was here until 26 December 2026, without its time. It was taken out for [what it
tells strangers](#who-sees-them), and has been back since 29 December 2026, because the
person who runs this project wants it to be public.

The state tells a little of the same: where a supervisor goes [by the
battery](#how-a-supervisor-would-use-it), on which side of its marks it is, and in `since` when
it came there. And whoever sends a write while they are closed, signed in or not, is told in
`Retry-After` the seconds that were given when it closed them, which with `since` says when it
means to be back.

## how a supervisor would use it

A sketch, not tested on hardware. The supervisor, or a small program on
the Pi that talks to it, runs:

- every quarter of an hour: `solarpds power store.db --battery <percent>`, with
  `--sun` and `--draw` if it measures them, and `thrifty` below 35%, `awake` above;
- at 15%: `solarpds wind-down store.db --retry-after <seconds until it
  expects to wake>`, then halts the Pi and cuts its power;
- at boot, the server with `solarpds serve store.db --waking ...`, which
  closes writes before it listens: a battery that ran out without a wind
  down leaves the store saying awake;
- once the Pi has the time: `solarpds wake store.db --crawl bsky.network
  --hostname pds.example.com`.

Where [something else](battery.md) gives the readings, the supervisor gives the state
and leaves `--battery` out, since only one thing can report.

It goes by what it measures itself, on a wire of its own, and never by the readings.
Those are for looking at. They may come through a socket that is open to a program of a
stranger's making, which has them over the air from whatever passes for the power
station. If something acted on that word alone, whoever stood near enough could put the
server to sleep, or keep it awake until the battery is empty. Nothing that is built acts
on them.

### with systemd

The last two are systemd's to do.
[`deploy/solarpds.service`](../deploy/solarpds.service) starts the server at
boot, and [trying it](trying-it.md) has the steps for putting it there. A box
with no supervisor needs no more than that: its store says awake, and writes are
open from the start.

On a box with one, the server is started with `--waking`. `sudo systemctl edit
solarpds` opens a file for what is to be different, which gets these lines. The
empty one takes the line of the service file away:

```text
[Service]
ExecStart=
ExecStart=/usr/local/bin/solarpds serve /var/lib/solarpds/store.db --hostname pds.example.com --listen 127.0.0.1:583 --crawl bsky.network --waking
```

The checklist is a service of its own, `/etc/systemd/system/solarpds-wake.service`,
which runs once in each boot. `sudo systemctl enable solarpds-wake` sees to that:

```text
[Unit]
Description=The wake checklist of Solar PDS
After=solarpds.service time-sync.target

[Service]
Type=oneshot
RemainAfterExit=yes
User=solarpds
ExecStart=/usr/local/bin/solarpds wake /var/lib/solarpds/store.db

[Install]
WantedBy=multi-user.target
```

It names no relay, since the server asks once writes are open, and again if that
fails. `wake --crawl` would ask once, when the way out may not be there yet.

If a check fails, writes stay closed, `sudo systemctl status solarpds-wake` says
which it was, and `sudo systemctl restart solarpds-wake` runs them again. Both
services come after `time-sync.target`, which waits for the clock only where
[something is told to](trying-it.md#the-program-its-user-and-the-clock). There
the server waits for it too, and nothing can be read until the time is known.

Whatever the supervisor runs, it runs as the user that has the store, as in
`sudo -u solarpds solarpds wind-down /var/lib/solarpds/store.db`.

Both files were tried on the machine that [trying it](trying-it.md) tells of: with
the plug pulled after a wind-down and without one, with a store whose newest
event was a minute ahead of the clock, and with no name server for the first
seconds, when the relay was asked a minute later. No box with a supervisor has run
them.

## what is not done

- The supervisor, the e-ink screen and halting the Pi.
- The front door's "napping" reply while the Pi is off. With Cloudflare
  Tunnel in front, a sleeping box gives Cloudflare's own error; a reply of
  our own needs a Worker in front of the tunnel.
- What thrifty does outside the server: one CPU core at a low clock and
  Wi-Fi power saving are the operating system's to set. Of the server's own work it puts
  off the [daily copy](#making-a-copy).
- A request already under way when winding down begins is not waited for
  as a request: if it writes, the store refuses it, and its client is told
  503.

## how it is checked

- [`crates/store/tests/power.rs`](../crates/store/tests/power.rs): the
  state and the battery kept apart and across opening the store again,
  the newest revision, the quick check and the checkpoint; the upgrade to
  version 10 is checked with the other upgrades.
- [`crates/store/tests/readings.rs`](../crates/store/tests/readings.rs) and
  [`crates/cli/tests/readings.rs`](../crates/cli/tests/readings.rs): readings cut at the
  hours and at midnight, silences, a clock that goes back or ahead and one that changes
  for the summer, what is dropped with age, and what is refused through `-`; and
  [`crates/cli/tests/owner.rs`](../crates/cli/tests/owner.rs). A power station has not
  told anything here yet: see [reading a battery](battery.md).
- [`crates/server/tests/power.rs`](../crates/server/tests/power.rs):
  writes, uploads and preferences refused with 503 and `Retry-After` while
  winding down and waking, signing in, revoking an app password and reading
  still answered, and `_status` in each state, which has how full the battery is and
  nothing else of a reading.
- `one_export_at_a_time_while_thrifty` in
  [`crates/server/tests/serve.rs`](../crates/server/tests/serve.rs): a
  second export refused while thrifty, taken when awake again.
- [`crates/cli/tests/power.rs`](../crates/cli/tests/power.rs): the
  commands, a clock an hour behind the newest commit keeping writes
  closed, and crawl requests to a relay on this machine and to one that is
  not there.
- `a_copy_of_the_store_comes_through_whole_and_passes_what_was_lost` in
  [`crates/cli/tests/spaces_store.rs`](../crates/cli/tests/spaces_store.rs): a
  copy taken after `wind-down`, put back in the order above;
  [`crates/cli/tests/relay_after_a_copy.rs`](../crates/cli/tests/relay_after_a_copy.rs):
  a reader of the firehose that comes back after a copy was put back, with a
  cursor from before and with one from a clock a year ahead, which reads on after
  `number-past`; and the tests of sleep in
  [`round_tests.rs`](../crates/server/src/space/notifier/round_tests.rs), of
  both servers in turn.
- The `review17_*` tests in [`crates/cli/tests`](../crates/cli/tests), from
  the first review of this work: a restart in the same boot, a write whose
  body arrives after winding down began, the command line's own writes, a
  `wind-down` at the same moment as `power` or `wake`, a reader holding the
  log, a slow relay, a clock between the newest commit and the newest
  event, and an upload across a night.
- The `review18_*` tests, from the second: a DID published and then
  refused, a wind-down during `move-out`, `power` marking the boot, `wake`
  during a wind-down, `Retry-After` on the store's own refusal, an upload
  after a battery ran out, and `--trust-clock` on an earlier boot's
  winding down.
- The `review19_*` tests, from the third: a wind-down that finishes while
  `wake` runs, a `wake` during the last checkpoint, a wind-down while the
  PLC directory answers `create-account`, and the first row of the power
  table.
- `review20_wake_begun_during_last_checkpoint`, from the fourth: a `wake`
  that begins while the last checkpoint runs and opens after it.
