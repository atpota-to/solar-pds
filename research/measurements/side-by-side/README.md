# side-by-side: Solar PDS and ten other servers, given the same work

How big Solar PDS is, what it costs to keep running and how fast it answers,
next to ten other PDSs, the reference among them. Every server got the same
20,000 records, the same requests and the same two processors, one server at
a time.

Measured on 27 December 2026. Solar PDS is the static x86-64 build of commit
99b0ecd; what `main` has had since is five lines of a test. Three rounds each,
in a new random order every round, each from a fresh copy of the server's
folder. The tables have the median of the three. The table for a machine that
says it has 1 GB has two rounds and the mean of them.

**What this cannot say.** The machine is an x86-64 virtual machine (Intel Xeon,
2.1 GHz, 4 processors, 16 GB of memory) and not a Raspberry Pi. No power was
measured. Its disk answers a forced write of 4 KB in a sixth of a millisecond, which
an SD card does not, so there is a second series in which every forced write
takes 5 ms longer.

**How far to trust a difference.** Solar PDS ran twice in every round as if it
were two servers, and has two rows. Those two differ by up to about 10% in most
lines, by 23% in the worst rate and by 26% in one p99. Take anything under a
quarter as a tie, and under a third in the p99 columns.

## What came out

- **Size and memory.** Solar PDS is the smallest of these, on disk (4.6 MB) and
  in memory: 4 MB at the start and 6.4 MB after the load. The next in memory is
  rustproto at the start (10 MB) and zds after the load (55 MB). The reference
  has 348 and 721 MB here, and 206 and 373 MB on a machine that says it has 1 GB.
- **At rest.** With one firehose reader connected, Solar PDS did not wake once
  in 20 seconds. zds wakes about once in two and a half seconds, the reference
  1.4 times a second, most others 2 to 40 times, and vlpds with its MinIO 1,200
  times. This is what Solar PDS is held to by its own checks, so it is no
  surprise that it does well here.
- **One client at a time.** Solar PDS, zds and Cocoon answer a record, a page of
  100 posts, a proof and a picture in under a millisecond. The reference takes 1
  to 3 ms. An upload of 1 MB takes Solar PDS 5.9 ms, Cocoon 4.4 with full
  sync and 3.3 without, and zds 1.8, the last two before it is on the disk. A whole
  account just after a post takes Solar PDS 23 ms, Cocoon 10, zds 38 and the
  reference 314.
- **A new post, on the disk before the answer.** 2.0 ms for Solar PDS, 1.7 for
  zds, 1.6 for Cocoon when it is told to sync each write, 11 for the reference.
  Cocoon by itself answers in 0.9 ms and syncs about a second later, and Pegasus
  does not wait for the disk either, so with these two a power cut can take the
  last posts.
- **Many at once is where Solar PDS falls behind.** With eight people posting it
  takes 560 posts a second, vlpds 1,570, zds 1,650 and Cocoon with full sync
  1,860. The reference takes 115. With slower forced writes zds is four times as
  fast and Cocoon with full sync nearly five, because zds, vlpds and Cocoon save
  several people's posts with one forced write and Solar PDS saves each by
  itself. Reading falls behind too: with eight clients Solar PDS gives 2,000 to
  2,400 pages of 100 posts a second, vlpds 4,600, zds 5,100 and Cocoon 12,100.
- **Reads wait for writes in Solar PDS.** While somebody posts without a pause,
  the slowest of a hundred reads takes 4 to 5 ms, and 20 to 21 when forced writes
  are slow. At zds, Cocoon and vlpds it stays under 2 in both.
- **An export from Solar PDS breaks off when its account posts meanwhile.** Taken
  at 10 Mbit/s, the 6 MB of the test account need five seconds, and one post in
  that time ended it at 2 MB, both times it was tried, so that a relay or a backup
  has to ask again. The other ten servers gave it whole both times
  (`results/slow_export.jsonl`). In a rough try with somebody posting to the
  account without a pause, eight of them still did, but some exports from Pegasus
  and rustproto arrived with success and were not whole.
- **Timelines.** Solar PDS opens a new connection to the AppView for every
  request it passes on. The other four that were tried keep theirs. With a
  stand-in AppView where a new connection costs 60 ms and an answer 30, that is
  92 ms against 31 to 35. The 60 and 30 are made up; the new connection each time
  is not.
- **Lost posts.** With eight clients posting to one account at once, pds.js lost
  seven posts in eight and Pegasus about one in eleven: answered with success and
  then missing from the signed copy of the account. With one client neither lost
  any. Nobody else lost any either way.

## Size

What has to be on the machine to run it, on x86-64, in millions of bytes.
"Stripped" is the same program without its symbols.

| server | program | stripped | what it needs besides |
| --- | ---: | ---: | --- |
| **Solar PDS** | 4.6 | as it is | nothing |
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
| **Solar PDS** | 4.02 | 6.42 | 0.0 | 0.000 | 27 | 13 |
| Solar PDS, once more | 4.02 | 6.42 | 0.0 | 0.000 | 24 | 12 |
| reference 0.7.3 | 348 | 721 | 1.4 | 0.078 | 2,574 | 1,552 |
| zds 0.31.12 | 18.2 | 55.3 | 0.4 | 0.008 | 31 | 14 |
| Cocoon 0.17.1 | 39.9 | 171 | 14.7 | 0.064 | 111 | 59 |
| Cocoon, full sync | 39.9 | 174 | 15.1 | 0.069 | 119 | 76 |
| vlpds 1.5.1 | 75.6 + 127 | 120 + 314 | 1,221.5 | 4.661 | 1,840 | 1,541 |
| Tranquil 0.10.0, Postgres | 26.3 + 73.8 | 58.0 + 347 | 40.2 | 0.320 | 255 | 122 |
| Tranquil 0.10.0, own store | 59.9 | 121 | 15.4 | 0.131 | 610 | 513 |
| rsky 1.16.0 | 42.1 | 197 | 8.0 | 0.089 | 324 | 184 |
| atproto-crates 0.16.0-rc.2 | 25.2 | 198 | 10.8 | 0.053 | 104 | 56 |
| Pegasus 95bb2c2 | 63.8 | 125 | 20.0 | 0.080 | 185 | 82 |
| pds.js 2.5.2 | 69.5 | 288 | 3.1 | 0.381 | 313 | 140 |
| rustproto 0.4.0 | 10.1 | 170 | 2.1 | 0.077 | 55 | 14 |

After the plus sign is what runs beside the server: MinIO, or PostgreSQL. The other
columns have it included: about 420 of vlpds's 1,221 wake-ups are MinIO's, and half
of Tranquil's 40 are PostgreSQL's. A wake-up is a context switch of any thread.

### One client at a time, ms at the median

| server | a record | 100 posts | a record with its proof | 1 MB picture | upload of 1 MB | whole account after a post | the same once more |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 0.06 | 0.40 | 0.11 | 0.76 | 5.87 | 23.0 | 20.6 |
| Solar PDS, once more | 0.06 | 0.39 | 0.10 | 0.77 | 5.86 | 24.9 | 20.5 |
| reference 0.7.3 | 1.30 | 2.24 | 2.23 | 3.14 | 9.62 | 314 | 301 |
| zds 0.31.12 | 0.08 | 0.53 | 0.11 | 0.49 | 1.84 | 38.1 | 1.34 |
| Cocoon 0.17.1 | 0.10 | 0.21 | 0.17 | 0.62 | 3.28 | 9.74 | 8.47 |
| Cocoon, full sync | 0.11 | 0.25 | 0.20 | 0.64 | 4.44 | 11.4 | 10.6 |
| vlpds 1.5.1 | 0.25 | 0.73 | 0.34 | 2.03 | 12.3 | 18.9 | 18.2 |
| Tranquil 0.10.0, Postgres | 2.22 | 5.96 | 1.80 | 1.13 | 10.7 | 189 | 170 |
| Tranquil 0.10.0, own store | 0.33 | 1.67 | 0.92 | 1.00 | 8.55 | 127 | 140 |
| rsky 1.16.0 | 0.80 | 42.0 | 1.91 | 7.29 | 9.22 | 79.2 | 72.3 |
| atproto-crates 0.16.0-rc.2 | 0.68 | 9.24 | 4.10 | 1.66 | 5.92 | 2,311 | 2,306 |
| Pegasus 95bb2c2 | 1.17 | 2.42 | 2.75 | 6.41 | 12.1 | 975 | 990 |
| pds.js 2.5.2 | 0.11 | 0.70 | 118 | 1.59 | 5.34 | 312 | 339 |
| rustproto 0.4.0 | 2.46 | 2.53 | 167 | 2.50 | 8.67 | 222 | 219 |

An upload is not the same promise everywhere. Solar PDS, Tranquil, atproto-crates
and Cocoon with full sync have the picture on the disk before they answer. Cocoon by
itself answers first, and zds forces the picture there when a post first names it.
The reference, rsky, Pegasus, pds.js and rustproto never force the file. How vlpds
and its MinIO do it was not looked at.

### A new post

| server | one after another, ms | p99 | disk, KB | now and then, ms | event on the firehose, ms | processor, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 2.03 | 6.80 | 201 | 3.23 | 3.39 | 2.61 |
| Solar PDS, once more | 1.97 | 6.81 | 200 | 3.12 | 3.29 | 2.51 |
| reference 0.7.3 | 11.2 | 35.4 | 358 | 13.0 | 248 | 30.5 |
| zds 0.31.12 | 1.67 | 3.57 | 174 | 2.54 | 2.67 | 1.76 |
| Cocoon 0.17.1 | 0.94 | 1.46 | 203 | 2.07 | 2.12 | 3.34 |
| Cocoon, full sync | 1.60 | 5.13 | 281 | 2.87 | 2.90 | 3.49 |
| vlpds 1.5.1 | 2.93 | 4.71 | 32 | 5.03 | 6.14 | 21.5 |
| Tranquil 0.10.0, Postgres | 13.2 | 20.5 | 89 | 17.5 | 20.0 | 22.8 |
| Tranquil 0.10.0, own store | 28.2 | 32.7 | 51 | 41.1 | 45.0 | 44.6 |
| rsky 1.16.0 | 13.5 | 26.0 | 372 | 14.5 | 12.0 | 11.6 |
| atproto-crates 0.16.0-rc.2 | 12.2 | 23.7 | 352 | 16.5 | 16.5 | 16.0 |
| Pegasus 95bb2c2 | 6.67 | 19.5 | 179 | 9.43 | 9.53 | 9.17 |
| pds.js 2.5.2 | 17.2 | 28.6 | 684 | 21.3 | 20.7 | 14.8 |
| rustproto 0.4.0 | 181 | 281 | 403 | 182 | 644 | 173 |

The last three columns are of posts 0.7 seconds apart, and their processor time has in
it whatever the server does in between; at vlpds that is all of it. The disk column
is all that the disk was given for each post, the file system's own notes included.

### Many at once, answers a second

| server | a record, 8 clients | 100 posts, 8 | proof, 8 | new posts, 8 people | refused | new posts, 32 clients of 8 people | refused |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 21,495 | 1,950 | 10,316 | 558 | 0 of 2,400 | 510 | 0 of 2,400 |
| Solar PDS, once more | 22,560 | 2,398 | 10,181 | 550 | 0 of 2,400 | 572 | 0 of 2,400 |
| reference 0.7.3 | 854 | 454 | 401 | 115 | 0 of 2,400 | 120 | 0 of 2,400 |
| zds 0.31.12 | 34,032 | 5,144 | 21,569 | 1,654 | 0 of 2,400 | 1,743 | 0 of 2,400 |
| Cocoon 0.17.1 | 29,219 | 12,088 | 12,332 | 2,457 | 0 of 2,400 | 2,889 | 0 of 2,400 |
| Cocoon, full sync | 28,714 | 11,457 | 11,255 | 1,862 | 0 of 2,400 | 2,330 | 0 of 2,400 |
| vlpds 1.5.1 | 18,214 | 4,608 | 12,746 | 1,568 | 0 of 2,400 | 5,050 | 0 of 2,400 |
| Tranquil 0.10.0, Postgres | 962 | 343 | 1,356 | 184 | 0 of 2,400 | 196 | 0 of 2,400 |
| Tranquil 0.10.0, own store | 10,449 | 1,438 | 2,782 | 239 | 0 of 2,400 | 184 | 0 of 2,400 |
| rsky 1.16.0 | 5,768 | 20 | 1,479 | 346 | 0 of 2,400 | 365 | 0 of 2,400 |
| atproto-crates 0.16.0-rc.2 | 4,307 | 346 | 790 | 351 | 0 of 2,400 | 315 | 0 of 2,400 |
| Pegasus 95bb2c2 | 938 | 391 | 390 | 156 | 217 of 2,400 | 162 | 87 of 2,400 |
| pds.js 2.5.2 | 12,465 | 1,470 | 8 | - | - | - | - |
| rustproto 0.4.0 | 316 | 307 | 12 | - | - | - | - |

### Eight clients posting to one account

| server | new posts a second | refused | taken, and missing from the signed copy, in each round |
| --- | ---: | ---: | ---: |
| **Solar PDS** | 453 | 0 of 1,200 | 0 / 0 / 0 |
| Solar PDS, once more | 496 | 0 of 1,200 | 0 / 0 / 0 |
| reference 0.7.3 | 99 | 0 of 1,200 | 0 / 0 / 0 |
| zds 0.31.12 | 709 | 0 of 1,200 | 0 / 0 / 0 |
| Cocoon 0.17.1 | 1,380 | 0 of 1,200 | 0 / 0 / 0 |
| Cocoon, full sync | 793 | 0 of 1,200 | 0 / 0 / 0 |
| vlpds 1.5.1 | 1,653 | 0 of 1,200 | 0 / 0 / 0 |
| Tranquil 0.10.0, Postgres | 83 | 0 of 1,200 | 0 / 0 / 0 |
| Tranquil 0.10.0, own store | 32 | 0 of 1,200 | 0 / 0 / 0 |
| rsky 1.16.0 | 97 | 0 of 1,200 | 0 / 0 / 0 |
| atproto-crates 0.16.0-rc.2 | 84 | 0 of 1,200 | 0 / 0 / 0 |
| Pegasus 95bb2c2 | 118 | 175 of 1,200 | 30 / 44 / 25 |
| pds.js 2.5.2 | 63 | 0 of 1,200 | 385 / 385 / 385 |
| rustproto 0.4.0 | 5 | 0 of 255 | 0 / 0 / 0 |

Each round has 400 such posts, 40 more to warm up, and 230 by one client before them.

### Processor time for a request, ms

| server | a record | 100 posts | proof | new post | export after a post |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 0.072 | 0.555 | 0.123 | 1.79 | 23 |
| Solar PDS, once more | 0.068 | 0.458 | 0.125 | 1.75 | 25 |
| reference 0.7.3 | 1.250 | 2.286 | 3.003 | 12.1 | 370 |
| zds 0.31.12 | 0.054 | 0.375 | 0.087 | 1.17 | 37 |
| Cocoon 0.17.1 | 0.058 | 0.153 | 0.152 | 1.06 | 12 |
| Cocoon, full sync | 0.060 | 0.167 | 0.164 | 1.51 | 14 |
| vlpds 1.5.1 | 0.107 | 0.433 | 0.154 | 3.01 | 26 |
| Tranquil 0.10.0, Postgres | 1.799 | 5.329 | 1.344 | 16.2 | 203 |
| Tranquil 0.10.0, own store | 0.178 | 1.232 | 0.666 | 27.2 | 123 |
| rsky 1.16.0 | 0.316 | 52.337 | 1.243 | 11.7 | 112 |
| atproto-crates 0.16.0-rc.2 | 0.435 | 5.586 | 2.481 | 11.7 | 2,831 |
| Pegasus 95bb2c2 | 1.180 | 2.641 | 2.525 | 6.78 | 917 |
| pds.js 2.5.2 | 0.081 | 0.712 | 131.935 | 9.47 | 349 |
| rustproto 0.4.0 | 2.131 | 2.383 | 160.490 | 177 | 220 |

The three reads are from eight clients, the posts from one, one after another.

### Reading while somebody posts, ms

| server | alone, median | alone, p99 | beside, median | beside, p99 | reads refused beside |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 0.36 | 0.55 | 0.61 | 4.34 | 0 of 624 |
| Solar PDS, once more | 0.37 | 0.53 | 0.69 | 5.46 | 0 of 624 |
| reference 0.7.3 | 1.96 | 3.27 | 4.73 | 16.3 | 0 of 623 |
| zds 0.31.12 | 0.48 | 0.65 | 0.32 | 1.26 | 0 of 624 |
| Cocoon 0.17.1 | 0.47 | 0.78 | 0.38 | 1.18 | 0 of 624 |
| Cocoon, full sync | 0.53 | 0.82 | 0.36 | 1.48 | 0 of 624 |
| vlpds 1.5.1 | 0.77 | 1.45 | 0.53 | 1.10 | 0 of 624 |
| Tranquil 0.10.0, Postgres | 1.55 | 2.72 | 1.27 | 2.61 | 0 of 622 |
| Tranquil 0.10.0, own store | 0.87 | 1.26 | 3.64 | 10.1 | 0 of 621 |
| rsky 1.16.0 | 1.29 | 1.72 | 0.88 | 1.58 | 0 of 623 |
| atproto-crates 0.16.0-rc.2 | 1.44 | 2.08 | 1.15 | 1.83 | 0 of 623 |
| Pegasus 95bb2c2 | 1.96 | 4.30 | 2.51 | 8.88 | 13 of 622 |
| pds.js 2.5.2 | 0.83 | 1.33 | 2.24 | 9.50 | 0 of 624 |
| rustproto 0.4.0 | 3.46 | 6.61 | 32.9 | 199 | 0 of 592 |

A hundred records a second are asked for here and not one after another, so a request
may find the processor asleep. A writer keeps it awake, which is probably why
several servers read faster beside one.

### Forced writes that take 5 ms longer

| server | a new post, ms | p99 | new posts a second, 8 people | refused | a record while somebody posts, median | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Solar PDS** | 8.79 | 29.8 | 126 | 0 of 480 | 4.40 | 21.4 |
| Solar PDS, once more | 8.72 | 28.4 | 127 | 0 of 480 | 4.22 | 20.0 |
| reference 0.7.3 | 38.5 | 98.3 | 29 | 0 of 480 | 17.4 | 37.4 |
| zds 0.31.12 | 8.36 | 9.70 | 489 | 0 of 480 | 0.45 | 1.77 |
| Cocoon 0.17.1 | 1.14 | 2.37 | 2,313 | 0 of 480 | 0.39 | 1.54 |
| Cocoon, full sync | 7.56 | 8.82 | 582 | 0 of 480 | 0.38 | 0.83 |
| vlpds 1.5.1 | 8.21 | 10.3 | 468 | 0 of 480 | 0.50 | 1.23 |
| Tranquil 0.10.0, Postgres | 32.0 | 62.2 | 100 | 0 of 480 | 3.31 | 6.75 |
| Tranquil 0.10.0, own store | 60.7 | 71.6 | 87 | 0 of 480 | 0.91 | 10.5 |
| rsky 1.16.0 | 59.2 | 79.9 | 53 | 0 of 480 | 1.07 | 2.11 |
| atproto-crates 0.16.0-rc.2 | 77.7 | 105 | 103 | 0 of 480 | 1.29 | 1.99 |
| Pegasus 95bb2c2 | 8.32 | 69.6 | 135 | 170 of 480 | 1.95 | 11.8 |
| pds.js 2.5.2 | 321 | 341 | - | - | 58.1 | 192 |
| rustproto 0.4.0 | 416 | 510 | - | - | 2,259 | 4,063 |

Cocoon (without full sync) and Pegasus answer before a post is forced to the disk, so
their times for one are mostly without a forced write. At vlpds many forced writes
escaped the delay, so its time for a post is too good. The writer beside the reads
gave up at Pegasus after 21 refusals in every round.

### A timeline passed on to a stand-in AppView

| server | one client, ms | 8 clients, ms | processor, ms | new connections in 240 requests |
| --- | ---: | ---: | ---: | ---: |
| **Solar PDS** | 92.0 | 93.2 | 0.68 | 240 |
| Solar PDS, once more | 92.1 | 92.7 | 0.63 | 240 |
| reference 0.7.3 | 35.2 | 36.2 | 2.93 | 0 |
| zds 0.31.12 | 31.8 | 31.8 | 0.48 | 0 |
| vlpds 1.5.1 | 31.2 | 31.3 | 0.27 | 0 |
| pds.js 2.5.2 | 33.9 | 34.5 | 2.11 | 0 |

A new connection costs 60 ms here and an answer 30. Both are made up, and there is no TLS.
Cocoon and rsky pass on to https addresses only and could not be tried. Tranquil,
atproto-crates, Pegasus and rustproto were not set up for it.

### Eight exports at once, compression offered

| server | each, ms | exports a second | MB sent | clients told to come back |
| --- | ---: | ---: | ---: | ---: |
| **Solar PDS** | 116 | 35.7 | 6.1 | yes |
| Solar PDS, once more | 105 | 38.9 | 6.1 | yes |
| reference 0.7.3 | 4,122 | 1.9 | 2.1 | no |
| zds 0.31.12 | 5 | 1,148.1 | 6.1 | no |
| Cocoon 0.17.1 | 190 | 40.2 | 2.3 | no |
| Cocoon, full sync | 184 | 42.2 | 2.3 | no |
| vlpds 1.5.1 | 876 | 8.5 | 1.8 | no |
| Tranquil 0.10.0, Postgres | 499 | 8.1 | 6.1 | yes |
| Tranquil 0.10.0, own store | 291 | 13.8 | 6.2 | yes |
| rsky 1.16.0 | 311 | 25.4 | 6.1 | no |
| atproto-crates 0.16.0-rc.2 | 2,944 | 1.4 | 6.1 | yes |
| Pegasus 95bb2c2 | 9,931 | 0.8 | 6.1 | no |
| pds.js 2.5.2 | 2,139 | 2.7 | 6.1 | no |
| rustproto 0.4.0 | 880 | 8.7 | 6.0 | no |

Where it says yes the time is of the exports that were let in, at Solar PDS four at once,
so compare the exports a second. The rest were refused and asked again at once.

### On a machine that says it has 1 GB, two rounds

| server | memory just started, MB | after the load, MB | a record, ms | a new post, ms |
| --- | ---: | ---: | ---: | ---: |
| reference 0.7.3 | 206 | 373 | 1.38 | 11.1 |
| pds.js 2.5.2 | 68.4 | 155 | 0.11 | 17.2 |

## Why Solar PDS is slower where it is

Found by reading its code and watching it with `strace` and `callgrind`, on 27
December 2026. None of the remedies has been built; what they would bring is
measured only where it says so.

| what | why | what would mend it |
| --- | --- | --- |
| exports break off | the store has one connection, and an export goes on from where it was only while the account has not changed | a connection that only reads for each export under way, which holds the state the export began with. It costs memory for each, and SQLite's log grows until the slowest of them is done, so it wants a limit. `docs/store.md` and `docs/server.md` have had a second connection among the things not done |
| timelines | `crates/fetch` sends one request over each connection and closes it | keep one or two connections to the AppView and use them again, without a thread or a timer |
| reads beside posts | one connection under one lock, which is held for the whole of each post, its forced write too | a second connection that only reads; not tried |
| the slowest posts | SQLite folds its log back into the database inside every 32nd post or so, before the answer goes out: three forced writes and some 370 to 540 pages in place of one and about 30 | fold it after the answer, over a connection of its own, or reads and the next post wait for it all the same. With the folding left out altogether, so at best, the p99 of a post went from 6.4 to 2.6 ms, and from 23 to 12 with slower forced writes; that of the reads beside from 5.3 to 3.9, and from 18 to 13. On an SD card this may be the one to feel; that was not measured |
| uploads | SHA-256 is compiled for size with the rest (1.9 ms for 1 MB in place of 0.6), and three writes are forced | one line in `Cargo.toml` for the `sha2` crate, 7 KB more program: 5.8 to 4.0 ms, measured on x86-64. On ARM the crate as it is used here leaves the processor's own instructions alone, and the line should take about a fifth off the hashing. The forced writes are there on purpose |
| many people posting | checking, signing and saving are all done under one lock, and each post has a forced write of its own | save waiting posts together, as zds does. Much work and risk for something a household does not do |
| pages of 100 posts | the JSON is written under the same lock, and dearly | write it after letting go. 2,000 pages a second are more than a household asks for |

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
  server does not have. It was held against Cocoon's own load generator with
  Solar PDS, zds, Cocoon and the reference, which that puts in the same order
  wherever they differ by more than a quarter, and against 40 lines of C.
- `results/floor.txt` is a plain server that does nothing, written in Go: 0.06 ms
  for a small answer, 0.5 for 1 MB, 3.4 for 6 MB. With one client the fastest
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
- **Cocoon** maps its database into memory; some of its 171 MB the kernel can
  take back.
- **vlpds** keeps everything in an object store. MinIO on the same disk is what
  its authors say is for development and benchmarks; in production that would be
  S3 or R2, with a longer wait for each write and nothing of it on this machine.
  In the slow series many of its forced writes escaped the delay, and not the
  same share each time (one round's median was 4.2 ms, the others' 8.2 and 8.8),
  so its time for a post there is not to be relied on.
- **Tranquil** ran with PostgreSQL 16, where its authors ship 18, and as the
  program of 42.4 MB, not the packed one. It looks up record types on the network
  and found none here, so it checked less than it would in production.
  PostgreSQL is its default; its authors speak of a slight risk of losing
  everything with its own store.
- **rsky** and rustproto do not check records against their lexicons, and Pegasus
  only when a client asks. The others do. Cocoon did not in November, when
  [the report](../../pds-anatomy-and-implementations.md) was written.
- **atproto-crates** has 198 MB by its share and 638 by what `ps` shows, because it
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
| `slow_export.py` | an export at a home connection's speed, with a post half way |
| `pdsload/` | the load generator, and the stand-in AppView |
| `slowsync/` | makes every fsync and fdatasync of a program take longer, and nothing else |
| `floor/` | the server that does nothing |
| `show.py`, `tables.py` | print the results: any file that `many.py` wrote, or the tables above |
| `results/` | the raw lines (`.jsonl`) and what was printed from them |

`bin/` needs the servers, `repocheck` from this repository, and `plcstub`, the
stand-in for the DID directory, which is `perf/plcstub` in Cocoon's repository.
The adapters say what each server is called there, or where in `src/` it is
looked for. Some want more: Tranquil PostgreSQL 16 in `/usr/lib/postgresql/16/bin`,
pds.js Node 22 at `/opt/node22/bin/node`, rustproto the `openssl` command, Pegasus
libev, PCRE, GMP and SQLite. These were built, with their authors' own commands
where nothing else is said:

| server | version | licence |
| --- | --- | --- |
| Solar PDS, and `repocheck` | commit 99b0ecd, `tools/build-static.sh x86_64` | MIT or Apache-2.0 |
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
The results here came from these, the first two in two goes (two rounds with
order 11 and 21, one with 12 and 22):

```sh
ALL="ours ours=again reference cocoon cocoon_full rsky rustproto vlpds pdsjs zds pegasus crates tranquil tranquil_store"
python3 many.py results/main.jsonl 2 11 $ALL
python3 many.py results/slow.jsonl 2 21 $ALL -- --sync-ms 5
MEM_MB=1024 python3 many.py results/small.jsonl 2 31 reference pdsjs
(cd floor && go build -o floor . && ../netns.sh python3 floor.py)
for s in ours reference zds cocoon cocoon_full vlpds tranquil tranquil_store \
    rsky crates pegasus pdsjs rustproto; do
  ./netns.sh python3 slow_export.py $s
done > results/slow_export.jsonl
```

`many.py` adds to the file it is given. To make the tables from your own runs,
move `main.jsonl`, `slow.jsonl` and `small.jsonl` out of `results/` first, or
their rounds are counted with yours.

`NAME=anything` is the same server once more, with a row of its own. After the
runs the scripts were changed so that they also work where there is only the
second kind of cgroup, and one more round of Solar PDS and zds gave the same
figures as before. On such a machine, and on ARM, they have not been run.
