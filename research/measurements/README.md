# measurements

The scripts and raw results behind the numbers marked "measured" in
[the PDS report](../pds-anatomy-and-implementations.md) and
[the build plan](../../docs/build-plan.md). They are here so the same runs can
be repeated on a Raspberry Pi in phase 0.

What is described on this page was run on 28 and 29 November 2026 on an x86-64
Linux container (4 virtual CPUs, 16 GB of memory), once per variant. None of it
ran on ARM, and none of it measures power.

Three later folders have pages of their own:

| folder | what it is |
| --- | --- |
| [`implementations/`](implementations) | our size next to the other implementations: lines, dependencies, what gets shipped (30 November 2026) |
| [`http-layer/`](http-layer) | threads against tokio for the listener |
| [`side-by-side/`](side-by-side) | Solar PDS and eleven other servers given the same work: size, memory, wake-ups and speed (28 and 29 December 2026) |

## repo-shape

`carstats.py` reads a repo export (a CAR file) and reports how many records and
tree nodes it holds, their sizes, the tree's height and how much one write
rewrites. Standard library only.

```sh
curl -o repo.car "https://<pds host>/xrpc/com.atproto.sync.getRepo?did=<did>"
python3 carstats.py repo.car
```

`results.txt` has the output for three public accounts on Bluesky's hosts,
fetched on 28 November 2026. Three accounts are not a sample of typical users.

## idle-footprint

One tiny server in several languages: answer `GET /health` by running one query
against one SQLite file. No TLS, no JSON library, no WebSocket, no timers. A
real PDS adds all of those, so treat the results as floors.

| file | what it is |
| --- | --- |
| `rust/` | four variants: tokio and axum, `tiny_http`, plain threads, and plain threads on redb in place of SQLite |
| `go/` | `net/http` with a pure-Go SQLite driver or the cgo one |
| `c/server.c` | a single-threaded epoll server; `build-c.sh` compiles it against the SQLite source that `rusqlite` bundles |
| `node/` | Node's and Bun's built-in HTTP and SQLite |
| `tls/` | an HTTPS client with no TLS, with `rustls` on `ring`, and with `rustls` on `aws-lc-rs`, to see what outbound TLS adds to a binary |
| `measure.py` | starts one server, sends 1,000 requests, then watches `/proc` while it idles: memory, threads, context switches, CPU time, and the system calls `strace` sees |
| `run-all.sh`, `run-extra.sh`, `run-long.sh` | the 60-second runs, the extra variants, and the 300-second runs |
| `refpds-run.sh` | runs the reference PDS under the same harness, with an empty data directory and no accounts. It expects the reference's `service` directory installed next to it as `refpds/` |
| `build-rust.sh`, `build-c.sh`, `build-tls.sh`, `timing.sh` | the exact build commands, including the cross-compiles used for binary sizes |
| `results/` | one JSON file per run, and the binary sizes |

To repeat a run, build with the matching script and then:

```sh
./measure.py my-run 18101 -- path/to/server
```

The compiled binaries and the reference PDS's `node_modules` are not in the
repo.

What to keep in mind when reading the results:

- One run each, so there is no estimate of variance.
- The cross-compiled ARM and RISC-V binaries were built for their size and never
  run. The "armv6" build links Ubuntu's ARMv7 start-up files and would not run
  on an original Pi Zero.
- The reference PDS ran on Node 22, where its image uses Node 24, and on a
  machine with 16 GB of memory. Node sizes its heap from the memory available,
  so a 512 MB board will behave differently.
- A 60-second window misses slower periodic work. Go showed 2 wake-ups in 60
  seconds and 91 in 300.
