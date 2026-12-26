#!/usr/bin/env python3
"""A stand-in for a power station and for the Bluetooth of Linux.

It answers on a D-Bus of its own as `org.bluez` does, as far as Bleak asks it,
with one adapter and one station that behaves as SolixBLE's own recordings of a
C300X do: the opening in the clear, a key agreed on, then telemetry in AES-CBC.
The recordings are from SolixBLE's tests, which are Copyright (c) 2026 Harvey Lelliott
and under the MIT licence: the text of LICENSE-MIT, with that name. The key pair here is
made afresh, since the station's own is not known.

What it cannot show: radio, a real bluetoothd, and whether the owner's own
firmware opens a session in this way at all.

It is told what to do by lines on its standard input, and writes what happens
to its standard output, one line of JSON each.
"""

import asyncio
import json
import os
import sys

from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
from cryptography.hazmat.primitives.padding import PKCS7
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat
from dbus_fast import BusType, DBusError, Message, Variant
from dbus_fast.aio import MessageBus
from dbus_fast.constants import PropertyAccess
from dbus_fast.service import ServiceInterface, dbus_property, method

ADAPTER = "/org/bluez/hci0"
ADDRESS = "F4:9D:8A:00:00:01"
DEVICE = f"{ADAPTER}/dev_{ADDRESS.replace(':', '_')}"
ANKER = "0000ff09-0000-1000-8000-00805f9b34fb"
WRITES = "8c850002-0302-41c5-b46e-cf057c562025"
TELLS = "8c850003-0302-41c5-b46e-cf057c562025"

# The answers of a real C300X to the four first messages (its serial number and
# address made anonymous, the last byte worked out again).
OPENING = {
    "0001": ("0801", "00a10101"),
    "0003": ("0803", "00a10102a202fd00a30144a40101a50102"),
    "0029": (
        "0829",
        "00a10103a2054553503332a307302e302e302e33a410"
        + b"AAAAAA0000000001".hex()
        + "a506f49d8a000001",
    ),
    "0005": ("0805", "00"),
}

# A real C300X with 84 W on its sockets and one on USB-A, as recorded.
RECORDED = bytes.fromhex(
    "a10131a2050300000000a3050300000000a40302ffffa503020000a603025400a703020000a803020000"
    "a903020000aa03020100ab03020000ac03020000ad03020000ae03025500af03020000b003020100b103"
    "021b04b20302fc01b30302fc01b403021c00b503027b00b603021b04b7020101b8020100b9020124ba02"
    "0100bb020164bc020164bd020100be020100bf020100c0020101c1020100c2020100c3020100c4020100"
    "c51100415a5653424a30453339323030303438c603024a01c70302a005c803022c01c903023c00ca0302"
    "0000cb020101cc020100cd020102ce020132cf020100d0020100d1020101"
)


def fields(payload):
    found, at = {}, 0
    while at < len(payload):
        size = payload[at + 1]
        found[f"{payload[at]:02x}"] = payload[at + 2 : at + 2 + size]
        at += 2 + size
    return found


def packed(found):
    return b"".join(bytes.fromhex(k) + bytes([len(v)]) + v for k, v in found.items())


def frame(kind, command, payload):
    body = bytes.fromhex(kind + command) + payload
    whole = b"\xff\x09" + (len(body) + 5).to_bytes(2, "little") + body
    check = 0
    for b in whole:
        check ^= b
    return whole + bytes([check])


def happened(what, **more):
    print(json.dumps({"happened": what, **more}), flush=True)


class Station:
    """What the station itself knows and does."""

    def __init__(self):
        self.figures = fields(RECORDED) | {"c5": b"\x00AAAAAA0000000001"}
        self.answers = True  # to the question 4040
        self.opens = True  # a session
        self.key = None
        self.pair = ec.generate_private_key(ec.SECP256R1())

    def set(self, battery=None, sun=None, draw=None, ac=None):
        two = lambda n: b"\x02" + n.to_bytes(2, "little")  # noqa: E731
        if battery is not None:
            self.figures["bb"] = b"\x01" + bytes([battery])
        if sun is not None:
            self.figures["ac"] = self.figures["ad"] = two(sun)
        if draw is not None:
            self.figures["ae"] = two(draw)
        if ac is not None:
            self.figures["a6"] = two(ac)

    def cipher(self):
        return Cipher(algorithms.AES(self.key[:16]), modes.CBC(self.key[16:]))

    def telemetry(self, command="c402"):
        """What it tells, in as many packets as the real one needs for its length."""
        pad = PKCS7(128).padder()
        plain = pad.update(packed(self.figures)) + pad.finalize()
        lock = self.cipher().encryptor()
        sealed = lock.update(plain) + lock.finalize()
        parts = [sealed[i : i + 240] for i in range(0, len(sealed), 240)]
        total = len(parts)
        return [
            frame("03010f", command, bytes([(i + 1) << 4 | total]) + part)
            for i, part in enumerate(parts)
        ]

    def written(self, data):
        """What it answers to what is written to it."""
        kind, command, payload = data[4:7].hex(), data[7:9].hex(), data[9:-1]
        happened("written", kind=kind, command=command)
        if kind == "030001":
            if not self.opens:
                return None
            if command in OPENING:
                answer, body = OPENING[command]
                return [frame("030001", answer, bytes.fromhex(body))]
            if command == "0021":
                theirs = ec.EllipticCurvePublicKey.from_encoded_point(
                    ec.SECP256R1(), b"\x04" + fields(payload)["a1"]
                )
                self.key = self.pair.exchange(ec.ECDH(), theirs)
                mine = self.pair.public_key().public_bytes(
                    Encoding.X962, PublicFormat.UncompressedPoint
                )
                return [frame("030001", "0821", b"\x00\xa1\x40" + mine[1:])]
            return []
        if command == "4040" and self.key:
            key = self.cipher().decryptor()
            plain = key.update(payload) + key.finalize()
            assert plain.startswith(bytes.fromhex("a10121")), plain
            return self.telemetry("c840") if self.answers else []
        return []


class Adapter(ServiceInterface):
    def __init__(self, air):
        super().__init__("org.bluez.Adapter1")
        self.air = air

    @dbus_property(PropertyAccess.READ)
    def Address(self) -> "s":
        return "00:00:00:00:00:01"

    @dbus_property(PropertyAccess.READ)
    def Powered(self) -> "b":
        return True

    @dbus_property(PropertyAccess.READ)
    def Discovering(self) -> "b":
        return self.air.scanning

    @dbus_property(PropertyAccess.READ)
    def Roles(self) -> "as":
        return ["central", "peripheral"]

    @method()
    def SetDiscoveryFilter(self, wanted: "a{sv}"):
        pass

    @method()
    def StartDiscovery(self):
        self.air.scanning = True
        happened("scan starts")

    @method()
    def StopDiscovery(self):
        self.air.scanning = False
        happened("scan stops")


class Device(ServiceInterface):
    def __init__(self, air):
        super().__init__("org.bluez.Device1")
        self.air = air
        self.connected = self.resolved = False
        self.rssi = -60

    @dbus_property(PropertyAccess.READ)
    def Address(self) -> "s":
        return ADDRESS

    @dbus_property(PropertyAccess.READ)
    def Name(self) -> "s":
        return "SOLIX C300X"

    @dbus_property(PropertyAccess.READ)
    def Alias(self) -> "s":
        return "SOLIX C300X"

    @dbus_property(PropertyAccess.READ)
    def Adapter(self) -> "o":
        return ADAPTER

    @dbus_property(PropertyAccess.READ)
    def Paired(self) -> "b":
        return False

    @dbus_property(PropertyAccess.READ)
    def UUIDs(self) -> "as":
        return [ANKER]

    @dbus_property(PropertyAccess.READ)
    def RSSI(self) -> "n":
        return self.rssi

    @dbus_property(PropertyAccess.READ)
    def Connected(self) -> "b":
        return self.connected

    @dbus_property(PropertyAccess.READ)
    def ServicesResolved(self) -> "b":
        return self.resolved

    def now(self, connected):
        self.connected = self.resolved = connected
        self.emit_properties_changed({"Connected": connected, "ServicesResolved": connected})
        happened("connected" if connected else "disconnected")

    @method()
    async def Connect(self):
        if not self.air.on:
            await asyncio.sleep(0.5)
            raise DBusError("org.bluez.Error.Failed", "le-connection-create-timeout")
        self.now(True)

    @method()
    def Disconnect(self):
        happened("asked to disconnect")
        self.air.station.key = None
        self.now(False)


class Service(ServiceInterface):
    def __init__(self):
        super().__init__("org.bluez.GattService1")

    @dbus_property(PropertyAccess.READ)
    def UUID(self) -> "s":
        return ANKER

    @dbus_property(PropertyAccess.READ)
    def Device(self) -> "o":
        return DEVICE

    @dbus_property(PropertyAccess.READ)
    def Primary(self) -> "b":
        return True


class Characteristic(ServiceInterface):
    def __init__(self, air, uuid, flags):
        super().__init__("org.bluez.GattCharacteristic1")
        self.air, self.uuid, self.flags = air, uuid, flags
        self.value = b""

    @dbus_property(PropertyAccess.READ)
    def UUID(self) -> "s":
        return self.uuid

    @dbus_property(PropertyAccess.READ)
    def Service(self) -> "o":
        return f"{DEVICE}/service000e"

    @dbus_property(PropertyAccess.READ)
    def Flags(self) -> "as":
        return self.flags

    @dbus_property(PropertyAccess.READ)
    def MTU(self) -> "q":
        return 256

    @dbus_property(PropertyAccess.READ)
    def Value(self) -> "ay":
        return self.value

    def tell(self, data):
        self.value = data
        self.emit_properties_changed({"Value": data})

    @method()
    def StartNotify(self):
        happened("listening")

    @method()
    def StopNotify(self):
        pass

    @method()
    def WriteValue(self, value: "ay", options: "a{sv}"):
        answers = self.air.station.written(bytes(value))
        if answers is None:  # newer firmware drops the link at the plain opening
            asyncio.get_running_loop().call_later(0.05, self.air.device.now, False)
            return
        for i, answer in enumerate(answers):
            asyncio.get_running_loop().call_later(0.01 * (i + 1), self.air.tells.tell, answer)


class Air:
    """Bluetooth as one program sees it: an adapter, and one station near it."""

    def __init__(self):
        self.station = Station()
        self.scanning = False
        self.on = True
        self.device = Device(self)
        self.writes = Characteristic(self, WRITES, ["write", "write-without-response"])
        self.tells = Characteristic(self, TELLS, ["notify"])

    async def start(self):
        self.bus = bus = await MessageBus(bus_type=BusType.SYSTEM).connect()
        bus.export(ADAPTER, Adapter(self))
        bus.export(DEVICE, self.device)
        bus.export(f"{DEVICE}/service000e", Service())
        bus.export(f"{DEVICE}/service000e/char000f", self.writes)
        bus.export(f"{DEVICE}/service000e/char0011", self.tells)
        await bus.request_name("org.bluez")
        asyncio.get_running_loop().create_task(self.advertise())

    async def advertise(self):
        """A station that is connected does not advertise."""
        while True:
            await asyncio.sleep(0.1)
            if self.scanning and self.on and not self.device.connected:
                self.device.rssi = -60 if self.device.rssi != -60 else -61
                self.device.emit_properties_changed({"RSSI": self.device.rssi})

    async def taken(self):
        """Waits until the bus has read all that was sent: dbus-fast ends a connection on
        which there is no room for more."""
        await self.bus.call(Message(destination="org.freedesktop.DBus", path="/org/freedesktop/DBus",
                                    interface="org.freedesktop.DBus.Peer", member="Ping"))

    def told(self, order):
        """An order from the test: `tell`, `drop`, `off`, `on`, `mute`, `refuse`, …"""
        what = order.pop("do")
        if what == "tell":
            self.station.set(**order)
            if self.device.connected and self.station.key:
                for i, part in enumerate(self.station.telemetry()):
                    asyncio.get_running_loop().call_later(0.01 * i, self.tells.tell, part)
        elif what == "set":
            self.station.set(**order)
        elif what == "garbage":
            self.tells.tell(bytes.fromhex(order["hex"]))
        elif what in ("drop", "off"):
            self.on = what == "drop"
            self.station.key = None
            if self.device.connected:
                self.device.now(False)
        elif what == "on":
            self.on = True
        elif what == "mute":
            self.station.answers = False
        elif what == "refuse":
            self.station.opens = False
        elif what == "allow":
            self.station.opens = self.station.answers = True
        else:
            raise ValueError(what)


async def main():
    air = Air()
    await air.start()
    happened("ready")
    orders = asyncio.StreamReader()
    await asyncio.get_running_loop().connect_read_pipe(
        lambda: asyncio.StreamReaderProtocol(orders), sys.stdin
    )
    while line := await orders.readline():
        air.told(json.loads(line))
        await air.taken()


if __name__ == "__main__":
    assert os.environ.get("DBUS_SYSTEM_BUS_ADDRESS"), "never on the machine's own bus"
    asyncio.run(main())
