#!/usr/bin/env python3
"""Tests of solarpds-battery.py. Run with a Python that has requirements.txt:

    python3 -m venv <folder>
    <folder>/bin/pip install --require-hashes --only-binary :all: --no-deps -r requirements.txt
    <folder>/bin/python -I tests/test_helper.py

It takes four minutes. The second half runs the program itself against a stand-in for
the station and for Linux's Bluetooth (standin.py) on a D-Bus of its own; it needs
dbus-daemon. Nothing here speaks to the machine's own Bluetooth, or to the internet.
"""

import asyncio
import contextlib
import http.server
import importlib.util
import inspect
import io
import json
import os
import pathlib
import queue
import re
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
PROGRAM = HERE.parent / "solarpds-battery.py"
spec = importlib.util.spec_from_file_location("helper", PROGRAM)
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)

import SolixBLE  # noqa: E402
from bleak import BleakClient, BLEDevice  # noqa: E402

FOUND = BLEDevice("F4:9D:8A:00:00:01", "SOLIX C300X", {"path": "/x", "props": {}})


class Arithmetic(unittest.TestCase):
    def test_a_figure_holds_until_the_next(self):
        m = helper.Means(holds=150)
        m.heard(0, {"draw": 4})
        m.heard(10, {"draw": 10})  # 4 W for 10 s
        m.heard(12, {"draw": 4})  # 10 W for 2 s
        m.heard(20, {"draw": 4})  # 4 W for 8 s
        mean, seconds = m.take(20)["draw"]
        self.assertAlmostEqual(mean, (40 + 20 + 32) / 20)
        self.assertEqual(seconds, 20)

    def test_every_second_is_in_one_reading_and_in_no_other(self):
        """`solarpds power` counts none that the reading before spoke for."""
        m = helper.Means(holds=150)
        m.heard(0, {"draw": 5})
        m.heard(60, {"draw": 7})
        self.assertEqual(m.take(100), {"draw": ((300 + 280) / 100, 100)})
        self.assertEqual(m.take(100), {})
        m.heard(110, {"draw": 9})
        self.assertEqual(m.take(120), {"draw": (8, 20)})
        self.assertEqual(m.take(150), {"draw": (9, 30)})

    def test_a_gap_is_left_out(self):
        m = helper.Means(holds=150)
        m.heard(0, {"sun": 50})
        m.heard(10, {"sun": 50})
        m.lost()
        m.heard(1000, {"sun": 0})
        m.heard(1010, {"sun": 0})
        m.lost()
        self.assertEqual(m.take(1020), {"sun": (25, 20)})
        self.assertEqual(m.take(1300), {})

    def test_a_figure_that_no_word_comes_after_does_not_hold_for_ever(self):
        """Whatever it is that hangs: what nobody has said for so long nobody knows."""
        m = helper.Means(holds=150)
        m.heard(0, {"draw": 5})
        self.assertEqual(m.take(100), {"draw": (5, 100)})
        self.assertEqual(m.take(400), {"draw": (5, 50)})
        self.assertIsNone(m.last)
        self.assertEqual(m.take(700), {})
        m.heard(700, {"draw": 5})
        m.heard(1000, {"draw": 9})
        self.assertEqual(m.take(1010), {"draw": ((5 * 150 + 9 * 10) / 160, 160)})

    def test_what_is_not_known_is_left_out_of_its_own_mean_only(self):
        m = helper.Means(holds=150)
        m.heard(0, {"sun": None, "draw": 4})
        m.heard(10, {"sun": 8, "draw": 4})
        m.heard(20, {"sun": 8, "draw": 4})
        self.assertEqual(m.take(20), {"sun": (8, 10), "draw": (4, 20)})

    def test_the_line(self):
        self.assertEqual(
            helper.reading(72, {"sun": (7.66, 288.4), "draw": (4.12, 288.4)}, "+0100"),
            "--battery 72 --sun 7.7 --draw 4.1 --for 288 --zone +0100",
        )
        self.assertEqual(helper.reading(72, {}, "-0330"), "--battery 72 --zone -0330")
        self.assertEqual(helper.reading(0, {}, "+0000"), "--battery 0 --zone +0000")
        self.assertIsNone(helper.reading(None, {}, "+0000"))

    def test_the_words_are_none_that_a_shell_would_read_otherwise(self):
        line = helper.reading(100, {n: (9999.96, 1e6) for n in ("sun", "draw")}, "+1245")
        self.assertRegex(line, r"\A[a-z0-9. +-]+\Z")
        self.assertIn("--for 3600 ", line)
        self.assertLess(len(line), 200)  # `power -` takes 500 bytes

    def test_the_zone_is_that_of_now_and_not_of_the_start(self):
        """Somebody may set it while this runs. The C library looks again only if it is told to."""
        self.addCleanup(time.tzset)
        for name, wanted in (("UTC0", "+0000"), ("IST-5:30", "+0530"), ("NST3:30", "-0330")):
            with mock.patch.dict(os.environ, TZ=name):
                self.assertEqual(helper.zone_now(), wanted)


class Units(unittest.TestCase):
    maxDiff = None

    """The files for systemd, those for others and the server's own among them."""

    @unittest.skipUnless(shutil.which("systemd-analyze"), "needs systemd-analyze")
    def test_systemd_has_nothing_to_say(self):
        folders = HERE.parent, HERE.parent / "other", HERE.parents[2] / "deploy"
        files = [f for d in folders for f in d.iterdir() if f.suffix in (".service", ".socket", ".timer")]
        self.assertEqual(len(files), 6, files)
        with tempfile.TemporaryDirectory() as d:
            units = pathlib.Path(d, "etc/systemd/system")
            units.mkdir(parents=True)
            (units / "sysinit.target").write_text("[Unit]\nDescription=What every service comes after\n")
            for f in files:
                shutil.copy(f, units)
                # systemd looks whether what is to run is there.
                for program in re.findall(r"(?m)^ExecStart=-?(\S+)", f.read_text()):
                    program = pathlib.Path(d, program.lstrip("/"))
                    program.parent.mkdir(parents=True, exist_ok=True)
                    program.touch(0o755)
            check = ["systemd-analyze", "verify", f"--root={d}", "--man=no"]
            run = subprocess.run([*check, *(f.name for f in files)], capture_output=True, text=True)
        self.assertEqual((run.returncode, run.stdout, run.stderr), (0, "", ""))

    def test_nothing_reads_while_the_server_is_stopped(self):
        """It is stopped to copy the store. What writes a reading comes and goes with it."""
        for name in ("solarpds-power.socket", "other/solarpds-reading.timer"):
            unit = (HERE.parent / name).read_text()
            self.assertIn("\nPartOf=solarpds.service\n", unit, name)
            self.assertIn("\nWantedBy=solarpds.service\n", unit, name)
        for name in ("solarpds-power@.service", "other/solarpds-reading.service"):
            self.assertIn("\nPartOf=solarpds.service\n", (HERE.parent / name).read_text(), name)
        # And to start the helper does not open the door again.
        helper = (HERE.parent / "solarpds-battery.service").read_text()
        for word in ("Requires", "Wants", "BindsTo", "Upholds"):
            self.assertNotRegex(helper, rf"(?m)^{word}=.*solarpds-power")

    def test_a_reading_by_a_clock_that_is_not_set_is_not_taken(self):
        """The server waits for the clock where something is told to. What takes readings waits
        for the server, and so for the clock too."""
        for name in ("solarpds-power.socket", "other/solarpds-reading.timer"):
            unit = (HERE.parent / name).read_text()
            self.assertRegex(unit, r"(?m)^After=solarpds\.service$", name)

    def test_what_a_script_complains_of_is_not_thrown_away(self):
        """Without a word on it, errors go where the rest goes, which is nowhere."""
        unit = (HERE.parent / "other/solarpds-reading.service").read_text()
        self.assertIn("\nStandardOutput=null\nStandardError=journal\n", unit)
        # A service that is run once has no limit of its own.
        self.assertRegex(unit, r"(?m)^TimeoutStartSec=\d+$")

    def test_the_settings_name_every_model(self):
        said = (HERE.parent / "solarpds-battery.conf").read_text()
        for model in helper.MODELS:
            self.assertRegex(said, rf"\b{model}\b")


class Others(unittest.TestCase):
    """The script for whoever has something else, with a `solarpds` that says what it was given."""

    def run_it(self, change):
        with tempfile.TemporaryDirectory() as d:
            script, tool = pathlib.Path(d, "reading"), pathlib.Path(d, "solarpds")
            script.write_text(change((HERE.parent / "other/solarpds-reading").read_text()))
            tool.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
            tool.chmod(0o755)
            env = {"PATH": f"{d}:/usr/bin:/bin"}
            run = subprocess.run(["/bin/sh", script], env=env, capture_output=True, text=True)
        given = run.stdout.split("\n")[:-1]
        self.assertEqual(given[:3], ["power", "/var/lib/solarpds/store.db", "--zone"], run)
        self.assertRegex(given[3], r"\A[+-]\d{4}\Z")
        return given[4:]

    def test_the_battery_of_a_laptop(self):
        with tempfile.NamedTemporaryFile("w+") as f:
            here = lambda s: s.replace("/sys/class/power_supply/BAT0/capacity", f.name)
            for text, wanted in (("72\n", "72"), ("", ""), ("72 thrifty\n", "72 thrifty")):
                f.seek(0), f.truncate(), f.write(text), f.flush()
                self.assertEqual(self.run_it(here), ["--battery", wanted])

    def test_a_plug(self):
        # As the maker's pages show the answer.
        told = b'{"id":0, "source":"init", "output":true, "apower":4.7, "voltage":229.8, "current":0.052, "aenergy":{"total":11.679,"by_minute":[0.0,0.0,0.0],"minute_ts":1798290000},"temperature":{"tC":38.2, "tF":100.8}}'
        asked = []

        class Plug(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                asked.append(self.path)
                self.send_response(200)
                self.end_headers()
                self.wfile.write(told)

            def log_message(self, *_):
                pass

        plug = http.server.HTTPServer(("127.0.0.1", 0), Plug)
        threading.Thread(target=plug.serve_forever, daemon=True).start()
        self.addCleanup(plug.server_close)
        self.addCleanup(plug.shutdown)

        def second(text):
            head, tail = text.split("\n# An old laptop")
            tail = tail.split("later.\n")[1].replace("#exec", "exec").replace("#\t", "\t")
            return head + "\n" + tail.replace("192.168.1.50", f"127.0.0.1:{plug.server_port}")

        self.assertEqual(self.run_it(second), ["--draw", "4.7"])
        self.assertEqual(asked, ["/rpc/Switch.GetStatus?id=0"])
        told = b"Not Found"
        self.assertEqual(self.run_it(second), ["--draw", ""])


class Scan(unittest.TestCase):
    def scan(self, *names):
        found = [mock.Mock(address="F4:9D:8A:00:00:01", **{"name": None}) for _ in names]
        for device, name in zip(found, names):
            device.name = name
        with mock.patch.object(SolixBLE, "discover_devices", mock.AsyncMock(return_value=found)):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                status = asyncio.run(helper.scan())
        return status, out.getvalue()

    def test_a_name_with_something_in_it(self):
        status, text = self.scan("SOLIX C300X", "\x1b[1A\x1b[2Kmine\r\n\u202e", None, "W" * 300)
        self.assertEqual(status, 0)
        self.assertEqual([c for c in text if not c.isprintable() and c != "\n"], [])
        self.assertIn("F4:9D:8A:00:00:01  ?[1A?[2Kmine ?\n", text)
        self.assertLess(max(map(len, text.split("\n"))), 90)
        self.assertIn("compare with the display", text)

    def test_none(self):
        status, text = self.scan()
        self.assertEqual(status, 1)
        self.assertIn("sudo systemctl stop solarpds-battery", text)


class Figures(unittest.TestCase):
    def station(self, **data):
        s = SolixBLE.C300(FOUND)
        s._data = {k: bytes.fromhex(v) for k, v in data.items()} or None
        return s

    def test_nothing_heard_is_minus_one_and_not_known(self):
        s = self.station()
        self.assertEqual(s.battery_percentage, -1)
        self.assertIsNone(helper.figure(s, "battery_percentage", 100))

    def test_missing_absurd_and_minus_one_on_the_wire(self):
        s = self.station(ae="02ffff", bb="0165")
        self.assertIsNone(helper.figure(s, "power_out", helper.MOST_WATTS))  # 65535
        self.assertIsNone(helper.figure(s, "battery_percentage", 100))  # 101
        self.assertIsNone(helper.figure(s, "solar_power_in", helper.MOST_WATTS))  # no such field
        self.assertIsNone(helper.figure(s, "no_such_thing", 1))

    def test_below_freezing(self):
        s = self.station(b9="01ff")
        self.assertEqual(helper.figure(s, "temperature", 100, least=-50), -1)

    def test_nought_is_a_figure(self):
        s = self.station(ae="020000", bb="0100")
        self.assertEqual(helper.figure(s, "power_out", helper.MOST_WATTS), 0)
        self.assertEqual(helper.figure(s, "battery_percentage", 100), 0)

    def test_what_comes_from_the_wall_is_no_sun(self):
        """For a panel on a USB-C port all that comes in is taken, less what the mains give."""
        # As the library's own recordings have them: on the mains (403 W), and on USB-C (29 W).
        for data, sun in ((dict(a5="029301", ac="020000", ad="029301"), 0),
                          (dict(a5="020000", ac="020000", ad="021d00"), 29),
                          (dict(a5="029301", ac="020000", ad="02b001"), 29),
                          (dict(a5="029301", ac="020000", ad="029001"), 0),
                          (dict(a5="02ffff", ac="020000", ad="021d00"), None),
                          (dict(ac="020000", ad="021d00"), None),
                          (dict(a5="020000", ac="020000"), None)):
            self.assertEqual(helper.panel(self.station(**data), "power_in"), sun, data)
        self.assertEqual(helper.panel(self.station(a5="029301", ac="020700", ad="029a01"),
                                      "solar_power_in"), 7)
        # The one without a mains input has no figure for it either.
        s = SolixBLE.C300DC(FOUND)
        with mock.patch.object(SolixBLE.C300DC, "power_in", 29):
            self.assertEqual(helper.panel(s, "power_in"), 29)

    def test_every_model_named_is_there_with_battery_and_sun(self):
        for name in helper.MODELS:
            for wanted in ("battery_percentage", "solar_power_in"):
                self.assertIsInstance(getattr(getattr(SolixBLE, name), wanted), property)
        without = [n for n in helper.MODELS if not hasattr(getattr(SolixBLE, n), "power_out")]
        self.assertEqual(without, ["F2000"])
        # docs/battery.md, "other models", goes by these.
        without = [n for n in helper.MODELS if not hasattr(getattr(SolixBLE, n), "power_in")]
        self.assertEqual(without, ["C1000G2", "F2000", "F3800"])
        without = [n for n in helper.MODELS if not hasattr(getattr(SolixBLE, n), "ac_power_in")]
        self.assertEqual(without, ["C300DC"])
        without = [n for n in helper.MODELS if not hasattr(getattr(SolixBLE, n), "get_status_update")]
        self.assertEqual(without, ["C300DC", "C1000G2", "F2000", "F3800"])


class OnlyWatching(unittest.IsolatedAsyncioTestCase):
    """Every method of every model that is not known to be a question is refused."""

    HARMLESS = {"connect", "disconnect", "get_status_update"}

    async def asyncSetUp(self):
        self.sent = []

        async def write(_, where, data, response=None):
            self.sent.append(bytes(data))

        for patch in (
            mock.patch.object(BleakClient, "write_gatt_char", write),
            mock.patch.object(BleakClient, "is_connected", True),
        ):
            patch.start()
            self.addCleanup(patch.stop)

    def station(self, model):
        s = model(FOUND)
        s._client = helper.WatchOnly(FOUND)
        s._shared_secret = bytes(range(32))
        s._negotiation_timestamp = time.time()
        return s

    def test_the_library_has_the_watching_client(self):
        self.assertIs(SolixBLE.device.BleakClient, helper.WatchOnly)
        # And the library makes its connection in one place, and writes to no other.
        files = [*pathlib.Path(SolixBLE.__file__).parent.rglob("*.py")]
        makes = re.compile(r"BleakClient\(|establish_connection\(")
        self.assertEqual([p.name for p in files if makes.search(p.read_text())], ["device.py"])
        writes = {w for p in files for w in re.findall(r"\S*write_gatt_\w+", p.read_text())}
        self.assertEqual(writes, {"self._client.write_gatt_char"})

    async def test_nothing_that_changes_a_station_is_sent(self):
        tried = 0
        for name in helper.MODELS:
            model = getattr(SolixBLE, name)
            for method, does in inspect.getmembers(model, inspect.iscoroutinefunction):
                if method.startswith("_") or method in self.HARMLESS:
                    continue
                for given in self.arguments(does):
                    s = self.station(model)
                    try:
                        await getattr(s, method)(*given)
                    except ValueError:  # the library itself knows better
                        continue
                    except PermissionError:
                        tried += 1
                    else:
                        self.fail(f"{name}.{method}{given} was sent")
        self.assertEqual(self.sent, [])
        self.assertGreater(tried, 50)
        print(f"\n  refused: {tried} calls that would have changed a station", file=sys.stderr)

    def arguments(self, does):
        """Something fitting for each argument: every value of an enum, a few numbers."""
        needed = [p for p in inspect.signature(does).parameters.values() if p.name != "self"]
        if not needed:
            return [()]
        self.assertEqual(len(needed), 1, does)
        kind = needed[0].annotation
        if inspect.isclass(kind) and hasattr(kind, "__members__"):
            return [(v,) for v in kind if v.value != -1]
        return [(v,) for v in (200, 300, 1000)]

    async def test_the_question_is_sent(self):
        s = self.station(SolixBLE.C300)
        await s._send_command(bytes.fromhex("4040"), bytes.fromhex("a10121"))
        await self.station(SolixBLE.C1000G2)._post_connect()
        self.assertEqual([p[4:9].hex() for p in self.sent], ["03000f4040", "03000f4100"])

    async def test_nor_anything_else(self):
        c = helper.WatchOnly(FOUND)
        for frame in ("", "ff09", "00", "ff090b0003000f404a00", "ff090b000300014040", "0803000f4040"):
            with self.assertRaises(PermissionError, msg=frame):
                await c.write_gatt_char("x", bytes.fromhex(frame))
        with self.assertRaises(PermissionError):
            await c.write_gatt_descriptor(1, b"\1\0")
        self.assertEqual(self.sent, [])


class Lines:
    """The lines that a stream gives, as they come, with a wait that ends."""

    def __init__(self, stream, made=lambda line: line):
        self.all, self.new = [], queue.Queue()

        def read():
            for line in stream:
                self.all.append(made(line.rstrip("\n")))
                self.new.put(self.all[-1])

        threading.Thread(target=read, daemon=True).start()

    def wait(self, test, seconds=40):
        until = time.monotonic() + seconds
        while True:
            try:
                line = self.new.get(timeout=max(0.01, until - time.monotonic()))
            except queue.Empty:
                raise AssertionError(f"not within {seconds} s; so far: {self.all[-12:]}") from None
            if test(line):
                return line

    def forget(self):
        with contextlib.suppress(queue.Empty):
            while True:
                self.new.get_nowait()


class Door:
    """Stands for solarpds-power.socket: takes a line, answers what it is told to. With None to
    answer it is as if the command could not be run: nobody reads the line."""

    def __init__(self, path):
        self.path, self.answer = str(path), b""
        self.taken = queue.Queue()
        self.server = socket.socket(socket.AF_UNIX)
        self.server.bind(self.path)
        self.server.listen()
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                c, _ = self.server.accept()
            except OSError:
                return
            with c:
                if self.answer is None:
                    select.select([c], [], [], 10)
                    continue
                line = c.makefile().read()
                self.taken.put((time.monotonic(), line))
                with contextlib.suppress(OSError):
                    for piece in self.answer.splitlines(keepends=True):
                        c.sendall(piece)
                        time.sleep(0.2)

    def next(self, seconds=30):
        try:
            _, line = self.taken.get(timeout=seconds)
        except queue.Empty:
            raise AssertionError(f"no reading within {seconds} s") from None
        words = line.split()
        assert line.endswith("\n") and line.count("\n") == 1, line
        got = dict(zip(words[::2], words[1::2], strict=True))
        assert got.pop("--zone") == time.strftime("%z"), line
        return {k[2:]: float(v) for k, v in got.items()}

    def forget(self):
        with contextlib.suppress(queue.Empty):
            while True:
                self.taken.get_nowait()


EVERY = 6  # seconds between readings, in place of 300


@unittest.skipUnless(shutil.which("dbus-daemon"), "needs dbus-daemon")
class AgainstTheStandIn(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(tempfile.mkdtemp(prefix="solarpds-battery-"))
        self.addCleanup(shutil.rmtree, self.dir)
        bus = f"unix:path={self.dir}/bus"
        self.env = {"PATH": f"{self.dir}:/usr/bin:/bin", "DBUS_SYSTEM_BUS_ADDRESS": bus}
        self.run_beside(
            ["dbus-daemon", "--session", f"--address={bus}", "--nofork", "--nopidfile"],
            stderr=subprocess.DEVNULL,
        )
        until = time.monotonic() + 5
        while not (self.dir / "bus").exists() and time.monotonic() < until:
            time.sleep(0.02)
        self.station = self.run_beside(
            [sys.executable, "-I", HERE / "standin.py"], stdin=subprocess.PIPE
        )
        self.air = Lines(self.station.stdout, json.loads)
        self.air.wait(lambda e: e["happened"] == "ready", 10)
        self.door = Door(self.dir / "door")
        self.addCleanup(self.door.server.close)

    def run_beside(self, command, **more):
        p = subprocess.Popen(command, env=self.env, stdout=subprocess.PIPE, text=True, **more)

        def end():
            p.kill()
            p.wait()
            for pipe in (p.stdin, p.stdout, p.stderr):
                if pipe:
                    pipe.close()

        self.addCleanup(end)
        return p

    def tell(self, do, **more):
        self.station.stdin.write(json.dumps({"do": do, **more}) + "\n")
        self.station.stdin.flush()

    def helper(self, *more, command="watch", to=True):
        words = [sys.executable, "-I", PROGRAM, command, "f4:9d:8a:00:00:01", "--model", "C300"]
        words += ["--every", str(EVERY), *(["--to", self.door.path] if to else []), *more]
        p = self.run_beside(words, stderr=subprocess.PIPE)
        p.log = Lines(p.stderr)
        return p

    def happened(self, what, seconds=40):
        return self.air.wait(lambda e: e["happened"] == what, seconds)

    def connected(self, p):
        p.log.wait(lambda line: line == "connected to the station")

    def commands(self):
        return [e["kind"] + e["command"] for e in self.air.all if e["happened"] == "written"]

    def test_a_reading_is_the_mean_of_what_was_told(self):
        self.tell("set", battery=72, sun=0, draw=4)
        p = self.helper()
        self.connected(p)
        self.tell("tell", battery=72, sun=10, draw=4)
        self.door.next()
        # From here one whole period: half of it at 4 W, half at 20.
        self.tell("tell", battery=72, sun=10, draw=20)
        time.sleep(EVERY / 2)
        self.tell("tell", battery=71, sun=10, draw=4)
        got = self.door.next()
        self.assertEqual(got["battery"], 71)
        self.assertEqual(got["sun"], 10)
        self.assertAlmostEqual(got["draw"], 12, delta=1.5)
        self.assertGreater(got["for"], EVERY * 0.6)
        self.assertLessEqual(got["for"], EVERY * 1.4)
        self.assertEqual(p.log.all, ["connected to the station", "readings are taken"])

    def test_a_station_with_nothing_new_is_asked_and_goes_on(self):
        """A constant draw: the station says nothing by itself, and is asked."""
        self.tell("set", battery=50, sun=0, draw=3)
        p = self.helper()
        self.connected(p)
        for _ in range(3):
            got = self.door.next()
        self.assertEqual({**got, "battery": 50, "sun": 0, "draw": 3}, got)
        self.assertEqual(sorted(got), ["battery", "draw", "for", "sun"])
        self.assertAlmostEqual(got["for"], EVERY, delta=0.1 * EVERY + 0.5)
        self.assertEqual(self.commands()[:6], ["0300010001", "0300010003", "0300010029",
                                               "0300010005", "0300010021", "0300014022"])
        self.assertEqual(set(self.commands()[6:]), {"03000f4040"})

    def test_nothing_is_said_once_it_is_gone_and_it_is_found_again(self):
        self.tell("set", battery=60, sun=0, draw=5)
        p = self.helper()
        self.connected(p)
        self.door.next()
        self.tell("off")
        p.log.wait(lambda line: "the connection is gone" in line)
        time.sleep(EVERY + 1)  # the reading of what was still heard, if any
        self.door.forget()
        time.sleep(2 * EVERY)
        self.assertTrue(self.door.taken.empty(), "a reading of a station that is gone")
        self.tell("on")
        self.tell("set", battery=55)
        self.connected(p)
        got = self.door.next()
        self.assertEqual(got["battery"], 55)
        self.assertLess(got["for"], 2 * EVERY)  # the time it was gone is not in it
        self.assertNotIn("Traceback", "\n".join(p.log.all))
        self.assertLess(len(p.log.all), 8)

    def test_a_station_that_no_longer_answers_is_left_and_tried_again(self):
        p = self.helper()
        self.connected(p)
        self.door.next()
        self.tell("mute")
        p.log.wait(lambda line: "it says nothing" in line)
        # That goes on for a night, or for ever. It is tried again, and the log has it once.
        for _ in range(2):
            self.happened("asked to disconnect")
            self.happened("connected")
        self.assertEqual(sum("it says nothing" in line for line in p.log.all), 1, p.log.all)
        self.assertEqual(p.log.all.count("connected to the station"), 1, p.log.all)
        self.door.forget()
        self.tell("allow")
        self.door.next()

    def test_bluetooth_that_hangs(self):
        """bluetoothd is there and answers nothing any more, as one that is stopped."""
        p = self.helper()
        self.connected(p)
        self.door.next()
        self.station.send_signal(signal.SIGSTOP)
        self.addCleanup(self.station.send_signal, signal.SIGCONT)
        # What was heard before is handed over, and then nothing: not the last figures again.
        time.sleep(EVERY + 1)
        self.door.forget()
        time.sleep(2 * EVERY)
        self.assertTrue(self.door.taken.empty(), "a reading of what nobody has heard")
        p.log.wait(lambda line: "Bluetooth on this machine does not answer" in line)
        self.assertEqual(len(p.log.all), 3, p.log.all)
        self.station.send_signal(signal.SIGCONT)
        self.connected(p)
        self.door.next()
        # And to stop it takes no longer than systemd waits, 20 s.
        self.station.send_signal(signal.SIGSTOP)
        time.sleep(1)
        p.send_signal(signal.SIGTERM)
        self.assertEqual(p.wait(15), 0)

    def test_firmware_that_refuses_the_plain_opening(self):
        self.tell("refuse")
        p = self.helper()
        p.log.wait(lambda line: "no word from the station" in line, 120)
        self.assertIsNone(p.poll())
        self.assertTrue(self.door.taken.empty())
        self.assertNotIn("Traceback", "\n".join(p.log.all))
        self.assertEqual(len(p.log.all), 1)
        self.assertIn("would not open a session", p.log.all[0])

    def test_a_packet_that_makes_no_sense(self):
        p = self.helper()
        self.connected(p)
        for junk in ("00", "ff09", "ff090a00aabbccdd", "ff091b0003010fc402110011223344556677889900112233ff"):
            self.tell("garbage", hex=junk)
        self.assertEqual(self.door.next()["battery"], 100)
        self.assertIsNone(p.poll())
        # As many as there may be, each with something else in it: one line of the log for all.
        for n in range(200):
            self.tell("garbage", hex="ff091b0003010fc40211%034x" % n)
        self.door.next()
        self.door.next()
        self.assertEqual(sorted(p.log.all), ["a packet was not understood; --debug says more",
                                             "connected to the station", "readings are taken"])

    def test_told_to_stop_it_lets_the_station_go(self):
        p = self.helper()
        self.connected(p)
        began = time.monotonic()
        p.send_signal(signal.SIGTERM)
        self.assertEqual(p.wait(10), 0)
        self.assertLess(time.monotonic() - began, 3)
        self.happened("disconnected", 5)
        self.assertEqual(p.log.all[-1], "stopped; the station is let go")

    def test_told_to_stop_while_it_looks(self):
        self.tell("off")
        p = self.helper()
        self.happened("scan starts")
        # It has to hear that the scan has started, or it does not know of one to stop. BlueZ
        # ends what somebody asked for who left the bus, and the stand-in does not.
        time.sleep(1)
        p.send_signal(signal.SIGTERM)
        self.assertEqual(p.wait(10), 0)
        self.happened("scan stops", 5)

    def test_a_connection_left_by_one_that_was_killed(self):
        p = self.helper()
        self.connected(p)
        p.kill()
        p.wait()
        time.sleep(0.5)
        self.assertNotIn("asked to disconnect", [e["happened"] for e in self.air.all])
        q = self.helper()
        self.happened("asked to disconnect", 10)
        self.connected(q)
        self.door.next()

    def test_a_door_that_is_shut_or_says_no(self):
        self.door.answer = b"solarpds: the store is busy\n"
        p = self.helper()
        self.connected(p)
        p.log.wait(lambda line: line == "reading refused: solarpds: the store is busy")
        self.door.next()
        # A command may write what it has to say in pieces.
        self.door.answer = b"solarpds:\n\"x\" is not\na percentage\n"
        p.log.wait(lambda line: line == 'reading refused: solarpds: "x" is not a percentage')
        self.door.answer = b""
        p.log.wait(lambda line: line == "readings are taken")
        # The command is not there, say. To hear nothing of it would pass for a yes.
        self.door.answer = None
        p.log.wait(lambda line: line.startswith("reading refused: ConnectionResetError"))
        self.door.server.close()
        os.unlink(self.door.path)
        p.log.wait(lambda line: line.startswith("reading refused: FileNotFoundError"))
        self.assertIsNone(p.poll())

    def test_on_the_screen_and_look_and_scan(self):
        self.tell("set", battery=33, sun=7, draw=9)
        p = self.helper(to=False)
        self.assertRegex(p.stdout.readline(), r"^--battery 33 --sun 7\.0 --draw 9\.0 --for ")
        p.send_signal(signal.SIGINT)
        self.assertEqual(p.wait(10), 0)
        p = self.helper(command="look", to=False)
        self.assertRegex(p.stdout.readline(), r"battery_percentage=33 .*power_in=7 power_out=9 .*usb_a1")
        p.terminate()
        p.wait(10)
        p = self.run_beside([sys.executable, "-I", PROGRAM, "scan"])
        self.assertIn("F4:9D:8A:00:00:01  SOLIX C300X", p.stdout.read())

    def test_the_first_figures_do_not_wait_for_something_to_change(self):
        self.tell("set", battery=81)
        p = self.helper("--every", "300", command="look", to=False)
        self.connected(p)
        began = time.monotonic()
        self.assertIn(" battery_percentage=81 ", p.stdout.readline())
        self.assertLess(time.monotonic() - began, 5)

    def test_a_panel_on_a_usb_port(self):
        self.tell("set", battery=40, sun=11, draw=9)
        got = (self.helper("--sun", "power_in"), self.door.next())[1]
        self.assertEqual(got["sun"], 11)

    def test_settings_that_are_wrong_end_it(self):
        for words in (["watch", "somewhere", "--model", "C300"], ["watch", "F4:9D:8A:00:00:01"],
                      ["watch", "F4:9D:8A:00:00:01", "--model", "SolixBLEDevice"],
                      ["watch", "F4:9D:8A:00:00:01", "--model", "F3800", "--sun", "power_in"], []):
            p = subprocess.run([sys.executable, "-I", PROGRAM, *words], capture_output=True,
                               env=self.env, timeout=20)
            self.assertEqual(p.returncode, 2, words)


if __name__ == "__main__":
    unittest.main(verbosity=2)
