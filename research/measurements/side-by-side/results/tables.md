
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
