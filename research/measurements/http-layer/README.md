# the listener: threads or tokio

The [build plan](../../../docs/build-plan.md) left the HTTP layer to be
chosen by measurement, with tokio's single-threaded runtime as the default
because an earlier toy server showed it cost little. This is the
measurement, on the real server.

Measured on 30 November and 1 December 2026 on one x86-64 Linux container
(4 virtual CPUs), over loopback, with a Python client. Nothing ran on ARM.
Nothing here involves TLS, calls to other servers or WebSockets, which the
server does not have yet.

## what was compared

Two programs that answer the same requests with the same code. Parsing
([`crates/http`](../../../crates/http)), the handlers and the framing of
responses ([`crates/server`](../../../crates/server)) and the store are
shared. Only the part that waits on sockets differs, and both keep the same
limits.

| | |
| --- | --- |
| [`threads/`](threads) | the listener in `crates/server`: a thread for each connection, blocking reads and writes, nothing but the standard library |
| [`tokio/`](tokio) | the same loop written as tasks on tokio's single-threaded runtime, with its timers for the limits |

Each has the same small `main`, so the binaries differ by the listener and
what it pulls in.

## what came out

Three runs of each, on a quiet machine. A range is the lowest and highest of
the three. The store held one real repo of 220,262 records, 84 MB as a CAR
file. "musl" is the static build, linked the way the real binaries are;
that is the column that matters, because it is what goes on a board.

| | threads, glibc | tokio, glibc | threads, musl | tokio, musl |
| --- | ---: | ---: | ---: | ---: |
| binary, bytes | 1,575,032 | 1,659,256 | 1,823,528 | 1,907,624 |
| the same for 64-bit ARM | | | 1,702,400 | 1,784,320 |
| crates beyond our own | 43 | 49 | | |
| resident at start, KiB | 3,732 to 3,764 | 3,792 to 3,900 | 1,864 to 1,880 | 2,004 to 2,036 |
| context switches, 20 s idle, nothing connected | 0 | 0 | 0 | 0 |
| 2,000 `getRecord` on one connection, s | 0.22 | 0.22 to 0.26 | 0.22 to 0.27 | 0.24 to 0.26 |
| 500 `getRecord`, a connection each, s | 0.12 to 0.13 | 0.07 to 0.08 | 0.14 | 0.07 to 0.08 |
| 32 connections held open: resident, KiB | 6,272 to 6,296 | 5,516 to 5,620 | 3,688 to 3,704 | 3,680 to 3,712 |
| 32 connections held open: threads | 33 | 1 | 33 | 1 |
| context switches, 20 s idle, 32 held | 0 | 0 | 0 | 0 |
| four 84 MB exports at once, s | 0.85 to 0.89 | 0.77 to 0.83 | 1.26 to 1.34 | 1.09 to 1.11 |
| most ever resident, KiB | 7,680 to 7,704 | 6,328 to 6,432 | 4,380 to 4,512 | 4,556 to 4,604 |

The crate counts are for every platform, which is why they are higher than
the budget's figure for the same code on ARM. The difference between the two
is the six crates tokio brings: `tokio`, `mio`, `socket2`, `bytes`, `libc`
and `pin-project-lite`.

Read narrowly:

- **Neither wakes while idle.** With nothing connected, and with 32
  connections open and silent, no thread of either was run once in 20
  seconds. The thing the plan cared most about does not separate them.
- **In the build that ships, they use the same memory.** A thread that is
  waiting costs about 13 KiB there, and 32 of them come to no more than
  tokio's 32 tasks. With glibc the threaded one holds 0.7 to 1.3 MiB more.
  My guess is that this is glibc keeping a pool of memory for each thread;
  I did not confirm it, because that build is not the one that ships.
- **tokio is quicker to take a new connection**, by about 0.13 ms each,
  which is the cost of starting a thread. It is also 8 to 15% quicker
  with four exports running at once.
- **Threads are smaller**: 84 KB less in the binary and six fewer crates.
- The speeds are mostly the Python client's. They are for comparing these
  two with each other and nothing else.

## the decision

Threads, for now. The costs are small and so are tokio's advantages, so the
choice falls to what else each brings:

- The threaded listener needs only the standard library. That is six fewer
  crates to audit and keep current. It is also the form I expect to move
  most easily to an ESP32, where Espressif's framework provides the
  standard library's threads and sockets. I have not checked what tokio
  would need there.
- What is specific to it is about 400 lines. Parsing, handlers, framing and
  the resumable export do not know which listener is driving them. If the
  firehose or the calls out to the AppView show that threads are the wrong
  shape, replacing the listener does not touch the rest.

What would change it: a board where 64 thread stacks are a real cost; or
finding that proxied requests, each of which holds a thread while it waits
on another server, need more threads at once than is comfortable.

This departs from the plan's stated default, on evidence the plan did not
have.

## the allocator, which mattered more than the listener

The first static builds were made with `cargo zigbuild`, which uses Zig as
the linker. The table above was first measured with those, and the tokio
variant showed 15.7 MiB resident after four exports where the threaded one
showed 7. Running exports round after round ([`growth.py`](growth.py))
showed that neither was stable:

| linked against | anonymous memory after rounds of exports |
| --- | --- |
| glibc | flat: 2.5 MiB one at a time, 3.0 to 3.1 MiB four at a time |
| Zig 0.17.1's C library | climbing: 25 MiB after 90 exports one at a time; 61 MiB after 90 rounds of four |
| musl, as shipped with the Rust target | flat: 2.5 to 2.7 MiB after 180 exports four at a time |

That Zig release supplies its own `malloc` to static musl programs. The one
it picks for a program with threads takes memory in 64 KiB slabs, and in
the trace none was ever given back. The numbers and the trace that showed it are in
[`results/allocators.txt`](results/allocators.txt).

So the static builds no longer let Zig link. Zig compiles SQLite, and Rust's
own linker links against the musl that comes with each Rust target
([`tools/build-static.sh`](../../../tools/build-static.sh)). A server built
the old way would have passed every test and then grown until the board ran
out of memory. `budgets.toml` now has a ceiling on that growth, measured on
every change.

Two things this does not say. It does not say Zig's allocator is wrong in
general: it is fast, and this workload, with SQLite growing buffers through
many sizes, is hard on a design that never coalesces. And it does not say
musl's allocator is free: the same exports took about half as long again as
under glibc.

## repeating it

```sh
./build.sh                       # both variants, glibc and static musl
python3 measure.py threads-musl-1 threads/target/x86_64-unknown-linux-musl/release/solarpds-threads-variant <store> <did> 20
python3 measure.py tokio-musl-1 tokio/target/x86_64-unknown-linux-musl/release/solarpds-tokio-variant <store> <did> 20
```

`<store>` is a store made with `solarpds import`, holding the repo `<did>`.
The docstring of [`measure.py`](measure.py) says what each number is. Each
run writes `results/<name>.json`. Run them on a machine doing nothing else:
the first attempt here ran beside a large build, and showed the threaded
listener fourteen times slower on new connections, which was the build and
not the listener.
