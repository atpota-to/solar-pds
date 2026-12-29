<!-- What is known about running Solar PDS on an ESP32-C5, without Linux, and how each thing
     is known. The firmware itself is in firmware/esp32-c5. -->

# the ESP32-C5: Solar PDS without Linux

> **Status, 29 December 2026.** No board has run any of this. It runs in Espressif's
> emulator, which says whether the code is right and nothing about power, real speed or
> what a real card does. The store works there: it creates, writes, reads, exports and
> imports, and comes to the same CIDs and commits as on x86-64. The server answers there
> over Wi-Fi, for reading only, and says what the one on Linux says. Writing, signing in
> and asking other servers have not been tried on the chip.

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
firmware/esp32-c5/trials.py         # the store on the card, what kills do to it, the server
```

`run.py setup` gets ESP-IDF, its compiler and the emulator in the versions of
[`versions.toml`](../firmware/esp32-c5/versions.toml), about 4 GB, and checks their hashes.
It is the only step that uses the internet. The emulator is started in a network of its
own with nothing else in it, so what the firmware sends can reach nobody.

The folder is a workspace of its own. Nothing in the root workspace depends on it, and the
usual build and tests do not see it. CI does not build it.

## the two boards

`run.py --board` takes `t-dongle`, which it also takes if nothing is said, or `xiao`. Only
the pins differ.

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
- Its display listens on the card's clock and MOSI. The firmware holds the display's select
  pin high, so that it takes nothing for its own, and puts out its light. It shows nothing.
- The page puts the coloured LED on two of the card's pins, and the schematic on GPIO 4 and
  5. If the page is right the LED will flicker with the card.
- There is no connector for a battery. A linear regulator draws as much current at 5 V as
  the board uses at 3.3 V, so the 21.7 mA in the table below would be about 110 mW there
  (estimated). Many power banks switch themselves off at so little.
- The card can only be taken out when the board is unplugged.

**Cards.** One of 32 GB or less is sold with FAT32 on it, which is what is needed. Larger
ones come with exFAT, and the firmware refuses it: it says "there is no FAT on it" and
leaves the card as it was. Formatted as FAT32, with a partition table, cards of 32 and
64 GB start (both run, with images). What a card is rated for hardly matters here, since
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
  tables, so the fewer writes to them the better.

A rename onto a file that is there takes two steps, and a power cut between them leaves the
new file under its old name and no file under the new one. The store does this when a blob
is uploaded a second time. That has to be dealt with before the board takes writes. A file
can have 2 GB at most, because ESP-IDF counts places in files in 32 bits.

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
file and telling other programs of a write. In `server/src/serve.rs` the threads of a
connection share one socket through an `Arc`, where each had a copy of it made with
`try_clone`, which ESP-IDF does not have. The interval and number of keepalive probes are
not set on the chip, where the socket library cannot: they are ESP-IDF's own, nine probes
75 seconds apart.

## the store on the card

**The same result** (run). `trials.py same` imports a repo of 2,000 records, makes a second
one with 200 commits of posts, changes, deletions and images, exports both, reads every
record and blob back, and does it again with the other kind of signing key. All ten lines
that it says, with the revisions, commit CIDs and digests of everything read and exported,
are what x86-64 says for the same input.

**Stopped in the middle** (run). In each round the firmware is stopped while it writes. This
computer then checks the card's file system, has SQLite check the database, reads every
record and blob, and compares the last commit with what x86-64 has at that step. A step that
the firmware said was written has to be there. The next round goes on from the same card.

| how it was stopped | rounds | steps written | store wrong | file system wrong |
| --- | --- | --- | --- | --- |
| the emulator is killed | 120 | 382 | 0 | 0 |
| the card stops between two sectors | 300 | 1,949 | 0 | 0 |
| the same, and the sector it was at is noise | 120 | 891 | 0 | 0 |

An earlier run of 60 rounds with noise had one failure. The sector was one of the first of
FAT's two tables, and the firmware could not find a file whose clusters it listed. The
second table was whole, and copying it over the first on a computer brought everything
back. The firmware does not do this by itself. Whether a real card ever leaves a sector as
noise depends on the card.

None of this is a power cut. When the emulator is killed, everything that the firmware gave
the card is on it, in order. A real card has a memory and a processor of its own. It may
have said that data was written when it was not, or lose sectors next to the ones it was
writing, which nothing here imitates. That is what the twenty cuts on a real board are for.

## the server over Wi-Fi

`trials.py serve` puts a store with two accounts on the card, starts the server on the chip
and another on this computer with a copy of the same store, and asks both the same things.
Both have writes closed, as after a battery has run down.

| what was asked | result (run) |
| --- | --- |
| 120 requests, one at a time: `describeServer`, `getRecord`, `listRecords`, `getRepo`, blobs, and wrong ones | every answer the same as Linux's |
| the firehose from the beginning | 205 frames, 843,717 bytes, the same as Linux's |
| 87 requests over 10 connections with 2 firehose readers, four times | every answer right |
| 36 connections at once, for the 12 that there is room for | 16 answered, 1 told that the server is busy, 19 cut off; the next one is answered |
| 200 connections one after another, after 200 others | no memory on the chip lost |

On the chip it allows 12 connections, 4 firehose readers, 2 exports and 2 answers from
other services at once, 96 KB of stack for each connection's thread, and 512 KB for
SQLite to keep pages in. On Linux those are higher. More connections than ESP-IDF has room
for are cut off without an answer.

The emulator took about 3 seconds for the 120 requests. That says nothing about the board.

When the store is opened, the server writes to its log that it cannot listen for other
programs' writes. There are none, so it has no effect.

## size and memory

With the store and the server, as built for the T-Dongle (run):

| | |
| --- | --- |
| program in flash | 3,887,232 bytes, 47% of the 8,323,072 there is room for |

| free, in bytes | on the chip | largest piece of it | outside |
| --- | --- | --- | --- |
| at the start | 237,391 | 147,456 | 8,116,556 |
| with Wi-Fi connected | 158,575 | 73,728 | 8,046,408 |
| with the store open | 142,271 | 63,488 | 7,856,024 |

| the least that was ever free, in bytes | on the chip | outside |
| --- | --- | --- |
| the store's trial, without Wi-Fi | 145,456 | 5,557,140 |
| the server, one request at a time | 71,308 | 6,816,512 |
| the server, 10 connections and 2 firehose readers | 65,192 | 5,477,140 |
| the server, after 400 connections in quick succession | 65,192 | 3,127,684 |

These include the 64 KB on the chip that ESP-IDF is told to keep for the radio and for
what the card's hardware reads into, and which the program's ordinary memory does not come
from. The last row's outside RAM is stacks waiting to be given back.

The stacks of the program's threads are in the outside RAM. The emulator's outside RAM is
as fast as the rest, which the real one is not.

## what else is known

| finding | how |
| --- | --- |
| Rust's files, threads and sockets work, and Wi-Fi connects with WPA2 | run |
| Eight threads with stacks of 256 KB in the outside RAM run at once. Such a thread must not write to the chip's own flash | run; read |
| `TcpStream::try_clone` fails with "not implemented" | trial |
| `shutdown` from another thread ends a blocked read, with the error `NotConnected` | trial |
| Sending to a Unix socket stops the firmware with a failed assertion if the network has not been started | run |
| The network stack allows 10 sockets unless told otherwise, 16 connections counting those that are ending, and 6 that wait to be picked up. The firmware has 24, 32 and 16 | read; run |
| Checking an app password is one SHA-256, since the password is 80 random bits, so it needs no large memory | read |
| The server's socket tests pass with stacks of 40 KB and overflow at 36 KB | x86-64 |
| A database page of 512 bytes instead of 4,096 cuts what one post writes to the log from about 169 KB to 35 KB | x86-64 |
| A post takes 60 to 160 ms of the processor. The chip has no hardware for secp256k1, which most accounts sign with | estimated |
| There is no `/etc/resolv.conf`, so the name servers have to come from elsewhere | read |
| Random numbers are only as good as they should be while the radio is on, so keys are to be made after Wi-Fi has started | read |
| On revision 1.0 of the chip the outside RAM is not encrypted, even with flash encryption on. ESP-IDF warns of it at every start | run |

## who can see what

HTTPS stays outside the chip for now. Something that is always on holds the public name on
port 443 and passes requests on to the board, over plain HTTP on the local network. Whoever
runs that machine can read everything that goes through it, passwords and session tokens
included. So can anyone who can listen on the network between the two.

Whoever takes the card out has the accounts' signing keys. Nothing on it is encrypted.
The name and password of the Wi-Fi network are on it as well, in `solarpds.txt`.

## what only a board can tell

- The current it draws, asleep and awake, with the card and the outside RAM in use. The
  emulator does not model the chip's sleep.
- How long a write takes on a real card, and how long a signature takes.
- What a power cut does to a real card.
- Whether Wi-Fi, the card and the outside RAM get in each other's way.
- Whether the card's clock and data pins are right.
