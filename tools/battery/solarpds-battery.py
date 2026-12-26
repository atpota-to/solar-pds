#!/opt/solarpds-battery/bin/python -I
"""Reads an Anker SOLIX power station over Bluetooth and hands Solar PDS a reading.

It only watches. It keeps one connection open, averages what the station says,
and every five minutes hands over one line such as

    --battery 72 --sun 7.7 --draw 4.1 --for 300 --zone +0100

which `solarpds power <store> -` reads from its standard input. With `--to` the
line goes to a socket, where a unit of systemd runs that command as the user
that has the store (solarpds-power.socket); without it, to the screen.

What it does not know it does not say. While the station is out of reach nothing
is handed over, and the last reading grows old on the page, as it should.

    solarpds-battery scan                      which stations are near
    solarpds-battery look  ADDRESS --model C300    every figure as it comes
    solarpds-battery watch ADDRESS --model C300    a reading every five minutes

Needs SolixBLE 3.9.0 (MIT) and what it brings: requirements.txt has each by its
hash. docs/battery.md in the repository has the steps, and what nobody has tried.
"""

import argparse
import asyncio
import contextlib
import logging
import re
import signal
import sys
import time

import SolixBLE
import SolixBLE.device
from bleak import BleakClient, BleakError, BleakScanner
from bleak_retry_connector import close_stale_connections_by_address

log = logging.getLogger("solarpds-battery")

MODELS = ("C300", "C300DC", "C800", "C1000", "C1000G2", "F2000", "F2600", "F3800")
# As much as `solarpds power` takes. It keeps out 65535, which is a station's -1.
MOST_WATTS = 10_000
# Seconds before the next try, after one, two, three and more that failed.
WAITS = (5, 15, 60, 300)


# ── Only watching ───────────────────────────────────────────────────────────
#
# The library can also switch the sockets, the display and the light. Whatever
# it sends goes through the one method below, and nothing leaves but the opening
# of a session and the two questions "how are you".

OPENING, SESSION = "030001", "03000f"
MAY_SEND = {OPENING + part for part in ("0001", "0003", "0029", "0005", "0021", "4022")}
MAY_SEND |= {SESSION + "4040", SESSION + "4100"}


class WatchOnly(BleakClient):
    """A Bluetooth connection that lets nothing through that changes a station.

    It guards against a mistake. A package in here that has gone bad could go round
    it, and so could any other program of this machine: BlueZ asks nobody.
    """

    async def write_gatt_char(self, char_specifier, data, response=None):
        # ff09, two bytes of length, three that say of what kind, two which command.
        frame = bytes(data).hex()
        if not (frame.startswith("ff09") and frame[8:18] in MAY_SEND):
            raise PermissionError(f"not sent, for it is no question: {frame[8:18]}")
        await super().write_gatt_char(char_specifier, data, response)

    async def write_gatt_descriptor(self, desc_specifier, data):
        raise PermissionError("not sent: nothing here writes to a descriptor")


SolixBLE.device.BleakClient = WatchOnly
# And connecting again is for `Watch.station` to do: the library's own way is
# every three seconds for ever, with a page of log each time.
SolixBLE.device.RECONNECT_ATTEMPTS_MAX = 0


# ── The arithmetic ──────────────────────────────────────────────────────────


class Means:
    """Means over time of figures that are told now and then, at uneven times.

    A figure holds from the moment it was told until the next is told, and up to now
    while the connection stands, since a station tells what changes. But it holds for no
    more than `holds` seconds without another word, whatever the reason. What came after
    the last word before a connection was lost is left out, and never guessed.
    """

    def __init__(self, holds):
        self.holds = holds
        self.sums = {}
        self.last = None

    def heard(self, now, figures):
        self.count(now)
        self.last = (now, now + self.holds, figures)

    def count(self, now):
        """Adds what was told last, from where it was added up to until now."""
        if self.last:
            since, until, held = self.last
            more = min(now, until) - since
            for name, value in held.items():
                if value is not None:
                    total, seconds = self.sums.get(name, (0.0, 0.0))
                    self.sums[name] = (total + value * more, seconds + more)
            self.last = (now, until, held) if now < until else None

    def lost(self):
        """The connection is gone: what was told last holds no longer."""
        self.last = None

    def take(self, now):
        """Each mean with the seconds that it covers, up to now, and starts again."""
        self.count(now)
        means = {n: (total / s, s) for n, (total, s) in self.sums.items() if s > 0}
        self.sums = {}
        return means


def figure(station, name, most, least=0):
    """One figure, or None: missing, -1 (the library's word for unknown), absurd."""
    try:
        value = getattr(station, name)
    except Exception:  # KeyError, ValueError, AttributeError: all mean "not known"
        return None
    known = isinstance(value, (int, float)) and least <= value <= most
    return value if known else None


def panel(station, name):
    """What the panel gives, or None. One on a USB-C port has no figure for itself, only the
    one for all that comes in. What comes from the wall is taken off that: it is no sun."""
    watts = figure(station, name, MOST_WATTS)
    if name == "power_in" and watts is not None and hasattr(type(station), "ac_power_in"):
        wall = figure(station, "ac_power_in", MOST_WATTS)
        watts = None if wall is None else max(0, watts - wall)
    return watts


def zone_now():
    """How far the clock on the wall is from UTC. Without the first line it would be what it
    was when this program started, whatever somebody has set since."""
    time.tzset()
    return time.strftime("%z")


def reading(battery, means, zone):
    """The line that is handed over, or None if there is nothing to say."""
    words = [] if battery is None else [f"--battery {round(battery)}"]
    words += [f"--{name} {mean:.1f}" for name, (mean, _) in means.items()]
    if means:
        # Never more time than every mean in the line was seen for; an hour is the most taken.
        seconds = min(seconds for _, seconds in means.values())
        words.append(f"--for {min(seconds, 3600):.0f}")
    return " ".join([*words, f"--zone {zone}"]) if words else None


# ── Watching ────────────────────────────────────────────────────────────────


class Watch:
    def __init__(self, options):
        self.address = options.address
        self.model = getattr(SolixBLE, options.model)
        self.question = "4100" if options.model == "C1000G2" else "4040"
        if self.question == "4040" and not hasattr(self.model, "get_status_update"):
            self.question = None  # no question is known that this model answers
        self.sun = options.sun
        self.show = options.command == "look"
        self.to = getattr(options, "to", None)
        self.every = options.every
        # The library calls at every change. Between, at 300 s: look every 30 s, ask after
        # 60 s of silence, give up after 120 s, or 300 s if there is no question.
        self.tick = min(30, options.every / 10)
        self.quiet = options.every / 5
        self.patience = 2 * self.quiet if self.question else options.every
        self.failed = 0
        self.battery = None
        self.means = Means(self.patience + self.tick)
        self.said = {}

    def say(self, about, text):
        """Logs what is new, and not the same again at every try."""
        if self.said.get(about) != text:
            self.said[about] = text
            log.info(text)

    async def station(self):
        """One connection after the other, for ever."""
        while True:
            try:
                await self.visit()
            except TimeoutError:
                self.say("station", "no word from the station: "
                                    "Bluetooth on this machine does not answer")
            except Exception as e:
                self.say("station", f"no word from the station: {short(str(e)) or repr(e)}")
            wait = WAITS[min(self.failed, len(WAITS) - 1)]
            self.failed += 1  # and none again once a connection has held: see `look`
            await asyncio.sleep(wait)

    async def visit(self):
        """Finds the station, connects, and listens. Ends by raising why it ended, or by
        returning if the station said nothing.

        bluetoothd can be there and answer nothing. Where the library has no limit of its
        own it would then wait for ever, so there is one here round each thing asked of it.
        """
        # BlueZ keeps the connection of a program that was killed, and a station
        # that is connected cannot be found.
        await close_stale_connections_by_address(self.address)
        async with asyncio.timeout(60):
            found = await BleakScanner.find_device_by_address(self.address, timeout=20)
        if found is None:
            raise ConnectionError("it is not found (off, too far, or the phone has it?)")
        station = self.model(found)
        # The answer to 4040 comes in the same form as what it tells by itself.
        station._TELEMETRY_COMMANDS = (*station._TELEMETRY_COMMANDS, "c840")
        seen, opened, heard = None, None, None

        def look():
            """Called at every change, and now and then for what came unchanged."""
            nonlocal seen, heard
            if station.last_update == seen:
                return
            seen, heard = station.last_update, time.monotonic()
            if opened and heard - opened > self.quiet:
                self.failed = 0
            self.battery = figure(station, "battery_percentage", 100)
            draw = figure(station, "power_out", MOST_WATTS)
            self.means.heard(heard, {"sun": panel(station, self.sun), "draw": draw})
            if self.show:
                show(station)

        station.add_callback(look)
        try:
            async with asyncio.timeout(240):  # its own limits, where it has any, come to less
                with contextlib.suppress(BleakError):  # it hung up in the middle
                    await station.connect(max_attempts=2)
            if not station.negotiated:
                raise ConnectionError("it is there, but would not open a session")
            if not isinstance(station._client, WatchOnly):
                raise SystemExit("SolixBLE has changed: this is not a watch-only connection")
            self.say("station", "connected to the station")
            self.said.pop("packet", None)
            opened = heard = time.monotonic()
            asked = 0
            while station.negotiated:
                look()
                silence = time.monotonic() - heard
                if silence > self.patience:
                    # Under a name of its own, so that it is logged once: with a station that
                    # never answers this comes every few minutes, all night.
                    self.say("silence", "connected, but it says nothing. It is tried again, "
                                        "now and each time that this happens")
                    return
                # Asked at first, so that the first figures do not wait for a change, and
                # after a minute of silence.
                silent = heard == opened or silence > self.quiet
                if silent and asked < heard and self.question:
                    asked = time.monotonic()
                    async with asyncio.timeout(self.quiet):
                        await station._send_command(
                            bytes.fromhex(self.question), bytes.fromhex("a10121")
                        )
                await asyncio.sleep(self.tick)
            raise ConnectionError("the connection is gone")
        finally:
            self.means.lost()
            with contextlib.suppress(Exception):
                async with asyncio.timeout(10):  # systemd gives 20 s to stop in
                    await station.disconnect()

    async def report(self):
        """One reading every five minutes, of what was heard in them."""
        due = time.monotonic()
        while True:
            due += self.every
            await asyncio.sleep(due - time.monotonic())
            means = self.means.take(time.monotonic())
            line = reading(self.battery, means, zone_now())
            if not self.means.last:  # nothing is known any more, and this was from before
                self.battery = None
            if line:
                await self.hand_over(line)

    async def hand_over(self, line):
        if not self.to:
            print(line, flush=True)
            return
        try:
            async with asyncio.timeout(60):
                answers, door = await asyncio.open_unix_connection(self.to)
                with contextlib.closing(door):
                    door.write(line.encode() + b"\n")
                    door.write_eof()
                    # The command says nothing if all is well. Read to the end, since what
                    # it says may come in pieces.
                    answer = (await answers.read()).decode(errors="replace").strip()
        except (OSError, TimeoutError) as e:
            answer = repr(e)
        refused = f"reading refused: {short(answer)}"
        self.say("door", refused if answer else "readings are taken")


def short(text, most=200):
    """On one line, and only what can be printed: some of it is for strangers to choose."""
    return "".join(c if c.isprintable() else "?" for c in " ".join(text.split()))[:most]


def show(station):
    """Every figure on one line, to hold against the station's own display."""
    names = [n for n in dir(type(station)) if n.startswith(("usb_", "ac_", "dc_", "solar_"))]
    names = [n for n in names if n.endswith(("_power", "power_in", "power_out"))]
    names = ["battery_percentage", "temperature", "power_in", "power_out", *names]
    figures = {n: figure(station, n, MOST_WATTS, least=-50) for n in names}
    told = " ".join(f"{n}={'?' if v is None else v}" for n, v in figures.items())
    print(time.strftime("%H:%M:%S"), told, flush=True)


async def scan():
    print("Looking for ten seconds …", flush=True)
    found = await SolixBLE.discover_devices(timeout=10)
    for device in found:
        print(f"{device.address}  {short(device.name or '', 60)}")
    if found:
        print("Anyone can give a device such a name: `look` at it, and compare with the display.")
    else:
        print("Nothing found. Is the station on, near, its Bluetooth light blinking, the app on")
        print("the phone closed, and the service stopped (sudo systemctl stop solarpds-battery)?")
        print("It speaks to one at a time.")
    return 0 if found else 1


async def watch(options):
    me = asyncio.current_task()
    loop = asyncio.get_running_loop()
    for number in (signal.SIGTERM, signal.SIGINT):
        loop.add_signal_handler(number, me.cancel)
    w = Watch(options)

    def not_understood(_, what):
        """A packet that the library cannot read ends in a task nobody waits for."""
        # The same words each time, so that they are logged once for each connection: what
        # is in the packet is for whoever sends it to choose.
        w.say("packet", "a packet was not understood; --debug says more")
        logging.getLogger("SolixBLE").debug("%s: %r", what["message"], what.get("exception"))

    loop.set_exception_handler(not_understood)
    try:
        async with asyncio.TaskGroup() as tasks:
            tasks.create_task(w.station())
            if not w.show:
                tasks.create_task(w.report())
    except asyncio.CancelledError:
        log.info("stopped; the station is let go")
    return 0


def address(text):
    if not re.fullmatch(r"([0-9A-Fa-f]{2}:){5}[0-9A-Fa-f]{2}", text):
        raise argparse.ArgumentTypeError("an address looks like F4:9D:8A:00:00:00")
    return text.upper()


def main():
    parser = argparse.ArgumentParser(prog="solarpds-battery", description=__doc__.split("\n")[0])
    parser.add_argument("--debug", action="store_true", help="log all that the library says")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("scan", help="which stations are near")
    for name, does in (("look", "every figure as it comes"), ("watch", "hand over readings")):
        c = commands.add_parser(name, help=does)
        c.add_argument("address", type=address)
        c.add_argument("--model", choices=MODELS, required=True)
        c.add_argument("--sun", choices=("solar_power_in", "power_in"), default="solar_power_in",
                       help="which figure is the sun: power_in for a panel on a USB-C port, "
                       "which is all that comes in but for the mains")
        c.add_argument("--every", type=float, default=300, help="seconds between readings")
        if name == "watch":
            c.add_argument("--to", metavar="SOCKET", help="where readings go; else the screen")
    options = parser.parse_args()
    if options.command != "scan" and not hasattr(getattr(SolixBLE, options.model), options.sun):
        parser.error(f"the library has no {options.sun} for the {options.model}")
    logging.basicConfig(format="%(message)s", level=logging.INFO)
    # The library logs a page at every failed try, and at debug the station's
    # serial number and the key of the session.
    for name in ("SolixBLE", "bleak", "bleak_retry_connector"):
        logging.getLogger(name).setLevel(logging.DEBUG if options.debug else logging.CRITICAL)
    return asyncio.run(scan() if options.command == "scan" else watch(options))


if __name__ == "__main__":
    sys.exit(main())
