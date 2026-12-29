# side-by-side: Solar PDS and eleven other servers, given the same work

How big Solar PDS is, what it costs to keep running and how fast it answers,
next to eleven other PDSs, the reference among them. Every server got the same
20,000 records, the same requests and the same two processors, one server at
a time.

Measured on 28 December 2026. Solar PDS is the static x86-64 build of commit
f9eb882, on 29 December too. Two changes to the server have come since and are not
measured here: what it writes by itself waits in another way, and its pages show how
full the battery is and a line of one's own. Three rounds each, in a new random order
every round, each from a fresh copy of the server's folder. The tables have the median
of the three. The table for a machine that says it has 1 GB has two rounds and the mean
of them. The two tables about a server that is left alone are of two runs on 29
December, in which every server had one turn and all of them ran at the same time. It
is the second measurement, and
[what is different from the first](#what-changed-since-the-first-measurement) is
further down.

**What this cannot say.** The machine is an x86-64 virtual machine (Intel Xeon,
2.1 GHz, 4 processors, 16 GB of memory) and not a Raspberry Pi. No power was
measured. Its disk answers a forced write of 4 KB in a sixth of a millisecond, which
an SD card does not, so there is a second series in which every forced write
takes 5 ms longer.

**How far to trust a difference.** Solar PDS ran twice in every round as if it
were two servers, and has two rows. About four fifths of their figures are within
10% of each other and nearly all the rest within 17%. Two are further apart: the
median of the reads beside a writer, 0.51 and 0.73 ms, and the new connections to
the AppView, 25 and 32. Take anything under a quarter as a tie, and anything under a
half in the p99 columns and in the table of reads beside a writer. Starts with the
files not in memory are less steady still: at servers that had not changed they took
16 to 86% longer than in the first measurement, so there anything under double is a
tie.

## What came out

- **Size and memory.** Solar PDS is the smallest of these, on disk (4.7 MB) and
  in memory: 4 MB at the start and 6.4 MB after the load. The next in memory is
  rustproto at the start (10 MB), and after the load zds (54 MB) and millipds
  (65 MB). The reference has 349 and 720 MB here, and 204 and 377 MB on a machine
  that says it has 1 GB.
- **At rest.** With one firehose reader connected, Solar PDS and millipds did not
  wake once in 20 seconds. zds wakes about once in three seconds, the reference
  1.4 times a second, most others 2 to 41 times, and vlpds with its MinIO 1,300
  times. This is what Solar PDS is held to by its own checks, so it is no
  surprise that it does well here. Those 20 seconds begin some ten after the load.
  On 29 December the servers were looked at again, for fifteen minutes that began three
  minutes after the last request. Then pds.js woke once in eight seconds, not 3.4 times
  a second, and vlpds 840 times a second, not 1,300. With four readers that each ping
  every thirty seconds, as Bluesky's relay does, nobody is quite at rest: Solar PDS and
  millipds use 0.02 ms of processor time a second, zds and pds.js 0.1, the reference 1.2
  and vlpds with its MinIO 20.
- **One client at a time.** Solar PDS, zds and Cocoon answer a record, a page of
  100 posts, a proof and a picture in under a millisecond, millipds in 0.3 to 1.8
  and the reference in 1 to 3. An upload of 1 MB takes Solar PDS 5.2 ms, Cocoon 4.3
  with full sync and 3.1 without, and zds 1.8, the last two before it is on the
  disk. A whole account just after a post takes Solar PDS 23 ms, Cocoon 10, zds 39
  and the reference 304.
- **A new post, on the disk before the answer.** 1.8 ms for Solar PDS, 1.7 for
  zds and for Cocoon when it is told to sync each write, 4.1 for millipds, 10 for
  the reference. The slowest posts take longer at Solar PDS than at zds: a p99 of 6 ms
  against 3, and with slower forced writes 28 against 10, where that Cocoon has 8.
  Cocoon by itself answers in 1.0 ms and syncs about a second later, and Pegasus does
  not wait for the disk either, so with these two a power cut can take the last posts.
- **Many at once is where Solar PDS falls behind.** With eight people posting it
  takes 560 posts a second, vlpds 1,600, Cocoon with full sync 1,730 and zds 1,870.
  The reference takes 118. With four clients for each of the eight people vlpds goes
  up to 5,100, and nobody else gains as much as a tenth. With slower forced writes zds
  is nearly four times as fast as Solar PDS and Cocoon with full sync four and a half,
  because zds, vlpds and Cocoon save several people's posts with one forced write and
  Solar PDS saves each by itself. Reading falls behind too: with eight clients Solar
  PDS gives 2,300 to 2,700 pages of 100 posts a second, vlpds 4,800, zds 5,300 and
  Cocoon 11,700.
- **Reads wait for writes in Solar PDS.** While somebody posts without a pause,
  the slowest of a hundred reads takes 4 to 5 ms, and 18 to 20 when forced writes
  are slow. At zds, Cocoon, vlpds, rsky and atproto-crates it stays under 2 in both.
  With slow forced writes the usual read waits too: 4 ms at the median, where those
  five have 1.2 or less.
- **An export while the account posts.** Taken at 10 Mbit/s, the 6 MB of the test
  account need five seconds. With one post in that time all twelve servers gave it
  whole, both times it was tried (`results/slow_export.jsonl`). With fifty posts a
  second, or as many as a server took, ten of them still did every time, in eight tries
  or more. Pegasus and rustproto answered some with success that were not whole, 8 of
  24 and 7 of 20 (`results/slow_export_busy.jsonl`). At Solar PDS a client that deletes or edits many
  old records meanwhile can still
  [end an export](../../../docs/server.md#an-export-while-the-account-writes). What
  that does at the others was not tried.
- **Timelines.** With a stand-in AppView where a new connection costs 60 ms and an
  answer 30, all six that were tried pass one on in 31 to 35 ms for one client. The
  60 and 30 are made up. With eight clients at once Solar PDS opens a new connection
  for about one request in nine, since it keeps only four, and such a request takes
  94 ms; the other five opened none.
- **Lost posts.** With eight clients posting to one account at once, pds.js lost
  seven posts in eight and Pegasus about one in ten: answered with success and
  then missing from the signed copy of the account. With one client neither lost
  any. Nobody else lost any either way.

## Size

What has to be on the machine to run it, on x86-64, in millions of bytes.
"Stripped" is the same program without its symbols.

| server | program | stripped | what it needs besides |
| --- | ---: | ---: | --- |
| **Solar PDS** | 4.7 | as it is | nothing |
| reference 0.7.3 | - | - | Node 126.9 and its packages 124.1; the authors' image unpacks to 345 |
| zds 0.31.12 | 14.9 | 7.4 | the C library |
| Cocoon 0.17.1 | 56.1 | 38.3 | the C library |
| vlpds 1.5.1 | 58.2 (theirs) | 49.6 | the C library, pages 4.4, and an object store: here MinIO, 111 |
| Tranquil 0.10.0 | 42.4, 9.9 as they pack it | as it is | the C library and OpenSSL (6.0), pages 0.8, and PostgreSQL unless its own store is used: 46 by itself, about 210 with what Ubuntu's package needs |
| rsky 1.16.0 | 119.3 | 99.7 | the C library and OpenSSL (6.0) |
| atproto-crates 0.16.0-rc.2 | 59.8 | 46.2 | the C library |
| Pegasus 95bb2c2 | 84.8 | 57.9 | the C library and 8.6 of others (OpenSSL, SQLite, GMP, PCRE, libev) |
| pds.js 2.5.2 | - | - | Node 123.6 and its packages 33 |
| rustproto 0.4.0 | 16.0 | 12.2 | the C library and OpenSSL (6.0) |
| millipds faf0c36 | - | - | Python 22.3, its packages 43.5 and its own code 0.1; the C library and 10.7 of others (OpenSSL, the C++ library, SQLite, xz, expat, zlib, bzip2) |

Two things make Solar PDS look smaller than like for like would. It is compiled
for size, with whole-program optimisation and parts of SQLite left out, where
rsky, atproto-crates and rustproto are built with cargo's defaults and would
shrink if built our way; by how much was not tried. And it does less than most
of them: no sign-ups, invite codes, mail or moderation queue, and one's own new
posts are not added to what the AppView answers.

Nearly all of them, ours too, want a proxy such as Caddy in front for TLS. No
figure here has it, and next to a server of 4 to 6 MB it may be the larger part.

Two more were left out, MetalBear and ezpds. They are under the AGPL, as
Tranquil is, and this project reads the documents of such projects and not their
code. Of these three Tranquil alone was built and run, as a closed box, and its
code was not read. MetalBear's documents say 12.7 MiB of memory at rest and 29.5 at most under
load, on its author's laptop. For ezpds an [earlier count](../implementations) here
quotes about 470 MB in production, which was not found again in its documents.

## The tables

Printed by `tables.py` from `results/`. Memory and exports are in units of
1,048,576 bytes and the disk column in units of 1,024, so by the measure of the
size table they are a twentieth, or a fortieth, larger than they look.

### At rest

| server | memory just started, MB | after the load, MB | wake-ups a second | processor, % of one | start, files not in memory, ms | start again, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 3.96 | 6.39 | 0.0 | 0.000 | 26 | 11 |
| Solar PDS, once more | 3.96 | 6.39 | 0.0 | 0.000 | 23 | 11 |
| reference 0.7.3 | 349 | 720 | 1.4 | 0.080 | 3,286 | 1,598 |
| zds 0.31.12 | 18.2 | 54.3 | 0.3 | 0.008 | 42 | 14 |
| Cocoon 0.17.1 | 39.7 | 173 | 14.7 | 0.071 | 206 | 53 |
| Cocoon, full sync | 41.3 | 172 | 12.2 | 0.063 | 211 | 58 |
| vlpds 1.5.1 | 75.7 + 125 | 119 + 301 | 1,315.7 | 5.709 | 2,188 | 1,557 |
| Tranquil 0.10.0, Postgres | 26.5 + 83.9 | 51.0 + 354 | 41.1 | 0.320 | 303 | 106 |
| Tranquil 0.10.0, own store | 59.9 | 124 | 15.0 | 0.131 | 864 | 512 |
| rsky 1.16.0 | 42.1 | 181 | 7.9 | 0.084 | 393 | 181 |
| atproto-crates 0.16.0-rc.2 | 25.1 | 203 | 10.2 | 0.050 | 192 | 50 |
| Pegasus 95bb2c2 | 63.8 | 127 | 19.9 | 0.073 | 266 | 74 |
| pds.js 2.5.2 | 72.5 | 275 | 3.4 | 0.355 | 361 | 143 |
| rustproto 0.4.0 | 9.87 | 174 | 2.4 | 0.079 | 84 | 14 |
| millipds faf0c36 | 57.5 | 65.1 | 0.0 | 0.000 | 513 | 272 |

After the plus sign is what runs beside the server: MinIO, or PostgreSQL. The other
columns have it included: about 490 of vlpds's 1,316 wake-ups are MinIO's, and half
of Tranquil's 41 are PostgreSQL's. A wake-up is a context switch of any thread.

### Left alone for longer

| server | processor, ms a second | wake-ups a second | processor with four readers that ping, ms a second | its lowest and highest minute | wake-ups a second then |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 0.00 | 0.00 | 0.02 | 0.02 to 0.03 | 0.14 |
| reference 0.7.3 | 0.81 | 1.34 | 1.18 | 0.83 to 3.55 | 1.72 |
| zds 0.31.12 | 0.10 | 0.40 | 0.11 | 0.10 to 0.14 | 0.94 |
| Cocoon 0.17.1 | 0.54 | 10.1 | 0.65 | 0.55 to 0.76 | 16.1 |
| Cocoon, full sync | 0.48 | 8.15 | 0.67 | 0.62 to 0.73 | 15.5 |
| vlpds 1.5.1 | 20.4 | 838 | 19.9 | 18.2 to 22.4 | 636 |
| Tranquil 0.10.0, Postgres | 2.26 | 32.5 | 2.63 | 2.14 to 3.36 | 34.8 |
| Tranquil 0.10.0, own store | 0.74 | 15.2 | 0.82 | 0.78 to 0.87 | 15.3 |
| rsky 1.16.0 | 0.55 | 8.41 | 0.58 | 0.55 to 0.62 | 8.58 |
| atproto-crates 0.16.0-rc.2 | 0.34 | 8.57 | 0.39 | 0.36 to 0.44 | 8.66 |
| Pegasus 95bb2c2 | 0.42 | 20.0 | 0.46 | 0.43 to 0.50 | 20.1 |
| pds.js 2.5.2 | 0.02 | 0.13 | 0.10 | 0.06 to 0.44 | 0.38 |
| rustproto 0.4.0 | 0.65 | 2.25 | 2.03 | 1.91 to 2.25 | 6.83 |
| millipds faf0c36 | 0.00 | 0.00 | 0.02 | 0.02 to 0.03 | 0.13 |

Measured on 29 December, all fourteen at once on the same two processors, once each.
The first two columns are fifteen minutes with one silent reader of the firehose,
begun three minutes after the last request. The others are ten minutes with four
readers that each ping the server every thirty seconds, as Bluesky's relay does, two
minutes after a fresh start and three seconds of reading, so the pings are not the
only difference. MinIO and PostgreSQL are included. Ten milliseconds a second would be
one per cent of a processor. millipds did not answer the pings.

### Processor time for a request that comes by itself, ms

| server | a record | 100 posts | a record with its proof | the session | 1 MB picture | upload of 1 MB | a post | a timeline |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 0.25 | 0.53 | 0.52 | 0.28 | 1.05 | 3.58 | 2.35 | 0.69 |
| reference 0.7.3 | 4.16 | 14.2 | 14.8 | 2.78 | 13.5 | 13.6 | 28.7 | 8.12 |
| zds 0.31.12 | 0.57 | 0.79 | 0.48 | 0.57 | 0.67 | 1.89 | 1.61 | 0.88 |
| Cocoon 0.17.1 | 0.49 | 0.67 | 1.01 | 0.57 | 1.40 | 5.79 | 2.81 | - |
| Cocoon, full sync | 0.55 | 0.69 | 1.44 | 0.63 | 1.42 | 4.59 | 2.54 | - |
| vlpds 1.5.1 | lost in the rest | 5.91 | lost in the rest | lost in the rest | 1.00 | 8.51 | 3.57 | 0.60 |
| Tranquil 0.10.0, Postgres | 1.60 | 2.75 | 3.71 | 2.35 | 2.08 | 8.23 | 21.5 | - |
| Tranquil 0.10.0, own store | 0.77 | 1.96 | 1.52 | 1.02 | 1.23 | 5.73 | 26.6 | - |
| rsky 1.16.0 | 0.95 | 40.2 | 2.51 | 0.90 | 11.3 | 9.12 | 13.4 | - |
| atproto-crates 0.16.0-rc.2 | 1.56 | 13.5 | 6.38 | 1.13 | 2.45 | 5.69 | 11.7 | - |
| Pegasus 95bb2c2 | 1.62 | 2.83 | 3.14 | 1.58 | 7.64 | 11.9 | 7.79 | - |
| pds.js 2.5.2 | 1.19 | 3.17 | 139 | 1.43 | 7.87 | 8.99 | 10.6 | 6.83 |
| rustproto 0.4.0 | 2.05 | 2.16 | 148 | 2.83 | 2.44 | 5.24 | 167 | - |
| millipds faf0c36 | 1.11 | 2.73 | 2.52 | 1.25 | 3.43 | 7.30 | 5.47 | 2.26 |

From the first of the two runs of 29 December: one client, half a second between two
requests, and up to three servers busy at a time, but for the first half-minute, when
Solar PDS, zds and Cocoon were asked while the others were still starting. What the
server uses at rest in that time is taken out. At vlpds that is ten milliseconds for
each request, more than some of them cost, so its other figures here can be out by a
millisecond or two. Most requests cost more by themselves than among many, whose
figures are in the table of [processor time](#processor-time-for-a-request-ms). A
dash: not asked.

### One client at a time, ms at the median

| server | a record | 100 posts | a record with its proof | 1 MB picture | upload of 1 MB | whole account after a post | the same once more |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 0.06 | 0.39 | 0.10 | 0.73 | 5.28 | 23.2 | 20.8 |
| Solar PDS, once more | 0.06 | 0.38 | 0.10 | 0.71 | 5.13 | 22.3 | 20.9 |
| reference 0.7.3 | 1.32 | 2.29 | 2.26 | 2.94 | 10.3 | 304 | 308 |
| zds 0.31.12 | 0.08 | 0.53 | 0.12 | 0.50 | 1.77 | 38.5 | 1.34 |
| Cocoon 0.17.1 | 0.11 | 0.21 | 0.19 | 0.62 | 3.05 | 9.62 | 8.89 |
| Cocoon, full sync | 0.11 | 0.22 | 0.19 | 0.67 | 4.29 | 10.2 | 9.54 |
| vlpds 1.5.1 | 0.19 | 0.60 | 0.35 | 1.91 | 11.0 | 18.7 | 17.6 |
| Tranquil 0.10.0, Postgres | 2.27 | 5.85 | 1.82 | 1.14 | 10.2 | 190 | 184 |
| Tranquil 0.10.0, own store | 0.33 | 1.79 | 1.00 | 1.06 | 9.58 | 139 | 142 |
| rsky 1.16.0 | 0.73 | 40.3 | 1.61 | 7.42 | 7.98 | 72.6 | 69.8 |
| atproto-crates 0.16.0-rc.2 | 0.65 | 9.09 | 4.12 | 1.58 | 5.44 | 1,982 | 2,029 |
| Pegasus 95bb2c2 | 0.99 | 2.08 | 2.49 | 5.77 | 10.7 | 876 | 846 |
| pds.js 2.5.2 | 0.11 | 0.74 | 113 | 1.63 | 5.31 | 342 | 332 |
| rustproto 0.4.0 | 2.28 | 2.60 | 160 | 2.50 | 7.87 | 225 | 220 |
| millipds faf0c36 | 0.28 | 1.20 | 1.08 | 1.75 | 9.03 | 398 | 377 |

An upload is not the same promise everywhere. Solar PDS, Tranquil, atproto-crates,
millipds and Cocoon with full sync have the picture on the disk before they answer.
Cocoon by itself answers first, and zds forces it there when a post first names it.
The reference, rsky, Pegasus, pds.js and rustproto never force the file. How vlpds
and its MinIO do it was not looked at.

### A new post

| server | one after another, ms | p99 | disk, KB | now and then, ms | event on the firehose, ms | processor, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 1.89 | 6.41 | 200 | 3.10 | 3.36 | 2.51 |
| Solar PDS, once more | 1.72 | 6.19 | 197 | 3.17 | 3.23 | 2.45 |
| reference 0.7.3 | 9.88 | 32.3 | 359 | 12.3 | 249 | 30.9 |
| zds 0.31.12 | 1.67 | 2.82 | 173 | 2.52 | 2.57 | 1.69 |
| Cocoon 0.17.1 | 0.96 | 1.80 | 198 | 1.87 | 1.85 | 3.24 |
| Cocoon, full sync | 1.65 | 4.93 | 282 | 3.01 | 2.99 | 3.43 |
| vlpds 1.5.1 | 2.56 | 4.00 | 32 | 4.62 | 6.52 | 20.4 |
| Tranquil 0.10.0, Postgres | 12.7 | 18.6 | 76 | 17.1 | 19.4 | 23.4 |
| Tranquil 0.10.0, own store | 30.3 | 35.5 | 51 | 43.3 | 45.6 | 45.9 |
| rsky 1.16.0 | 13.2 | 20.7 | 378 | 18.6 | 17.0 | 16.0 |
| atproto-crates 0.16.0-rc.2 | 11.3 | 20.5 | 328 | 15.7 | 16.1 | 14.9 |
| Pegasus 95bb2c2 | 5.76 | 28.4 | 178 | 9.13 | 9.11 | 8.86 |
| pds.js 2.5.2 | 18.8 | 33.2 | 678 | 22.9 | 22.3 | 14.5 |
| rustproto 0.4.0 | 180 | 224 | 397 | 188 | 627 | 179 |
| millipds faf0c36 | 4.10 | 9.20 | 207 | 6.72 | 6.80 | 6.18 |

The last three columns are of posts 0.7 seconds apart, and their processor time has in
it whatever the server does in between; at vlpds that is most of it. The disk column
is all that the disk was given for each post, the file system's own notes included.

### Many at once, answers a second

| server | a record, 8 clients | 100 posts, 8 | proof, 8 | new posts, 8 people | refused | new posts, 32 clients of 8 people | refused |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 21,845 | 2,334 | 10,940 | 539 | 0 of 2,400 | 562 | 0 of 2,400 |
| Solar PDS, once more | 22,218 | 2,692 | 11,323 | 578 | 0 of 2,400 | 592 | 0 of 2,400 |
| reference 0.7.3 | 812 | 446 | 404 | 118 | 0 of 2,400 | 127 | 0 of 2,400 |
| zds 0.31.12 | 34,459 | 5,270 | 21,041 | 1,867 | 0 of 2,400 | 1,953 | 0 of 2,400 |
| Cocoon 0.17.1 | 29,748 | 11,712 | 12,191 | 2,745 | 0 of 2,400 | 2,965 | 0 of 2,400 |
| Cocoon, full sync | 28,352 | 11,783 | 11,713 | 1,727 | 0 of 2,400 | 1,868 | 0 of 2,400 |
| vlpds 1.5.1 | 18,783 | 4,763 | 13,116 | 1,596 | 0 of 2,400 | 5,133 | 0 of 2,400 |
| Tranquil 0.10.0, Postgres | 1,043 | 360 | 1,399 | 192 | 0 of 2,400 | 201 | 0 of 2,400 |
| Tranquil 0.10.0, own store | 10,083 | 1,389 | 2,722 | 216 | 0 of 2,400 | 171 | 0 of 2,400 |
| rsky 1.16.0 | 6,344 | 23 | 1,603 | 382 | 0 of 2,400 | 365 | 0 of 2,400 |
| atproto-crates 0.16.0-rc.2 | 3,990 | 337 | 790 | 352 | 0 of 2,400 | 336 | 0 of 2,400 |
| Pegasus 95bb2c2 | 1,096 | 434 | 444 | 173 | 73 of 2,400 | 170 | 83 of 2,400 |
| pds.js 2.5.2 | 10,859 | 1,486 | 8 | - | - | - | - |
| rustproto 0.4.0 | 332 | 331 | 12 | - | - | - | - |
| millipds faf0c36 | 4,283 | 804 | 995 | 283 | 0 of 2,400 | 265 | 0 of 2,400 |

### Eight clients posting to one account

| server | new posts a second | refused | taken, and missing from the signed copy, in each round |
| --- | ---: | ---: | ---: |
| **Solar PDS** | 483 | 0 of 1,200 | 0 / 0 / 0 |
| Solar PDS, once more | 494 | 0 of 1,200 | 0 / 0 / 0 |
| reference 0.7.3 | 100 | 0 of 1,200 | 0 / 0 / 0 |
| zds 0.31.12 | 699 | 0 of 1,200 | 0 / 0 / 0 |
| Cocoon 0.17.1 | 1,407 | 0 of 1,200 | 0 / 0 / 0 |
| Cocoon, full sync | 756 | 0 of 1,200 | 0 / 0 / 0 |
| vlpds 1.5.1 | 1,748 | 0 of 1,200 | 0 / 0 / 0 |
| Tranquil 0.10.0, Postgres | 82 | 0 of 1,200 | 0 / 0 / 0 |
| Tranquil 0.10.0, own store | 28 | 0 of 1,200 | 0 / 0 / 0 |
| rsky 1.16.0 | 79 | 0 of 1,200 | 0 / 0 / 0 |
| atproto-crates 0.16.0-rc.2 | 84 | 0 of 1,200 | 0 / 0 / 0 |
| Pegasus 95bb2c2 | 144 | 255 of 1,200 | 23 / 41 / 39 |
| pds.js 2.5.2 | 54 | 0 of 1,200 | 385 / 385 / 385 |
| rustproto 0.4.0 | 5 | 0 of 263 | 0 / 0 / 0 |
| millipds faf0c36 | 225 | 0 of 1,200 | 0 / 0 / 0 |

Each round has 400 such posts, 40 more to warm up, and 230 by one client before them.

### Processor time for a request, ms

| server | a record | 100 posts | proof | new post | export after a post |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 0.071 | 0.470 | 0.116 | 1.69 | 23 |
| Solar PDS, once more | 0.070 | 0.410 | 0.111 | 1.53 | 22 |
| reference 0.7.3 | 1.306 | 2.323 | 2.968 | 10.4 | 341 |
| zds 0.31.12 | 0.054 | 0.366 | 0.089 | 1.11 | 37 |
| Cocoon 0.17.1 | 0.058 | 0.160 | 0.151 | 1.12 | 12 |
| Cocoon, full sync | 0.060 | 0.157 | 0.158 | 1.56 | 13 |
| vlpds 1.5.1 | 0.105 | 0.419 | 0.151 | 2.64 | 25 |
| Tranquil 0.10.0, Postgres | 1.714 | 5.026 | 1.285 | 15.5 | 202 |
| Tranquil 0.10.0, own store | 0.184 | 1.289 | 0.681 | 29.3 | 132 |
| rsky 1.16.0 | 0.289 | 44.875 | 1.153 | 11.5 | 94 |
| atproto-crates 0.16.0-rc.2 | 0.469 | 5.731 | 2.474 | 10.7 | 2,460 |
| Pegasus 95bb2c2 | 1.020 | 2.366 | 2.256 | 6.08 | 828 |
| pds.js 2.5.2 | 0.094 | 0.718 | 130.594 | 9.29 | 372 |
| rustproto 0.4.0 | 2.075 | 2.089 | 161.202 | 174 | 224 |
| millipds faf0c36 | 0.232 | 1.243 | 1.004 | 3.88 | 392 |

The three reads are from eight clients, the posts from one, one after another.

### Reading while somebody posts, ms

| server | alone, median | alone, p99 | beside, median | beside, p99 | reads refused beside |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 0.39 | 0.58 | 0.73 | 4.61 | 0 of 624 |
| Solar PDS, once more | 0.36 | 0.52 | 0.51 | 4.19 | 0 of 624 |
| reference 0.7.3 | 1.88 | 3.28 | 4.77 | 14.7 | 0 of 623 |
| zds 0.31.12 | 0.50 | 0.75 | 0.31 | 1.19 | 0 of 624 |
| Cocoon 0.17.1 | 0.56 | 0.79 | 0.36 | 1.19 | 0 of 624 |
| Cocoon, full sync | 0.55 | 0.78 | 0.36 | 1.84 | 0 of 624 |
| vlpds 1.5.1 | 0.69 | 1.25 | 0.50 | 1.02 | 0 of 624 |
| Tranquil 0.10.0, Postgres | 1.74 | 2.88 | 1.31 | 2.82 | 0 of 624 |
| Tranquil 0.10.0, own store | 0.99 | 1.39 | 4.06 | 11.3 | 0 of 622 |
| rsky 1.16.0 | 1.27 | 1.75 | 0.76 | 1.45 | 0 of 624 |
| atproto-crates 0.16.0-rc.2 | 1.42 | 2.19 | 1.06 | 1.64 | 0 of 623 |
| Pegasus 95bb2c2 | 1.68 | 3.75 | 2.23 | 8.23 | 12 of 623 |
| pds.js 2.5.2 | 0.87 | 1.37 | 2.65 | 10.7 | 0 of 622 |
| rustproto 0.4.0 | 3.46 | 6.08 | 10.9 | 201 | 0 of 595 |
| millipds faf0c36 | 0.88 | 1.29 | 2.45 | 4.92 | 0 of 622 |

A hundred records a second are asked for here and not one after another, so a request
may find the processor asleep. A writer keeps it awake, which is probably why
several servers read faster beside one.

### Forced writes that take 5 ms longer

| server | a new post, ms | p99 | new posts a second, 8 people | refused | a record while somebody posts, median | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 8.45 | 27.6 | 131 | 0 of 480 | 4.12 | 18.4 |
| Solar PDS, once more | 8.68 | 28.5 | 130 | 0 of 480 | 4.18 | 19.8 |
| reference 0.7.3 | 37.8 | 91.4 | 30 | 0 of 480 | 15.9 | 35.2 |
| zds 0.31.12 | 8.44 | 9.92 | 487 | 0 of 480 | 0.42 | 1.34 |
| Cocoon 0.17.1 | 1.08 | 1.72 | 2,237 | 0 of 480 | 0.35 | 1.26 |
| Cocoon, full sync | 7.35 | 7.89 | 596 | 0 of 480 | 0.38 | 0.67 |
| vlpds 1.5.1 | 8.30 | 9.45 | 480 | 0 of 480 | 0.48 | 0.98 |
| Tranquil 0.10.0, Postgres | 29.1 | 43.9 | 99 | 0 of 480 | 3.01 | 5.45 |
| Tranquil 0.10.0, own store | 57.7 | 66.7 | 90 | 0 of 480 | 0.91 | 9.87 |
| rsky 1.16.0 | 56.2 | 79.8 | 53 | 0 of 480 | 0.98 | 1.79 |
| atproto-crates 0.16.0-rc.2 | 76.0 | 99.8 | 105 | 0 of 480 | 1.20 | 1.78 |
| Pegasus 95bb2c2 | 7.06 | 45.6 | 138 | 210 of 480 | 1.71 | 5.65 |
| pds.js 2.5.2 | 323 | 330 | - | - | 59.0 | 190 |
| rustproto 0.4.0 | 388 | 427 | - | - | 2,012 | 4,127 |
| millipds faf0c36 | 16.5 | 32.2 | 64 | 0 of 480 | 8.58 | 22.9 |

Cocoon (without full sync) and Pegasus answer before a post is forced to the disk, so
their times for one are mostly without a forced write. At vlpds many forced writes
escaped the delay, so its time for a post is too good. The writer beside the reads
gave up at Pegasus after 21 refusals in every round.

### A timeline passed on to a stand-in AppView

| server | one client, ms | 8 clients, ms | p99 | processor, ms | new connections |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 31.5 | 31.7 | 94.8 | 0.59 | 32 |
| Solar PDS, once more | 31.4 | 31.6 | 94.2 | 0.54 | 25 |
| reference 0.7.3 | 34.7 | 36.6 | 45.7 | 2.67 | 0 |
| zds 0.31.12 | 31.9 | 31.9 | 36.5 | 0.45 | 0 |
| vlpds 1.5.1 | 31.2 | 31.3 | 32.0 | 0.27 | 0 |
| pds.js 2.5.2 | 33.7 | 40.9 | 49.2 | 1.96 | 0 |
| millipds faf0c36 | 32.7 | 32.9 | 37.9 | 1.26 | 0 |

A new connection costs 60 ms here and an answer 30. Both are made up, and there is no TLS.
The last four columns are of 240 requests by eight clients. Solar PDS keeps no more than
four connections, so when eight ask at once it opens some anew, and those are its p99.
Cocoon and rsky pass on to https addresses only and could not be tried. Tranquil,
atproto-crates, Pegasus and rustproto were not set up for it.

### Eight exports at once, compression offered

| server | each, ms | exports a second | MB sent | clients told to come back |
| --- | ---: | ---: | ---: | ---: |
| **Solar PDS** | 121 | 33.9 | 6.1 | yes |
| Solar PDS, once more | 103 | 39.4 | 6.1 | yes |
| reference 0.7.3 | 3,924 | 2.0 | 2.1 | no |
| zds 0.31.12 | 5 | 1,168.6 | 6.1 | no |
| Cocoon 0.17.1 | 172 | 45.7 | 2.3 | no |
| Cocoon, full sync | 173 | 45.3 | 2.3 | no |
| vlpds 1.5.1 | 920 | 8.0 | 1.8 | no |
| Tranquil 0.10.0, Postgres | 493 | 8.2 | 6.1 | yes |
| Tranquil 0.10.0, own store | 301 | 13.4 | 6.1 | yes |
| rsky 1.16.0 | 302 | 26.2 | 6.1 | no |
| atproto-crates 0.16.0-rc.2 | 2,851 | 1.4 | 6.1 | yes |
| Pegasus 95bb2c2 | 8,810 | 0.9 | 6.1 | no |
| pds.js 2.5.2 | 1,940 | 2.8 | 6.1 | no |
| rustproto 0.4.0 | 925 | 8.2 | 6.0 | no |
| millipds faf0c36 | 3,038 | 2.5 | 6.1 | no |

Where it says yes the time is of the exports that were let in, at Solar PDS four at once,
so compare the exports a second. The rest were refused and asked again at once. zds,
rsky and vlpds take four at once too, but let the rest wait. Nothing is written
meanwhile, so zds sends the export that it has kept.

### On a machine that says it has 1 GB, two rounds

| server | memory just started, MB | after the load, MB | a record, ms | a new post, ms |
| --- | ---: | ---: | ---: | ---: |
| reference 0.7.3 | 204 | 377 | 1.35 | 10.5 |
| pds.js 2.5.2 | 68.6 | 162 | 0.11 | 14.8 |

## Why Solar PDS is slower where it is

Found by reading its code and watching it with `strace` and `callgrind`, on 27
December 2026. None of these remedies has been built; what they would bring is
measured only where it says so. The times in this table are of that day's version.

| what | why | what would mend it |
| --- | --- | --- |
| reads beside posts | one connection under one lock, which is held for the whole of each post, its forced write too | a second connection that only reads; not tried |
| the slowest posts | SQLite folds its log back into the database inside every 32nd post or so, before the answer goes out: three forced writes and some 370 to 540 pages in place of one and about 30 | fold it after the answer, over a connection of its own, or reads and the next post wait for it all the same. With the folding left out altogether, so at best, the p99 of a post went from 6.4 to 2.6 ms, and from 23 to 12 with slower forced writes; that of the reads beside from 5.3 to 3.9, and from 18 to 13. On an SD card this may be the one to feel; that was not measured |
| uploads | SHA-256 is compiled for size with the rest (1.9 ms for 1 MB in place of 0.6), and three writes are forced | one line in `Cargo.toml` for the `sha2` crate, 7 KB more program: 5.8 to 4.0 ms, measured on x86-64. On ARM the crate as it is used here leaves the processor's own instructions alone, and the line should take about a fifth off the hashing. The forced writes are there on purpose |
| many people posting | checking, signing and saving are all done under one lock, and each post has a forced write of its own | save waiting posts together, as zds does. Much work and risk for something a household does not do |
| pages of 100 posts | the JSON is written under the same lock, and dearly | write it after letting go. 2,000 pages a second are more than a household asks for |

## What changed since the first measurement

The first one was made on 27 December 2026 with commit 99b0ecd of Solar PDS and
without millipds. Its figures are in this repository's history, in commit 05dfc93.
It found two things that have been mended since:

- An export from Solar PDS broke off when its account posted meanwhile. Now it
  goes on ([how, and when it still ends](../../../docs/server.md#an-export-while-the-account-writes)).
- Every timeline was asked for over a new connection to the AppView, which with this
  stand-in made 92 ms for one client and 93 for eight. Now
  [up to four are kept](../../../docs/server.md#connections-that-are-kept), and it
  is 31 and 32. With the real AppView the gain is whatever a connection and its TLS
  handshake cost from where the server is, which nobody has measured.

[Twelve small features](../../what-the-reference-has.md#what-they-came-to) came in as
well. With them and the two mends the program grew by 34 KB on x86-64 and by 21 on
64-bit ARM. Its memory is where it was. Its other times moved too little to count as a
difference here, and by less than some did at servers that had not changed.

## What to know when reading the tables

**About the work**

- 20,000 records in one account (14,000 posts, 5,000 likes, 1,000 follows) and
  1,000 in each of eight more, except at pds.js and rustproto, which hold one
  account. Those two were not asked for posts of eight people, and beside the
  reads they wrote to the account that was read.
- This is about the size Solar PDS has been measured and tuned on all along.
  100,000 records were tried with Solar PDS, zds and Cocoon, and changed their
  order little. The size weighs on others more: rsky sorts the whole collection
  for each page of posts. In a separate small trial, 60 posts at a time from one
  client, the reference took 93 to 107 a second in an account of 1,000 records and
  60 to 89 in this one.
- The load comes from [`pdsload`](pdsload/main.go) on the two processors that the
  server does not have. On 27 December it was held against Cocoon's own load
  generator with Solar PDS, zds, Cocoon and the reference, which that puts in the same
  order wherever they differ by more than a quarter, and against 40 lines of C.
- `results/floor.txt` is a plain server that does nothing, written in Go: 0.05 ms
  for a small answer, 0.5 for 1 MB, 3.2 for 6 MB. With one client the fastest
  servers are close to that, and zds is under it when it has an export ready, so
  it is a yardstick and not a limit.
- p99 of 200 posts is the second-worst post, and of 40 in the slow series the
  worst. No request was begun after 15 seconds, so rustproto got about 80 posts
  where the others got 200 or 400.
- Processor time is of the server and everything it starts. Memory is the share
  of each process (Pss), added up.
- Signing in is not in the tables. The reference takes a third of a second for it on
  purpose, and an app password of ours is checked with one hash because the
  program made it up itself.

**About the servers**

- **Solar PDS** has limits without a switch: 1,666 new records an hour for each
  account, 64 connections, 4 exports, 16 firehose readers and 8 requests passed on
  at once. Its rates for posts are bursts, and filling its account took 12
  restarts. Pegasus has the same 1,666 an hour, also without a switch. The
  reference and vlpds have it as well unless it is turned off, as it was here.
  Four exports at once is also what zds, Tranquil and rsky allow unless told
  otherwise, what atproto-crates allows each address, and what vlpds was set to
  here (its own default is 32; four is its authors' profile for a small machine).
- **The reference** ran with its rate limits off, as did all that have a switch for
  them. Its installer sets them on. It looks for new events after a wait that
  doubles up to a second: with posts 0.7 seconds apart, as in the table, the event
  came a quarter of a second after the post, and in a short try with three seconds
  between them after half a second or more. It runs SQLite with the same setting as
  Cocoon by itself. The post is on the disk before the answer all the same, because
  the account's file is closed after each write, but its event may not be. It sizes
  its memory by the machine's, and the same as here from 4 GB up.
- **zds** keeps finished exports, so the second one is quick until something is
  written.
- **Cocoon** maps its database into memory; some of its 173 MB the kernel can
  take back.
- **vlpds** keeps everything in an object store. MinIO on the same disk is what
  its authors say is for development and benchmarks; in production that would be
  S3 or R2, with a longer wait for each write and nothing of it on this machine.
  In the slow series many of its forced writes escaped the delay, and not the
  same share each time (one round's median was 3.5 ms, the others' 8.3 and 8.8),
  so its time for a post there is not to be relied on.
- **Tranquil** ran with PostgreSQL 16, where its authors ship 18, and as the
  program of 42.4 MB, not the packed one. It looks up record types on the network
  and found none here, so it checked less than it would in production.
  PostgreSQL is its default; its authors speak of a slight risk of losing
  everything with its own store.
- **rsky**, rustproto and millipds do not check records against their lexicons, and
  Pegasus only when a client asks. The others do. Cocoon did not in November, when
  [the report](../../pds-anatomy-and-implementations.md) was written.
- **atproto-crates** has 203 MB by its share and 642 by what `ps` shows, because it
  maps its files several times.
- **Pegasus** refused some posts with "Internal server error" when several came at
  once, and a few reads beside them. Its rates are of what it took.
- **pds.js** is no longer maintained; its repository was archived on 6 December
  2026. Two clients at once are enough for it to lose posts. It answers a proof
  with the account's whole tree, 1.8 MB.
- **rustproto** holds one account and works out the whole tree again at every
  write. It writes a count to the disk for every request, reads too, which is why
  they are slow when forced writes are. Its list of posts, newest first, never
  gets past the newest 100.
- **millipds** is a work in progress, as its README says, for testing and
  experiments. Its newest commit is of 9 October 2025, and
  [the report](../../pds-anatomy-and-implementations.md) of November lists it as
  archived. It is one process in Python with one thread that does the work, and
  one SQLite file, which has the pictures in it too. For each change of records it
  opens the file anew, which makes a post two forced writes; an upload of 1 MB takes
  18, one for each 64 KB and two more. It has no rate limits and no limit on the size
  of an upload or on how many connections, exports and firehose readers there are at
  once. Like the reference, Cocoon, rsky, Pegasus and rustproto it writes to its log
  for every request. It was given Python as Ubuntu 24.04 has it, but for the `ssl`
  module, which on this machine is another build; no TLS was used.
- The reference, Cocoon and vlpds compress what they send when asked; the rest
  do not. On a slow uplink a third of the bytes counts for more than the
  milliseconds in these tables.

**What nobody measured:** ARM, power, an SD card, TLS, OAuth, a real AppView,
videos, many firehose readers, changing and deleting records, hundreds of
accounts, and more or fewer than two processors. Solar PDS has one lock over its
store, so more processors should help it less than zds, Cocoon, vlpds or rsky.

## How to repeat it

The scripts want Linux, root (for a network of their own, and to count processor
time), four processors, and a disk that is a block device with nothing else
writing to it, since what is written is counted for the whole machine. They use
Python 3, Go 1.27, GCC, and `taskset`, `unshare` and `setpriv` from util-linux. No
server under test can reach the internet: each runs in a network that has only
its own loopback, with a stand-in for the DID directory.

| file | what it is |
| --- | --- |
| `netns.sh`, `loup.py` | runs a command in a closed network |
| `adapters/` | one file for each server: how it is set up, started and signed in to, and what differs from its authors' instructions |
| `common.py` | what the scripts share |
| `selftest.py` | does everything once at a server, to see that its adapter works |
| `seed.py` | fills a server and keeps its folder |
| `round.py` | one round of one server, as one line of JSON |
| `many.py` | rounds of several servers in a random order |
| `slow_export.py` | an export at a home connection's speed, with one post on the way or with many |
| `pdsload/` | the load generator, and the stand-in AppView |
| `slowsync/` | makes every fsync and fdatasync of a program take longer, and nothing else |
| `floor/` | the server that does nothing |
| `show.py`, `tables.py` | print the results: any file that `many.py` wrote, or the tables above |
| `results/` | the raw lines (`.jsonl`) and what was printed from them |

`bin/` needs the servers, `repocheck` from this repository, and `plcstub`, the
stand-in for the DID directory, which is `perf/plcstub` in Cocoon's repository.
The adapters say what each server is called there, or where in `src/` it is
looked for. Some want more: Tranquil PostgreSQL 16 in `/usr/lib/postgresql/16/bin`,
pds.js Node 22 at `/opt/node22/bin/node`, rustproto the `openssl` command, millipds a
`curl` that knows `--json`, Pegasus libev, PCRE, GMP and SQLite. These were built, with
their authors' own commands where nothing else is said:

| server | version | licence |
| --- | --- | --- |
| Solar PDS, and `repocheck` | commit f9eb882, `tools/build-static.sh x86_64` | MIT or Apache-2.0 |
| reference | `@atproto/pds` 0.7.3 from npm, on Node 24.22.1 | MIT or Apache-2.0 |
| zds | commit c514cbcf3c24, `zig build deploy-build -Dtarget=x86_64-linux-gnu -Doptimize=ReleaseSafe` | MIT |
| Cocoon | v0.17.1, with its Dockerfile's flags | MIT |
| vlpds | the program and pages from the authors' image of 1.5.1, in `src/vlpds-image/`; MinIO RELEASE.2025-10-15T17-29-55Z, as it is published, in `src/vlpds-minio/` | MIT; MinIO AGPL-3.0 |
| Tranquil | commit 56f0d0af7b64, `SQLX_OFFLINE=true cargo build --release --locked -p tranquil-server`, with protobuf-compiler; its pages with pnpm in `frontend/` | AGPL-3.0-or-later |
| rsky | commit e4ba62d46ac1, `cargo build --release --locked -p rsky-pds` | Apache-2.0 |
| atproto-crates | commit d65d0899d2, `-p atproto-pds --features clap,smtp,metrics,hickory-dns` | MIT |
| Pegasus | commit 95bb2c2, `dune build --release` | MPL-2.0 |
| pds.js | `@pdsjs/node` 2.5.2 from npm, on Node 22 | MIT |
| rustproto | 0.4.0 from crates.io, `cargo build --release --locked` | MIT |
| millipds | commit faf0c36, `pip install` from its repository into a virtual environment of CPython 3.12.3, with aiohttp 3.14.5 and apsw 3.55.0.0; GCC once, for one of its packages | MIT |

Then, for two of them:

```sh
mkdir -p work snap
(cd pdsload && go build -o ../bin/pdsload .)
gcc -O2 -pthread -o bin/slowsync slowsync/slowsync.c
for s in ours zds; do ./netns.sh python3 selftest.py $s && ./netns.sh python3 seed.py $s; done
python3 many.py results/again.jsonl 3 1 ours zds
python3 many.py results/again-slow.jsonl 3 2 ours zds -- --sync-ms 5
python3 show.py results/again.jsonl
```

A round of one server takes about two minutes, and 20 seconds in the slow series.
The results here came from these:

```sh
ALL="ours ours=again reference cocoon cocoon_full rsky rustproto vlpds pdsjs zds pegasus crates tranquil tranquil_store millipds"
python3 many.py results/main.jsonl 3 41 $ALL
python3 many.py results/slow.jsonl 3 51 $ALL -- --sync-ms 5
MEM_MB=1024 python3 many.py results/small.jsonl 2 61 reference pdsjs
i=0; EACH="reference ours zds cocoon cocoon_full vlpds tranquil \
    tranquil_store rsky crates pegasus pdsjs rustproto millipds"
for s in $EACH; do
  ./netns.sh python3 round.py $s --quiet $((i % 3)) --idle 900 > work/quiet-$s.json &
  i=$((i + 1)); sleep 2
done; wait; for s in $EACH; do cat work/quiet-$s.json; done > results/quiet.jsonl
for s in $EACH; do
  ./netns.sh python3 round.py $s --quiet r$s --rest-only --readers 4 --ping 30 --idle 600 \
      > work/relays-$s.json & sleep 3
done; wait; for s in $EACH; do cat work/relays-$s.json; done > results/relays.jsonl
(cd floor && go build -o floor . && ../netns.sh python3 floor.py) > results/floor.txt
for s in ours reference zds cocoon cocoon_full vlpds tranquil tranquil_store \
    rsky crates pegasus pdsjs rustproto millipds; do
  ./netns.sh python3 slow_export.py $s >> results/slow_export.jsonl
  ./netns.sh python3 slow_export.py $s busy >> results/slow_export_busy.jsonl
done
```

`many.py` adds to the file it is given, and the last loop to its two. The second line
of that loop was run several times over, most often for Pegasus and rustproto. To make
the tables from your own runs, move `main.jsonl`, `slow.jsonl` and `small.jsonl` out of
`results/` first, or their rounds are counted with yours. The two runs of servers left
alone keep all fourteen in memory at once: 1.5 GB at rest, and 3 GB if all their peaks
came together. They took 25 and 13 minutes. Between them `round.py` learnt to have
several readers, to ping, and to leave out the single requests; the rest of it stayed as
it was.

`NAME=anything` is the same server once more, with a row of its own. The scripts
are meant to work also where there is only the second kind of cgroup. On such a
machine, and on ARM, they have not been run.
