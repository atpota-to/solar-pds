"""A display, a coloured LED and a button for the emulator, in place of the T-Dongle's.

The emulator has a socket for devices that are not in it (`--cosim-tcp`). This is one: it gets what
the firmware sends while the display's pin is low, and does with it what an ST7735 would, as far as
the firmware uses one. So it has what a person would see, and finds what is out of place, such as a
picture sent to a display that sleeps. What it knows of the display is from LilyGO's files for it
and from the display's datasheet as remembered: it is no proof that the real one agrees.

The messages are those of `proto/esp_cosim.proto` in Espressif's esp-emulator 1.6.0. The few that
are needed are read and written here by their numbers.
"""

import socket
import struct
import threading
import time
import zlib

WIDTH, HEIGHT = 160, 80
# The T-Dongle's pins, and where on the display's memory its glass is once it is turned.
CS, DATA, RESET, LIGHT, LED_CLOCK, LED_DATA, BUTTON = 10, 3, 1, 0, 4, 5, 28
SCK, MOSI = 6, 2
LEFT, ABOVE, TURNED = 1, 26, 0xA8
TURNED_ROUND = 0x68  # the same with the plug to the other side
MEMORY = (162, 132)  # its columns and rows, so turned

NAMES = {0x01: "SWRESET", 0x10: "SLPIN", 0x11: "SLPOUT", 0x21: "INVON", 0x28: "DISPOFF",
         0x29: "DISPON", 0x2A: "CASET", 0x2B: "RASET", 0x2C: "RAMWR", 0x36: "MADCTL",
         0x3A: "COLMOD"}


def round_(picture):
    """The same picture upside down."""
    pixels = struct.unpack(f">{WIDTH * HEIGHT}H", picture)
    return struct.pack(f">{WIDTH * HEIGHT}H", *reversed(pixels))


def png(path, picture, size=4):
    """Writes a picture as the display has it, each pixel so many times as large."""
    def part(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(
            ">I", zlib.crc32(kind + data))

    rows = b""
    for y in range(HEIGHT):
        row = b"".join(
            bytes(((pixel >> 11) * 255 // 31, (pixel >> 5 & 63) * 255 // 63,
                   (pixel & 31) * 255 // 31)) * size
            for (pixel,) in struct.iter_unpack(">H", picture[2 * WIDTH * y:2 * WIDTH * (y + 1)]))
        rows += (b"\0" + row) * size
    head = struct.pack(">IIBBBBB", WIDTH * size, HEIGHT * size, 8, 2, 0, 0, 0)
    with open(path, "wb") as file:
        file.write(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", head)
                   + part(b"IDAT", zlib.compress(rows)) + part(b"IEND", b""))


def number(value):
    """A number as protobuf writes it."""
    out = b""
    while value > 127:
        out, value = out + bytes([value & 127 | 128]), value >> 7
    return out + bytes([value])


def message(*fields):
    """A message of protobuf: pairs of a field's number and its value, a number or bytes."""
    out = b""
    for field, value in fields:
        if isinstance(value, bytes):
            out += number(field << 3 | 2) + number(len(value)) + value
        else:
            out += number(field << 3) + number(value)
    return out


def fields(data):
    """What is in a message: each field's last value, by its number."""
    at, found = 0, {}

    def one():
        nonlocal at
        value = shift = 0
        while True:
            byte = data[at]
            at += 1
            value |= (byte & 127) << shift
            shift += 7
            if byte < 128:
                return value

    while at < len(data):
        key = one()
        if key & 7 == 0:
            found[key >> 3] = one()
        elif key & 7 == 2:
            size = one()
            found[key >> 3] = data[at:at + size]
            at += size
        else:  # numbers of a fixed length
            size = {1: 8, 5: 4}[key & 7]
            found[key >> 3] = int.from_bytes(data[at:at + size], "little")
            at += size
    return found


class Display:
    """Joins the emulator that listens on this port, or will soon, and is there until `close`."""

    def __init__(self, port, patience=30):
        self.port, self.patience, self.socket = port, patience, None
        self.wrong = []  # what did not go as it should
        self.commands = []  # every one, with when it came
        self.levels = 1 << LIGHT  # those of the pins, as far as they were told
        self.is_dead = False
        # How often the chip started; its time in seconds, and what that was at the last start,
        # when the emulator begins to count again.
        self.starts, self.now, self.began = 1, 0.0, 0.0
        self.led = None  # how bright, red, green, blue
        self.led_bits, self.led_all = "", []
        # When each picture was lit and whole, and that picture; or nothing for the dark.
        self.seen = []
        self.pictures = 0  # how many whole ones came
        self.reset(0)
        threading.Thread(target=self.listen, daemon=True).start()

    def reset(self, now):
        """As it is after its reset pin was low, or after SWRESET."""
        self.awake = self.displays = self.inverted = False
        self.turned = self.format = None
        self.memory = bytearray(2 * MEMORY[0] * MEMORY[1])
        self.window, self.command, self.with_it = [0, 0, 0, 0], None, b""
        self.at, self.quiet_until, self.slept_or_woke = 0, now, None

    def send(self, what):
        self.socket.sendall(struct.pack("<I", len(what)) + what)

    def press(self, seconds=0.3):
        """Somebody presses the button for so long."""
        for level in (0, 1):
            self.button(level)
            time.sleep(seconds)

    def button(self, level):
        """The button goes down, which is 0, or up."""
        self.send(message((6, message((1, BUTTON), (2, level)))))

    def close(self):
        if self.socket:
            self.socket.close()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def join(self):
        until = time.monotonic() + self.patience
        while True:
            try:
                self.socket = socket.create_connection(("127.0.0.1", self.port), timeout=5)
                break
            except OSError:
                if time.monotonic() > until:
                    raise
                time.sleep(0.01)
        self.socket.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.socket.settimeout(None)
        spi = message((1, CS), (2, SCK), (3, MOSI))
        watched = 1 << LIGHT | 1 << RESET | 1 << LED_CLOCK | 1 << LED_DATA
        self.send(message((4, message(
            (1, 1), (2, b"display"), (3, message((3, spi))),
            (3, message((1, message((1, 1 << BUTTON), (2, watched)))))))))

    def listen(self):
        try:
            self.join()
        except OSError as error:
            self.wrong.append(f"the display did not get to the emulator: {error}")
        try:
            with self.socket.makefile("rb") as file:
                while size := file.read(4):
                    frame = file.read(int.from_bytes(size, "little"))
                    what = fields(frame[2 + int.from_bytes(frame[:2], "little"):])
                    if 9 in what:
                        self.starts, self.began = self.starts + 1, self.now
                    self.now = self.began + what.get(1, 0) / 1e9
                    self.take(what, self.now)
        except (AttributeError, OSError):
            pass  # it was killed, or was never there
        except (IndexError, KeyError, ValueError, struct.error) as error:
            self.wrong.append(f"the display fell over: {error!r}")
        self.is_dead = True

    def take(self, what, now):
        if 5 in what:
            answer = fields(what[5])
            if not answer.get(5):
                raise ValueError(answer.get(6, b"").decode())
            self.levels = answer.get(7, 0)
        elif 9 in what:
            self.levels = fields(what[9]).get(1, 0)
            self.look(now)
        elif 3 in what:
            change = fields(what[3])
            self.pin(change.get(1, 0), change.get(2, 0), now)
        elif 7 in what:
            request = fields(what[7])
            transfer = fields(request.get(3, b""))
            if transfer.get(4):  # the firmware waits, and nothing answers
                self.send(message((8, message((1, request[1]), (4, 2)))))
                self.wrong.append(f"{now:.3f} s: it was asked something")
            self.bytes(transfer.get(5, 0) >> DATA & 1, transfer.get(3, b""), now)

    def pin(self, pin, level, now):
        before = self.levels >> pin & 1
        self.levels = self.levels & ~(1 << pin) | level << pin
        if pin == RESET and not level:
            self.reset(now)
        elif pin == RESET and level and not before:
            self.quiet_until = now + 0.005
        elif pin == LED_CLOCK and level and not before:
            self.led_bit(self.levels >> LED_DATA & 1)
        elif pin == LIGHT and level != before:
            self.look(now)

    def led_bit(self, bit):
        # A beginning of 32 zeros, and then three ones, how bright of 31, and three colours.
        self.led_bits = (self.led_bits + str(bit))[-64:]
        if len(self.led_bits) == 64 and self.led_bits.startswith("0" * 32 + "111"):
            word = int(self.led_bits[32:], 2)
            self.led = (word >> 24 & 31, word & 255, word >> 8 & 255, word >> 16 & 255)
            self.led_all.append(self.led)
            self.led_bits = ""

    def bytes(self, is_data, data, now):
        """What came while its pin was low."""
        if not is_data:
            for command in data:
                self.end(now)
                self.begin(command, now)
        elif self.command == 0x2C:
            self.pixels(data, now)
        else:
            self.with_it += data

    def begin(self, command, now):
        name = NAMES.get(command, f"{command:#x}")
        self.commands.append((now, name))
        if now < self.quiet_until:
            self.wrong.append(f"{now:.3f} s: {name} came before it could listen")
        if command in (0x10, 0x11):
            if self.slept_or_woke is not None and now - self.slept_or_woke < 0.12:
                self.wrong.append(f"{now:.3f} s: {name} came too soon after the last of its kind")
            self.awake, self.slept_or_woke = command == 0x11, now
            self.quiet_until = now + 0.005
        elif command == 0x01:
            self.reset(now)
            self.quiet_until = now + 0.12
        elif command == 0x21:
            self.inverted = True
        elif command in (0x28, 0x29):
            self.displays = command == 0x29
        self.command, self.with_it, self.at = command, b"", 0

    def end(self, now):
        """The last command is over: what came with it counts."""
        if self.command in (0x2A, 0x2B):
            first, last = struct.unpack(">HH", self.with_it)
            axis = self.command - 0x2A
            if not first <= last < MEMORY[axis]:
                self.wrong.append(f"{now:.3f} s: {NAMES[self.command]} from {first} to {last}")
            self.window[2 * axis:2 * axis + 2] = first, last
        elif self.command == 0x36:
            self.turned = self.with_it[0]
        elif self.command == 0x3A:
            self.format = self.with_it[0]
        elif self.command == 0x2C:
            left, right, top, bottom = self.window
            wanted = 2 * (right - left + 1) * (bottom - top + 1)
            if self.at != wanted:
                self.wrong.append(f"{now:.3f} s: {self.at} bytes of pixels, not {wanted}")
        self.command = None

    def pixels(self, data, now):
        left, right, top, _ = self.window
        row = 2 * (right - left + 1)
        while data:
            y, x = divmod(self.at, row)
            some = data[:row - x]
            to = 2 * ((top + y) * MEMORY[0] + left) + x
            self.memory[to:to + len(some)] = some
            self.at, data = self.at + len(some), data[len(some):]
        # A picture comes from the top down, and is whole when its last row has come.
        if self.window[3] == ABOVE + HEIGHT - 1 and self.at == row * (self.window[3] - top + 1):
            self.pictures += 1
            self.look(now)

    def is_lit(self):
        return not self.levels >> LIGHT & 1

    def look(self, now):
        """Keeps what a person would see, if it is another than before."""
        if self.is_lit() and not (self.awake and self.displays and self.inverted
                                  and self.turned in (TURNED, TURNED_ROUND)
                                  and self.format == 5):
            self.wrong.append(f"{now:.3f} s: it is lit and shows nothing, or not as it should")
        picture = self.picture()
        if (self.seen[-1][1] if self.seen else None) != picture:
            self.seen.append((now, picture))

    def picture(self):
        """What is on the glass, as the drawing makes it, or nothing if it is dark. It is seen from
        the side that is usual, so if the display was turned round, the last pixel comes first."""
        if not self.is_lit():
            return None
        rows = (2 * ((ABOVE + y) * MEMORY[0] + LEFT) for y in range(HEIGHT))
        glass = b"".join(self.memory[at:at + 2 * WIDTH] for at in rows)
        return round_(glass) if self.turned == TURNED_ROUND else glass

    def until(self, wanted, patience=30):
        """Waits for a picture, or for the dark if it is `None`. Whether it came."""
        until = time.monotonic() + patience
        while time.monotonic() < until and not self.is_dead:
            if self.picture() == wanted:
                return True
            time.sleep(0.02)
        return self.picture() == wanted
