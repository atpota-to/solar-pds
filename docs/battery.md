# reading a battery

`solarpds power` takes [what a battery, a panel or a plug
says](power.md#readings-of-the-battery-and-the-panel), and the Power page shows it to
the owner. How full the battery is, [everybody sees](power.md#who-sees-them), from the
first reading on. This page is about what does the reading: a helper for Anker SOLIX power
stations, and a script of one line for anything else. Both are beside the server and
optional: whoever has no battery installs neither, and the server knows nothing of
them.

> **Nobody has tried this on the real thing, 26 December 2026.** No Raspberry Pi 5 and
> no Anker C300 has run any of it, nor any other board or station. The station and
> Linux's Bluetooth were a stand-in here, written after the source of the library that
> the helper uses. So it is not known:
>
> - whether your station's firmware lets the helper in at all;
> - whether connecting changes anything on the station;
> - whether it answers when it is asked, without which a night of steady draw would
>   have gaps;
> - whether it rounds its watts or cuts them off. It speaks in whole ones, and if it
>   cuts them off, a steady 3.4 W stands there as 3;
> - what it says of the sun when it is full;
> - what the connection costs, in watts, at either end;
> - whether a station that was left alone for a night is found again without switching
>   it off and on.
>
> [What to try, and in which order](#what-to-look-for-on-a-real-station), is below. What
> was tried here is [at the end](#how-it-is-checked).

## what it costs

- **A second program, with ten times the memory of the server**: 38 to 44 MB, measured
  on x86-64, and a dozen packages from PyPI, 50 MB on the disk with the `pip` that
  fetches them.
- **The phone's app cannot reach the station** while the helper holds it. `sudo systemctl
  stop solarpds-battery` lets it go within a second.
- Next to no work for the processor. What Bluetooth costs has not been measured.

## what it can be trusted with

The packages run as a user of their own, `solarpds-battery`, that owns nothing and sees
nothing of the store. They have no network either: the service gives them none, and
`unshare -n` takes it from what is started by hand below. What the helper reads goes
through a socket to `solarpds power <store> -`, which takes figures and nothing else.

It only watches: everything but the opening of a session and two questions is refused
before it is sent. That guards against a mistake. It does not guard against a package
that has gone bad, which could **switch the station's sockets off**, and so could any
other program on the machine that knows how. So hang the server on one of the station's
USB-C ports and not on a socket: the library knows how to switch the sockets, and knows
of nothing for the ports.

As far as the library shows, anybody within some ten metres can open a session with the
station too, and could pass for it. A false figure is all they would get in here, and on
the front page. Nothing acts on one, and [nothing should](power.md#how-a-supervisor-would-use-it).

## installing

On Raspberry Pi OS, 64 bits, with Python 3.11 to 3.14, and with the server [set up as a
service](trying-it.md). **Have the machine on a wall plug until all of this works**: the
cure for a station that cannot be found is to switch it off and on. Do not update the
station's firmware first: newer firmware is said to refuse the way this version opens a
session. Close the app on the phone. On another Debian or Ubuntu, `sudo apt install bluez
python3-venv` first: a small one has neither.

1. **The files.** Copy the folder [`tools/battery`](../tools/battery) of this repository
   to the machine, and go into it. `bluetoothctl show` should say `Powered: yes`; if not,
   `sudo rfkill unblock bluetooth`.

2. **The user and the program.**

   ```sh
   sudo groupadd --system --force solarpds-battery
   sudo useradd --system -g solarpds-battery --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin solarpds-battery
   sudo usermod -aG bluetooth solarpds-battery
   sudo python3 -m venv /opt/solarpds-battery
   sudo env PIP_CONFIG_FILE=/dev/null /opt/solarpds-battery/bin/pip install \
        --require-hashes --only-binary :all: --no-deps -r requirements.txt
   sudo install -m 755 solarpds-battery.py /opt/solarpds-battery/
   sudo ln -sf /opt/solarpds-battery/solarpds-battery.py /usr/local/bin/solarpds-battery
   sudo install -m 644 solarpds-battery.service solarpds-power.socket solarpds-power@.service /etc/systemd/system/
   sudo systemctl daemon-reload
   ```

3. **Which station.** Always with `sudo unshare -n sudo -u solarpds-battery` in front:
   started as yourself, a dozen packages run with whatever you may do, and on a Raspberry
   Pi that is everything.

   ```sh
   sudo unshare -n sudo -u solarpds-battery solarpds-battery scan
   ```

   A line with an address and a name. If there is none, press the station's Bluetooth
   button until its light blinks, and run it again. A station on the Wi-Fi is off
   Bluetooth, as far as the library knows.

4. **Is it yours, and does it let the helper in?**

   ```sh
   sudo unshare -n sudo -u solarpds-battery solarpds-battery look F4:9D:8A:00:00:01 --model C300
   ```

   With the address from step 3. Within half a minute there is a line of figures, and
   another at each change. Hold them against the station's display: anyone can give a
   device its name. Ctrl+C ends it. If it says that the station "would not open a
   session", go by the first line of [the table](#what-to-look-for-on-a-real-station).

   Later, when the service runs, `sudo systemctl stop solarpds-battery` before a `scan` or a
   `look`. The station speaks to one at a time, and the two would take it from each other.

5. **Write it down.** `sudo install -m 644 solarpds-battery.conf /etc/`, and the address and
   the model go in there. For a panel on a USB-C port, `MORE=--sun power_in`: that is all
   that comes in, less what comes from the wall. A charger on another of those ports would
   count as sun.

6. **Start it.**

   ```sh
   sudo systemctl enable --now solarpds-power.socket solarpds-battery
   sudo -u solarpds solarpds power /var/lib/solarpds/store.db --capacity 288
   sudo -u solarpds solarpds owner /var/lib/solarpds/store.db alice.example.com
   ```

   The last but one says how much the battery holds, 288 Wh for a C300, once. The last
   names [the account that sees all of it](power.md#who-sees-them). After five minutes `sudo
   journalctl -u solarpds-battery` has "connected to the station" and "readings are
   taken", and `solarpds power` shows a reading.

`cat /sys/fs/cgroup/cgroup.controllers` should have `memory` in it. If it does not, the
limit on the helper's memory, `MemoryMax=`, does nothing.

**In public** paste neither the station's address, which there are maps of, nor what
`--debug` prints, which has its serial number and the key of the session.

## what to look for on a real station

In this order, with the machine on a wall plug up to the seventh. Write down the model
from the label and the firmware's version from the app, and what you saw at each step:
nobody has seen any of it yet.

| | do | what should be seen | if it is not |
| --- | --- | --- | --- |
| 1 | `look`, as in step 4 above | `connected to the station`, within half a minute, and a line of figures | "Would not open a session": run it again and press the station's Bluetooth button quickly several times. If that fails as well, the firmware is too new for this version, and no other step is worth trying. Until there is a newer helper, [something else](#something-else-than-an-anker) has to read, such as a plug between the wall and the station. "It is not found": the button until its light blinks, the app closed, a metre away |
| 2 | Watch the station while `look` runs. End it and start it again, five times | Nothing on it changes: the sockets, the 12 V, the light, the display, the timers | Stop here, [take the helper away](#afterwards), and say what changed in an [issue](https://github.com/atpota-to/solar-pds/issues). This is the most important one |
| 3 | Plug in a lamp, then the panel, then the station's own mains cable | Battery, in and out are those on the display. The panel moves `solar_power_in`. The mains move `ac_power_in`, and `power_in` by as much | The panel moves a `usb_c` figure and `power_in`: `MORE=--sun power_in`. Figures that fit nothing: another `--model` |
| 4 | Leave `look` running for ten minutes with a steady load | A line every two minutes at the latest, by itself | "Connected, but it says nothing": this station does not answer when it is asked. The helper connects anew each time, which it does not log again, and the hours will have gaps |
| 5 | Steps 5 and 6 above. After ten minutes `sudo systemctl kill -s KILL solarpds-battery` | The log has `connected to the station` again after five minutes or a little more | "It is not found", and goes on so: Linux still holds the old connection. `sudo systemctl restart bluetooth` lets it go |
| 6 | `sudo systemctl stop solarpds-battery` for a night, and `scan` in the morning | The station is still found | The button brings it back, or only switching it off and on does. If it is the latter, never leave the helper stopped for long, and keep in mind what else that switches off |
| 7 | Now the machine on a USB-C port of the station. `sudo reboot` | Connected again without a hand, and a reading after some seven minutes | `systemctl status solarpds-battery solarpds-power.socket` says which of the two is not there |
| 8 | The battery full while the panel is in the sun | What sun and draw say then: write it down | A sun of 0 W at noon would be the station's own way to say that it takes nothing. The hours then have too little sun, and nothing here can mend that |
| 9 | A day and a night | No gaps in the hours of the Power page. The battery falls by about what is drawn, and by what the station uses itself, which somebody measured as 2.3 W for a C300 | Much more draw than that at night, or much less: the station may cut its watts off. A meter in the USB-C line tells |

## afterwards

- The socket opens after the server and shuts with it, so an update or putting back a copy
  goes [as written](trying-it.md#keeping-it-running). A reading that falls into that time is
  refused, and its five minutes are missing from the hours. So it is after the machine was
  started, for as long as the server [waits for the
  clock](trying-it.md#the-program-its-user-and-the-clock). After going back to an older
  program that does not know `-`, stop the helper too: each reading would be refused.
- **To update the helper is to make it anew**: `sudo systemctl stop solarpds-battery`,
  `sudo rm -r /opt/solarpds-battery`, then step 2 from `python3 -m venv` on, and start it.
  Not `pip` a second time: Python runs what it finds in that folder before `pip` does
  anything, and it would do so as root. The same after a new Debian, which has another
  Python.
- **To take it away:**

  ```sh
  sudo systemctl disable --now solarpds-battery solarpds-power.socket
  sudo rm -r /opt/solarpds-battery /usr/local/bin/solarpds-battery /etc/solarpds-battery.conf \
       /etc/systemd/system/solarpds-battery.service \
       /etc/systemd/system/solarpds-power.socket /etc/systemd/system/solarpds-power@.service
  sudo userdel solarpds-battery
  sudo systemctl daemon-reload
  ```

  What was read stays in the store.

| the log says | |
| --- | --- |
| it is not found (off, too far, or the phone has it?) | it tries again every five minutes at the latest. If that goes on while the station's light blinks, `sudo systemctl restart bluetooth`: before version 5.88, BlueZ can get into a state in which it finds nothing until then |
| Bluetooth on this machine does not answer | `bluetoothd` is there, and hangs. `sudo systemctl restart bluetooth`. Nothing is handed over meanwhile |
| it is there, but would not open a session | the button, or firmware that is too new |
| connected, but it says nothing. … | it does not answer when asked: the wrong model, or one that does not. This is said once, however often it happens after that |
| reading refused: … | what `solarpds power` had against it, or that the socket is shut because the server is stopped, or has not started yet. `ConnectionResetError` is a command that did not run: `solarpds-power@.service` looks for it at `/usr/local/bin/solarpds`. If the store is on another disk, `solarpds-power@.service` needs the same [`ReadWritePaths=`](trying-it.md#keeping-it-running) as the server |
| a packet was not understood | once for each connection; `--debug` says more |

## something else than an Anker

Anything that can run a command can report, and one thing only: a reading says everything
at once, and what it leaves out counts as not known. `other/solarpds-reading` is a script
with two examples, an old laptop's own battery and a smart plug. Keep one, change it, and
try it:

```sh
sudo install -m 755 other/solarpds-reading /usr/local/bin/
sudo -u solarpds /usr/local/bin/solarpds-reading
```

Once that says nothing, have a timer run it:

```sh
sudo install -m 644 other/solarpds-reading.service other/solarpds-reading.timer /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now solarpds-reading.timer
```

`sudo journalctl -u solarpds-reading` has what it complains of. If it hangs, it is ended
after a minute. It runs as the user that has the keys of every account, so it is for lines
that you can read in full. Leave the quotes: without them what a plug answers would become
words of the command. If you put the line into a unit instead of a script, `date +%z` has
to be `date +%%z` there.

A script that leaves `--battery` out tells nobody how full it is, and the Power page does not
have it then either. The helper above always says it.

A plug does well for a small PC of 10 W or more. For a Raspberry Pi it is coarse: people
who measured theirs report that the figure wanders by 0.2 W and that the plug draws up to
0.5 W itself.

A program that needs packages belongs in a user of its own, in the group
`solarpds-battery`, whose members may write a line to `/run/solarpds-power.sock`. The
socket is there without the helper too:

```sh
sudo groupadd --system --force solarpds-battery
sudo install -m 644 solarpds-power.socket solarpds-power@.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now solarpds-power.socket
```

One line, such as `--battery 72 --draw 4.1 --for 300 --zone +0100`, and then the end of
what is written. No answer means that it was taken, and an answer says what was wrong. One
that comes less than a minute after the last is refused.

To take away the script and its timer, without the first line if there never was one:

```sh
sudo systemctl disable --now solarpds-reading.timer
sudo rm -f /usr/local/bin/solarpds-reading \
     /etc/systemd/system/solarpds-reading.service /etc/systemd/system/solarpds-reading.timer
sudo systemctl daemon-reload
```

And the socket, where the helper was never put in:

```sh
sudo systemctl disable --now solarpds-power.socket
sudo rm /etc/systemd/system/solarpds-power.socket /etc/systemd/system/solarpds-power@.service
sudo groupdel solarpds-battery
sudo systemctl daemon-reload
```

## other models

`MODEL=` in the settings. The C300 (and C300X), C800, C1000 and F2600 are asked when they
fall silent, and so is the C1000 of the second generation. The C300DC, the F2000 and the
F3800 are not known to answer, so a silent one is connected anew every five minutes. The
second C1000, the F2000 and the F3800 have no total for what comes in, and the helper does
not start for them with `--sun power_in`. The F2000 has none for what goes out either.

The library says of the F2000 and the F3800 that nobody has tried them with it, and of the
second C1000 that where its sun stands in what it tells is inferred and not confirmed. All
of this is from its source. The wrong model gives wrong figures, and perhaps no error.

## how it is checked

- [`tests/test_helper.py`](../tools/battery/tests/test_helper.py), beside the helper: the
  arithmetic, every method of every model that would change something on a station, 113
  calls, none of which was sent, the units by `systemd-analyze`, the script for others,
  and the helper itself against a stand-in for a C300X and for Linux's Bluetooth: gone and
  back, silent, one that hangs up at the opening, Bluetooth that hangs, packets that make
  no sense, killed and stopped.
- **All of it together, on 26 December 2026**, on x86-64: a fresh Ubuntu 24.04 in namespaces
  of its own, with systemd 255, Python 3.12, the D-Bus rules of BlueZ, and the stand-in as
  its Bluetooth. Every block of commands on this page was run there, with the packages from
  pypi.org. Then the server, the socket and the helper ran for 66 minutes, into a second
  and a third hour of the clock. Meanwhile the connection was broken, the station was gone
  for 200 seconds, the server was started again and the helper was killed. The hours in the
  store came to 42.81 Wh of sun and 7.02 Wh drawn, in 3,135 seconds. The stand-in had been
  told 42.75 and 7.01, in the 3,126 that somebody listened. An update by the lines of the
  guide and going back from it left whole stores, a reading that was due while the server
  was stopped changed nothing, and after the plug was pulled all of it came back by itself.
  That machine cannot hold a program to a limit of memory, so `MemoryMax=` was not tried.
- **Again on the same day**, after some things were mended, in a machine like that one with
  the packages copied into it: every block of commands above but the line with `pip`; a
  clock that was set 25 seconds after the start, for which the server, the socket, the
  timer and the helper waited; Bluetooth that hung, when nothing more was handed over, the
  log said why, and to stop the helper took ten seconds; three readings that were refused,
  which left nothing in systemd's log; a script that hung; and another time zone, set while
  the helper ran. The 66 minutes were not run again.
- **Python 3.14, on 27 December 2026**: the packages go in and the tests of the helper
  pass. It was not started there as a service.
- The packages are pinned by hash in
  [`requirements.txt`](../tools/battery/requirements.txt), and none was younger than 30
  days when it was. [`pins.py`](../tools/battery/pins.py) makes that file.

The library is [SolixBLE](https://github.com/flip-dots/SolixBLE) 3.9.0 by Harvey Lelliott,
under the MIT licence. It is not in this repository, but its recording of a C300X is, in
the stand-in.
