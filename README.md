# solar pds

A low-power PDS for [atproto](https://atproto.com), the open network Bluesky is
built on. One person's account in one small binary, made to run on a board that
draws under a watt and to cope when its power runs low or cuts out.

> **Planning only.** Nothing is built yet. This repo holds the plan, and will
> hold the code.

The name comes from the first setup we're tuning for: a Raspberry Pi Zero 2 W on
a 10–20 W solar panel and a ~75 Wh battery. The software shouldn't depend on
that. The same PDS should run off the wall, a UPS, a battery pack or a panel, and
the only thing that changes between them is how it learns about its power.

## what's here so far

| file | what it is |
| --- | --- |
| [`docs/feasibility.md`](docs/feasibility.md) | The first plan, written for solar: the power budget, the hardware, five power states, what a single-user PDS has to implement, and a roadmap |
| [`docs/plan.html`](docs/plan.html) | The same plan as a page, with a battery simulator. Download it and open it in a browser |
| [`docs/woke-gay-data-center.md`](docs/woke-gay-data-center.md) | A brainstorm for a bigger sibling: a home or community server with a small app store. It shares this PDS's power states and front door, and runs the PDS as its first app |
| [`research/`](research/) | Research reports to refer back to. The first, [low-power small language models](research/low-power-small-language-models.md) (November 2026), covers what it takes to run a small model on a few watts or off solar, and who has tried |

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
- **One binary, one SQLite file, blobs on disk.** A backup or an update is a
  file copy.
- **Heavy work waits for spare power.** Backups, repo exports and other big jobs
  run when power is plentiful: whenever they're due on wall power, and on solar
  only once the battery is full and the panel is still producing.
- **It shuts down on purpose.** When power runs low it refuses new writes,
  checkpoints SQLite and halts before the battery gives out. When power comes
  back it checks the clock first, then asks relays to reconnect so they replay
  what they missed.
- **One user, nothing extra.** No sign-ups, invite codes, email or moderation
  queue. The owner runs admin tasks from a CLI.

## any power source

This part is a first sketch. The PDS core doesn't know about panels or
batteries. A small power-source adapter reports what it can (on wall power or
not, how full the battery is, whether it's charging), and a policy turns that
into one of the five power states from the study: awake, thrifty, winding down,
asleep and waking.

| setup | how the PDS hears about its power | what changes |
| --- | --- | --- |
| wall power | nothing to hear | always awake; heavy jobs run whenever they're due |
| solar and battery | a power board or supervisor microcontroller with a fuel gauge | all five states, a wide gap between the sleep and wake thresholds, and waking only while the panel is charging |
| UPS | [Network UPS Tools](https://networkupstools.org/), which reports whether the UPS is on battery and how much charge is left | thrifty on battery, winding down at low battery, awake again when wall power returns |
| battery pack | a power board that reports charge, since most USB power banks don't tell the computer how full they are | thrifty, then winding down as the charge falls |
| anything else | a local hook: a file, a socket or a CLI command (not decided) | whatever that setup reports |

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

Adapted from the study, which has the effort guesses for each phase.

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
   lands here too.
3. **OAuth.** A full authorization server, so OAuth-only apps can sign in.
4. **The box.** Enclosure, power board, Wi-Fi setup from a phone, a recovery
   card, over-the-air updates.

The moonshot after that is porting the core to an ESP32-S3, with the front door
handling HTTPS.

## open questions

- **The name.** The study calls the software *sunchoke*, as a working name. Keep
  it for the software, use Solar PDS for everything, or pick something else?
- **Language.** The study suggests Rust, single-user, on SQLite. No code exists
  yet, so this is still open.
- **License.** None chosen yet.
- **Which power sources follow solar.** Wall power costs almost nothing to
  support. A UPS through Network UPS Tools looks like the next easiest.
