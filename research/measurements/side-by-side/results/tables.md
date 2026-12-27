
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
