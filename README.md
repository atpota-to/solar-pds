# solar pds

A low-power PDS for [atproto](https://atproto.com), the open network Bluesky is
built on. One person's account, or a household's, in one small binary, made to
run on a board that draws under a watt and to cope when its power runs low or
cuts out.

> **Early.** The protocol core is written and tested: identifiers, the binary
> encoding, the repo tree, signed commits and CAR files. Repos can be imported
> into a store, read and exported, and `solarpds serve` answers the calls that
> need no signing in, blobs and handles included, and serves the firehose. The
> owner makes accounts from the command line, and most of what comes after that is
> done on the server's own pages. An account that wants one has [a web page with
> its posts and pictures](docs/trying-it.md#a-page-of-your-own), and a feed to follow
> them by without Bluesky. An account signs in with an
> app password to post, upload and keep its preferences, and what the Bluesky
> app asks of the AppView, the chat service, feed generators and any other
> service it names is passed on as the account. Apps that use OAuth sign in on a
> page of the server's own. They can also keep things in spaces, atproto's
> permissioned data: what is written there is for the members of the space and
> not for everybody. All of that has been tested with the reference's client
> libraries against stand-in services, not yet with a real app. Accounts can be
> made with a new `did:plc`, moved in from another PDS, on to another Solar PDS
> and back out, and had back with a key of the owner's after a machine has died;
> that has been done with the reference PDS and PLC directory on one machine,
> not over the internet. [`docs/moving.md`](docs/moving.md) has what to type.
> Writes can be closed before the power goes and opened once it is back. It
> builds for 64-bit and 32-bit ARM and is tested there under emulation. Nothing
> has run on a board.
> [`docs/core.md`](docs/core.md),
> [`docs/store.md`](docs/store.md), [`docs/server.md`](docs/server.md),
> [`docs/spaces.md`](docs/spaces.md) and
> [`docs/identity.md`](docs/identity.md) say what is built, how it is checked
> and what it costs; [`docs/targets.md`](docs/targets.md) says where it builds
> and how far it is from fitting an ESP32-S3, and
> [`docs/esp32-c5.md`](docs/esp32-c5.md) what runs of it on an ESP32-C5 without
> Linux, so far in an emulator.
> [`docs/trying-it.md`](docs/trying-it.md) has the steps for putting it on a
> machine and trying it with the Bluesky app, followed so far in a closed
> network and not on the internet.

The name comes from the first setup we're tuning for: a Raspberry Pi Zero 2 W on
a 10–20 W solar panel and a ~75 Wh battery. The software shouldn't depend on
that. The same PDS should run off the wall, a UPS, a battery pack or a panel, and
the only thing that changes between them is how it learns about its power.

## what's here so far

| file | what it is |
| --- | --- |
| [`docs/feasibility.md`](docs/feasibility.md) | The first plan, written for solar: the power budget, the hardware, five power states, what a single-user PDS has to implement, and a roadmap |
| [`docs/plan.html`](docs/plan.html) | The same plan as a page, with a battery simulator. Download it and open it in a browser |
| [`docs/build-plan.md`](docs/build-plan.md) | The first plan for the server itself (November 2026): what goes in the base and what is a module, how it is laid out, how it stays asleep, how it gets tested, and in what order to build it |
| [`docs/core.md`](docs/core.md) | The core, as it was when it was built first (30 November 2026): what it does, the outside answers it is tested against, what a commit costs on real repos, what building it turned up, and what was still unknown |
| [`docs/store.md`](docs/store.md) | Storage: how a repo is imported into one SQLite file and exported again with flat memory, what that costs on seven real repos, and what is not done |
| [`docs/server.md`](docs/server.md) | The server: what it answers, the firehose, what it refuses and why, its limits, how it is tested, what it costs at rest and under load, and what building it turned up |
| [`docs/power.md`](docs/power.md) | Power, as far as the server goes: the power states, writes closed from winding down until the wake checklist has passed, the readings of the battery and who sees them, copies of the store, the status endpoint, and what is not built |
| [`docs/battery.md`](docs/battery.md) | Reading a battery: a helper that has an Anker SOLIX power station tell the server how it is, over Bluetooth, and a script for anything else. No such station and no Raspberry Pi 5 has run it yet, and the page has what to try first |
| [`docs/oauth.md`](docs/oauth.md) | Signing in to apps with OAuth: how to use it, what the page shows, how a session works, where it differs from the reference and why, and what is not done |
| [`docs/spaces.md`](docs/spaces.md) | Spaces, atproto's permissioned data: who can read what is written in one, how to turn them on, the two parts this server plays, where it differs from the reference, what they cost, and what is not done |
| [`docs/identity.md`](docs/identity.md) | An account's DID and keys: making one, the key for spaces, how an account moves in and out and is had back, and what is not done |
| [`docs/trying-it.md`](docs/trying-it.md) | The steps from an empty machine to an account in the Bluesky app and in an app that uses OAuth: the name and the certificate, the account, the service, the relay, and how to keep it running |
| [`docs/moving.md`](docs/moving.md) | What to type to bring an account here, to go from one Solar PDS to another, to leave, and to have an account back after a machine has died or somebody has its key |
| [`docs/targets.md`](docs/targets.md) | Where it builds and what was checked there: ARM under emulation, the static binaries and their size, the heap and stack the store needs at small cache sizes, and what the measurements say about an ESP32-S3 |
| [`docs/esp32-c5.md`](docs/esp32-c5.md) | Solar PDS on a microcontroller, the ESP32-C5, without Linux: what has run in an emulator, what had to be different, how much memory it takes, and what only a board can tell |
| [`firmware/esp32-c5`](firmware/esp32-c5) | That version: a small program in C and one in Rust around the same crates, and the script that sets up, builds and boots it in the emulator. The usual build does not touch it |
| [`deploy/solarpds.service`](deploy/solarpds.service) | The systemd service that starts the server at boot and keeps it running |
| [`tools/battery/`](tools/battery) | That helper, in Python, with its units for systemd, the script for others, and the stand-in for a station that it is tested against |
| [`crates/`](crates) | The core, in four crates that need no operating system: `syntax`, `drisl`, `mst` and `repo`. `http`, which reads requests and writes responses, `lexicon`, which checks records, `oauth`, the rules of signing in to apps, and `space`, those of spaces, need none either. Then `store`, which puts repos in a SQLite file, `fetch`, which asks other servers, `server`, which answers requests, and `cli`, the `solarpds` command |
| [`tools/`](tools), [`probes/`](probes), [`budgets.toml`](budgets.toml) | `repocheck` verifies and measures real repo exports; the footprint probe and the budget script keep size, memory and idle wake-ups from creeping up, and CI fails a change that pushes one over |
| [`tests/vectors`](tests/vectors) | A pinned copy of the official atproto interop test files, and what the reference answers about OAuth and spaces |
| [`tests/oracles`](tests/oracles) | Other implementations, the reference PDS among them, run beside this one so that the answers can be compared |
| [`docs/anatomy.html`](docs/anatomy.html) | The report and the plan as a page. Click through every part of a PDS to see what it does and where it lands in our build, and filter the comparison of 18 implementations. Download it and open it in a browser |
| [`docs/woke-gay-data-center.md`](docs/woke-gay-data-center.md) | A brainstorm for a bigger sibling: a home or community server with a small app store. It shares this PDS's power states and front door, and runs the PDS as its first app |
| [`research/`](research/) | Research reports to refer back to. [What a PDS does, and what ours can leave out](research/pds-anatomy-and-implementations.md) (November 2026) explains how a PDS works, sorts its parts into needed and optional, and compares 18 implementations; the scripts behind its measurements are in [`research/measurements`](research/measurements), along with three later ones: [our size beside the other implementations](research/measurements/implementations), [threads against tokio for the listener](research/measurements/http-layer), and [Solar PDS and eleven other servers given the same work](research/measurements/side-by-side), with their size, memory and speed (December 2026). [What the reference has and Solar PDS does not](research/what-the-reference-has.md) (December 2026) lists the missing features, what each would cost and which are worth adding. [Low-power small language models](research/low-power-small-language-models.md) (November 2026) covers what it takes to run a small model on a few watts or off solar, and who has tried |

These started in [atpota.to](https://github.com/atpota-to/atpota.to)
([#181](https://github.com/atpota-to/atpota.to/pull/181),
[#182](https://github.com/atpota-to/atpota.to/pull/182)) and moved here with
their history.

## what low power means here

The feasibility study found that a single-user PDS on a Pi Zero 2 W is idle
almost all the time, so the board and the Wi-Fi set the power draw, not the
code. A leaner server barely changes the watts on the same board. What it buys
is the option of a smaller board, and better use of the power it has:

- **Small enough for small boards.** A Pi Zero 2 W has 512 MB of memory and
  idles at about 0.6 W. The longer-term dare is an ESP32-S3 with 8 MB of PSRAM,
  at an estimated third of that.
- **One binary, one SQLite file, blobs on disk.** An
  [update](docs/trying-it.md#keeping-it-running) is a file copy, and a
  [backup](docs/power.md#making-a-copy) is a copy of the store and of the folder
  its blobs are in, which the server makes once a day if it is given a place for it.
- **Heavy work is held back when power is short.** While power is `thrifty` the
  daily copy is made once a week, and whole accounts and videos are sent one at a
  time. Waiting for a full battery with the panel still producing is a plan, and
  nothing does it yet.
- **It shuts down on purpose.** When power runs low it refuses new writes,
  checkpoints SQLite and halts before the battery gives out. When power comes
  back it checks the clock first, then asks relays to reconnect so they replay
  what they missed.
- **A handful of accounts, nothing extra.** The owner creates each one from a
  CLI, or brings one from another server. No sign-ups, invite codes, email or
  moderation queue.
- **A small base, with modules.** The base is everything needed to exist on the
  network and use the Bluesky app. OAuth, account migration, power awareness,
  spaces and the rest are meant to be modules chosen when the binary is built.
  So far there is one build, with all of them in.

## any power source

This part is a first sketch. The PDS core doesn't know about panels or
batteries. A small power-source adapter reports what it can (on wall power or
not, how full the battery is, whether it's charging), and a policy turns that
into one of the five power states from the study: awake, thrifty, winding down,
asleep and waking. So far there is the command that takes a report, `solarpds
power`, and the pages that show it to the owner, and how full the battery is to
everybody. Nothing acts on one yet: there is no policy.

| setup | how the PDS hears about its power | what changes |
| --- | --- | --- |
| wall power | nothing to hear | always awake; heavy jobs run whenever they're due |
| solar and battery | a power board or supervisor microcontroller with a fuel gauge | all five states, a wide gap between the sleep and wake thresholds, and waking only while the panel is charging |
| UPS | [Network UPS Tools](https://networkupstools.org/), which reports whether the UPS is on battery and how much charge is left | thrifty on battery, winding down at low battery, awake again when wall power returns |
| battery pack | a power board that reports charge, since most USB power banks don't tell the computer how full they are | thrifty, then winding down as the charge falls |
| anything else | a command, [`solarpds power`](docs/power.md#readings-of-the-battery-and-the-panel), run by whatever can read it, or through a socket by what is trusted with less | whatever that setup reports |

Thresholds belong to the setup, not the code. The study's numbers (thrifty below
35%, winding down at 15%, waking above 45% while charging) are tuned for a
LiFePO4 battery on a windowsill panel. A UPS will want its own.

The always-on front door from the study isn't specific to solar either. Home
networks rarely accept connections from the internet (no port forwarding, often
CGNAT), so a box at home dials out to the front door whatever powers it. The
front door also keeps the PDS hostname answering while the box is asleep.

## first target: solar on a pi zero 2 w

We're starting with solar because it's the setup that uses every power state,
with the weather deciding when. If the PDS naps and wakes cleanly there, a UPS
and wall power ask less of it.

| | from the feasibility study |
| --- | --- |
| board | Raspberry Pi Zero 2 W, ≈0.6 W idle on Wi-Fi, measured at 5 V |
| energy | 18–23 Wh a day at the battery, with converter losses |
| panel | 10–20 W for most of the year in temperate places; ~45 W for a northern winter |
| battery | ~75 Wh LiFePO4, enough for 3+ days with no sun |
| front door | Cloudflare Tunnel to start |

## roadmap

Adapted from the study, which has the effort guesses for each phase. The
[build plan](docs/build-plan.md) breaks phases 0 to 3 into smaller steps, each
with a check that says when it is done, and says how far each has got. The
software for all of them is built, apart from the front door and whatever is
to read the battery or the UPS. What is left of the checks needs a board, a
phone or the internet. Step 0, measuring on the hardware, has not started.

0. **Measure.** A Pi Zero 2 W, a power board, a USB meter and
   [Cocoon](https://github.com/haileyok/cocoon) with a throwaway account. Done
   when there's a week of real watt-hours logged and relays pick the box back up
   after the power is pulled.
1. **Core.** Repo, sync and firehose, sessions, the proxy to the AppView,
   preferences and identity. Done when a test account posts from the Bluesky app
   and the post shows up through the relay.
2. **Power awareness.** Power states, write gating, the wake checklist, crawl
   requests on wake, a status endpoint, and the front door with its napping
   reply. Solar first, then wall power and a UPS. Account migration in and out
   lands here too, and is [built](docs/moving.md), though not yet tried with a real
   server or directory.
3. **OAuth.** A full authorization server, so OAuth-only apps can sign in.
   Built, and not yet tried with an app on the internet: see
   [`docs/oauth.md`](docs/oauth.md). [Spaces](docs/spaces.md), which the study
   did not plan for, stand on it and are built to the same point.
4. **The box.** Enclosure, power board, Wi-Fi setup from a phone, a recovery
   card, over-the-air updates.

The moonshot after that is porting the core to an ESP32-S3, with the front door
handling HTTPS.

## open questions

- **The name.** Solar PDS for now, as a placeholder. The crates are called
  `solarpds-*` and are not published, so a rename is a search and replace.
- **`did:plc` or `did:web` for new accounts**, and whether OAuth and spaces are
  in every build. The [build plan](docs/build-plan.md) lists these under "still
  to decide".
- **Which power sources follow solar.** Wall power costs almost nothing to
  support. A UPS through Network UPS Tools looks like the next easiest.

Decided since the study: the server is written in Rust, hosts a handful of
owner-created accounts, and is licensed under MIT and Apache-2.0 together, with
atpotato, LLC as the copyright holder.

## building and testing

The toolchain is pinned in `rust-toolchain.toml`, and `rustup` installs it on
first use.

```sh
tools/run-tests.py --workspace   # as cargo test does, several at once
python3 tools/check-vectors.py
python3 tools/budget.py
tools/compare-reference.sh    # needs Node; compares with the reference implementation
```

The other `tools/compare-*.sh` do the same for the server, OAuth, spaces, moving
and the rest: [`tests/oracles`](tests/oracles) says what each asks.

## license

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. The files under
[`tests/vectors/atproto-interop-tests`](tests/vectors/atproto-interop-tests)
are a copy of Bluesky's interop test files and are under CC0.
