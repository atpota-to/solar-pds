# where it builds, and what was checked there

> **Status, 28 December 2026.** Everything here was built and run on one
> x86-64 machine. ARM was reached through emulation, which tells you whether
> the code is right and nothing about speed or power. No board has run any of
> it. The sizes are of 29 December, and the rest is of 1 December unless it
> says otherwise. Nothing was built for the ESP32-S3's processor. Espressif's
> compiler for it could not be installed in the session that tried, and stock
> Rust's own Xtensa back end could not link the core: see [the
> ESP32-S3](#the-esp32-s3).

## the short version

| target | built | tests | what was measured |
| --- | --- | --- | --- |
| x86-64 Linux | yes | all, on every change | everything in [`budgets.toml`](../budgets.toml) |
| 64-bit ARM Linux (Pi Zero 2 W, Pi 3, 4, 5) | yes | all but the reviewers', under emulation, on every change | static binary size; the core's heap |
| 32-bit ARM Linux (ARMv7) | yes | all but the reviewers', under emulation, on every change | static binary size; the core's heap |
| 32-bit RISC-V, no operating system (the ESP32-C3's kind of processor) | the core, the HTTP layer, and the rules of [OAuth](oauth.md) and of [spaces](spaces.md) | none | flash size of the first two |
| ESP32-C5 (32-bit RISC-V), on ESP-IDF | the store and the server, in a program of their own | its own trials against x86-64, in Espressif's emulator, not in CI: see [esp32-c5.md](esp32-c5.md) | flash size and free memory |
| ESP32-S3 (Xtensa) | no: tried, see below | none | nothing |

## ARM Linux

[`tools/test-arm.sh`](../tools/test-arm.sh) builds the whole workspace for
64-bit and 32-bit ARM and runs its tests under QEMU's user-mode emulation,
the ones that drive the server over sockets included. The tests that reviewers
left, whose names begin with `review`, take more than half of the time and hold
what the rules are, not how a processor counts. They are left out unless
`SOLARPDS_TEST_WHOLE=1` is set. The few that move a program's clock from
inside it do nothing under emulation and are counted as passed, because an
emulator's clock is not the program's.

The last full run was on 28 December 2026, of f9eb882, on an x86-64 machine with four
cores. All 2,790 tests passed for 32 bits, in 32 minutes. For 64 bits 2,789 passed and one
failed, in 27 minutes. That one was at fault itself: it put the clock ahead by 20 minutes to
the second, and was told 19 when a second was up while it asked. It did the same on the
machine itself once it was started at the right moment. It has half a minute to spare since,
and passed 45 times out of 45 for 64 bits, started at such moments. The tests that begin with
`review` were left out of both runs.

The 32-bit run is there mostly because a 32-bit word is where arithmetic on
lengths goes wrong, and none did.

[`tools/build-static.sh`](../tools/build-static.sh) builds the two programs as
single static files, the form they would be copied onto a board in, and puts
each through a round trip under emulation: make a repo, import it, export it,
check the export.

| | 64-bit ARM | 32-bit ARM | 64-bit x86 |
| --- | --- | --- | --- |
| `solarpds`: the command line, the store, SQLite and the server | 3,740,872 bytes | 4,239,136 bytes | 4,663,552 bytes |
| `repocheck`: the core and no SQLite | 577,160 bytes | 687,876 bytes | 684,840 bytes |

The build plan's ceiling for the finished server is 6 MB. What each step added
to the 64-bit ARM file is told in [`budgets.toml`](../budgets.toml), whose
ceiling for it is set just above the figure here, so that each thing added has
to raise it on purpose.

The files hold no path of the machine they were built on, so the same commit gives
the same file elsewhere. That was tried with the 64-bit ARM one, built three times
on one machine: as here, with the home folder that GitHub's machines have, and
there again without Rust's own source installed. All three were the same, byte for
byte. Before, they could differ by up to 5 KB.

Three settings keep the file from being more than a third larger:

- **Parts of SQLite are left out**: full-text search, R-trees, JSON, dates,
  extensions and a few more, none of which the store asks for. The settings are
  in [`.cargo/config.toml`](../.cargo/config.toml), which Cargo reads only when
  it is run inside this repository. Built from outside it, the program has all
  of SQLite in it and is some 420 KB larger.
- **The 64-bit files have no unwinding tables**, the maps by which a debugger
  finds who called whom. The linker drops them
  ([`tools/no-unwind.ld`](../tools/no-unwind.ld)). The program does not miss
  them, since a panic ends it at once and still says where it happened and why.
  A debugger or a profiler cannot walk the stack of such a file, so whoever
  looks into a crash on a board has to build without that. The tables of 32-bit
  ARM are of another kind and stay, which is why that file is the larger of the
  two.
- **What runs a few times for each request is compiled for size alone**, and
  the loops over a repo's blocks and bytes are not. The list is in
  [`Cargo.toml`](../Cargo.toml). For it an import takes 1% more instructions and
  an export 4%, and a page of 100 records takes about 6% longer to put
  together.

On 1 December the static builds were also given the largest real repo there is
to hand, 220,262 records in 84 MB. Both imported it and exported a file that
passes the full check with the same signed commit as the original.

The synthetic repo that the budgets are measured on came out byte for byte
the same on x86-64 and 32-bit ARM, and so did every count that does not
depend on the size of a pointer.

**How they are linked matters.** SQLite is C, so a static build needs a C
compiler that targets musl, and Zig is used for that. The first version of
the script let Zig link as well. The C library Zig links has an allocator of
its own, and under it the server's memory rose with every repo export it
served, to 61 MiB after 90 rounds where musl's allocator stays at 2.6. The
static builds now use Zig only to compile, and link with Rust's linker
against the musl that comes with each Rust target. The numbers are in
[`research/measurements/http-layer`](../research/measurements/http-layer),
and a budget now measures that growth on every change.

What emulation cannot say:

- **Memory as the kernel sees it.** Under emulation the kernel counts the
  emulator. The nearest thing available is the same static build for x86-64,
  run directly: it has the same C library and allocator as the ARM builds.
  On three real repos it peaked at 5.6 to 6.7 MiB importing and 3.1 to
  4.1 MiB exporting, a little under the glibc figures in
  [store.md](store.md). The server's own figures are in
  [server.md](server.md). ARM's will differ somewhat, and are not known.
- **Time and power.** Not at all.
- **Storage.** An SD card is slower than this machine's disk by a large
  factor, and unevenly. The store's settings were chosen with that in mind
  and have never met one.

## what has to fit in RAM

On a board with Linux the number that matters is the memory the kernel has
resident for the process. On a microcontroller the program runs from flash,
and what has to fit in RAM is the heap, the stack and the static data. Those
were measured separately.

**The core alone**, counted by an allocator that records every request
([`tools/repocheck`](../tools/repocheck)), on a 20,001-record repo:

| | 64-bit | 32-bit ARM |
| --- | --- | --- |
| checking the whole tree, at its highest | 13,089 bytes | 11,793 bytes |
| one commit, the worst of 2,000 | 51,635 bytes | 48,156 bytes |

**With the store**, counted by Valgrind's heap profiler
([`tools/measure-heap.py`](../tools/measure-heap.py)) on x86-64: heap, the
allocator's bookkeeping and stack together at their highest. The cache is
SQLite's page cache, which is the one setting that matters here. It can now
be set (`Store::set_cache_kib`, or `SOLARPDS_CACHE_KIB` for the command).

| | cache 2 MiB (the default) | 256 KiB | 64 KiB | 16 KiB |
| --- | --- | --- | --- | --- |
| open the store and read one record | 193,992 | 193,976 | 193,976 | 193,976 |
| export 20,001 records | 2,273,896 | 365,296 | 193,056 | 193,056 |
| import them | 4,459,200 | 655,320 | 479,640 | 479,640 |
| deepest stack in any of these | 9,216 | 6,704 | 6,464 | 6,464 |

The table is of 1 December. On 24 December the column for 64 KiB, which
[`budgets.toml`](../budgets.toml) holds to a ceiling, was 11 to 13 KB more in
each row, and the deepest stack was 8,480 bytes.

Three things in that table are worth reading twice.

- About 187 KB is spent before any question is asked. That is what SQLite
  sets up when it opens a database. Leaving out the parts of it that nothing
  here uses ([`.cargo/config.toml`](../.cargo/config.toml)) took 6 KB off.
  Most of what is left is the first piece of its page cache, 87 KB, and the
  room it keeps for small things, 48 KB. With a quarter of that room the
  server had 40 KiB less at rest, but an import took 6% more instructions,
  so it is as SQLite has it.
- Below 64 KiB the cache setting stops mattering. SQLite keeps what the
  statement in hand needs whatever it is told.
- A smaller cache cost no time on this machine: the import of the largest
  real repo took five or six seconds at every size. That is this machine's disk and
  its own cache behind SQLite's. On an SD card the small cache will cost
  something, and how much is not known.

The stack figure includes checking a signature. Signing was not in any of
these runs.

## the ESP32-S3

The README's long-term dare is an ESP32-S3 with 8 MB of PSRAM. Here is what
the measurements say about it, and what they cannot.

The chip, from Espressif's datasheet and not from anything measured here: two
240 MHz Xtensa cores, 512 KB of RAM on the chip, and modules that add 4 to
32 MB of flash and, on some, 2 to 16 MB of slower external RAM (PSRAM). Wi-Fi
and the TCP/IP stack take a share of the 512 KB. I have no figure for that
share that I would vouch for.

| | needs | has |
| --- | --- | --- |
| flash, core, firehose frames included | about 153 KB (measured for 32-bit RISC-V; Xtensa has not been built) | megabytes |
| flash, reading requests and writing responses and JSON, and WebSocket | 21 KB more (measured the same way) | megabytes |
| flash, SQLite, the store, the server and the command line | 3.2 to 3.5 MB more, going by the two ARM programs above | megabytes |
| RAM, core: one commit | 48 KB | 512 KB on the chip |
| RAM, store: read or export | 205 KB | 512 KB less the radio's share: tight |
| RAM, store: import | 492 KB | does not fit on the chip alone; fits in PSRAM |
| stack | under 10 KB so far | set per task; this is an ordinary size |

So far, then:

- The protocol core fits with a great deal of room. Nothing about the repo
  format, the tree or the signatures stands in the way.
- The store as it is built fits a module with PSRAM, which is the one the
  dare names, and does not fit one without. On the chip alone it would need
  SQLite cut down, or a store written for flash that keeps no cache.
- The HTTP layer is written so that it needs no operating system: reading a
  request, writing a response, turning a record into JSON and the WebSocket
  handshake and frames build for the same bare RISC-V target and add 21 KB. The
  handlers above it need the store, and the listener needs threads and sockets,
  which Espressif's framework provides and which I have not tried there.
- None of this includes Wi-Fi, or the RAM that TLS takes. Those are the larger
  unknowns now.

What is not known, in rough order of how much it could hurt:

1. **Nothing has been compiled for Xtensa.** Until it is, the flash figure
   is a RISC-V figure standing in. What was tried is below.
2. **TLS.** Relays connect over HTTPS on port 443 at a plain hostname.
   Either the chip terminates TLS itself, which costs tens of KB of RAM per
   connection and a certificate to renew, or something in front of it does.
3. **SQLite on the chip.** It has been ported to ESP-IDF by others. Our use
   of write-ahead logging assumes shared memory between connections, which
   a microcontroller does not have; SQLite's exclusive locking mode is the
   documented way round that, and it has not been tried.
4. **The clock.** Revisions are timestamps and must only go up. A board with
   no battery-backed clock has to learn the time before it signs anything.
5. **Storage.** An SD card over SPI, a file system on it, and what a power
   cut does to both.
6. **Passwords.** The usual password hashes are built to need megabytes of
   RAM. The settings have to be chosen with the chip in mind.

The RISC-V members of the ESP32 family build with stock Rust today. One of
them, the ESP32-C5, takes 8 MB of PSRAM, and the store and the server have
since been tried on it in an emulator. [esp32-c5.md](esp32-c5.md) has what came
of points 3, 5 and 6 there, and why it was taken before the S3.

### building for Xtensa: what was tried

Espressif's fork of the Rust compiler is the usual way to build for the
S3, installed with their `espup` tool. On 1 December it could not be
installed in the session doing this work. `espup` downloads the fork from
the releases of `esp-rs/rust-build` on GitHub, and that session's network
reached GitHub only for this project's own repository. Espressif's own
download server (`dl.espressif.com`) mirrors their GCC and LLVM releases,
but not the Rust fork.

Stock Rust 1.97 was tried instead. Its LLVM (22.1.6) has an Xtensa back end
that knows two processors, `esp32` and `esp8266`, and not the S3. In order:

- Rust's own `xtensa-esp32s3-none-elf` target is rejected, because its
  data layout is the fork's and differs from the upstream back end's.
- With a target of the same shape but upstream's layout, set to the
  `esp32` processor, compiling `core` and `compiler_builtins` from source
  stopped with an LLVM error ("Cannot select") on a float constant in
  `compiler_builtins`.
- With the floating-point unit turned off, everything compiled, and the
  link with Espressif's GCC 14.2 linker failed: 3,023 "l32r: misaligned
  literal target" and 170 "literal placed after use". The upstream back end
  places literal pools in a way the linker refuses.

So the upstream back end cannot build this code yet, and a size from it
would not have stood for what the fork produces in any case. The figure
needs the fork, on a machine or in CI where `espup` can reach GitHub. The
command expected to do it, not yet run with the fork, is `cargo +esp build
--release --target xtensa-esp32s3-none-elf -Zbuild-std=core,alloc` in
`probes/footprint`, with `-C link-arg=-nostartfiles` so that GCC's start-up
file does not clash with the probe's own `_start`. The need for that flag
was found with stock Rust, and may or may not hold with the fork.
