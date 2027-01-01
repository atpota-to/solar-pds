<!-- What is known about running Solar PDS on an ESP32-C5, without Linux, and how each thing
     is known. The firmware itself is in firmware/esp32-c5. -->

# the ESP32-C5: Solar PDS without Linux

> **Status, 1 January 2027.** One board runs this, a T-Dongle-C5 with a made-up account on a
> home network. It takes posts there, half of them within 0.4 seconds ([what a board has
> shown](#what-a-board-has-shown)). The plug was pulled five times while it wrote, and no
> post that it had answered was lost. Its current has not been measured, and nobody has
> reached it over the internet. All else is from Espressif's emulator, which says whether
> the code is right and nothing about power, real speed or what a real card does. There it serves an account: it learns the time, answers over
> Wi-Fi, takes posts and images, lets an app sign in with OAuth, asks other servers over
> TLS, and is asked by a relay. It also makes [a first account by
> itself](#a-first-account), which no board has done yet. The store comes to the same CIDs and commits as on x86-64,
> and has come through every stop in the middle of a write that was tried. What to do with
> a real board is under [trying it on a board](#trying-it-on-a-board).

The Linux version stays the main one. This is a second program around the same crates, in
[`firmware/esp32-c5`](../firmware/esp32-c5), for boards with an ESP32-C5: one RISC-V core of
240 MHz, 384 KB of RAM on the chip, 8 MB of outside RAM (PSRAM), 8 MB of flash or more,
Wi-Fi, and a microSD card over SPI. It is meant for one account or a few. Under it is ESP-IDF,
Espressif's framework, with FreeRTOS, a network stack and a FAT file system. Rust's
standard library runs on top of that.

Each finding below is marked with how it is known:

- **run**: seen in the emulator, with the firmware in this repository;
- **trial**: seen in the emulator, in small programs that were not kept;
- **x86-64**: seen on a computer only;
- **compiled**: built for the chip and never run;
- **read**: taken from a document or from somebody else's source or measurement;
- **estimated**: worked out, not seen.

## building it and starting it

```
firmware/esp32-c5/run.py            # sets up, builds and boots
firmware/esp32-c5/trials.py         # the card's file system, the store on it, what kills do to
                                    # both, the server, a wrong clock, a damaged store, a first
                                    # account, card.py, more than one Wi-Fi network, the setup
                                    # with a phone, and a tunnel of its own
firmware/esp32-c5/card.py           # moves a store to a card and back
firmware/esp32-c5/on_a_board.py     # tries a real board
```

`run.py setup` gets ESP-IDF, its compiler, the emulator and `workerd`, in which the far end of a tunnel
runs, in the versions of [`versions.toml`](../firmware/esp32-c5/versions.toml), over 4 GB, and checks
their hashes.
It also has cargo get the crates, and is the only step that uses the internet: after it, a build
in a network with nothing in it went through (run). If it is cut off, run it again. The emulator
is started in a network of its own with nothing else in it, so what the firmware sends can reach
nobody.

The folder is a workspace of its own. Nothing in the root workspace depends on it, and the
usual build and tests do not see it. CI does not build it.

For `live`, `clock`, `first` and `tunnel` `trials.py` builds a second firmware, in `build/tests-only`, which also trusts the
certificate authority of the repository's tests. Its key is in the repository for all to
use, so that one must never go on a board. `build/firmware.bin` does not have it.

## the two boards

`run.py --board` takes `t-dongle`, which it also takes if nothing is said, or `xiao`. The pins
differ, and only the T-Dongle has [a screen, an LED and a button](#the-screen-the-led-and-the-button)
that the firmware uses.

| | LilyGO T-Dongle-C5 | Seeed XIAO ESP32-C5 |
| --- | --- | --- |
| chip | ESP32-C5HR8, 8 MB of PSRAM in it | ESP32-C5, 8 MB of PSRAM |
| flash | 16 MB, of which 8 are used | 8 MB |
| card: clock, MISO, MOSI, select | GPIO 6, 7, 2, 23 | GPIO 8, 9, 10, 25 |
| where the card is | in the USB plug | on Seeed's Expansion Base, or wired by hand |
| power | 5 V from USB-A, through a linear regulator | USB-C, or a battery |

What is said of the T-Dongle is from [LilyGO's
page](https://wiki.lilygo.cc/products/t-dongle-series/t-dongle-c5/) and its schematic V1.1
of July 2026 (read). The two agree on the card's pins. The emulator looks at the pin that
selects the card and at no other, so the rest of them have been tried nowhere.

- The page's settings for Arduino call its PSRAM "OPI", which is octal. Espressif's
  datasheet says that the one in this chip is quad, and ESP-IDF knows no other for the C5.
- Its display listens on the card's clock and MOSI, and has a select pin of its own. What it shows
  is under [the screen, the LED and the button](#the-screen-the-led-and-the-button).
- The page puts the coloured LED on two of the card's pins. The schematic, and `pin_config.h` and the
  readme in [LilyGO's repository](https://github.com/Xinyuan-LilyGO/T-Dongle-C5), put it on GPIO 4
  and 5, and so does the firmware. If the page is right the LED will flicker with the card.
- There is no connector for a battery. A linear regulator draws as much current at 5 V as
  the board uses at 3.3 V, so the 21.7 mA in the table below would be about 110 mW there
  (estimated). Many power banks switch themselves off at so little.
- The card can only be taken out when the board is unplugged.

**Cards.** One of 32 GB or less is sold with FAT32 on it, which is what is needed. Larger
ones come with exFAT, and the firmware refuses it: it says "there is no FAT on it" and
leaves the card as it was. Formatted as FAT32 they work as well: cards of 32, 64, 128, 256 and
512 GB start, and the store's trial comes to the same result on one of 256 GB (run, with images). On
Linux `lsblk` shows which device the card is, and `sudo mkfs.fat -F 32 /dev/sdX1` formats it, once it
is not mounted. That deletes all that is on it. What a card is rated for hardly matters here, since
SPI goes at 20 MHz, about 2.5 MB a second at best. What it does when the power goes matters
more, and no label says that.

## why this chip

| | C5 | C6 | S3 |
| --- | --- | --- | --- |
| cores | one, 240 MHz, RISC-V | one, 160 MHz, RISC-V | two, 240 MHz, Xtensa |
| outside RAM | yes | no | yes |
| stock Rust builds for it | yes | yes | no |
| connected and in light sleep, 2.4 GHz | 21.7 mA at 3.7 V, 80 mW | 22.4 mA at 3.7 V, 83 mW | 39.5 mA at 4.2 V, 166 mW |
| the same, 5 GHz | 11.9 mA at 3.7 V, 44 mW | has no 5 GHz | has no 5 GHz |

The first two rows are from ESP-IDF 6.1.1's own lists of what each chip has (read). The
currents are one person's, taken on Seeed's boards with the same program on each, for about
a minute a setting, with no card, no TLS and no outside RAM in use
([limengdu/XIAO-Board-Comparison](https://github.com/limengdu/XIAO-Board-Comparison), read
on 29 December). The milliwatts are current times voltage.

The C6 is out because the store's trial took 2.5 MB of outside RAM at its highest, and the
C6 can have none. The S3 has what it takes, and a second core. It needs Espressif's fork of
the Rust compiler, which has not been tried with this code: see
[targets.md](targets.md#building-for-xtensa-what-was-tried).

## what had to be different

**Which C library the headers belong to** (run). ESP-IDF 6 links picolibc. Its compiler,
asked plainly, takes the headers of newlib, where `O_CREAT` is `0x200` and not `0x40`.
SQLite built that way asks to open its journal, does not get one, and says "unable to open
database file". The C code in Rust's crates therefore has to be built with
`-specs=picolibc.specs`, as `run.py` does. Rust has the same trap on its side: without
`--cfg espidf_picolibc` it builds, runs, and appends to files that it should have emptied
(trial).

**The file layer** (run). ESP-IDF's own layer over FAT gives every file the inode 0 and the
mode 777, refuses to rename onto a file that is there, and cannot delete a file that is
open. The store relies on all of those. [`main/files.c`](../firmware/esp32-c5/main/files.c)
is a layer of ours over the same FAT library that:

- gives each open file a number of its own and says that only its owner can read it;
- lets several openings share one file, and lets an open file be deleted or replaced;
- stores the `:` of a DID as another character, since FAT allows none in a name;
- lengthens the database and its log by a megabyte at a time. FAT has no journal for its
  tables, so the fewer writes to them the better;
- says that the card does not answer (`ENODEV`) when a read fails for good. SQLite takes the
  usual `EIO` for a sign that the database itself is damaged;
- keeps in memory what it was told to write and the card then refused, reads it from there, and
  writes it before anything new once the card takes writes again. SQLite counts on what it has
  written before it asks for a sync, and FatFs by itself would read nothing more of the file.

A file can have 2 GB at most, because ESP-IDF counts places in files in 32 bits. The store's
database is one file. The pictures and videos are files of their own.

**A journal under the file system** (run). FAT keeps its tables and folders in place and
writes over them. In an earlier run of 100 rounds the sector that was being written when the
card stopped was left as noise, and twice that ruined the file system, though never the store:
once a folder was lost and once the sector that says how much is free. A rename onto a file
that is there was two such writes, with no file under the name between them.
[`main/volume.c`](../firmware/esp32-c5/main/volume.c) now holds back what FatFs writes to its
tables and folders until the whole change is known. It writes the change to 16 sectors that
FAT32 keeps in reserve before its tables, then where it belongs, and then marks it as done.
If the power goes meanwhile the next start finishes the change, or finds it incomplete and
leaves everything as it was. A sector that cannot be read after a cut is written first. If the
card fails meanwhile, the change is finished before anything else is written, and one that
failed before it was whole is taken back. A computer sees an ordinary FAT32 card.

A rename makes the new name and gives it the file in one such change. Until now a new name was there as an
empty file first, and a cut between the two left it so: in the test on a computer 25 of 32 cards had that
once it was looked for, and none of 1,200 since (run). What a cut can still leave is an empty file under the
old name.

- It needs FAT32 with at least 32 reserved sectors, which is what formatting programs make.
  Without them it says so in the log and goes on without a journal.
- A computer may have the card between the cut and the next start, and knows nothing of the
  change. So the journal also has a checksum of what each sector held before. The change is
  finished if every sector has that or what it was to have. One may have neither, if it is
  something that no computer would write: the sector that was being written when the power
  went. If a computer has changed one of them, the board gives the change up, says so, and
  leaves what the computer wrote. It does the same if the card's note of how much is free has
  changed, and nothing of the change was in place yet or the odd sector may by now belong to
  another file. The file system then has the small faults that a cut leaves on any FAT card,
  for `fsck.fat` to clear up.
- **After a cut, start the board once more before the card goes into a computer**, above all
  before a program there repairs the file system. If the change was in place in part, such a
  repair can give a file's room to another, and the board, which then finishes the change, gives
  it back as well. That case is known and not solved (read, in the code).
- FAT32 also notes how many clusters are free, and a cut can leave that wrong. After one the
  board counts them again when it needs to know.

**Finding a name in a large folder** (run). FatFs reads a folder from its beginning for each
name that it looks for, and all images of an account are in one folder. With 2,000 of them one
upload read about 6,800 sectors. 1 MB of the outside RAM now remembers sectors of folders and
tables:

| images of one account | sectors read for one upload | for one download, before its first byte |
| --- | --- | --- |
| 2,000 | 1 | 5 |
| 5,000 | 58 | 15 |
| 10,000 | 23,439 | 5,882 |

Up to 5,000 images that is little. The last row would be 10 to 25 seconds for each upload on a
real card (estimated, at half a millisecond to one for each sector). These were counted with
the firmware's file system on a computer.

**A log that ends in the middle of a sector** (run). SQLite is built here to take a sector that
was being written when the power went for lost (`SQLITE_POWERSAFE_OVERWRITE=0`), so it ends each
commit on a sector of its own. After a cut its log can end in the middle of one all the same, and
SQLite would go on from there. A second cut just then could take the last answered post with it, which
happened once in 1,000 cards of the test below. So at each start the board has SQLite put its log
into the database and empty it before anything is written. If the card refuses that for a while,
the file layer lets nobody else write to the log until it is done. Whoever signs in meanwhile gets
an error.

On a full card the database may have no room for what is in its log. The board then gives up some of
the 16 MB that the store keeps for a full card. `trials.py full` has a card with 300 KB free and 3 MB
in the log: writes opened, and a post was taken (run).

That sector may also be one that the card gives an error for until it is written again, and SQLite
then refuses to open the store. [`main/mend.c`](../firmware/esp32-c5/main/mend.c) writes zeros
there, and only if nothing of a commit comes after it in the log. In 15 of 456 such cases it
left the store as it was, because it could not tell: an earlier write that the card refused, or a log
that was being written over from its beginning, had left whole commits there. The board
then says so and starts again every ten seconds. `card.py copy` brings such a store to a computer.

**The card's errors** (run). A read or write that fails is tried twice more. ESP-IDF's driver
can report a write of several sectors as good when the card has refused one of them (read, in
`sdmmc_write_sectors_dma`), so the firmware makes an error of what leads it there.

**SQLite's locks** (run). There is no shared memory and there are no file locks. SQLite's
own `unix-excl` keeps both inside the program and lets the program open the store several
times. No other program can use the store meanwhile, and on the chip there is none.

**Shortening a file** (run). FatFs gives a file's clusters back before it corrects the
file's length in the folder. A cut between the two left the write-ahead log at 5 MB with
clusters for 4 MB. The store was whole, and the file system was not. The layer now corrects
the length first.

**Threads** (run). Rust keeps what each thread has for itself in slots that ESP-IDF gives.
When a thread ends ESP-IDF empties them before Rust has given back what it knows of the
thread, and 156 bytes were lost each time: 104 on the chip and 52 outside. The server starts
a thread for each connection, so about a thousand connections would have used up what is
free on the chip. Built with `-Zhas-thread-local=yes`, Rust uses the compiler's own way of keeping
such things, and nothing is lost.

ESP-IDF gives back the stack of a thread that has ended when the chip is idle. A hundred
connections a second left it no time for that, until there was no room for the next stack
and connections were cut off. Whoever starts a thread now waits for up to a second while
less than 3 MB of the outside RAM is free.

**The shared crates.** `AtomicU64` became `AtomicU32` in two counters of the store, since
the chip has no 64-bit atomics. `store::LONE`, true only on the chip, skips locking a blob's
file, and has the server hear of writes through a queue in the program, since there are no
Unix sockets. `store::give_up_room` is public, for the board to call at its start where Linux has
commands that do. `store::hold_writes` is new: while it is on, the store takes no change to a repo.
Only the board calls it, and it does nothing anywhere else. In `server/src/serve.rs` the threads of a
connection share one socket through an `Arc`, where each had a copy of it made with
`try_clone`, which ESP-IDF does not have. There and in `fetch/src/deadline.rs` no wait on a
socket is shorter than a millisecond, since ESP-IDF rounds less down to nothing, which means
to wait for ever. The listener also goes on after the error `NotConnected`. The interval and
number of keepalive probes are not set on the chip, where the socket library cannot: they are
ESP-IDF's own, nine probes 75 seconds apart.

**What Linux has in files** (run). The crates read a few files that Linux keeps:
the name servers in `/etc/resolv.conf`, and in `/proc` the time since the start, a number for
this start, the machine's name and its memory.
[`main/system.c`](../firmware/esp32-c5/main/system.c) answers those from what ESP-IDF knows.

## the store on the card

**The same result** (run). `trials.py same` imports a repo of 2,000 records, makes a second
one with 200 commits of posts, changes, deletions and images, exports both and reads every
record and blob back. It then makes an account with the other kind of signing key, which is one
commit, opens the store again, has SQLite check it and exports the second repo once more. All ten lines
that it says, with the revisions, commit CIDs and digests of everything read and exported,
are what x86-64 says for the same input.

**Stopped in the middle** (run). In each round the firmware is stopped while it writes. This
computer then checks the card's file system, has SQLite check the database, reads every
record and blob, and compares the last commit with what x86-64 has at that step. A step that
the firmware said was written has to be there. The next round goes on from the same card,
which was full of random bytes before the first.

`trials.py damaged` puts noise into one page of the store, at three places in turn. The server
says that the store is damaged, takes no writes, and goes on serving whoever reads (run). It
says so only if SQLite finds the damage twice. If anything else keeps it from opening writes,
such as a card that fails for a while, it tries again every minute.

A card can come to take no more writes and still be readable. `trials.py refused` has a card that
was in use refuse every write for 40 seconds from the start. The server answered whoever reads,
refused every post, and took them once the card did and the store had been looked through (run).
A store that comes fresh from a computer needs one write before it opens, so with such a card the
board starts again every ten seconds and serves nobody.

| how it was stopped | rounds | steps written | store wrong | file system wrong |
| --- | --- | --- | --- | --- |
| the emulator is killed | 100 | 278 | 0 | 0 |
| the card stops between two sectors | 100 | 476 | 0 | 0 |
| the same, and the sector it was at is noise, or partly new and the rest noise or erased; in some rounds it cannot be read until it is written again | 100 | 365 | 0 | 0 |
| the card fails now and then, and the firmware goes on | 100 | 590 | 0 | 0 |

`trials.py rename` goes through the operations that change a folder (renaming, deleting,
shortening) and stops each after its first sector, its second, and so on to its end: 252
stops, a third of them with the last sector as it was, a third with noise in it and a third with a
part of it written. A name always had what it had before or what it was to have. Where a stop of
the first kind left a whole change in the journal, a computer also wrote a file to a copy of the card
before the next start, and the file was there afterwards. Of these 42 changes the board
gave up 40.

`trials.py posts` does the same to the running server while somebody posts over Wi-Fi. In
50 cuts, a third of each kind, every one of the 540 posts and images that had been
answered was in the store.

**The file system by itself** (x86-64). The emulator is too slow for the rarer combinations,
such as a card that fails once in the middle of a rename and loses its power a little later.
`trials.py files` builds the firmware's file layer and journal for a computer, with the same
FatFs, and [`test_files.c`](../firmware/esp32-c5/test_files.c) does things with it by chance: it
opens, writes, reads, shortens, renames and deletes nine names in three folders, on cards that
are nearly full or not. Commands to the card fail, and the power goes, as in the table above,
sometimes again during the next start. After each start every file has to have what was last
written and synced, `fsck.fat` has to find nothing that does harm, and no file may lead to a part of
the card that is free or another's. A card that takes no
writes has to start as well, with every file to be read, and one that begins to refuse them while
files are open has to go on giving all that was written, even if a file that takes most of the card
is being emptied just then. Since a rename became one change, 1,200 cards, each started up to 20
times, went through 15,008 cuts, and nothing was wrong.

[`test_sqlite.c`](../firmware/esp32-c5/test_sqlite.c) puts SQLite on top of that, built with the
chip's options. It writes, deletes and reads back posts under the same failures and cuts. Every
post that was told to be written has to be there after the next start, and SQLite's longer check
has to find nothing. After a cut the sector that was being written is sometimes one that cannot be
read. The test also makes each sector of a store with seven posts unreadable in turn, without a
cut. The store then has to stay shut, or to have all of the posts but the last. On the same files
3,600 cards went through 20,523 cuts. No answered post was missing and no store was damaged.

The first version of the journal failed the first of these tests within seconds, and so did the
second once the test had been made harder. A third passed it and still lost posts that had been
answered, if the card had refused a write before: a reviewer's test found that, and the second test
was written for it. The fourth passed both. If the card refused several writes to the journal in a
row and the power went soon after, it could leave a file that led to free parts of the card, which
the next image would then have been given as well. A reviewer found that, and the test looks for it
since: it found it on 15 of 400 cards (x86-64). Two more reviews of the code found nothing wrong with the
order in which changes are written, and lesser faults beside it. A file that was closed after an
error, opened again and synced was called written when it was not yet. And while the card
refused writes, to empty a very large file could keep every other file from being read. What was
wrong with each has been put right. Each of these versions had a fault that its tests at the time did
not show, so this one may have another.

To see what these tests would notice, 36 protections in the two files were taken away, one at a
time, and both tests run without each, on 300 cards by itself and 300 with SQLite (x86-64). Without 23
of them something went wrong, for one of them on 3 cards only. Without the other 13 nothing did. Two
of those cover for each other: without both, 3 of 300 cards had a file that led to a free part of the
card. For the rest, either another part covers for them as well, or their case did not come up, and
only reading the code speaks for them.

None of this is a power cut. When the emulator is killed, everything that the firmware gave
the card is on it, in order. A real card has a memory and a processor of its own. It may
have said that data was written when it was not, or lose sectors next to the ones it was
writing, which nothing here imitates. That is what the twenty cuts on a real board are for.

## the server over Wi-Fi

**Reading.** `trials.py serve` puts a store with two accounts on the card, starts the server
on the chip and another on this computer with a copy of the same store, and asks both the
same things. Both have writes closed.

| what was asked | result (run) |
| --- | --- |
| 169 requests, one at a time: `describeServer`, `getRecord`, `listRecords`, `getRepo`, blobs, the accounts' [own pages](trying-it.md#a-page-of-your-own), their feeds and pictures, and wrong ones | every answer the same as Linux's, but for the top of a page, which says how the server is and was not compared |
| the firehose from the beginning | 205 frames, 843,717 bytes, the same as Linux's |
| 87 requests over 10 connections with 2 firehose readers, four times | every answer right |
| 36 connections at once, for the 12 that there is room for | 15 were answered and 21 cut off; the next one is answered |
| 200 connections one after another, after 200 others | all answered; 0 bytes on the chip and 3,820 outside did not come back |

On the chip it allows 12 connections, 4 firehose readers, 2 exports and 2 answers from
other services at once, 96 KB of stack for each connection's thread, and 512 KB for
SQLite to keep pages in. On Linux those are higher. More connections than ESP-IDF has room
for are cut off without an answer.

**Writing, signing in and asking others.** `trials.py live` gives the chip an internet of its
own: a time server, name servers, a PLC directory, a relay, an app and an app's back end, all
on this computer and reached over TLS with certificates of the repository's tests (run):

- it asks for the time, and answers nobody until it has it;
- the relay is asked to read the server and reads the firehose from the beginning: 261 commits, those
  that were there before and one for each change;
- 30 posts of text with an app password. Each has the chip read 51 KB from the card and write
  about 80 KB, with what the screen looks up. Then two with images, of 20 KB and 900 KB;
- an app signs in with OAuth, with PAR, PKCE and DPoP, posts, refreshes its session, and has
  the server ask its back end for a timeline;
- posts, timelines, exports and the account's own page from seven connections at once.

Afterwards the card is read on this computer: every record and image that was answered is
there, the export passes the repository's own checker, and the Linux server opens the store
and gives the same answers.

At each start the chip looks through the whole database, and opens writes only if SQLite finds
nothing wrong with it. The log says `writes are open`, or `WRITES STAY CLOSED` and why, and
repeats that every minute with the server's name, its address, the card's size and speed and the
time. `/xrpc/_status` says whether they are open. The chip asks the directory about the accounts
as well, for ten seconds at most, in case one has moved away, as `solarpds wake` does, and once
more about those with an operation on its way. Whoever reads is served meanwhile. The
look grows with the database: at 1 to 2 MB a second, one of 100 MB takes one to two minutes on a
card (estimated). The first start also writes the 16 MB file that is kept for a full card.

The card then goes back to the chip, and its account is changed in a browser, at
[`/account/settings`](oauth.md#settings) (run): off and on, with the directory asked over TLS;
another handle, whose operation the chip signs and the directory gets; another password, after
which the old one is refused; and sign-in codes, each good once.

The emulator's times say nothing about the board's. It has the chip's time go by at a pace of its
own, and after two minutes of `live` the chip's clock was 46 seconds behind this computer's (run).
Whether a board keeps time is for a board to say.

When a name does not exist, the log says only that the lookup failed, since ESP-IDF gives no
reason.

## the screen, the LED and the button

The T-Dongle has a colour display of 160 by 80 pixels, a coloured LED and a button. The XIAO has no
display, and this part of the firmware does nothing there. A real display has shown `no card`,
`waking`, `awake` and `posted!`.

On the left of the picture is a sun with a face. On the right are the handle, how the server is,
and how full the battery is:

| the sun | what it says |
| --- | --- |
| one eye open | what the board is doing until it serves, such as `looking for Wi-Fi`; then `waking`, until the store was looked through, and for good with `writes = closed` |
| awake, and smiles | `awake` |
| eyes closed, `z z` | `napping`: it is awake, and nothing was written for ten minutes |
| eyes half closed | `thrifty` |
| yawns | `winding down` |
| eyes closed, `z z` | `asleep` |
| grins, with sparks | `posted!`, with the handle of whoever has posted |
| worried | what is wrong: `no card`, `the card cannot be read`, what is wrong with the settings, `no Wi-Fi`, `no Wi-Fi is set: hold the button`, `the clock is not known`, `no store on the card` and what was found in its place, `the store cannot be read`, `no writes:` and why, what is in the way of [a first account](#a-first-account), or what is wrong with [the tunnel](#a-tunnel-of-its-own) |

Each network that it tries is named, with `joining Wi-Fi` under it. If one is there and does not let
the board in, and no other does, the worried sun says `no Wi-Fi: wrong password?`. `no Wi-Fi` also
comes while it serves, half a minute after the network was lost, and goes once the board is in one.
The screen's letters are those of ASCII: in the name of a network `ü` is shown as `u`, a round quote as
a straight one, and what is no Latin letter as `?`. The name itself is kept and compared as it is.

The handle is the one of the owner of the box, or of the first account if there is no owner. A long
one is written smaller, over up to six lines, or four beside a battery, and cut if that is not enough. An account without a
handle is shown as the server's name.

The states and the battery are those of [power.md](power.md). There the box's supervisor sets them
with `solarpds power`, and on the board nobody does. So a board is `waking` and then `awake`, and the
battery shows only if a reading was on the card already and is less than a day old.

The nap is the face's own, and the server knows nothing of it: whoever asks is answered as ever,
writes are open, and the front page says `awake`. A post, a like or another change to an account's
records wakes it. Signing in does not, and neither does the button, or nobody whose screen is dark would ever see it nap.

**When it is lit.** With `screen = short`, which it is if nothing is said, for 20 seconds each time:

- at the start, unless the board started again by itself since something was wrong. After
  [the setup](#the-setup-with-a-phone) it stays lit until the board is in a network or says why not;
- when the state changes, when something goes wrong and when that is over. If the server cannot start, the
  board starts again after 20 seconds, and from then on after 10. So the message comes back for 10
  seconds each time, and a press of the button shows it at once;
- when somebody posts. Likes, follows and the rest do not light it;
- when the button is pressed. It is the one that is marked BOOT. Do not hold it while plugging the
  board in: that is for [writing the firmware](#trying-it-on-a-board).

**The board's address** is there when the button is pressed while the screen is lit, with the name
of the network that it is in. With [a tunnel](#a-tunnel-of-its-own) the public name comes before it, and
whether it leads to the board. So in the dark press twice, and with `screen = on` once. Another
press goes back, and so do 20 seconds. If another network is there that did not take its password,
it says that as well: `wrong password for Home?`.

**To hold the button** for five seconds opens [the setup for Wi-Fi](#the-setup-with-a-phone). Without
a card that can be read there is none.

The picture is upright with the plug to its left, as in a port on a computer's right side. In a port on
the left side it is upside down, and `turned = yes` turns it round. What goes wrong before the settings
were read, such as `no card`, is always shown the first way.

`screen = on` leaves it lit, and `screen = off` has it do nothing. After a post the LED glows a dim
yellow for the same 20 seconds, whatever `screen` says; `led = off` keeps it out.
LilyGO's photographs have what looks like the LED on the back, between the button and the edge. So with
the screen up it is underneath, and easily missed.

While it is dark the display sleeps, and nothing on the board wakes for it: its thread waits for the
button, or for the server to say that something may be new, which it also says when a reader of the
firehose goes away. In 20 seconds with nobody asking for anything it did not run once (run). It looks at the store every two seconds at most, so of two posts in the same second
it may show only the later. While less than 64 KB are free on the chip it does not look at all, since
the network needs them, and tries again ten seconds later: a post can glow that late on a busy board.
A commit of more than 64 KB, such as a hundred posts that a tool writes at once, is passed over. If
the store cannot be read, it tries again every minute.

**On the card's wires.** [`main/display.c`](../firmware/esp32-c5/main/display.c) is told to draw only
once the card has been set to SPI, and sends a picture as ten strips. The card gets its turn between
two of them. A strip is on the wires for about a millisecond, and a picture for 11 (run, and 20 MHz
gives the same). The display never answers, so nothing notices one that is broken or not there. If
the chip's own driver fails, the log says so once, in a line with `the screen:`, and the server goes
on without it.

**What was tried.** `trials.py face` attaches [`display.py`](../firmware/esp32-c5/display.py) to the
emulator, which does with the pins what the display, the LED and the button would. Every picture
that came was, pixel for pixel, one that [`face.rs`](../firmware/esp32-c5/app/src/face.rs) draws on
x86-64 for what the board was at, and it was lit and dark at the times above (run). Four kinds of
trouble that keep the server from starting (no card, a card without FAT, no Wi-Fi, no
store) were each shown, and shown again after the board had started again. The other faces, a reading
of the battery that gets too old, a clock that is ahead, a store that cannot be read for a while, and
a display that fails were tried on x86-64 only.

The emulator was also killed and cut off as [above](#the-store-on-the-card) while the display got one
picture after another on the same wires. In 60 rounds, 20 each of a kill, a cut and a cut that leaves
noise, 269 steps were written and 2,880 pictures drawn. Neither the store nor the file system was
wrong (run).

`display.py` was written after the same reading as the firmware. If that is wrong, both are.

**What it draws** (estimated, from other displays and LEDs of this kind). The light may take 10 to
20 mA, next to the 21.7 mA that [the table of chips](#why-this-chip) has for a C5. Ten posts a day
light it for 200 seconds, which is about 1 mAh, next to about 500 for the chip. With `screen = on` it
is 50 to 100 mW all the time. The LED may take 1 mA while it glows, and about as much while it is dark,
which no firmware can change.

**Where it is from.** The pins and how the display is told to start are from LilyGO's repository as it
was on 30 December 2026 (read): `include/pin_config.h`, `examples/LCD/lcd.ino`, `lib/lcd_st7735` and
the readme. No code of theirs is used.

| | GPIO |
| --- | --- |
| display: clock and MOSI, shared with the card | 6, 2 |
| display: select, data or command, reset, light (low is lit) | 10, 3, 1, 0 |
| LED: clock, data | 4, 5 |
| button (low is pressed) | 28 |

## size and memory

With the store and the server, as built for the T-Dongle (run):

| | |
| --- | --- |
| program in flash | 4,210,128 bytes, 51% of the 8,323,072 there is room for |

| free, in bytes | on the chip | largest piece of it | outside |
| --- | --- | --- | --- |
| at the start | 221,583 | 126,976 | 6,950,036 |
| with Wi-Fi connected | 138,607 | 63,488 | 6,837,332 |
| with the store open | 129,307 | 63,488 | 6,671,972 |

| the least that was ever free, in bytes | on the chip | outside |
| --- | --- | --- |
| the store's trial, without Wi-Fi and without the screen | 144,384 | 4,423,068 |
| reading, one request at a time | 52,984 | 5,502,776 |
| reading, 10 connections and 2 firehose readers | 50,192 | 4,124,828 |
| reading, after 400 connections in quick succession | 50,192 | 3,084,444 |
| making [a first account](#a-first-account), with TLS to its own name and to the directory | 42,460 | 4,885,856 |
| writing with an app password | 45,224 | 5,039,684 |
| after an app has signed in with OAuth, with TLS to its back end | 45,224 | 4,712,372 |
| posts, timelines, exports and pages from seven connections at once | 38,668 | 3,870,044 |

These include the 64 KB on the chip that ESP-IDF is told to keep for the radio and for
what the card's hardware reads into, and which the program's ordinary memory does not come
from. The outside RAM of the third row is mostly stacks waiting to be given back.

The screen has its part in that. It takes about 4 KB on the chip all the time, of which 2.5 are the
strip that goes to the display, and 49 KB outside for two threads. While it looks at the store it
takes more: the least that was free on the chip after one post was 46,920 bytes with `screen = on`,
and 57,152 with the screen and the LED off, when none of it is started (run). It makes the program
about 25 KB larger. That more than one Wi-Fi network can be known makes it 33 KB larger, and takes
about half a kilobyte on the chip.

[The setup with a phone](#the-setup-with-a-phone) makes the program 43 KB larger, and takes next to
nothing while the board serves, since it is a start by itself. With it open at least 65,352 bytes were free on
the chip, and 59,964 after twelve requests at once beside three connections that said nothing (run).

A real radio in a busy place may take more of the chip's memory than the emulator's does.
Wi-Fi's code is left in the flash for that reason, which gave back 12 KB. That power can be
saved at all, whether it is or not, costs 13 KB.

The stacks of the program's threads are in the outside RAM. The emulator's outside RAM is
as fast as the rest, which the real one is not.

## living without a command line

The board has no command line, and its button only lights the screen and opens the setup for Wi-Fi. What `solarpds` does on Linux
is done on a computer, with the card in it, and everyday things are done on the server's own
pages. The computer needs `solarpds` from this repository, and Python.

A new account needs none of that: the board can [make its first one itself](#a-first-account).
For an account that is there already, or for more than one:

```sh
solarpds create-account store.db …       # or move-in, as in moving.md
firmware/esp32-c5/card.py put store.db /media/you/CARD
firmware/esp32-c5/card.py set /media/you/CARD
```

`put` looks through the store, copies it and its images, reads all of it back from the card, and
then moves the store on the computer into a folder with the date in its name. Nobody else can
use the store meanwhile. `set` asks for the network, its password and the server's name, and
writes `solarpds.txt`. `take` brings the store back for the next command, and `copy` makes a copy
while it stays on the card. All of that has been done in turn with the emulator, on Linux (run):
written on the chip, copied, taken home, written at home, given a new password, put back with
settings that `set` wrote, and written on the chip again.
[`test_card.py`](../firmware/esp32-c5/test_card.py) has 35 tests of what can go wrong on the way (run).
No real card has been mounted for any of it.

**Before you unplug the board to take the card out**, see that nobody is writing, and that the log or
`/xrpc/_status` says that writes are open, or `WRITES STAY CLOSED`. To unplug it is a power cut like any
other. If the power went at another moment, or you are not sure, put it back with the card in it, wait
for that line, and unplug it then. Let no program repair the card before the board has started with it
once more: it can damage files that were whole, for the reason given
[above](#what-had-to-be-different).

- Python 3.9 or later will do for `card.py`, if the SQLite in it is 3.37 or later. Debian 11's is
  not. `run.py` and `trials.py` need Python 3.11.
- On Linux the card has to be mounted with the option `utf8`. Desktops do that by themselves.
  Without it the folders of the images, which are named after accounts, come out wrong, and
  `card.py` stops.
- An account can have about 10,900 images and videos on the card, which is what one FAT folder
  has room for. `put` stops if there are more. The server does not count, and refuses the
  10,921st as if the card were full (seen with the file system on a computer). Uploads get slow
  before that: see [above](#what-had-to-be-different).
- `take` leaves the store on the card in a folder `taken`, and the card needs room for both when
  the store comes back with `put`. If it has none, `put` says so. Delete that folder first, once
  you are sure of the store on the computer.

**A store may only be in use in one place.** Two that both go on writing are two histories of
one account, and relays and apps will refuse the second. `put` and `take` leave only one that
`solarpds` or the board would open. The dated folder is a copy, with the accounts' keys in it:
delete it, or keep it where nobody else can read it. It is asleep, and so is what `copy` makes:
`solarpds` writes nothing in it before `solarpds wake`. **A board does not go by that.** It opens
writes in whatever store is on its card, since nobody is there to type `wake`. So put such a copy
on a card only if the store that it was made of is never used again; `put` says so when it is
given one. What to do with a copy that has to be used is in
[power.md](power.md#after-a-copy-is-put-back).

If the database on the card is damaged, or a part of it cannot be read, `take` leaves it there, and
`copy` brings what there is of it to the computer and says where it is and what is wrong. What
could not be read is zeros in that copy. It is as it was on the card, so it is not asleep: go on with
it only if the board never gets that card again. If the power went while the board was writing, let
the board start once more with the card after you have made the copy, and try `take` again: it may
have put right what the cut left.

An image that cannot be read stops neither of the two: they name it, and the copy has zeros for what
is missing. `take` leaves the card's own in the folder `taken`, where another try at reading it can be
made until the next `put`. If the card gives all of a store and then refuses to have it moved aside,
`take` keeps what it has brought, puts it to sleep and says where it is. The store is then in two
places, so do not use that card any more.

| to do this | where |
| --- | --- |
| see who is signed in, sign an app out, make and revoke app passwords, download the posts | in a browser, at the server's `/account` |
| a new password, another handle, the birth date, sign-in codes, the account off and on | in a browser, at [`/account/settings`](oauth.md#settings). |
| see the machine, its memory and everybody's last write | in a browser, at `/box`, for the owner of the box: the first account in the store, or the one that `solarpds owner` names |
| make the first account | [by the board itself](#a-first-account), or with the card in a computer |
| make another, bring one here, delete one, the first password of those or one for whoever lost theirs, another key, `renew` | with the card in a computer |
| move an account to another server that fetches it by itself | not tried; with the card in a computer and `solarpds serve` there it is as in [moving.md](moving.md) |
| receive an account from another Solar PDS with `move-out` | the same |
| another Wi-Fi network, or [one more](#more-than-one-network) | [a phone](#the-setup-with-a-phone); or `card.py set` or any text editor, with the card in a computer |
| another name for the server | not tried, and more than a setting, since the accounts' DIDs name the old one: see below |
| a copy | `card.py copy`, with the card in a computer |

While the card is away the server is, too. A relay reads on from where it was when the board
is back.

**Another name for the server.** `solarpds plc change store.db --hostname <new>` has the directory
name the new one for each account, and first asks whether this server is to be found there. The board is
off while its card is in the computer, so `solarpds serve` has to run on the computer for that, with
whatever holds the public name passing the new one on to it. Then `put` the store back and set the
name with `card.py set`. [moving.md](moving.md#another-name-or-another-handle) has the rest. None of
this has been tried with a card.

**The settings** are lines of the form `name = value` in `solarpds.txt`:

| | |
| --- | --- |
| `job` | `serve`, which it is if nothing is said |
| `ssid`, `password` | the Wi-Fi network, with WPA2 or WPA3 |
| `ssid2`, `password2` to `ssid5`, `password5` | [more of them](#more-than-one-network), for when those before are not there |
| `hostname` | the server's public name, without `https://` |
| `tunnel_key`, `tunnel`, `home` | [a tunnel of its own](#a-tunnel-of-its-own) for that name; none if there is no `tunnel_key` |
| `new_account` | the handle of the account that the board makes [by itself](#a-first-account), if the card never had a store. The board takes the line out once that is done |
| `relays` | relays that are asked to read it, with spaces between; nobody is asked if it is not there |
| `services` | other services that apps may be passed on to, as `did#service=https://…` |
| `time_server` | `pool.ntp.org` if it is not there |
| `trust_clock = yes` | opens writes although something in the store is dated later than now: see below |
| `power` | `full`, `slower` or `sleep`: see [trying it on a board](#trying-it-on-a-board) |
| `screen` | `short`, `on` or `off`: see [above](#the-screen-the-led-and-the-button). `short` if it is not there |
| `turned = yes` | has the screen the other way up, for a USB port on the other side of a computer |
| `led = off` | keeps the coloured LED out |
| `writes = closed` | takes no writes, whatever state the store is in |

The rest of what `app/src` reads there is for the trials.

**The time.** The chip has no clock that goes on without power. It asks a time server at every
start, every 30 seconds until it is told, and every hour after that, and answers nobody before.
The answer has to come from the server that was asked, and to that question. It may not be a time
before this firmware was written, or the zero that a server sends that does not know. Once
the clock has been set, a step of more than five minutes is taken only if a second answer says
the same. None of that is a signature: whoever can change what comes over the network can still
set the clock.

If the clock is behind the newest commit, writes stay closed and the log says so. The server is
then asked every minute, and writes open once the time is right. `trials.py clock` has seen that
(run). A store that was once written with a clock far ahead would stay closed until that day:
`solarpds renew` helps with the posts, and `trust_clock = yes` opens writes regardless.

**The network.** If none that it knows is there, the board starts again every 50 seconds or so
until one is. If it is lost later, the board joins one again by itself and the server goes on. The
board asks for an address with the name `solarpds`, which most routers show. Give it a fixed one
there, for the machine that passes requests on.

### more than one network

The board can know five. `card.py set CARD ssid2=Phone password2` asks for the password of a
second. With nothing but a text editor it is done like this:

1. Unplug the board once it says `awake`, and put the card in a computer.
2. Open `solarpds.txt` on it with an editor for plain text, such as Notepad. TextEdit on a Mac does it after
   Format, Make Plain Text.
3. Add two lines for each network. Its name has to be written as the router has it, with the same capitals
   and spaces. Spaces at the ends do not count, and nothing goes around a name or a password:

   ```
   ssid = Home
   password = the password of Home
   ssid2 = Phone
   password2 = the password of Phone
   ```

4. Save it as plain text in UTF-8 under the same name, eject the card, and put it back in the board.

What counts is the number and not where a line stands. Numbers may be left out. If a network has a
new password, or will have one soon, put its name there twice, with both passwords. A name without
its password is passed over, and so is a password that is shorter than 8 signs or longer than 63,
or a name of more than 32 bytes. The log says which setting is wrong and never what it says;
`card.py set` says it before the card is back in the board.

**Which one it joins.** The board looks at what is there, on 2.4 and 5 GHz, for about 5 seconds.
Then it tries the ones that it knows and has seen, in the order of their numbers. If several access
points have the name, it asks the strongest first and then each of the others: a neighbour's router
or an old repeater can have the same name and another password. Those that are open, or have less
than WPA2, or ask for a user's name as well, are left out. The strongest has 20 seconds to let the
board in and give it an address, or 30 if the board knows no other network, and each of the others 12.
If there is only one, it is asked twice. So one with an old password or a dead router does not keep the
board from the next, and the password is only called wrong if all with that name refused it.

It remembers where it was in the file `wifi.last` on the card: the network's name, which access point it was,
on which channel, and how strong. If that was the first network of the list, the next start goes
there without a look. If that fails within 5 seconds it looks. It looks as well if the access point was
much weaker the last time, by 15 dB or more. In the emulator it was 6.2 seconds from the radio's start
to an address at the first start with a card, and 1.1 at the second (run).

**A network that hides its name** is asked for by name, which takes 11.5 seconds in the emulator. The
board only does that if it sees an access point that does not say its name, and for one network each time
round. Everybody near can read the names that it asks for, as with a phone that knows a hidden network. By
ESP-IDF's documentation a hidden one may not be found on channels 12 to 14, or on the
channels of 5 GHz where radar comes first (read). One that says its name is found on all of them.

**When one is lost.** The access point that the board was at is asked first, then that network by
itself for half a minute, and then all of them, over and over, with 10 seconds in between. Such a round
takes 5 seconds if none is there, and some 12 more if one hides its name. The chip does not start
again. The board only knows a network as lost if the access point is gone, cuts it off, or has
given no address again when the old one had run out.

A network that was lost three times in ten minutes counts as one that comes and goes. The board then
looks for the other ones that it knows, and joins the first that is there and lets it in. If none
does, it goes back. For ten minutes it does not look again for that reason, and if everything is
lost in that time, the one that came and went is tried after the others.

Apart from that a network that works is never left for one with a lower number: to have the board go
back to that, unplug it and plug it in. If Wi-Fi is there and the internet behind it is not, the board
does the same as with one that comes and goes, in two cases: at a start, if no time server has answered
for three minutes, since it does not serve before it has the time; and while it serves, if it has
[a tunnel](#a-tunnel-of-its-own) and neither the far end nor the time server has answered for so long.
Without a tunnel it stays where it is once it serves.

**Who can draw the board away.** Whoever knows the password of any network on the list can open one with
that name and password near the board, and disturb the one that it is in. After some 40
seconds the board is in theirs, and stays for as long as that is there. What they get is what anybody
in your own network has, [the plain HTTP](#who-can-see-what), and they can answer the board's questions
for names and the time. So put only networks on the list whose password is private, and no café's. If
a router only does WPA3, the board does not remember that, and would take WPA2 under the same name:
whoever offers that can record how the board says that it knows the password, and try to guess it from
there. A long password that nobody would guess is safe from that.

Every open connection ends with the network, even if the same one is back a moment later: ESP-IDF
takes the address away at once, and its network stack gives up whatever used it (read). The board
can tell nobody, so an app, a relay or a proxy on the other end finds out when it next sends
something, or when it loses patience. A request that was answered is kept. One that was not may
have been done or not, as with any server that is cut off. New connections are taken as soon as the
board has an address, on whatever address that is. A relay that is being asked to read the server
at that moment is asked again like after any other failure, and the time server 15 seconds after an
hourly question that failed, then less and less often, up to every two and a half minutes (read).

**What a second network is good for.** The server is found under its public name, and whatever
holds that name passes requests on to the board's address: see [who can see
what](#who-can-see-what). With [a tunnel of its own](#a-tunnel-of-its-own) the board is found from any
network that leads out. Without one it is another matter. If that machine is on the first network, or has the board's old address,
it does not reach the board on another. Then the board is awake and nobody gets to it. So more
networks help if each of them leads to that machine, such as two access points of one home, or if
it moves with the board, such as a small router that goes along.

**What was tried.** The emulator has one access point, with one name. `trials.py wifi` has the
board know it as the last of two, and twice with the wrong password first, each time at two starts with the
same card; has it know none that lets it in, and then the screen and the log say so and no
password is in the log; and drops it for 10 seconds and for a minute while somebody posts and reads the
firehose. Every post that was answered before and after was in the store, the same chip went on, and
had its twelve places for connections free again. It also has a thread say every 25 seconds that the
network is of no use: the board looked for the other one that it knew once, was back 7 seconds later,
and did not look again in that minute and a half (run).

What it does with several access points, with hidden names, with networks that come and go, and how long each
of these takes, is only tested on a computer, against a model of the radio that has the emulator's
times ([`which.rs`](../firmware/esp32-c5/app/src/which.rs)). That a board goes from one network to
another, with another address, is put together from that and from reading ESP-IDF. For that it takes
two access points and a board, and nobody has tried it.

### the setup with a phone

The T-Dongle can be told its networks with a phone as well, with the card left where it is:

1. Hold the button. The screen says `hold on for Wi-Fi setup`, and after five seconds `let go for
   Wi-Fi setup`. Let go. If you do so sooner, it was a short press and nothing else happens.
2. The board starts again, looks at what networks there are, and then has one of its own, called
   `Solar`. The screen shows a code for it, with the password beside. Point the phone's camera at the
   code, or choose `Solar` in the phone's list and type the password. Both are always needed: a `Solar`
   that asks for no password is not the board's.
3. Once the phone is in, the screen shows a code for the page, and its address, such as
   `http://10.77.5.1`. Many phones ask whether to stay in a network without internet: stay. Some may
   show the page by themselves, as in a hotel.
4. Choose a network from those that the board saw, or type its name as the router has it, and give its
   password. To give one a new password, add it again. Below are the networks that the board knows, with
   buttons to change their order and to remove one. Each change is on the card at once. If the card does not
   say `hostname` the page asks for that as well.
5. Press `Start the board`. What is typed and not yet added is added then. The screen says which
   network it joins, and stays lit until it is in one. That can take a minute. If it says
   `no Wi-Fi: wrong password?`, hold the button again. The password of `Solar` is a new one then. If the
   phone says that it is wrong, it still has the last one: have it forget `Solar`.

If something is refused, the page says why, and what was typed is still there. The setup is over ten
minutes after the page was last used, after an hour in any case, and when the button is pressed; the
board then starts with what is on the card. Until then it is no server: the store is not
opened, and who asks for it from outside gets no answer.

It opens by itself if the card has no `solarpds.txt`, or none of the networks there can be used. If
that ends without one, it stays shut until the power was gone, and the screen says
`no Wi-Fi is set: hold the button`.

**Who can get in.** Whoever can see the screen while it is open. That a network is away never opens it,
or anybody who can disturb the radio could have it opened. The password is another one each time: nine
signs out of 32, which makes one of about 35 million million. It is on the screen and not in the log.
Without a screen, on the XIAO or with `screen = off`, the setup stays shut, and the networks go into the
file as [above](#more-than-one-network).

What you type is encrypted by the radio and by nothing else, since the page is plain HTTP. The board's
network takes WPA3 and WPA2. With WPA3 a recording of the air is of no use afterwards, even to somebody
who knows the password. With a phone that only does WPA2, somebody near who records it can read what
you typed if they saw the screen, or if they work the password out afterwards. At 2.5 million tries a
second, which is about one fast graphics card, all there are would take 163 days, and half of that on average
(estimated). The text file has neither risk.

The page has the names of the networks and never their passwords. Its buttons send along a number that
only the page knows, so another site that the phone has open cannot press them. The board has another
address at each setup, so no page comes up in its place that the phone has kept from
somebody else's network. Names with signs in them that cannot be seen are left out of the list, since
one could look just like yours; they can still be typed.

**What it does to the file.** Comments, all other settings and the way that lines end stay. The networks
are numbered from the first on, and lines of a network that could not be used are taken out. A name or password
that would not fit on a line by itself is refused, and the whole text is read again as the board would
read it before it is written. The new file is written beside the old one, as `solarpds.txt.new`, and
then takes its name. If the power goes, the old one is there or the new one; the other can be left
beside it, with passwords in it like the first, and the next start deletes it. The line for [a first
account](#a-first-account) stays where it is. If the file is not written in
UTF-8, or has a line without a `=`, the page says so and changes nothing. A `hostname` that the file
had before the setup is never changed: [that takes more](#living-without-a-command-line).

**Why a code of its own.** The server's pages draw codes of 41 squares a side, which would get one
pixel each here. This one has 25, with three pixels each, and holds 32 letters: a name of five and a
password of nine are the longest that fit ([`code.rs`](../firmware/esp32-c5/app/src/code.rs)).

**What was tried.** In the emulator, which joins the board's network with the right password or a wrong
one (run): `trials.py setup` holds the button while it serves, gets through the page, and has the board
join what was put there and serve, with every post before and after in the store. It opens and shuts by
itself, with 25 seconds in place of ten minutes and later if the page is used, and by the button, and
stays shut without a screen. With a card that says neither a network nor `hostname`, and a mistake in
the password, the screen was lit for the 48 seconds until it said so, and after another setup the board
served. The emulator joins with WPA2, and the board's network takes that beside WPA3. If the button is
pressed again while the board ends what it was writing, it waits until that is up before it starts.
What phones ask for to find out whether there is internet leads to the page. The passwords are not in the
log. The writing of the file was cut off 102 times, after the first sector, the second and so on, with
three kinds of damage to the last one: the old file was there or the new one, whole. Chromium, set up as
a phone would be and with scripts off, came from the address that Apple's phones ask for to the page, and
all its buttons did what they say, in its light look and its dark one. The answers to questions about names, which lead a phone there, are only tested
on a computer, since the emulator does not pass such questions on.

Nobody has tried it with a phone. In pictures worked out on a computer, blurred and turned a little, two
programs read this code from one and a half pixels of the camera for each of the display's on. One with
a pixel for each square took three. Glare, and what a phone makes of a code with so little light around
it, are not in that.

### a tunnel of its own

A board at home cannot be reached from outside. The usual way round that is another machine at home,
always on, that holds the public name and passes requests on. With a tunnel the board needs none: it
dials out to a small program of yours at Cloudflare and keeps the connection, and what is asked at the
public name comes back through it. No port of the router has to be open, and it does not matter which
network the board is in or what address it has there.

[The folder deploy/tunnel](../deploy/tunnel/README.md) has the program and how to put it at Cloudflare,
which comes first. Nothing of this has been tried at Cloudflare itself, or with a real board.

**Who can read it.** Cloudflare can read and change everything that goes through the tunnel, passwords
at sign-in included, since HTTPS ends there. So can whoever gets into your account there, and whoever
can change the copy of the program that Cloudflare builds from. Whoever has the key can put a board of
their own in the place of yours and be sent what was meant for it. The accounts' signing keys do not
go through it. They are on the card, with `tunnel_key` beside them, and whoever takes the card has both.

**On the card** it takes one line beside `hostname`, and a second if the public name is still in use
elsewhere:

```
hostname = pds.example.com
tunnel_key = the 40 letters and digits that Cloudflare has as TUNNEL_KEY
tunnel = tunnel.example.com
```

- `tunnel_key` turns the tunnel on. It has 32 signs or more, and `card.py set CARD tunnel_key` asks for it
  without showing it. If it is shorter, the board says so and serves the home network only.
- `tunnel` is the name that the board dials. Without it that is `hostname`.
- `home = yes` has the board answer in its own network as well, at its address, over plain HTTP. Without
  that line a board with a tunnel answers nobody there. The reason: the server counts requests by the
  address that they come from, and the tunnel tells it in a line of the request. Whoever is in the same
  network could write any address in that line.

Without `tunnel_key` none of it is started, and the board does what it did before.

**What the screen says.** With a tunnel, the button goes from the face to the public name, and from
there to the board's address. The name has one line under it:

| under the public name, or beside the worried sun | what it means |
| --- | --- |
| `connected` | the far end has let the board in |
| `dialling` | it is being tried for the first time, or again |
| `the tunnel was cut` | there was a connection, and it is being made again |
| `the tunnel does not answer`, `no way to the tunnel`, `the tunnel's name is not found` | no internet, or no such name yet. A name that was looked up before it existed can stay missing for a while |
| `the tunnel's key is refused`, `the tunnel's key was changed` | `tunnel_key` is another one than `TUNNEL_KEY` at Cloudflare |
| `the tunnel has no key at Cloudflare` | `TUNNEL_KEY` is missing there, or shorter than 32 signs |
| `another board has the name. If you have only one, change the key` | a second board with the same key. The newer one keeps the name, and this one asks once a minute whether it is free |
| `there is no tunnel at that name` | something else answers there, or another version of the far end |
| `too many requests came today` | Cloudflare's free 100,000 of a day are used up, until midnight UTC |
| `the tunnel refuses`, `the tunnel is out of step` | the far end answered with something else. The log has what |
| `the tunnel's name cannot be one`, `no tunnel: its key is too short` | a mistake in `solarpds.txt` |

Where you have to do something, the worried sun says it at once. Anything that can pass by itself has
to last for a minute first. When the name can be reached again the screen shows it, with `connected`.

**When the connection is lost.** The board asks every 25 seconds whether the far end is there, and
gives up after 60 without any answer. It tries again after 1, 2, 4 and up to 60 seconds, each time half as
long to half as long again, so that not all boards come back at once. Whatever was under way is over:
the client sees a broken connection or an error, never an answer that ends early and looks whole. The
board sends no request to the server a second time, so a post that got no answer may have been written.
Look before you post it again. Readers of the firehose come back with their place and miss nothing.

In another network the board dials again at once. If nobody at all has answered for three minutes, neither
the far end nor the time server, it takes the network for one that leads nowhere and looks for
[another that it knows](#more-than-one-network). A far end that refuses, or is away while the time server
answers, is no reason for that. A network that wants a login page first does not work, since the board
cannot fill one in.

**The time.** If no time server answers, which some networks see to, the board asks the far end's name
over plain HTTP and takes the time from the answer, and once the tunnel is open it takes it from there,
over TLS. A time server that answers later has the last word. The first of these answers is no more
of a proof than a time server's: it only has to be near enough for the certificate to be checked.

**How much at once.** Six requests and five readers go through at a time. What is more than that waits at
the far end for up to 10 seconds and is then told to come back. One address gets four of these
places at most.

## a first account

Nobody needs `solarpds` for this, and no board has done it yet. What is said here was seen in the
emulator, with a PLC directory of its own (run), where nothing else is said. Put one file on a card with FAT32, `solarpds.txt`:

```
ssid = the name of your Wi-Fi
password = its password
hostname = pds.example.com
new_account = pds.example.com
relays = bsky.network
```

It has to be plain text in UTF-8. Notepad writes that on Windows 10 and 11. TextEdit on a Mac does after
Format, Make Plain Text; what it writes otherwise is rich text, and the board says so. Nothing goes around a
name or a password, and quotation marks that an editor has bent are other signs than straight ones. Disk
Utility on a Mac calls FAT32 `MS-DOS (FAT)`. None of these programs was tried here.

`hostname` has to lead to the board by then, with HTTPS: see [who can see what](#who-can-see-what).
`new_account` is the handle. The server's own name is the one that needs nothing else. Another name of
yours will do too, and needs a DNS record afterwards. The card must have no file or folder whose name
begins with `solar.db`, and none of the other things [named below](#which-card-gets-an-account).

A phone can say a part of it. If the file names no network, [the setup](#the-setup-with-a-phone) opens by
itself and asks for one, and for `hostname` too if that is not there. Who is to have an account it does not
ask, so the line `new_account` has to be on the card before. The phone can give the name of the server
once: if it was wrong, it takes a computer to put it right.

The board makes an empty store, serves, and opens writes. Then the screen says where it is, under
the handle:

| the screen | what the board does |
| --- | --- |
| `checking names` | asks for `hostname` over HTTPS and sees that the answer is its own; then sees that the handle leads to nobody, by DNS and by HTTPS, as other servers would |
| `making keys` | once the directory has answered, makes the keys and writes `account-keys.txt`, which has what is the owner's. All of them and the signed operation go into the store |
| `publishing` | sends the operation to the directory, and reads back what it has |
| `account made: its password is on the card` | nothing more: the account is there, with its password, and is the one that may open `/box`. The words stay until the board is unplugged |

If the screen is dark, press the button. The log says `the account is made` as well, and again every
minute.

Once the directory has taken the operation the DID is public, for good: the account can be switched off or
deleted here, and its DID stays in the directory. So nothing is sent before the names are right, the
clock is not ahead, and the file with the keys is on the card.

Then unplug the board and put the card in a computer. **Copy `account-keys.txt` to the computer, delete it
from the card, and empty the Trash while the card is still in.** On a Mac a file that was deleted from a
card stays on it until then. Keep the copy where only you can open it, and a second one somewhere else.
It has:

- the password, which signs you in at `/account` and wherever an app sends you to the server;
- the recovery key, which stands above the server's key in the DID. With it the account can be
  [had back](moving.md#my-board-died) when the card is gone, and what somebody else did to the
  DID can be undone for 72 hours. The store keeps it until the account is made and not after that, so
  nobody else has a copy then. If you lose it while the board works, [put another in its
  place](moving.md#another-recovery-key). `solarpds recover --key` takes the file as it is;
- the DID, and the DNS record that is still to be made if the handle is not `hostname`.

The log has neither the password nor the key. Until the file is gone each start has the screen say
`account made: take the keys off the card` for 20 seconds, and `card.py` says it too. Whoever
has the card afterwards still has the keys that the board signs with, and may be able to read the
deleted file.

### what is in the way

If something is, the sun is worried and the screen says what. The log says more, and what to do. The
board goes on serving and tries again every minute, or after ten if the directory has refused. A relay is
asked about a minute after the account is there.

| the screen | what it means |
| --- | --- |
| `pds.example.com does not lead here yet` | nobody answers there, or not this board. If what stands in front of the board answers 502 or the like, it does not reach the board: it has to go to the board's address, which is in the log each minute |
| `alice.example.com is somebody's already` | the handle leads to an account. That is remembered, and the handle is taken only once it is clear that it leads to nobody |
| `whose is alice.example.com? nobody says` | neither DNS nor the web can be asked. If that is so three times in a row, the board takes the handle, and says so in the log |
| `the directory does not answer`, `the directory refuses the account` | the log has what it said |
| `no account yet: the clock is ahead` | the time server was wrong. It is asked again each minute |
| `no account yet: take the old keys off the card` | `account-keys.txt` is there from another account, and is never written over |
| `no account: it was begun for alice.example.com` | see [below](#if-the-power-goes-meanwhile) |
| `account made, but` and why | the account is there, and something after that is not done, such as a change to `solarpds.txt` |

**If the router does not lead back.** The board asks for its own public name as anybody would. With a tunnel
that goes out to the internet and comes back. Some home routers do not let a machine inside reach their own
public address. If `https://pds.example.com` opens on a phone with its Wi-Fi off and the board still says that
nobody answers there, this is why. Any of these is a way round it, and none has been tried with a
board:

- a tunnel in place of an open port;
- a name server at home that gives the local address of whatever holds the public name and its
  certificate, if the router tells the board to ask that one;
- an account that is made on a computer, with `solarpds create-account` and [`card.py
  put`](#living-without-a-command-line). The board does not ask for its own name then.

### if the power goes meanwhile

Start the board again. To hold the button for the setup of Wi-Fi comes to the same: the chip starts again in
the middle of it, and goes on once the setup is over. The file is on the card before the operation can be sent, and the operation is in
the store before that too. So the next start asks the directory about the DID that was begun, and finishes
that one. If the file is not on the card any more by then, the store still has what was in it, and the
board writes it again before it sends anything or ends. If the account was just done and the screen had
no time to say so, the next start only says to take the keys off the card.

Leave `hostname` and `new_account` as they were until the account is made. One that was begun has both in
it. If the directory has it already the board finishes it, whatever handle the settings ask for by then. If
not, it waits and says so. Put the old handle back: it can be changed at `/account/settings` afterwards. Or
begin anew: if the log says that the directory does not have the DID, delete all that begins with
`solar.db` from the card, and `account-keys.txt`.

**What was tried.** `trials.py first` has cut off or killed the emulator at 79 moments in the making of 60
accounts, 10 of them when the DID was public and had no account yet. After that each had one DID in the
directory, its keys in the store and in the file, a password that let somebody in, and settings without the
line (run). A run before that had left an empty `solarpds.txt.new` beside one of them, which the board
deletes now. The same trial has a relay read a first post, and has an account back with `solarpds recover`
and nothing but the file. It has names that lead elsewhere, a handle that is somebody's, and a directory that
loses its answer or refuses. It changes the handle and deletes the file before the operation is sent, and
puts a card into the board that has only a folder `taken`, only a log or only the keys of an earlier store.
A phone gives the network and the server's name to a card that has neither, and then the button is held
three times while the account is made: before it is begun, as it is sent, and as the board asks whether the
directory has it.

`trials.py tunnel` has an account made through [a tunnel](#a-tunnel-of-its-own) (run): a card with nothing
but settings, one name for the server, the tunnel and the handle, and a far end that comes only later.

A clock that is ahead has been tried on a computer only. There the power was also cut at each question to the
directory and at each step, with a directory that answers, refuses, is late or loses what it is sent (x86-64).

### which card gets an account

A DID cannot be taken back, so the board makes no second one unless somebody asks for it.

- It makes an account only in a store that has none and never had one. Otherwise the log says that there is
  one already, and which.
- It makes a store only on a card that shows no trace of an earlier one: nothing whose name begins with
  `solar.db`, no folder `taken`, which is where `card.py take` leaves a store, and no `account-keys.txt`
  with something in it. Otherwise the screen says `no store on the card, but` and what was found.
  To have the board make another account on such a card, delete all of those. Keep what is in them
  somewhere else first: it has the keys of the account that was there.
- Once the account is made the board takes the line `new_account` out of `solarpds.txt`. In its place is
  a comment with the handle and the DID, and the rest of the file stays as it was. So the card's own
  file asks for nothing on a new card. `card.py put` and `take` take the line out as well.

A copy of the first `solarpds.txt` on your computer still has the line. On an empty card that is somebody
asking for a new account, and the board makes one. If the handle leads to the old account by then, it
says that it is somebody's already. But with the server's own name for a handle nobody answers for it while
the board is empty, and the board would take it. So delete that line there too.

## what else is known

| finding | how |
| --- | --- |
| Rust's files, threads and sockets work, and Wi-Fi connects with WPA2 | run |
| Eight threads with stacks of 256 KB in the outside RAM run at once. Such a thread must not write to the chip's own flash | run; read |
| `TcpStream::try_clone` fails with "not implemented" | trial |
| `shutdown` from another thread ends a blocked read, with the error `NotConnected` | trial; run |
| Sending to a Unix socket stops the firmware with a failed assertion if the network has not been started | run |
| The network stack allows 10 sockets unless told otherwise, 16 connections counting those that are ending, and 6 that wait to be picked up. The firmware has 38, 64 and 16 | read; run |
| It looks up four names at once, and a fifth fails. The server lets strangers have eight looked up, so the firmware has room for 16 | read |
| lwIP takes any packet for the answer of a time server unless it is built to look, as the firmware is | read; run |
| Checking an app password is one SHA-256, since the password is 80 random bits, so it needs no large memory | read |
| The server's socket tests pass with stacks of 40 KB and overflow at 36 KB | x86-64 |
| A database page of 512 bytes instead of 4,096 cuts what one post writes to the log from about 169 KB to 35 KB | x86-64 |
| A post takes 60 to 160 ms of the processor. The chip has no hardware for secp256k1, which most accounts sign with | estimated |
| Random numbers are only as good as they should be while the radio is on, so keys are to be made after Wi-Fi has started. ESP-IDF turns it off for moments when nothing is on its way, and the firmware has that stop while it makes an account. Whether that makes a difference nobody has measured | read |
| On revision 1.0 of the chip the outside RAM is not encrypted, even with flash encryption on. ESP-IDF warns of it at every start | run |

## who can see what

HTTPS for the public name stays outside the chip. With [a tunnel of its own](#a-tunnel-of-its-own) it ends
at Cloudflare, which can read everything that goes through, passwords and session tokens included, and so
can whoever gets into the account there. From Cloudflare to the board it goes over TLS.

Without one, something that is always on holds the public name on
port 443 and passes requests on to the board, over plain HTTP on the local network. Whoever
runs that machine can read everything that goes through it, passwords and session tokens
included. So can anyone who can listen on the network between the two. How to set one up is
in [trying-it.md](trying-it.md), with the board's address where that has `127.0.0.1:583`.

Whoever takes the card out has the accounts' signing keys. Nothing on it is encrypted.
After a board has made [its first account](#a-first-account) the recovery key and the password are on it as
well, until `account-keys.txt` is deleted there.
The names and passwords of the Wi-Fi networks are on it as well, in `solarpds.txt`, and the tunnel's key. A card that
`take` has emptied still has the store in the folder `taken` until the next `put`. A `put` that
stops half way clears away what it had copied, unless the card or the computer is gone by then: a
file `solar.db.new` on a card has the keys as well. What is deleted from a card can often be read
back.

What the chip itself asks of others, the PLC directory, relays and apps' back ends, goes over
TLS, with the certificate checked against Mozilla's list as it was when the firmware was built.

## trying it on a board

For a T-Dongle-C5 and a card with FAT32 on it: one of 32 GB or less as it is sold, or a larger one
that has been [formatted for it](#the-two-boards). Nobody has done any of this yet. Use the
made-up account of step 3, and none that you want to keep. If a step fails, the log is what
says why.

Steps 1, 3 and 8 need Linux, on a PC or an ARM machine, with about 5 GB of room. On Debian or
Ubuntu, where Python is 3.11 or later:

```sh
sudo apt install git gcc cmake ninja-build python3-venv dosfstools mtools
```

`rustup` comes from [rustup.rs](https://rustup.rs). The four lines that put the finished firmware on
the board can be run on a Mac or on Windows. Steps 5 and 7 need Python 3.9 and the folder `try` that
step 3 makes, and have been run on a Mac.

The bar: under 60 mA, most writes under 2 seconds, and no damaged store after twenty cuts.

1. **Put the firmware on it.** On Linux `firmware/esp32-c5/run.py setup build` makes
   `firmware/esp32-c5/build/firmware.bin`. Do not use the one in `build/tests-only`. The four lines
   below can be run on any computer with Python 3.10 or later, which `esptool` needs, in the folder
   that has `firmware.bin`. The Python that comes with a Mac is older: get one from python.org or
   Homebrew. PORT is what appears when the board
   is plugged in: `/dev/ttyACM0` on Linux, `/dev/cu.usbmodem…` on a Mac, `COM3` or so on Windows.
   The third line keeps what LilyGO has put there, which takes some minutes, and the last writes
   ours over it. In a new terminal the second line is needed again. On Windows it is
   `board\Scripts\activate`, and the first is `python -m venv board`, with `pip install esptool
   pyserial` after the second.

   ```sh
   python3 -m venv board && board/bin/pip install esptool pyserial
   . board/bin/activate
   esptool --port PORT read-flash 0 0x1000000 lilygo.bin
   esptool --port PORT write-flash 0 firmware.bin
   ```

   Without Python, [Espressif's flasher for a browser](https://espressif.github.io/esptool-js/) does it
   too, in Chrome or Edge: press Connect, set the address to `0x0`, choose the file and press Program.
   The first board got it like that. Under Console the same page shows the log.

   If it does not connect, hold the BOOT button while plugging the board in. If Linux answers
   `Permission denied`, run `sudo usermod -aG dialout $USER`, sign out and in again.
2. **See it start without a card**, with `python -m serial.tools.miniterm PORT 115200`. It should
   say `no card answers`, and start again every ten seconds. That much shows that the chip,
   its outside RAM and the program get along. After a few seconds the screen should show a worried sun
   and `no card`, and it should go dark and come back each time the board starts again. If it does
   not look like that, the table after step 8 says what to change.
3. **Prepare the card**, on Linux, in this repository:

   ```sh
   cargo build --release -p solarpds
   cd firmware/esp32-c5
   ./on_a_board.py make try
   ./card.py put try/solar.db /media/you/CARD
   ./card.py set /media/you/CARD job=serve ssid password hostname=pds.test
   ```

   Take the card out properly, so that all of it is written.
4. **Start it with the card**, and open the log as in step 2. What it says in the first seconds
   is lost, since the port is there only once the board has power. Within two minutes there should
   be a line with `SERVING`, the board's address, `writes are open`, and the card's size and speed,
   which should be 20000 kHz. That line comes again every minute. If there is none, the log says why,
   and in most cases the board starts over and over. If it says that `pool.ntp.org has not answered
   yet`, the network lets nobody ask for the time: name another server with
   `card.py set /media/you/CARD time_server=…`, such as the router, if it answers. If it says
   `no card answers`, the pins in `main/card.c` are the first thing to doubt.

   The screen goes from `looking for Wi-Fi` to the handle with `awake`, and is dark 20 seconds later.
   If the start takes longer than that, as it may the first time, it goes dark in between and is lit
   again once the board is awake.
   Press the button: it should be lit again for as long. Press it once more while it is lit, and it shows the
   board's address.
5. **Time the writes**, with the address from the screen or the log:

   ```sh
   ./on_a_board.py time http://192.168.1.20 try
   ```

   Its last line says how far the board's clock is from the computer's, at the beginning and at the
   end. Have the computer ask a time server for its own.

6. **Measure the current**, with a USB meter between the board and a plain charger. A computer's
   USB port keeps the chip awake, so `sleep` shows nothing there. Wait two minutes after the
   start and take the average of five, with nobody asking for anything. Do that for each of
   `power=full`, `power=slower` and `power=sleep` (`card.py set`), and with 5 GHz as well as
   2.4 GHz if your network has both. For `slower` and `sleep` repeat step 5: they may make writes
   slower, or Wi-Fi or the card unreliable. That neither has been seen to work on a board is why
   `full` is what you get if you choose nothing.
7. **Pull the plug twenty times**, with the setting that you would use:

   ```sh
   ./on_a_board.py cuts http://192.168.1.20 try
   ```

   It writes until the board is gone, and when the board is back looks for every post and image
   that had been answered. Pull at any moment, and put it back after a few seconds. Leave the card
   in the board between the cuts. If only the network was gone and the board has not started again, it
   says so and does not count that. If anything is missing it stops and says what.
8. **Look at the card.** Start the board once more, wait for `writes are open`, unplug it, and with the
   card in the computer but not mounted run `sudo fsck.fat -n /dev/sdX1`. Then mount it and run
   `./card.py copy /media/you/CARD after`, which has SQLite look through the store and
   checks every image.

**If the screen or the LED is not as it should be**, this is what to change. All of it is near the
top of [`main/display.c`](../firmware/esp32-c5/main/display.c). After that run `run.py build`, and
then only the last line of step 1: the third would write over the copy of what LilyGO had put there.
The log has a line with `the screen:` only if the chip's own driver fails, and only in the first
second. To see that one, start the board without a card as in step 2, where it starts again every ten
seconds.

| what you see | what to change |
| --- | --- |
| lit when it should be dark, and dark when it should be lit | `LIGHT_ON` from 0 to 1 |
| never lit | the same, and then the pins |
| lit, and white or full of dots | `HERTZ` to 10 MHz, and then the pins |
| a light blue sun on black | the display takes red for blue: `TURNED` to `0xa0` |
| a dark blue sun on white | take the line with `INVON, 0` out |
| the picture is shifted, with a strip of coloured dots at an edge | `LEFT` and `ABOVE`: some displays of this kind have 0 and 24 |
| upside down | nothing: put `turned = yes` in the settings on the card |
| the LED flickers when the card is in use | nothing: then LilyGO's page is right about its pins, and the firmware cannot keep it out |

Then look whether the card and the display, which share two wires, get in each other's way. A row of
posts has the display get one picture, so that needs more: after
`./card.py set /media/you/CARD redraw=yes` it gets one after another without end, and the log counts
them. Run `on_a_board.py time` like that and once without, compare the times and the log, and have ten of
the twenty cuts of step 7 fall while it draws. `redraw=` takes the setting away again.

The current of step 6 is worth measuring with the screen lit too, for the guess above. With `power=sleep` see whether the
button still lights the screen, and whether the light stays steady with `screen=on`: the emulator does not
model the chip's sleep.

What is useful to have back: the log of one start, a photograph of the screen, the three to six
currents, what step 5 and step 7 say, the make of the card, and what `fsck.fat` says.

## what a board has shown

A T-Dongle-C5 whose chip is of revision 1.2 was given the firmware on 31 December 2026, with
[Espressif's flasher for a browser](https://espressif.github.io/esptool-js/) at address 0. What the
flasher read back had the MD5 of the file. A photograph of it without a card has the worried sun and
`no card`, in the right place and with the light on. The sun is yellow and the words are white. The
background is blue in the photograph, which was taken in the dark, and black to the eye, as it is
drawn. So the chip starts, its outside RAM is there, and the display's pins and its light are as
LilyGO's files say.

With a card in it, with the settings and a store with a made-up account, whoever has the board saw
the sun wink with `waking` beside the account's handle, and later `awake`. The firmware shows that
only once it has joined the Wi-Fi network, been told the time, read the store on the card and
looked through it, and written there that writes are open. So the card's pins are right, and it bears
the display on the same wires at least that far. How long the start took was not measured.

`on_a_board.py time` was then run from a Mac on the same network, with `screen = on` and
`power` not set:

| what was asked for | how many | half within | nine in ten within | the slowest |
| --- | --- | --- | --- | --- |
| a post | 50 | 0.37 s | 0.58 s | 1.46 s |
| a post with an image of 50 KB | 5 | 0.82 s | 0.99 s | 0.99 s |
| a post with an image of 1 MB | 1 | 4.96 s | | 4.96 s |
| an export of the repo | 1 | 0.24 s | | 0.24 s |

The times are the computer's, so the network is in them. Posts keep to the bar of 2 seconds, and an
image of 1 MB does not. The board's clock was 0.3 seconds behind the computer's, and still was 32
seconds later. That is one run with one card, whose make is not known here.

`on_a_board.py cuts` then had the plug pulled five times while it posted one after another, after 74,
16, 13, 114 and 14 posts. Each time the board came back by itself, and every post that had been
answered was there: 289 at the end. That is a quarter of the cuts that the bar asks for, and the
card's file system was not looked at with `fsck.fat` afterwards. Meanwhile the screen showed `posted!`.

Whoever has the board saw no light beside the screen's. They were not told then to look at the back, so
that says nothing of the LED's pins yet.

Not seen on a board yet: the LED, the button, the current that it draws, `turned = yes`, a cut while
`redraw=yes` has the display busy, an app that signs in, and anything over the internet.

## what only a board can tell

- The current it draws, asleep and awake, with the card and the outside RAM in use. The
  emulator does not model the chip's sleep.
- How long a write takes on other cards, and what of it is the card, the signature and the network.
- What a power cut does to a real card, over more than five cuts and on other cards.
- Whether Wi-Fi, the card and the outside RAM get in each other's way, and whether the card
  bears the chip's sleep.
- Whether the LED's pins are right.
- Whether a phone reads the code of the setup off the screen, stays in a network without internet, and
  shows the page by itself. Whether phones with WPA3 and those without both get into the board's network:
  the emulator joins it with WPA2 and cannot try WPA3.
- Whether it goes from one Wi-Fi network to another, takes the strongest access point of one and the
  next if that refuses, finds a network that hides its name, and how long it takes to see that one is gone.
- How long a start takes that goes where the board was at last, without a look.
- Whether the card and the display bear each other on the same wires when both are busy, and whether the button wakes the
  chip from its sleep.
- Whether it makes an account there: with the real directory, with its own random numbers, and with its
  public name asked from inside a home network.
- Whether the chip keeps time between two answers of the time server. If it does not, sign-in codes
  are refused and posts are dated wrongly. `on_a_board.py time` says how far it is off.

