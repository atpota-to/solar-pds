#!/usr/bin/env python3
"""Puts the firmware through its trials in the emulator, and compares with a computer.

    firmware/esp32-c5/trials.py [files] [same] [rename] [kill] [cut] [noise] [fail]
                                [serve] [posts] [live] [clock] [damaged] [refused] [full] [pulled]
                                [first] [face] [wifi] [setup] [card] [--rounds N]
                                [--power SETTING]

Needs `run.py setup` and `run.py build` first, and builds what it compares with itself.

    files   the card's file system by itself, on this computer and without the emulator, so that
            many thousand cases can be tried of errors of the card and cuts of the power, one
            after the other and in the middle of all it does: `test_files.c`, and with SQLite
            on top `test_sqlite.c`. Also what a computer does to a card between a cut and the
            next start.
    same    the store on the card: a repo comes in and goes out, an account is made and
            written in, all is read back. Every CID, signature and digest has to be the one
            that this computer comes to.
    rename  a file is renamed, onto another or not, open or not; deleted while it is open; made
            shorter. Each is cut off after its first sector, its second, and so on to the end.
            A name has to have what it had or what it was to have, and the file system to be
            whole, then and after the next start. And if a computer writes to the card before
            that start, what it wrote has to be there afterwards.
    kill    the emulator is killed at any moment while the firmware writes, over and over.
            What was said to be written has to be there, and nothing be damaged. All that
            the firmware had given to the card by then is on it, in order, so this is
            weaker than a cut of the power.
    cut     the same, with the card's last write cut off between two sectors, wherever in
            the writing that is. This is what a good card does when the power goes.
    noise   the same, and the sector that it was at is full of noise, or partly written. In some
            rounds the card cannot read it until it is written again. A bad card can do this,
            and worse.
    fail    the card fails now and then while the firmware writes: often once, and sometimes
            more often in a row than it is asked again. The firmware has to go on.
    posts   somebody posts to the server over Wi-Fi, and the card is cut off meanwhile, as in
            `cut` and `noise`. Every post that was answered has to be in the store.
    live    the server as it would live, with a small internet of its own (`world.py`): it asks
            for the time, has a relay read it, and an account that was made on this computer
            writes, with an app password and through an app that signs in with OAuth. What it
            asks of others goes over TLS. Then the card goes back to this computer as with
            `card.py`, something is written there, and it returns to the chip. There the account
            is switched off and on in a browser, and given another handle, another password and
            sign-in codes. For this a firmware is built that trusts the authority of the
            repository's tests as well.
    clock   the server starts with a time server that does not know the time, then has one that
            is an hour behind, and then the right time. Nothing may be written before that.
    damaged the store on the card is damaged. Whoever reads is to be served all the same, and
            nobody may write.
    refused the card takes no writes for a while after the start. The same holds, until it does
            and the store was looked through.
    full    the card is full, and the store has more in its log than there is room for. The server
            gives up some of the room that the store keeps for that, and a post is taken.
    pulled  what `on_a_board.py` does with a real board, with the emulator killed in place of
            the plug that somebody pulls.
    first   a card with nothing on it but settings, and `new_account` among them: the board makes the
            account itself, with the small internet around it. Once as it should go, up to a post
            that the relay reads and a start with the line still there. Once with all in the way
            that can be: a public name that leads elsewhere, a handle that is somebody's, and a
            directory that is down, slow or late, that refuses, or whose answer is lost. Once the
            card names no network and no server: a phone says both, and then somebody holds the
            button while the account is being made. And then it is cut off and killed at any moment,
            up to three times for each card. The next start has to finish it, with one DID in the
            directory, its keys in the store and in the file. Leaves what the screen showed of it as
            `build/trials/first-stranger-*.png`.
    face    the T-Dongle's screen, LED and button, with `display.py` in their place. What comes to
            the display has to be what the drawing gives on this computer, pixel for pixel, and
            when it is lit and dark has to be as the settings say. Then the writer is killed and
            cut off as above, in a tenth of the rounds, while the display gets one picture after
            the other on the same wires. Leaves what was seen as PNGs in `build/trials/face`.
    wifi    several networks in the settings, of which the emulator has one: the right one last, its
            name twice with two passwords, and none. Then it is lost for a while in which somebody
            posts and the firehose is read: what was answered before and after has to be there. And
            the button has to show the address. A start that follows has to be shorter if it can go to
            where the board was. And somebody says that the network is of no use, with no other there:
            the board has to look and to go on serving.
    setup   the board's own network, which the emulator joins as a phone would, and the page there:
            opened with the button while it serves, and by itself where there is no network in the
            settings or there are none; changed, done, and then it has to join what was put there
            and serve, with all posts kept; shut by itself, and by the button. Then the file with the
            settings is written over and over, cut off after the first sector, the second and so on:
            the old one or the new one has to be there. Questions about names do not get to the
            board here, so that part is only tested on this computer.
    tunnel  the server behind a tunnel of its own, with the program of `deploy/tunnel` at the other
            end, in the program that Cloudflare runs it with. What the screen says while that is
            away, has another key, or another board has the name; that nobody answers, and the
            network is said to be of no use, and that it is not if somebody refuses; what breaks the
            rules; and a first account, made through the tunnel. Then one board writes, reads and has
            readers, many at once and some who are slow. The way is slow, silent, and cut in a sixth
            of the rounds: what was answered has to be there, once, and no reader may have missed
            anything. With 50 cuts that takes an hour.
    card    `card.py` by itself, with folders in place of cards: `test_card.py`.
    serve   the server over Wi-Fi, with writes closed. It and the Linux server get the same
            store and the same requests, and every answer has to be the same. Then many ask
            at once. Says how little memory was left.

Nothing here can reach the internet: see `run.py`.
"""

import argparse
import base64
import collections
import concurrent.futures
import contextlib
import filecmp
import functools
import glob
import hmac
import html
import io
import itertools
import json
import os
import random
import re
import shutil
import signal
import socket
import sqlite3
import statistics
import struct
import subprocess
import sys
import threading
import time
import traceback
import urllib.parse
import zlib

import card as card_tool
import display
import far
import on_a_board
import run
import test_card
from run import FELL, fell

WORK = os.path.join(run.BUILD, "trials")
HOST = "x86_64-unknown-linux-gnu"
ON_A_COMPUTER = os.path.join(
    run.HERE, "app", "target", HOST, "release", "examples", "on_a_computer")
REPOCHECK = os.path.join(run.ROOT, "target", "release", "repocheck")
MEMORY = re.compile(r"^memory .*$", re.M)
FOUND = re.compile(r"^FOUND (\d+) (\S+)$", re.M)


def prepare():
    """Builds what the emulator is compared with, and makes the repo that comes in."""
    os.umask(0o077)
    shutil.rmtree(WORK, ignore_errors=True)
    os.makedirs(WORK)
    run.run(["cargo", f"+{run.rust()}", "build", "--quiet", "--release", "--locked", "--example",
             "on_a_computer", "--target", HOST, "--config", "unstable.build-std=[]"],
            cwd=os.path.join(run.HERE, "app"), env={**os.environ, "RUSTC_BOOTSTRAP": "1"})
    run.run(["cargo", "build", "--quiet", "--release", "--locked", "-p", "solarpds-repocheck",
             "-p", "solarpds"], cwd=run.ROOT)
    run.run([REPOCHECK, "--make", "2000", repo_car()], stdout=subprocess.DEVNULL)


def repo_car():
    return os.path.join(WORK, "repo.car")


def here(*words):
    """Runs the trials' program on this computer, and returns what it says."""
    return run.run([ON_A_COMPUTER, *words], stdout=subprocess.PIPE, text=True).stdout


def sqlite_as_there(folder):
    """Builds SQLite for this computer as for the chip, as far as files go, and returns that and
    where its header is."""
    with open(os.path.join(run.HERE, "app", "Cargo.lock")) as file:
        version = re.search(r'name = "libsqlite3-sys"\nversion = "(.*)"', file.read())[1]
    crates = os.environ.get("CARGO_HOME", os.path.expanduser("~/.cargo"))
    where, = glob.glob(os.path.join(
        crates, "registry", "src", "*", f"libsqlite3-sys-{version}", "sqlite3"))
    built = os.path.join(folder, "sqlite3.o")
    run.run(["cc", "-O1", "-w", "-DSQLITE_POWERSAFE_OVERWRITE=0", "-DSQLITE_MAX_MMAP_SIZE=0",
             "-c", "-o", built, os.path.join(where, "sqlite3.c")])
    return built, where


def files(rounds):
    """Builds `main/files.c` and `main/volume.c` for this computer, and `test_files.c` with them.
    Then the same again with SQLite on top, and `main/mend.c`: `test_sqlite.c`."""
    folder, fatfs = os.path.join(WORK, "files"), os.path.join(run.IDF, "components", "fatfs")
    os.makedirs(os.path.join(folder, "freertos"))
    for name in ("esp_check", "esp_err", "esp_heap_caps", "esp_log", "esp_rom_crc", "esp_vfs",
                 "esp_vfs_ops", "freertos/FreeRTOS", "freertos/semphr", "freertos/task"):
        with open(os.path.join(folder, name + ".h"), "w") as file:
            file.write('#include "test_files.h"\n')
    for name in ("files.c", "volume.c"):
        with open(os.path.join(run.HERE, "main", name)) as file:
            code = file.read()
        # What is not the same here and in ESP-IDF: see `test_files.h`.
        for theirs, ours in (("off_t", "int32_t"), ("DIR", "struct vdir")):
            code = re.sub(rf"\b{theirs}\b", ours, code)
        with open(os.path.join(folder, name), "w") as file:
            file.write(code)
    parts = [os.path.join(fatfs, *name) for name in (
        ("src", "ff.c"), ("src", "ffunicode.c"), ("diskio", "diskio.c"))]
    sqlite, its_header = sqlite_as_there(folder)
    compile_it = ["cc", "-O2", "-g", "-w", "-D_GNU_SOURCE", *(f"-I{path}" for path in (
        folder, run.HERE, os.path.join(run.HERE, "main"), os.path.join(run.BUILD, "config"),
        os.path.join(fatfs, "src"), os.path.join(fatfs, "diskio"), its_header))]
    parts += [os.path.join(folder, name) for name in ("files.c", "volume.c")]
    test, with_sqlite = (os.path.join(folder, name) for name in ("test_files", "test_sqlite"))
    run.run([*compile_it, "-o", test, f"{test}.c".replace(folder, run.HERE), *parts, "-lpthread"])
    # The calls that it makes go to the card there, and to that of the test here. Some compilers
    # put others in their place unless told not to.
    mend = os.path.join(folder, "mend.o")
    run.run([*compile_it, "-U_FORTIFY_SOURCE", "-Dusleep=card_wait",
             *(f"-D{call}=card_{call}" for call in ("open", "close", "pread", "pwrite", "fstat")),
             "-c", "-o", mend, os.path.join(run.HERE, "main", "mend.c")])
    run.run([*compile_it, "-o", with_sqlite, f"{with_sqlite}.c".replace(folder, run.HERE), *parts,
             mend, sqlite, "-lpthread", "-ldl", "-lm"])
    return all([by_chance("files", test, rounds, 20),
                by_chance("SQLite on them", with_sqlite, 3 * rounds, 12),
                reused(test, folder)])


def by_chance(what, test, rounds, starts):
    """Runs one of the two on as many cards at once as this computer has processors."""
    folder = os.path.dirname(test)

    def lane(number):
        # Few sectors to a cluster, so that small files change much of the tables. Of those
        # there are two, but one is allowed.
        card = os.path.join(folder, f"{number}.img")
        run.run(["mkfs.fat", "-C", "-F", "32", "-s", str(1 + number % 2),
                 "-f", str(2 - number // 2 % 2), card, str(40960 * (1 + number % 2))],
                stdout=subprocess.DEVNULL)
        done = subprocess.run([test, card, str(number * rounds), str(rounds)],
                              stdout=subprocess.PIPE, text=True)
        os.remove(card)
        return done

    begun, lanes, opened, shut = time.monotonic(), os.cpu_count() or 2, 0, 0
    with concurrent.futures.ThreadPoolExecutor(lanes) as pool:
        all_done = list(pool.map(lane, range(lanes)))
    said = "".join(done.stdout for done in all_done)
    cards, cuts, wrong = (sum(map(int, some)) for some in zip(*re.findall(
        r"^(\d+) cards, (\d+) cuts, (\d+) wrong$", said, re.M)))
    print(f"{what}: {cards} cards, started up to {starts} times each, cut off {cuts} times, in "
          f"{time.monotonic() - begun:.0f} s: {wrong} wrong")
    for one, other in re.findall(r"^(\d+) stores were opened again .* and (\d+) not$", said, re.M):
        opened, shut = opened + int(one), shut + int(other)
    if opened:
        print(f"{what}: {opened} stores were opened again though a sector that a cut had left could "
              f"not be read, and {shut} were left as they were")
    print("".join(re.findall("^card .*\n", said, re.M)), end="")
    fell = any(done.returncode for done in all_done)
    return cards == rounds * lanes and cuts > cards and not fell and not wrong \
        and shut * 5 <= opened


def reused(test, folder):
    """The power goes while a file is made in a folder. Then a computer deletes that folder and
    fills the card with a file, which has to be as it was after the next start."""
    card, mine, back = (os.path.join(folder, name) for name in ("a.img", "mine", "back"))
    with open(mine, "wb") as file:
        file.write(os.urandom(38 << 20))
    cuts, given_up, wrong = 0, 0, []
    for kind, how in enumerate(NOISE.values()):
        for after in itertools.count():
            run.run(["mkfs.fat", "-C", "-F", "32", "-s", "1", card, "40960"],
                    stdout=subprocess.DEVNULL)
            if subprocess.run([test, card, "folder", str(after), str(kind)]).returncode == 0:
                os.remove(card)
                break
            quietly = {"stderr": subprocess.DEVNULL}
            if subprocess.run(["mdeltree", "-i", card, "::taken"], **quietly).returncode \
                    or subprocess.run(["mcopy", "-i", card, mine, "::mine"], **quietly).returncode:
                os.remove(card)  # a table is noise, and the computer will have none of it
                continue
            said = run.run([test, card, "start"], stdout=subprocess.PIPE, text=True).stdout
            run.run(["mcopy", "-n", "-i", card, "::mine", back])
            cuts += 1
            given_up += "is given up" in said
            if not filecmp.cmp(mine, back, shallow=False):
                wrong.append(f"cut after {after} sectors, the last {how}")
            os.remove(card)
    print(f"files: {cuts} cuts in a folder that a computer then had for a file: {len(wrong)} "
          f"files wrong; {given_up} changes were given up", *wrong, sep="\n  ")
    return cuts > 0 and given_up > 0 and not wrong


def emulate(card, seconds, *ends):
    """Runs the firmware until it says that it is done, or one of `ends`, and returns all it
    says."""
    process = subprocess.Popen(run.emulator(card, "--timeout", f"{seconds}s"),
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                               errors="replace")
    said = []
    for line in process.stdout:
        said.append(line)
        if line.startswith(("DONE: ", *ends)):
            break
    process.kill()
    process.wait()
    return "".join(said)


def to_compare(text):
    return [line for line in text.splitlines() if line.startswith("= ")]


def same():
    folder = os.path.join(WORK, "same")
    os.mkdir(folder)
    shutil.copy(repo_car(), folder)
    expected = to_compare(here("all", folder))
    card = os.path.join(WORK, "same.img")
    run.make_card(card, {"job": "trial"}, files=[(repo_car(), "repo.car")])
    begun = time.monotonic()
    said = emulate(card, 600)
    found = to_compare(said)
    for line in MEMORY.findall(said):
        print(line)
    if found != expected or fell(said) or "DONE: well" not in said:
        print("\n".join(said.splitlines()[-30:]))
        for mine, its in zip(expected + [None] * len(found), found):
            if mine != its:
                sys.exit(f"same: here   {mine}\n      there  {its}")
        sys.exit(f"same: {len(found)} of {len(expected)} lines came")
    print(f"same: {len(found)} lines, all alike, in {time.monotonic() - begun:.0f} s")
    damage = check_card(card)
    print("\n".join(damage) or "same: and the card's file system is whole")
    return not damage


def journal_of(sector):
    """The change that is whole in a card's journal: where each sector belongs, and what it is to
    have. `sector` reads one of the card's. See `struct head` in `main/volume.c`."""
    head = sector(16)
    is_one, volume, count, *places = struct.unpack("<16s17I", head[:84])
    if is_one.rstrip(b"\0") != b"solarpds change" or not 0 < count <= 15 \
            or volume != int.from_bytes(sector(0)[67:71], "little"):
        return []
    changes = [sector(17 + n) for n in range(count)]
    if zlib.crc32(b"".join(changes), zlib.crc32(head[:392])) != int.from_bytes(head[392:396], "little"):
        return []
    return list(zip(places, changes))


@contextlib.contextmanager
def finished(card):
    """Within this the card is as the firmware's next start will find it once it has done the
    change that is whole in its journal: see `main/volume.c`. Afterwards it is as it was, so
    that the firmware has this to do itself."""
    with open(card, "r+b") as file:
        def sector(number, new=None):
            file.seek(512 * number)
            if new is None:
                return file.read(512)
            file.write(new)
            file.flush()

        before, changes = {}, journal_of(sector)
        # One sector may be spoilt. That nobody else has written there is known here.
        for place, change in changes:
            before[place] = sector(place)
            sector(place, change)
        try:
            yield
        finally:
            for place, old in before.items():
                sector(place, old)


def by_hand(card, *commands):
    """Does something to a card as whoever has it in a computer: `commands` are of mtools. A change that
    is whole in the journal is done before that, and is then not there any more."""
    with open(card, "r+b") as file:
        def sector(number):
            file.seek(512 * number)
            return file.read(512)

        for place, change in journal_of(sector):
            file.seek(512 * place)
            file.write(change)
        file.seek(512 * 16)
        file.write(bytes(512))
    for name, *words in commands:
        run.run([name, "-i", card, *words])


def tell(card, settings, cut=""):
    """`run.tell`, on a card that may have been cut off while its folder was being written. Returns
    what the settings are then.

    `cut` is what the firmware said as it was cut off in the middle of a sector. Then the card may
    be unable to read that, until it is written again, and in half of the cases it is. The
    tables and folders are not for this: the journal is, and `test_files.c` has that."""
    where = re.search(r"CUT: at sector (\d+)", cut)
    if where and int(where[1]) % 2:
        with open(card, "rb") as file:
            def sector(number):
                file.seek(512 * number)
                return file.read(512)

            first, places = sector(0), [place for place, _ in journal_of(sector)]
            # The sectors that are set aside, and two tables of so many each.
            files_from = int.from_bytes(first[14:16], "little") + first[16] * int.from_bytes(
                first[36:40], "little")
        if int(where[1]) >= files_from and int(where[1]) not in places:
            settings = {**settings, "unread": where[1]}
    with finished(card):
        run.tell(card, settings)
    return settings


def check_card(card, stopped=False):
    """Has this computer look at the card's file system, and returns what is wrong.

    If the firmware was stopped, it is not wrong for room to be taken that is nobody's, or
    more of it than a file is long, or for the second of the two tables to be behind the
    first: that is how a file that was growing, or that had no name any more, is left, and it
    does no harm."""
    done = subprocess.run(["fsck.fat", "-n", card], stdout=subprocess.PIPE, text=True)
    fine = (r"fsck\.fat|.*files, \d+/\d+ clusters|Free cluster summary|  ?\(?[Aa]uto-"
            r"|Leaving filesystem unchanged|Dirty bit is set|  Automatically|$")
    said = done.stdout
    if stopped:
        fine += (r"|Reclaimed \d+ unused clusters? .*|FATs differ but appear to be intact"
                 r"|  Using first FAT")
        said = re.sub(r"^/.*\n  File size is \d+ bytes, cluster chain length is > \d+ bytes\."
                      r"\n  Truncating file to \d+ bytes\.$", "", said, flags=re.M)
    wrong = [line for line in said.splitlines() if not re.match(fine, line)]
    if not re.search(r"^.*: \d+ files, \d+/\d+ clusters$", said, re.M):
        wrong.append(f"fsck.fat did not get to its end ({done.returncode})")
    return wrong


def text_of(card, name):
    """What a file on the card holds, or None if there is none."""
    done = subprocess.run(["mtype", "-i", card, f"::{name}"], stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL)
    return done.stdout if done.returncode == 0 else None


# For each thing that may be cut off, what may be under the name it takes from and under the
# name it gives to: see `renaming` in `app/src/files.rs`.
OLD, NEW = b"o" * 90_000, b"n" * 70_000
RENAMES = {
    "new": ((NEW, b"", None), (NEW, None)),
    "open": ((NEW, b"", None), (NEW, None)),
    "onto": ((NEW, b"", None), (OLD, NEW)),
    "both-open": ((NEW, b"", None), (OLD, NEW)),
    "delete": ((NEW,), (OLD, b"", None)),
    "shorten": ((NEW,), (OLD, OLD[:40_000])),
}
# And what is there when nothing was cut off.
RENAMED = {
    "new": (None, NEW), "open": (None, NEW), "onto": (None, NEW), "both-open": (None, NEW),
    "delete": (NEW, None), "shorten": (NEW, OLD[:40_000]),
}


def written_elsewhere(card):
    """The card goes into a computer before the firmware has finished the change in its journal.
    What the computer writes there has to be there after the next start."""
    with open(card, "rb") as file:
        def sector(number):
            file.seek(512 * number)
            return file.read(512)

        if not journal_of(sector):
            return []
    other, mine = card + ".other", card + ".txt"
    run.run(["cp", "--sparse=always", card, other])
    with open(mine, "w") as file:
        file.write("written on a computer\n" * 5_000)
    run.run(["mcopy", "-i", other, mine, "::mine.txt"])
    # One entry of a folder and nothing else.
    for name in ("from", "to"):
        subprocess.run(["mattrib", "-i", other, "+h", f"::{name}"], stderr=subprocess.DEVNULL)
    tell(other, {"job": "files"})
    said = emulate(other, 60)
    wrong = fell(said) + ([] if "DONE: well" in said else ["it did not start again"])
    ELSEWHERE.append(card)
    with open(mine, "rb") as file:
        if text_of(other, "mine.txt") != file.read():
            wrong.append("what the computer wrote is not there any more")
    found = subprocess.run(["fsck.fat", "-n", other], stdout=subprocess.PIPE, text=True).stdout
    if "share clusters" in found:
        wrong.append("two files have the same place on the card")
    if "is given up" in said:
        GIVEN_UP.append(card)
    os.remove(mine)
    if not wrong:
        os.remove(other)
    return [f"after a computer: {line}" for line in wrong]


ELSEWHERE = []  # the cards that a computer wrote to while there was a change in the journal
GIVEN_UP = []   # those of them on which that change was given up
MENDED = []  # what the firmware said of sectors of the store that it had to write anew
# How the sector is left that was being written when the power went: `noise` in the settings.
NOISE = {"": "as it was", "yes": "noise", "torn": "partly written"}


def say_mended():
    if MENDED:
        print(f"   in {len(MENDED)} of those the firmware wrote a sector of the store anew that the cut "
              "had left so that it could not be read")
    MENDED.clear()


def rename():
    def one(kind, sectors, noise):
        """Cuts this off after so many sectors. Says whether there were as many, and what is
        wrong."""
        name = f"{kind}, after {sectors} sectors" + (f", the last {NOISE[noise]}" if noise else "")
        card = os.path.join(WORK, f"rename-{kind}-{sectors}-{noise or 'cut'}.img")
        run.make_card(card, {"job": "rename", "kind": kind, "noise": noise,
                             "cut_from_first_write": sectors})
        said = emulate(card, 60, "CUT: ")
        cut_off = "CUT: " in said
        wrong = fell(said) + ([] if cut_off or "DONE: well" in said else ["it had no end"])
        with finished(card):
            found = tuple(text_of(card, name) for name in ("from", "to"))
            damage = check_card(card, stopped=cut_off)
        wrong += damage
        if cut_off:
            # A computer that finds noise where a folder should be has no use for the card.
            wrong += [] if noise else written_elsewhere(card)
            if any(one not in may for one, may in zip(found, RENAMES[kind])):
                wrong.append("a name has what it should not")
            if NEW not in found:
                wrong.append("the file is lost")
        elif found != RENAMED[kind]:
            wrong.append("it was not cut off, and did not do it")
        # The next start puts away what is left, and then a few files are written.
        tell(card, {"job": "files"})
        said = emulate(card, 60)
        wrong += fell(said) + ([] if "DONE: well" in said else ["it did not start again"])
        if found != tuple(text_of(card, name) for name in ("from", "to")):
            wrong.append("the next start changed what a name has")
        wrong += check_card(card, stopped=True)
        if text_of(card, "gone/1") is not None:
            wrong.append("what was deleted is still there")
        if not wrong:
            os.remove(card)
        return cut_off, [f"{name}: {line}" for line in wrong]

    wrong, count, begun = [], 0, time.monotonic()
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count() or 2) as pool:
        for kind in RENAMES:
            sectors, more = 1, True
            while more:
                places = [(n, noise) for n in range(sectors, sectors + 8) for noise in NOISE]
                some = list(pool.map(lambda place, kind=kind: one(kind, *place), places))
                sectors += 8
                more = all(cut_off for cut_off, _ in some)
                count += sum(cut_off for cut_off, _ in some)
                wrong += [line for _, lines in some for line in lines]
                if sectors == 9 and not some[0][0]:
                    wrong.append(f"{kind}: it was not cut off at all")
    print(f"rename: cut off at {count} places, in {time.monotonic() - begun:.0f} s: "
          f"{len(wrong)} wrong; a computer wrote to {len(ELSEWHERE)} cards that had a change in their "
          f"journal, and {len(GIVEN_UP)} of the changes were given up")
    print("\n".join(wrong), end="\n" if wrong else "")
    return not wrong and bool(GIVEN_UP)


def steps(count):
    """The commit after each of the writer's first steps, as this computer makes them."""
    folder = os.path.join(WORK, "steps")
    os.mkdir(folder)
    commits = [line.split()[2] for line in here("steps", folder, str(count)).splitlines()
               if line.startswith("WROTE ")]
    shutil.rmtree(folder)
    return commits


def copy_store(card, folder):
    """Copies the store from a card to a new folder, with the names as Linux has them."""
    shutil.rmtree(folder, ignore_errors=True)
    os.mkdir(folder)
    names = subprocess.run(["mdir", "-b", "-i", card, "::"], stdout=subprocess.PIPE,
                           stderr=subprocess.DEVNULL, text=True, errors="replace")
    for name in names.stdout.split():
        if name.removeprefix("::/").startswith("solar.db"):
            subprocess.run(["mcopy", "-s", "-n", "-i", card, name.rstrip("/"), folder])
    blobs = os.path.join(folder, "solar.db.blobs")
    for name in os.listdir(blobs) if os.path.isdir(blobs) else []:
        os.rename(os.path.join(blobs, name), os.path.join(blobs, card_tool.from_card(name)))


def left(card, folder, reference):
    """What the card's store has on it: how far the writer came by it, as a step and its
    commit, or None if it had not begun; and what is wrong. `reference` is the folder of a
    store that is written here up to the same step, without being stopped."""
    copy_store(card, folder)
    if not os.path.exists(os.path.join(folder, "solar.db")):
        return None, []
    done = subprocess.run([ON_A_COMPUTER, "left", folder], stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True)
    found = FOUND.search(done.stdout)
    wrong = [] if done.returncode == 0 else done.stdout.splitlines()[-1:]
    if found and not wrong:
        os.makedirs(reference, exist_ok=True)
        theirs, ours = to_compare(done.stdout), to_compare(here("advance", reference, found[1]))
        if theirs != ours:
            wrong = ["not as written here: " + "; ".join(set(theirs) - set(ours))]
    return (int(found[1]), found[2]) if found else None, wrong


class Writer:
    """A card that the firmware writes on, and is stopped at, time after time."""

    def __init__(self, name, expected, port=None):
        self.port, self.drawn = port, 0  # for a display, and how many pictures it got
        self.card = os.path.join(WORK, f"{name}.img")
        self.folder = os.path.join(WORK, name)
        self.reference = os.path.join(WORK, f"{name}-reference")
        self.expected = expected
        self.random = random.Random(name)
        self.start_again()

    def start_again(self):
        """A new card, with nothing on it."""
        run.make_card(self.card, {"job": "write"})
        shutil.rmtree(self.reference, ignore_errors=True)
        self.last = None  # the last step that the firmware said is written
        self.failures = 0
        self.cut = ""  # what it said as it was cut off, if that left a sector spoilt

    def run(self, settings, seconds, cut=False):
        """Starts the firmware and reads what it says until it says `CUT`, if it is to be cut
        off, or, this many seconds after its first write, is killed. It is never asked to
        stop. If the last write failed it has some more seconds for one that does not."""
        more = ["--timeout", "300s"]
        if self.port:
            settings = {**settings, "screen": "on", "redraw": "yes"}
            more += ["--cosim-tcp", f"127.0.0.1:{self.port}"]
        tell(self.card, {"job": "write", **settings}, self.cut)
        self.cut = ""
        process = subprocess.Popen(run.emulator(self.card, *more),
                                   stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                   text=True, errors="replace")
        screen = self.port and display.Display(self.port)
        wrong, begun, starts, was_cut = [], self.last, 0, False
        went_on = threading.Event()  # not set while the last that it said is `FAILED`

        def stop():
            if not went_on.wait(20):
                wrong.append("it did not go on after a failure")
            process.kill()

        killer = threading.Timer(seconds, stop)
        for line in process.stdout:
            if not line.endswith("\n"):
                break
            starts += line.startswith("rst:")
            if line.startswith("the store: sector "):
                MENDED.append(line)
            if line.startswith("FOUND "):
                wrong += self.compare(int(line.split()[1]), line.split()[2])
                self.last = int(line.split()[1])
            elif line.startswith("WROTE "):
                self.last = int(line.split()[1])
                went_on.set()
                if not killer.ident:
                    killer.start()
                if self.expected[self.last] != line.split()[2]:
                    wrong.append(f"step {self.last} came to another commit")
            elif line.startswith("FAILED "):
                self.failures += 1
                went_on.clear()
                if "fail_one_in" not in settings:
                    wrong.append(line.strip())
            elif line.startswith("DONE: ") or starts > 1 or (
                    FELL.search(line) and not line.startswith("rst:")):
                wrong.append(line.strip())
                break
            elif line.startswith("CUT: "):
                was_cut = True
                self.cut = line if settings.get("noise") else ""
                break
        if process.poll() not in (None, -signal.SIGKILL):
            wrong.append(f"the emulator ended by itself, with {process.returncode}")
        if was_cut != cut:
            wrong.append("it was cut off, and not asked to be" if was_cut else "it was not cut off")
        if not cut and not killer.ident:
            wrong.append("it wrote nothing")
        process.kill()
        killer.cancel()
        # What it had said by then and nobody had read yet counts as said.
        for line in process.stdout:
            if line.startswith("WROTE ") and line.endswith("\n"):
                self.last = int(line.split()[1])
            elif FELL.search(line) and not line.startswith("rst:"):
                wrong.append(line.strip())
        process.wait()
        if screen:
            wrong += screen.wrong
            self.drawn += screen.pictures
            screen.close()
        return wrong, (self.last or 0) - (begun or 0)

    def compare(self, step, commit):
        """Whether the store may be at this step: the last that was said, or the one after,
        which may have been written and not said."""
        if self.expected[step] != commit:
            return [f"the store is at step {step} with a commit that is not its"]
        if step not in ((0,) if self.last is None else (self.last, self.last + 1)):
            return [f"the store is at step {step}, and {self.last} was said to be written"]
        return []

    def look(self):
        """What is wrong with the card, as this computer sees it."""
        with finished(self.card):
            damage = check_card(self.card, stopped=True)
            found, wrong = left(self.card, self.folder, self.reference)
        if found:
            wrong += self.compare(*found)
        elif self.last is not None and not wrong:
            wrong = ["the store is gone"]
        return damage, wrong


def many(name, rounds, one, port=None):
    """Has some writers do `one` round after round, and says how it went. If there is a `port`,
    each has a display too, on that and those after it."""
    expected = steps(4000)
    at_once = max(1, (os.cpu_count() or 2) - 1)
    begun = time.monotonic()

    def work(number):
        writer = Writer(f"{name}-{number}", expected, port and port + number)
        results = []
        for _ in range(number, rounds, at_once):
            wrong, wrote = one(writer)
            damage, more = writer.look()
            results.append((wrote, damage, wrong + more))
            if damage or wrong or more:
                os.rename(writer.card, f"{writer.card}.{len(results)}.wrong")
                writer.start_again()
        return results, writer.failures, writer.drawn

    with concurrent.futures.ThreadPoolExecutor(at_once) as pool:
        parts = list(pool.map(work, range(at_once)))
    results = [one for some, _, _ in parts for one in some]
    wrote, failures = sum(wrote for wrote, _, _ in results), sum(some for _, some, _ in parts)
    drawn = sum(some for _, _, some in parts)
    print(f"{name}: {len(results)} times, with {wrote} steps written"
          + (f" and {failures} that failed first" if failures else "")
          + (f" and {drawn} pictures drawn meanwhile" if port else "")
          + f", in {time.monotonic() - begun:.0f} s: the store was wrong "
          f"{sum(bool(wrong) for _, _, wrong in results)} times, the file system "
          f"{sum(bool(damage) for _, damage, _ in results)} times")
    say_mended()
    for _, damage, wrong in results:
        if damage or wrong:
            print("   ", "; ".join(wrong) or "the store is whole", "|", "; ".join(damage)[:300])
    if not wrote:
        print("    nothing was written at all")
    if port and not drawn:
        print("    nothing was drawn at all")
    return bool(wrote) and (drawn or not port) and all(not damage and not wrong for _, damage, wrong in results)


def kill(rounds, port=None):
    # Counted from its first write, so that the moment falls anywhere among them.
    return many("face-kill" if port else "kill", rounds,
                lambda writer: writer.run({}, writer.random.uniform(0, 1.0)), port)


def cut(rounds, noise=False, port=None):
    def one(writer):
        # One in five as it starts, when the files are opened or made and an earlier cut is
        # put right, and the others anywhere in some 25 steps.
        if writer.random.random() < 0.2:
            settings = {"cut_from_start": writer.random.randint(1, 60)}
        else:
            settings = {"cut_from_first_write": writer.random.randint(1, 5000)}
        left = random.choice(("yes", "torn")) if noise else ""
        return writer.run({**settings, "noise": left}, 60, cut=True)

    name = "noise" if noise else "cut"
    return many(f"face-{name}" if port else name, rounds, one, port)


def fail(rounds):
    def one(writer):
        # The card is asked three times for each thing.
        times = 1 if writer.random.random() < 0.5 else writer.random.randint(3, 9)
        return writer.run({"fail_one_in": 30 * times, "fail_times": times},
                          writer.random.uniform(0.5, 3.0))

    return many("fail", rounds, one)


# What both servers call themselves. No name that ends in `.test` is anybody's.
HOSTNAME = "pds.test"
IMPORTED = "did:plc:synthetic2222222222222222"
WRITTEN = "did:plc:trialtrialtrialtrialtria"


class Connection:
    """One connection to a server on this computer, for one request after another."""

    def __init__(self, port, hostname=None):
        self.socket = socket.create_connection(("127.0.0.1", port), timeout=60)
        self.file = self.socket.makefile("rb")
        self.hostname = hostname or HOSTNAME

    def ask(self, path, *lines, method="GET", body=b"", kind=None):
        """Sends a request, and returns the answer's status, its headers and its body."""
        head = [f"{method} {path} HTTP/1.1", f"Host: {self.hostname}", *lines]
        if body:
            head += [f"Content-Type: {kind or 'application/json'}", f"Content-Length: {len(body)}"]
        try:
            self.socket.sendall("\r\n".join([*head, "", ""]).encode() + body)
        except OSError:
            pass  # it can have been answered before all of it was sent
        return self.answer()

    def answer(self):
        """The answer to what was sent."""
        status = int(self.file.readline().split()[1])
        headers = {}
        while line := self.file.readline().strip().decode():
            name, value = line.split(":", 1)
            headers[name.lower()] = value.strip()
        if status == 101:
            return status, headers, b""
        if headers.get("transfer-encoding") == "chunked":
            pieces = []
            while size := int(self.file.readline(), 16):
                pieces.append(self.file.read(size))
                self.file.readline()
            self.file.readline()
            return status, headers, b"".join(pieces)
        body = self.file.read(size := int(headers.get("content-length", 0)))
        if len(body) < size:
            raise ValueError(f"{len(body)} bytes came of {size}")
        return status, headers, body

    def subscribe(self, cursor):
        """Becomes a reader of the firehose, from now on if there is no cursor."""
        after = "" if cursor is None else f"?cursor={cursor}"
        status, _, _ = self.ask(
            f"/xrpc/com.atproto.sync.subscribeRepos{after}", "Connection: Upgrade",
            "Upgrade: websocket", "Sec-WebSocket-Version: 13",
            "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==")
        if status != 101:
            raise ValueError(f"the firehose answered {status}")

    def frame(self):
        """The next frame of the firehose, as its kind and what it holds."""
        kind, size = self.file.read(2)
        if size >= 126:
            size = int.from_bytes(self.file.read(2 if size == 126 else 8))
        return kind & 15, self.file.read(size)

    def close(self):
        self.file.close()
        self.socket.close()


def a_store(folder):
    """Makes a store on this computer, with a repo that came in and one that was written."""
    os.mkdir(folder)
    shutil.copy(repo_car(), folder)
    here("all", folder)
    for name in os.listdir(folder):
        if name.endswith(".car"):
            os.remove(os.path.join(folder, name))
    give_pages(os.path.join(folder, "solar.db"), IMPORTED, WRITTEN)


def give_pages(store, *dids):
    """Switches on the page that anybody can open, as an account's settings do."""
    with contextlib.closing(sqlite3.connect(store)) as database, database:
        for did in dids:
            database.execute("INSERT INTO secret (name, value) VALUES (?, x'a0')", (f"page:{did}",))


def put_on(card, folder):
    """Puts a copy of a store on a card, as `card.py put` does. That writes to a folder, which
    is where a real card would be mounted."""
    copy, mounted = folder + "-to-go", folder + "-card"
    shutil.copytree(folder, copy)
    os.mkdir(mounted)
    card_tool.put(os.path.join(copy, "solar.db"), mounted, anywhere=True)
    fill(card, mounted)
    shutil.rmtree(copy)
    shutil.rmtree(mounted)


def fill(card, mounted):
    """Copies all that is in a folder to a card's image."""
    run.run(["mcopy", "-s", "-i", card, *(os.path.join(mounted, name) for name in os.listdir(mounted)),
             "::"])


def questions(port):
    """What to ask both: a bit of everything that needs no signing in."""
    linux = Connection(port)

    def json_of(path):
        status, _, body = linux.ask(path)
        return json.loads(body) if status == 200 else {}

    asked = ["/", "/xrpc/_health", "/xrpc/com.atproto.server.describeServer",
             "/.well-known/oauth-protected-resource", "/.well-known/oauth-authorization-server",
             "/robots.txt", "/nothing/here", "/xrpc/com.atproto.sync.listRepos",
             "/xrpc/com.atproto.repo.getRecord?repo=nobody", "/xrpc/app.bsky.feed.getTimeline"]
    for did in (IMPORTED, WRITTEN):
        for call in ("getRepo", "getLatestCommit", "getRepoStatus", "listBlobs"):
            asked.append(f"/xrpc/com.atproto.sync.{call}?did={did}")
        asked.append(f"/xrpc/com.atproto.repo.describeRepo?repo={did}")
        collections = json_of(asked[-1]).get("collections") or [
            "app.bsky.feed.post", "app.bsky.feed.like", "app.bsky.actor.profile"]
        for collection in collections:
            of = f"repo={did}&collection={collection}"
            asked.append(f"/xrpc/com.atproto.repo.listRecords?{of}&limit=100")
            for record in json_of(asked[-1]).get("records", [])[:12]:
                rkey = record["uri"].rsplit("/", 1)[1]
                asked.append(f"/xrpc/com.atproto.repo.getRecord?{of}&rkey={rkey}")
                asked.append(f"/xrpc/com.atproto.sync.getRecord?did={did}"
                             f"&collection={collection}&rkey={rkey}")
        for cid in json_of(f"/xrpc/com.atproto.sync.listBlobs?did={did}").get("cids", []):
            asked.append(f"/xrpc/com.atproto.sync.getBlob?did={did}&cid={cid}")
        asked += [f"/@{did}", f"/@{did}/feed"]
        page = linux.ask(asked[-2])
        if page[0] != 200:
            sys.exit(f"the page of {did} is a {page[0]}")
        # A post alone, what is older, and a picture, if it has them.
        asked += dict.fromkeys(re.findall(
            r'href="(/@[^"/?]+(?:/post/|/picture/|\?before=)[^"]+)"', page[2].decode()))
    linux.close()
    return asked


class Served:
    """A server that was started here, stopped at the end. It has started once it says `begun`."""

    def __init__(self, command, begun, log, patience=60):
        with open(log, "wb") as to:
            self.process = subprocess.Popen(command, stdout=to, stderr=subprocess.STDOUT)
        self.log = log
        if not self.until(begun, patience):
            self.process.kill()
            sys.exit(f"it did not start:\n{self.said()[-3000:]}")

    def until(self, words, patience):
        """Waits until it says this. False if it does not, or comes to an end."""
        until = time.monotonic() + patience
        while words not in self.said():
            if self.process.poll() is not None or "DONE: " in self.said() or time.monotonic() > until:
                return False
            time.sleep(0.1)
        return True

    def said(self):
        with open(self.log, encoding="utf-8", errors="replace") as file:
            return file.read()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.process.kill()
        self.process.wait()


def serve(power):
    folder = os.path.join(WORK, "served")
    a_store(folder)
    card = os.path.join(WORK, "serve.img")
    run.make_card(card, {"job": "serve", "hostname": HOSTNAME, "ssid": run.SSID, "watch": "yes",
                         "password": run.PASSWORD, "time": int(time.time()), "writes": "closed",
                         "power": power})
    put_on(card, folder)
    linux, chip = 18081, 18080
    with Served([solarpds(), "serve", os.path.join(folder, "solar.db"), "--hostname", HOSTNAME,
                 "--listen", f"127.0.0.1:{linux}", "--waking"], "listening on ",
                os.path.join(WORK, "linux.log")), \
         Served(run.emulator(card, net=f"user,hostfwd=tcp:127.0.0.1:{chip}-:80"), "SERVING: ",
                os.path.join(WORK, "chip.log")) as board:
        fine = compare_answers(linux, chip)
        fine = compare_firehoses(linux, chip) and fine
        time.sleep(1)
        print("serve: with one at a time:", *lows(board.said()))
        for _ in range(4):
            fine = many_at_once(linux, chip) and fine
            time.sleep(1)
            print("serve: after that:", *lows(board.said()))
        fine = too_many(chip) and fine
        time.sleep(1)
        print("serve: after that:", *lows(board.said()))
        fine = one_after_another(chip, board) and fine
        said = board.said()
    if fell(said) or "DONE: " in said:
        print(said[-3000:])
        return False
    with finished(card):
        damage = check_card(card, stopped=True)
    print("\n".join(damage) or "serve: the card's file system is whole")
    return fine and not damage


def lows(said):
    """The least memory there was, from the last line that says so."""
    chip, outside = re.search(r"chip free \d+ lowest (\d+) .*outside free \d+ lowest (\d+)",
                              MEMORY.findall(said)[-1]).groups()
    return [f"at least {int(chip):,} bytes free on the chip, {int(outside):,} outside"]


def compare_answers(linux, chip):
    asked = questions(linux)
    ports = [Connection(linux), Connection(chip)]
    different, answered, took = 0, {}, [0.0, 0.0]
    for path in asked:
        answers = []
        for n, connection in enumerate(ports):
            begun = time.monotonic()
            status, headers, body = connection.ask(path)
            took[n] += time.monotonic() - begun
            # What the page says of the time and the power is another matter.
            body = re.sub(rb"<header>.*?</header>", b"", body, flags=re.S)
            answers.append((status, headers.get("content-type"), body))
        answered[answers[0][0]] = answered.get(answers[0][0], 0) + 1
        if answers[0] != answers[1]:
            different += 1
            print(f"serve: {path}\n   here   {answers[0]!r:.300}\n   there  {answers[1]!r:.300}")
    print(f"serve: {len(asked)} requests, {different} answered otherwise than on Linux; by status "
          f"{answered}; {took[0]:.1f} s here and {took[1]:.1f} s in the emulator")
    for connection in ports:
        connection.close()
    # What changes something, each on a connection of its own: it may be closed after a refusal.
    for call, body in (
            ("server.createSession", {"identifier": "nobody.test", "password": "none"}),
            ("repo.createRecord", {"repo": WRITTEN, "collection": "app.bsky.feed.post", "record": {}}),
            ("repo.uploadBlob", {"not": "a blob"})):
        answers = []
        for port in (linux, chip):
            connection = Connection(port)
            answers.append(connection.ask(f"/xrpc/com.atproto.{call}", method="POST",
                                          body=json.dumps(body).encode())[::2])
            connection.close()
        print(f"serve: {call}: {answers[1][0]} {answers[1][1].decode()[:80]}")
        if answers[0] != answers[1] or answers[0][0] < 400:
            different += 1
            print(f"serve: and on Linux: {answers[0]}")
    return not different


def compare_firehoses(linux, chip):
    frames = []
    for port in (linux, chip):
        reader = Connection(port)
        reader.subscribe(0)
        reader.socket.settimeout(5)
        got = []
        try:
            while True:
                got.append(reader.frame())
        except TimeoutError:
            pass
        reader.close()
        frames.append(got)
    same = frames[0] == frames[1]
    print(f"serve: the firehose from the beginning: {len(frames[1])} frames, "
          f"{sum(len(body) for _, body in frames[1]):,} bytes, "
          f"{'the same as' if same else f'not the {len(frames[0])} there are'} on Linux")
    return same and len(frames[0]) > 0


def many_at_once(linux, chip):
    """Two readers of the firehose, two exports, and as many as there is room for who read
    records, all together and several times over."""
    expected = {}
    first = Connection(linux)
    records = [path for path in questions(linux) if "getRecord" in path or "listRecords" in path]
    export = f"/xrpc/com.atproto.sync.getRepo?did={IMPORTED}"
    for path in [export, *records]:
        expected[path] = first.ask(path)[::2]
    first.close()
    readers = [Connection(chip) for _ in range(2)]
    for reader in readers:
        reader.subscribe(0)

    def work(paths):
        connection = Connection(chip)
        wrong = [path for path in paths if connection.ask(path)[::2] != expected[path]]
        connection.close()
        return wrong

    begun = time.monotonic()
    jobs = [[export] * 3] * 2 + [records[n::8] for n in range(8)]
    with concurrent.futures.ThreadPoolExecutor(len(jobs)) as pool:
        wrong = [path for some in pool.map(work, jobs) for path in some]
    for reader in readers:
        reader.close()
    print(f"serve: {sum(map(len, jobs))} requests on {len(jobs)} connections, with 2 firehose "
          f"readers: {len(wrong)} wrong, in {time.monotonic() - begun:.1f} s")
    print("\n".join(wrong[:5]), end="\n" if wrong else "")
    return not wrong


def too_many(chip):
    """Three times as many connections as there is room for, all at once. Some have to be
    turned away, and afterwards it has to serve as before."""
    def work(_):
        try:
            connection = Connection(chip)
            status, _, _ = connection.ask("/xrpc/com.atproto.server.describeServer")
            time.sleep(1)
            connection.close()
            return status
        except (OSError, IndexError):
            return "cut off"

    with concurrent.futures.ThreadPoolExecutor(36) as pool:
        came = list(pool.map(work, range(36)))
    time.sleep(3)
    after = work(0)
    print(f"serve: 36 connections at once: {({one: came.count(one) for one in set(came)})}; "
          f"afterwards {after}")
    return after == 200 and 200 in came


def one_after_another(chip, board):
    """Hundreds of connections. What each took has to be free again when it is over: a chip
    that loses a hundred bytes each time has nothing left after a day."""
    def free():
        time.sleep(11)  # it says how much every ten seconds
        said = MEMORY.findall(board.said())[-1]
        return [int(free) for free in re.search(r"chip free (\d+) .*outside free (\d+)", said).groups()]

    def some():
        came = []
        for _ in range(200):
            connection = Connection(chip)
            came.append(connection.ask("/xrpc/com.atproto.server.describeServer",
                                       "Connection: close")[0])
            connection.close()
        return came.count(200)

    answered = some()  # the network stack remembers the last few dozen for two minutes
    before = free()
    answered += some()
    lost = [then - now for then, now in zip(before, free())]
    print(f"serve: 200 connections one after another took {lost[0]} bytes on the chip and {lost[1]} "
          f"outside that did not come back; {answered} of 400 were answered;", *lows(board.said()))
    return answered == 400 and lost[0] < 200 * 8 and lost[1] < 200 * 40


def solarpds():
    return os.path.join(run.ROOT, "target", "release", "solarpds")


def command(*words):
    """Runs `solarpds` on this computer, and returns what it says."""
    return run.run([solarpds(), *words], stdout=subprocess.PIPE, text=True).stdout


class Account:
    """An account made on this computer, as whoever has a board would."""

    def __init__(self, store, directory=None, hostname=HOSTNAME):
        self.handle = "alice.example.com"
        if directory:
            made = command("create-account", store, "--handle", self.handle, "--hostname",
                           hostname, "--plc", directory, "--any-handle")
            self.did = re.search(r"did:plc:\w+", made)[0]
        else:
            self.did = "did:plc:poststotheboard222222222"
            made = command("create-account", store, self.did)
        self.key = re.search(r"^signing key (\S+)", made, re.M)
        self.key = self.key and self.key[1]
        if not directory:
            document = os.path.dirname(store) + "-document.json"
            with open(document, "w") as file:
                json.dump({"id": self.did, "alsoKnownAs": [f"at://{self.handle}"],
                           "verificationMethod": [{
                               "id": f"{self.did}#atproto", "type": "Multikey",
                               "controller": self.did,
                               "publicKeyMultibase": self.key.removeprefix("did:key:")}]}, file)
            command("identity", store, document)
        self.app_password = command("app-password", store, self.did, "create", "trial").split(
            "\n")[0].split(": ")[-1]
        self.password = command("password", store, self.did).split("\n")[0].split(": ")[-1]


class Session:
    """Somebody who is signed in on a connection. `ask` makes the requests."""

    def __init__(self, connection, account, ask=None):
        self.connection, self.account, self.took = connection, account, []
        self.app_ask, self.tokens = ask, {}

    def sign_in(self):
        self.tokens = self.post("com.atproto.server.createSession", {
            "identifier": self.account.handle, "password": self.account.app_password})

    def ask(self, path, method="GET", body=b"", kind=None, token="accessJwt"):
        begun = time.monotonic()
        if self.app_ask:
            answer = self.app_ask(self.connection, path, method, body, kind)
        else:
            lines = [f"Authorization: Bearer {self.tokens[token]}"] if self.tokens else []
            answer = self.connection.ask(path, *lines, method=method, body=body, kind=kind)
        self.took.append(time.monotonic() - begun)
        if answer[0] != 200:
            raise ValueError(f"{path}: {answer[0]} {answer[2][:300]!r}")
        return answer[2]

    def get(self, call, **query):
        return json.loads(self.ask(f"/xrpc/{call}?{urllib.parse.urlencode(query)}"))

    def post(self, call, what=None, **more):
        said = self.ask(f"/xrpc/{call}", "POST", json.dumps(what).encode() if what else b"", **more)
        return json.loads(said) if said else None

    def create(self, collection="app.bsky.feed.post", **record):
        """Makes a record, and returns its address and its CID."""
        made = self.post("com.atproto.repo.createRecord", {
            "repo": self.account.did, "collection": collection,
            "record": {"$type": collection, "createdAt": "2026-12-29T00:00:00.000Z", **record}})
        return made["uri"], made["cid"]

    def create_with_image(self, size, number):
        """The same for a post with an image that no other has."""
        image = b"\xff\xd8\xff\xe0" + bytes((n * 31 + number) % 251 for n in range(size))
        said = self.ask("/xrpc/com.atproto.repo.uploadBlob", "POST", image, "image/jpeg")
        blob = json.loads(said)["blob"]
        post = self.create(text=f"with an image, {number}", embed={
            "$type": "app.bsky.embed.images", "images": [{"alt": "", "image": blob}]})
        return post, (blob["ref"]["$link"], image)


def check_store(card, folder, account, posts, blobs):
    """What is wrong with the store on a card, as SQLite and the Linux server see it, given
    what has to be in it: addresses of records with their CIDs, and blobs."""
    copy_store(card, folder)
    store = os.path.join(folder, "solar.db")
    with contextlib.closing(sqlite3.connect(store)) as database:
        found = database.execute("PRAGMA integrity_check").fetchone()[0]
    wrong = [] if found == "ok" else [f"SQLite finds: {found}"]
    car = os.path.join(folder, "repo.car")
    command("export", store, account.did, car)
    key = ["--key", account.key] if account.key else []
    checked = subprocess.run([REPOCHECK, car, *key], stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True)
    if checked.returncode:
        wrong.append(f"the repo: {checked.stdout.splitlines()[-1:]}")
    with Served([solarpds(), "serve", store, "--hostname", HOSTNAME, "--listen", "127.0.0.1:0"],
                "listening on ", os.path.join(folder, "server.log")) as server:
        connection = Connection(int(re.search(r"listening on \S+:(\d+)", server.said())[1]))
        for uri, cid in posts:
            did, collection, rkey = uri.removeprefix("at://").split("/")
            status, _, said = connection.ask(
                f"/xrpc/com.atproto.repo.getRecord?repo={did}&collection={collection}&rkey={rkey}")
            if status != 200 or json.loads(said)["cid"] != cid:
                wrong.append(f"{uri} was answered and is not there")
        for cid, bytes_of in blobs:
            status, _, said = connection.ask(
                f"/xrpc/com.atproto.sync.getBlob?did={account.did}&cid={cid}")
            if status != 200 or said != bytes_of:
                wrong.append(f"the blob {cid} was answered and is not there")
        connection.close()
    return wrong


def posts(rounds):
    """Each round starts the server anew on the card as the last one left it."""
    at_once = max(1, (os.cpu_count() or 2) - 1)
    begun = time.monotonic()

    def work(number):
        chance, results = random.Random(f"posts-{number}"), []
        folder, card = (os.path.join(WORK, f"posts-{number}{end}") for end in ("", ".img"))
        os.mkdir(folder)
        account = Account(os.path.join(folder, "solar.db"))
        run.make_card(card, {})
        put_on(card, folder)
        made, blobs, port, count, last = [], [], 18080 + number, 0, ""
        for turn in range(number, rounds, at_once):
            tell(card, {
                "job": "serve", "hostname": HOSTNAME, "ssid": run.SSID, "password": run.PASSWORD,
                # The emulator can be ahead of the clock here, and what is written is dated.
                "time": int(time.time()) + 600 * turn, "noise": list(NOISE)[turn % 3],
                "cut_from_serving": chance.randint(1, 3000)}, last)
            log, wrong, before = os.path.join(WORK, f"posts-{number}.log"), [], len(made)
            with Served(run.emulator(card, net=f"user,hostfwd=tcp:127.0.0.1:{port}-:80"),
                        "writes are open", log) as board:
                try:
                    session = Session(Connection(port), account)
                    # A card that is cut off answers nobody, and this is not to wait for long.
                    session.connection.socket.settimeout(20)
                    session.sign_in()
                    while "CUT: " not in board.said():
                        count += 1
                        if count % 5:
                            made.append(session.create(text=f"post {count}"))
                        else:
                            post, blob = session.create_with_image(3_000 + count * 977 % 90_000, count)
                            made.append(post)
                            blobs.append(blob)
                except (OSError, IndexError, ValueError) as error:
                    if "CUT: " not in board.said():
                        wrong.append(repr(error))
                said = board.said()
            MENDED.extend(re.findall("^the store: sector .*", said, re.M))
            wrong += fell(said) + re.findall("^DONE: .*", said, re.M)
            if "CUT: " not in said:
                wrong.append("it was not cut off")
            last = said if turn % 3 else ""
            with finished(card):
                damage = check_card(card, stopped=True)
                wrong += check_store(card, folder, account, made, blobs)
            results.append((len(made) - before, damage, wrong))
            if damage or wrong:
                os.rename(card, f"{card}.{turn}.wrong")
                break  # what comes after would only say it again
        return results

    with concurrent.futures.ThreadPoolExecutor(at_once) as pool:
        results = [one for some in pool.map(work, range(at_once)) for one in some]
    print(f"posts: cut off {len(results)} times, with {sum(count for count, _, _ in results)} posts "
          f"answered, in {time.monotonic() - begun:.0f} s: something was wrong "
          f"{sum(bool(damage or wrong) for _, damage, wrong in results)} times")
    say_mended()
    for _, damage, wrong in results:
        if damage or wrong:
            print("   ", "; ".join(wrong)[:600], "|", "; ".join(damage)[:300])
    return bool(sum(count for count, _, _ in results)) \
        and not any(damage or wrong for _, damage, wrong in results)


def pulled(turns=4):
    """What docs/esp32-c5.md asks of whoever has a board: `on_a_board.py` writes until the plug is
    pulled. The emulator is killed in its place."""
    folder, card, port = os.path.join(WORK, "pulled"), os.path.join(WORK, "pulled.img"), 18095
    on_a_board.make(folder, solarpds())
    os.mkdir(folder + "-store")
    shutil.copy(os.path.join(folder, "solar.db"), folder + "-store")
    run.make_card(card, {})
    put_on(card, folder + "-store")
    client = on_a_board.Board(f"http://127.0.0.1:{port}", folder)
    damage, stop = [], threading.Event()

    def power():
        """The board: on, and off a few seconds after something is written, until the last time."""
        for turn in range(turns + 1):
            tell(card, {"job": "serve", "hostname": HOSTNAME, "ssid": run.SSID,
                        "password": run.PASSWORD, "time": int(time.time()) + 600 * turn})
            with Served(run.emulator(card, net=f"user,hostfwd=tcp:127.0.0.1:{port}-:80"),
                        "writes are open", os.path.join(WORK, "pulled.log")) as board:
                before, until = len(client.answered), time.monotonic() + 600
                while turn < turns and len(client.answered) == before and time.monotonic() < until:
                    time.sleep(0.1)
                if turn < turns and len(client.answered) == before:
                    damage.append(f"nothing was written in ten minutes, after {turn} cuts")
                if not stop.wait(random.uniform(1, 12) if turn < turns else 600) and turn == turns:
                    damage.append("all that was written is not there ten minutes after the last cut")
                damage.extend(fell(board.said()) + re.findall("^DONE: .*", board.said(), re.M))
            with finished(card):
                damage.extend(check_card(card, stopped=True))

    with concurrent.futures.ThreadPoolExecutor(1) as pool:
        going = pool.submit(power)
        try:
            fine = on_a_board.cuts(client, turns)
        finally:
            stop.set()
        going.result()
    print("\n".join(damage) or "pulled: the card's file system was whole each time")
    return fine and not damage and len(client.answered) > turns


def let_in(app, connection, origin, account):
    """Signs somebody in to an app as a browser would: opens the page that the app sends them
    to, types the password, presses Allow, and hands the app the code."""
    status, _, page = connection.ask(app.push(connection, origin), "Accept: text/html",
                                     "Sec-Fetch-Site: cross-site")
    if status != 200:
        raise ValueError(f"the page that asks: {status} {page[:300]!r}")
    fields = dict(re.findall(r'<input type="hidden" name="([^"]*)" value="([^"]*)"', page.decode()))
    fields = {name: html.unescape(value) for name, value in fields.items()}
    body = urllib.parse.urlencode({**fields, "handle": account.handle, "password": account.password,
                                   "action": "allow"}).encode()
    status, headers, page = connection.ask(
        "/oauth/authorize", f"Origin: {origin}", "Sec-Fetch-Site: same-origin", method="POST",
        body=body, kind="application/x-www-form-urlencoded")
    if status != 303:
        raise ValueError(f"allowing the app: {status} {page[:300]!r}")
    answer = dict(urllib.parse.parse_qsl(headers["location"].split("?", 1)[1]))
    app.exchange(connection, origin, answer["code"])


@functools.cache
def the_world(**where):
    """The small internet, which there can only be one of."""
    sys.path += glob.glob(os.path.join(run.VENV, "lib", "python*", "site-packages"))
    from world import APPVIEW, World
    return World("atproto repo:app.bsky.feed.post blob:image/* "
                 f"rpc:app.bsky.feed.getTimeline?aud={APPVIEW}#bsky_appview", **where)


ONE_AT_A_TIME = threading.Lock()


def in_the_world(card, port, *more):
    """The command for a firmware that has the small internet around it, and trusts it."""
    with ONE_AT_A_TIME, run.for_tests():
        return run.emulator(card, *more,
                            net=f"user,dns=127.0.0.1,hostfwd=tcp:127.0.0.1:{port}-:80")


def live():
    folder, card = os.path.join(WORK, "live"), os.path.join(WORK, "live.img")
    world = the_world()
    from world import APPVIEW, TIMELINE
    a_store(folder)
    account = Account(os.path.join(folder, "solar.db"), world.directory)
    give_pages(os.path.join(folder, "solar.db"), account.did)
    with contextlib.closing(sqlite3.connect(os.path.join(folder, "solar.db"))) as database:
        old = sum(b"#commit" in frame[:40] for frame, in database.execute("SELECT frame FROM event"))
    settings = {
        "job": "serve", "hostname": HOSTNAME, "ssid": run.SSID, "password": run.PASSWORD,
        "time_server": "time.example.com", "plc": "https://plc.example.com",
        "relays": "relay.example.com", "watch": "yes",
        "services": f"{APPVIEW}#bsky_appview=https://appview.example.com"}
    run.make_card(card, settings)
    put_on(card, folder)
    port, origin = 18090, f"https://{HOSTNAME}"
    firmware = in_the_world(card, port)
    made, blobs, wrong = [], [], []
    with Served(firmware, "writes are open", os.path.join(WORK, "live.log")) as board:
        print("\n".join(re.findall(r"^(?:the time|writes are|WRITES).*", board.said(), re.M)))
        print("live: with the store open:", *lows(board.said()))
        reader, heard = Connection(port), []
        reader.subscribe(None)
        reader.socket.settimeout(None)

        def listen():
            with contextlib.suppress(OSError, ValueError):
                while True:
                    heard.append(reader.frame())

        threading.Thread(target=listen, daemon=True).start()

        # With an app password, as the Bluesky app does it.
        session = Session(Connection(port), account)
        session.sign_in()
        time.sleep(11)  # it says how it is every ten seconds
        before = card_use(board.said())
        session.took.clear()
        made += [session.create(text=f"post {n}") for n in range(30)]
        took = sorted(session.took)
        time.sleep(11)
        reads, wrote = (now - then for now, then in zip(card_use(board.said()), before))
        print(f"live: 30 posts, half of them within {took[15] * 1000:.0f} ms in the emulator, each "
              f"with {reads / 60:.0f} KiB read from the card and {wrote / 60:.0f} KiB written")
        for number, size in enumerate((20_000, 900_000)):
            post, blob = session.create_with_image(size, number)
            made.append(post)
            blobs.append(blob)
        subject = dict(zip(("uri", "cid"), made[0]))
        made.append(session.create("app.bsky.feed.like", subject=subject))
        # A second like of the same takes the place of the first.
        made[-1] = session.create("app.bsky.feed.like", subject=subject)
        gone = session.create(text="to be deleted")[0].rsplit("/", 1)[1]
        session.post("com.atproto.repo.deleteRecord", {
            "repo": account.did, "collection": "app.bsky.feed.post", "rkey": gone})
        said = session.post("com.atproto.repo.putRecord", {
            "repo": account.did, "collection": "app.bsky.actor.profile", "rkey": "self",
            "record": {"$type": "app.bsky.actor.profile", "displayName": "Alice"}})
        made.append((said["uri"], said["cid"]))
        said = session.post("com.atproto.repo.applyWrites", {"repo": account.did, "writes": [
            {"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post",
             "value": {"$type": "app.bsky.feed.post", "text": f"one of ten, {n}",
                       "createdAt": "2026-12-29T00:00:00.000Z"}} for n in range(10)]})
        made += [(one["uri"], one["cid"]) for one in said["results"]]
        kept = {"preferences": [{"$type": "app.bsky.actor.defs#adultContentPref", "enabled": False}]}
        session.post("app.bsky.actor.putPreferences", kept)
        if session.get("app.bsky.actor.getPreferences") != kept:
            wrong.append("the preferences are not what was kept")
        if len(session.get("app.bsky.feed.getTimeline")["filler"]) != TIMELINE:
            wrong.append("the timeline did not come through")
        print("live: after writing with an app password:", *lows(board.said()))

        # An app that signs in with OAuth.
        browser = Connection(port)
        let_in(world.app, browser, origin, account)
        app = Session(browser, account, lambda connection, path, method, body, kind:
                      world.app.ask(connection, origin, path, method, body, kind))
        if app.get("com.atproto.server.getSession")["did"] != account.did:
            wrong.append("the app is signed in as somebody else")
        made.append(app.create(text="from an app that signed in with OAuth"))
        post, blob = app.create_with_image(50_000, 7)
        made.append(post)
        blobs.append(blob)
        if len(app.get("app.bsky.feed.getTimeline")["filler"]) != TIMELINE:
            wrong.append("the timeline did not come through for the app")
        world.app.refresh(browser, origin)
        made.append(app.create(text="after new tokens"))
        status, _, _ = world.app.ask(
            browser, origin, "/xrpc/com.atproto.repo.createRecord", "POST", json.dumps({
                "repo": account.did, "collection": "app.bsky.graph.follow",
                "record": {"$type": "app.bsky.graph.follow", "subject": IMPORTED,
                           "createdAt": "2026-12-29T00:00:00.000Z"}}).encode())
        if status != 403:
            wrong.append(f"the app did what it was not let: {status}")
        print("live: after an app signed in with OAuth:", *lows(board.said()))

        # Its page and its feed, as whoever comes by gets them, and a picture on it.
        visitor, begun = Connection(port), time.monotonic()
        page = visitor.ask(f"/@{account.did}")
        between = time.monotonic()
        feed = visitor.ask(f"/@{account.did}/feed")
        print(f"live: a page of {len(page[2]):,} bytes in {(between - begun) * 1000:.0f} ms, and a "
              f"feed of {len(feed[2]):,} in {(time.monotonic() - between) * 1000:.0f} ms:",
              *lows(board.said()))
        for what, (status, _, body) in ("page", page), ("feed", feed):
            if status != 200 or b"after new tokens" not in body or b"/picture/" not in body:
                wrong.append(f"the {what} is a {status}: {body[:300]!r}")
        pictures = re.findall(rb'src="(/@[^"]+/picture/[^"]+)"', page[2])
        if [visitor.ask(path.decode())[0] for path in pictures] != [200] * len(pictures):
            wrong.append("a picture on the page is not to be had")
        visitor.close()

        # All at once.
        def busy(number):
            some = Session(Connection(port), account)
            some.tokens = session.tokens
            for n in range(6):
                if number < 3:
                    made.append(some.create(text=f"at once, {number}, {n}"))
                elif number == 3:
                    some.get("app.bsky.feed.getTimeline")
                elif number == 4:
                    if some.connection.ask(f"/@{account.did}")[0] != 200:
                        wrong.append("the page was not there while others were busy")
                else:
                    some.ask(f"/xrpc/com.atproto.sync.getRepo?did={IMPORTED}")
            some.connection.close()

        with concurrent.futures.ThreadPoolExecutor(7) as pool:
            for outcome in [pool.submit(busy, number) for number in range(7)]:
                try:
                    outcome.result()
                except (OSError, IndexError, ValueError) as error:
                    wrong.append(f"at once: {error!r}")
        time.sleep(1)
        print("live: after posts, timelines, exports and pages at once:", *lows(board.said()))
        session.tokens = session.post("com.atproto.server.refreshSession", token="refreshJwt")
        session.post("com.atproto.server.deleteSession", token="refreshJwt")

        car = browser.ask(f"/xrpc/com.atproto.sync.getRepo?did={account.did}")[2]
        time.sleep(1)
        said = board.said()
    commits = sum(b"#commit" in frame[:40] for _, frame in heard)
    print(f"live: the relay was asked to read {world.crawls}; {commits} commits were heard on the "
          f"firehose; {len(world.asked)} requests of others over TLS, to "
          f"{sorted({host for host, _ in world.asked})}")
    # Whoever reads without a cursor while a relay is being asked is taken for it, and gets what
    # was there before. Ten records came in one commit. The like that gave way was a commit too,
    # and so were the post that is gone and its end.
    if commits != old + len(made) - 9 + 3:
        wrong.append(f"{commits} commits on the firehose for {old} before and {len(made)} records")
    if world.crawls != [HOSTNAME]:
        wrong.append("the relay was not asked, or more than once")
    wrong += world.wrong + fell(said) + re.findall("^DONE: .*", said, re.M)
    with finished(card):
        wrong += check_card(card, stopped=True)
        wrong += check_store(card, folder + "-back", account, made, blobs)
    with open(os.path.join(folder + "-back", "repo.car"), "rb") as file:
        if file.read() != car:
            wrong.append("the repo is not what the chip sent of it")
    print("\n".join(wrong) or f"live: all {len(made)} records and {len(blobs)} blobs are in the "
          "store on the card, and it and the card's file system are whole")
    return not wrong and home_and_back(card, settings, firmware, port, account, made, blobs, world)


class Newcomer:
    """A card with nothing on it but its settings, for a board that is to make its account itself.
    The handle is the server's own name if it is to have the `same` for both."""

    LINES = ("handle", "DID", "server", "password", "recovery key")
    # What the board puts in the place of the line that asked for the account.
    NOTE = "# The board has made the account {}, {}, and took out the line that asked for it."

    def __init__(self, name, port, same=False, domain="example.com", world=None):
        self.port, self.world, self.last, self.told = port, world or the_world(), "", None
        self.folder = os.path.join(WORK, f"first-{name}")
        self.card = self.folder + ".img"
        self.hostname = f"pds-{name}.example.com"
        self.handle = self.hostname if same else f"{name}.{domain}"
        self.plc = f"plc-{name}.example.com"
        self.settings = {
            "ssid": run.SSID, "password": run.PASSWORD, "hostname": self.hostname,
            "relays": "relay.example.com", "new_account": self.handle,
            # Those are for the trial.
            "time_server": "time.example.com", "plc": f"https://{self.plc}", "watch": "yes",
            "try_again": 3}
        run.make_card(self.card, {})
        self.command = in_the_world(self.card, port)

    def leads_to(self, port):
        self.world.fronts[self.hostname] = port

    def start(self, begun="SERVING: ", **more):
        """Starts the board, with other settings for this time if `more` are given: none of that name
        if it is `None`. What asks for an account is only there if the board has left it there."""
        if self.told and "new_account" not in more and not self.still_asks():
            more["new_account"] = None
        self.told = tell(self.card, {
            name: value for name, value in {**self.settings, **more}.items() if value is not None},
            self.last)
        self.last = ""
        return Served(self.command, begun, self.folder + ".log")

    def still_asks(self):
        """Whether the line is in the settings. They have to be all of the old ones or all of the new
        ones, wherever the power went."""
        with finished(self.card):
            text = (text_of(self.card, "solarpds.txt") or b"").decode()
        # `run.tell` fills the file up with empty ones.
        text = "\n".join(line for line in text.splitlines() if line)
        lines = [f"{name} = {value}" for name, value in self.told.items()]
        line = f"new_account = {self.told.get('new_account')}"
        if text == "\n".join(lines):
            return line in lines
        did = next(iter(self.dids()), "no DID")
        note = self.NOTE.format(self.handle, did)
        if text != "\n".join(note if one == line else one for one in lines):
            raise ValueError(f"the settings are neither the old nor the new ones: {text}")
        return False

    def dids(self):
        """What the directory has of this server: the operations of each DID."""
        return {did: log for did, log in list(self.world.operations.items())
                if log[0]["operation"]["services"]["atproto_pds"]["endpoint"]
                == f"https://{self.hostname}"}

    def file(self):
        """What the file on the card says, by the names of its lines, and all of it."""
        with finished(self.card):
            text = (text_of(self.card, "account-keys.txt") or b"").decode()
        said = [line.split(": ", 1) for line in text.splitlines()]
        return {one[0]: one[1] for one in said if len(one) == 2 and one[0] in self.LINES}, text

    def signs_in(self, browser=None):
        """Signs in to an app with the password in the file, and posts."""
        from world import App
        app, (said, _) = App(self.world.app.id, self.world.app.scope), self.file()
        account = argparse.Namespace(handle=said["handle"], did=said["DID"],
                                     password=said["password"])
        browser, origin = browser or Connection(self.port, self.hostname), f"https://{self.hostname}"
        let_in(app, browser, origin, account)
        session = Session(browser, account, lambda connection, path, method, body, kind:
                          app.ask(connection, origin, path, method, body, kind))
        return session.create(text="written with the password in the file")

    def wrong(self, posts, asks=False):
        """What is wrong with an account that should be there now, with these posts, and whether the
        settings ask for one all the same."""
        said, text = self.file()
        if set(said) != set(self.LINES):
            return [f"the file has only {sorted(said)}"]
        dids, wrong = self.dids(), []
        if list(dids) != [said["DID"]] or len(dids[said["DID"]]) != 1:
            return [f"the file has {said['DID']}, and the directory {dids}"]
        first = dids[said["DID"]][0]["operation"]
        if (f"name: _atproto.{self.handle}\nvalue: did={said['DID']}\n" in text) \
                == (self.handle == self.hostname):
            wrong.append("the file is wrong about what is still to do")
        if first["alsoKnownAs"] != [f"at://{said['handle']}"] or said["handle"] != self.handle:
            wrong.append(f"the handle: {first['alsoKnownAs']}, {said['handle']}, {self.handle}")
        account = argparse.Namespace(did=said["DID"], key=first["verificationMethods"]["atproto"])
        with finished(self.card):
            wrong += check_card(self.card, stopped=True)
            wrong += check_store(self.card, self.folder, account, posts, [])
        with contextlib.closing(sqlite3.connect(os.path.join(self.folder, "solar.db"))) as store:
            accounts = store.execute("SELECT did FROM account").fetchall()
            (own,), = store.execute("SELECT value FROM secret WHERE name = 'plc-rotation'")
            marks = store.execute("SELECT name FROM secret WHERE name GLOB 'first-*'").fetchall()
        if accounts != [(said["DID"],)] or marks:
            wrong.append(f"the store has {accounts} and {marks}")
        if self.still_asks() != asks:
            wrong.append(f"the settings are not as they were left: {self.told}")
        with finished(self.card):
            names = run.run(["mdir", "-b", "-i", self.card, "::"], stdout=subprocess.PIPE,
                            text=True).stdout
        if re.search(r"\.new\b|new-store", names):
            wrong.append(f"something is left of a file that was being written: {names}")
        # Whoever has the file can give it to `solarpds` as it is.
        keys = []
        for name, text in (("account-keys.txt", text), ("own.key", own.hex() + "\n")):
            path = os.path.join(self.folder, name)
            with open(path, "w") as file:
                file.write(text)
            os.chmod(path, 0o600)
            keys += re.findall("did:key:\\S+", command("plc", "key", path))
        if keys != first["rotationKeys"]:
            wrong.append(f"the file's key and the store's are {keys}, and the DID's "
                         f"{first['rotationKeys']}")
        return wrong


# What a later start says while the file is still on the card.
IT_IS_THERE = "account-keys.txt is on the card"


def has_gone_well(board, newcomer, made="^the account is made: "):
    """What is wrong with how a board made its account, by what it says."""
    until = time.monotonic() + 90
    while not (done := re.search(made, board.said(), re.M)) and time.monotonic() < until:
        time.sleep(0.1)
    said, (words, text) = board.said(), newcomer.file()
    wrong = fell(said) + re.findall("^DONE: .*", said, re.M)
    if not done:
        wrong.append("it was not made: " + "\n".join(said.splitlines()[-12:]))
    if any(words.get(name, "?") in said for name in ("password", "recovery key")):
        wrong.append("a secret is in the log")
    return wrong


def first_as_it_should_go():
    """Nothing is in the way. Then somebody signs in, posts, and a relay reads it."""
    the_world()
    from world import cbor, check, from_base64url, key_of
    new = Newcomer("alice", 18110)
    del new.settings["try_again"]
    new.leads_to(new.port)
    begun = time.monotonic()
    with new.start() as board:
        serving = time.monotonic()
        wrong = has_gone_well(board, new)
        made = time.monotonic()
        posts = [new.signs_in()]
        # It is asked once a minute has gone by since it was not to be yet.
        while new.hostname not in new.world.crawls and time.monotonic() < made + 90:
            time.sleep(0.5)
        asked = time.monotonic()
        if new.world.crawls.count(new.hostname) != 1:
            wrong.append(f"the relay was asked to read {new.world.crawls}")
        reader, heard = Connection(new.port, new.hostname), b""
        reader.subscribe(0)
        while posts[0][0].rsplit("/", 1)[1].encode() not in heard:
            heard = reader.frame()[1]
        time.sleep(11)  # it says how it is every ten seconds
        print(f"first: it served after {serving - begun:.0f} s, the account was there "
              f"{made - serving:.0f} s later, and a relay was asked to read it {asked - made:.0f} s "
              "after that:", *lows(board.said()))
        said = board.said()
    wrong += fell(said) + re.findall("^DONE: .*", said, re.M) + new.wrong(posts)
    # The board has taken the line out. Then somebody writes one again, with another name.
    _, text = new.file()
    for handle in (None, "bob.example.com"):
        with new.start(new_account=handle) as board:
            if not board.until(IT_IS_THERE, 60):
                wrong.append("nothing is said of the file at a later start")
            posts.append(new.signs_in())
            why = f"`new_account` makes no account: the store has an account already, {new.handle}"
            if (why in board.said()) != bool(handle):
                wrong.append("it does not say why it makes none")
        if new.file()[1] != text:
            wrong.append("the file was written again")
        wrong += new.wrong(posts, asks=bool(handle))
    print(text)
    # The card is gone, and somebody has the account back with nothing but the file.
    said, _ = new.file()
    store = os.path.join(WORK, "first-had-back.db")
    command("recover", store, said["DID"], "--hostname", new.hostname, "--key",
            os.path.join(new.folder, "account-keys.txt"), "--empty-repo", "--yes", "--plc",
            new.world.directory)
    log = new.dids()[said["DID"]]
    keys = [one["operation"]["rotationKeys"] for one in log]
    if len(log) != 2 or said["DID"] not in command("accounts", store):
        wrong.append(f"`recover` has not had it back: {log}")
    # The world takes what it is given, so this is for it to say.
    signed = cbor({name: value for name, value in log[-1]["operation"].items() if name != "sig"})
    check(key_of(keys[0][0]), signed, from_base64url(log[-1]["operation"]["sig"]))
    return wrong


def first_with_an_old_card():
    """What is left of a store on a card, and the settings of the first day: no second DID comes of it.
    And what was begun is not sent for another handle, or without its file on the card."""
    new, wrong = Newcomer("dave", 18113), []
    new.leads_to(new.port)
    new.world.moods[new.plc] = "refuses"
    with new.start() as board:
        if not board.until("not today", 90):
            wrong.append("it was not refused: " + board.said()[-1000:])
    begun, text = new.file()
    by_hand(new.card, ["mdel", "::account-keys.txt"])
    del new.world.moods[new.plc]
    with new.start(new_account="bob.example.com") as board:
        if not board.until(f"{begun['DID']} was begun for {new.handle}, and", 60) or new.dids():
            wrong.append("another handle did not stop it")
    with new.start() as board:
        wrong += has_gone_well(board, new)
        if "account-keys.txt is not on the card as it was, and is written again" not in board.said():
            wrong.append("it does not say that the file was not there")
        posts = [new.signs_in()]
    if new.file()[1] != text:
        wrong.append("the file is not the one that was there before")
    wrong += new.wrong(posts)
    dids = list(new.dids())

    def refuses(found):
        with new.start(f"there is no store on the card, but `{found}` is there",
                       new_account=new.handle) as board:
            time.sleep(1)
            wrong.extend(fell(board.said()))
        if list(new.dids()) != dids or text_of(new.card, "solar.db") is not None:
            wrong.append(f"something was made beside {found}")

    # As `card.py take` leaves it, and then without the store, but with its log.
    names = run.run(["mdir", "-b", "-i", new.card, "::"], stdout=subprocess.PIPE, text=True).stdout
    by_hand(new.card, ["mmd", "::taken"], ["mmove", "::solar.db", "::taken"],
            *(["mdel", name] for name in names.split()
              if re.search("solar.db.|account-keys", name) and not name.endswith("/")))
    # And as a cut in a setup with a phone leaves it.
    old = new.folder + ".old"
    with open(old, "w") as file:
        file.write("ssid = half of a na")
    by_hand(new.card, ["mcopy", old, "::solarpds.txt.new"])
    refuses("taken")
    with finished(new.card):
        if text_of(new.card, "solarpds.txt.new") is not None:
            wrong.append("what was left of the new settings is there still")
    by_hand(new.card, ["mcopy", "-o", "::taken/solar.db", old], ["mdeltree", "::taken"],
            ["mcopy", "-o", old, "::solar.db-wal"])
    refuses("solar.db-wal")
    # Nothing is left but the keys.
    with open(old, "w") as file:
        file.write(text)
    by_hand(new.card, ["mdel", "::solar.db-wal"], ["mcopy", old, "::account-keys.txt"])
    refuses("account-keys.txt")
    return wrong


def first_with_a_phone():
    """A card that says nothing but who is to have an account. A phone gives the network and the
    server's name. Then somebody holds the button while the account is made, three times, and has the
    board start again from the phone each time: before it is begun, when the directory was just sent
    it, and when the board asks whether it has it."""
    new, wrong, secret = Newcomer("erin", 18114), [], "phonetest"
    new.leads_to(new.port)
    given = ("ssid", "password", "hostname")
    new.settings |= {"setup_password": secret, "setup_address": SETUP_AT}
    new.command += ["--wifi-fw-ap-password", secret, "--cosim-tcp", "127.0.0.1:18214"]
    phone, mood, public = Phone(new.port), new.world.moods, []
    mood[new.plc] = "slow"

    def expect(what, is_so):
        if not is_so:
            wrong.append(what)

    def says(words, count):
        until = time.monotonic() + 120
        while len(re.findall(words, board.said(), re.M)) < count and time.monotonic() < until:
            time.sleep(0.05)
        expect(f"it does not say `{words}` {count} times",
               len(re.findall(words, board.said(), re.M)) >= count)

    with display.Display(18214) as screen, \
            new.start("SETUP: open", **dict.fromkeys(given)) as board:
        phone.look()
        said = phone.press("done", name=run.SSID, password=run.PASSWORD, hostname=new.hostname)
        expect(f"the phone is told {said} {phone.page[-500:]}", "starts again" in phone.page)
        new.told |= {name: {**new.settings, "password": run.PASSWORD}[name] for name in given}
        moments = "^the new account: making keys", "^the new account: publishing", "^going on with "
        for turn, words in enumerate(moments, 1):
            # It has to be down for five seconds. So that is done before it serves, and what the
            # directory is asked takes four.
            says("^wifi: joining ", turn)
            screen.button(0)
            says(words, 1)
            screen.until(drawn("waking", "", "let go for Wi-Fi setup"), 20)
            screen.button(1)
            says("^SETUP: open", turn + 1)
            expect(f"{turn}: there is an account already", "the account is made" not in board.said())
            public.append(len(new.dids()))
            phone.look()
            expect(f"{turn}: the phone is shown {phone.knows()}", phone.knows() == [run.SSID])
            phone.press("done")
        del mood[new.plc]
        wrong += has_gone_well(board, new)
        says("^going on with ", 2)
        posts = [new.signs_in()]
        said = board.said()
        print("first: from a phone, and with the button held while it was made:",
              f"public by then {public}, going on with it "
              f"{len(re.findall('^going on with ', said, re.M))} times,", *lows(said))
        expect("a password is in the log", secret not in said and run.PASSWORD not in said)
        wrong += screen.wrong
    # For the setup and after it, each time, and no more.
    starts = [what for what in wrong if what.startswith("rst:0xc (SW_CPU)")]
    wrong = [what for what in wrong if what not in starts]
    expect(f"it started again {len(starts)} times", len(starts) == 7)
    return wrong + new.wrong(posts)


def first_with_all_in_the_way():
    # Nobody has given this name an address, as is so with most that are only handles.
    new, wrong = Newcomer("carol", 18111, domain="example.net"), []
    record, mood = f"_atproto.{new.handle}", new.world.moods
    folder = os.path.join(WORK, "first-stranger")
    os.mkdir(folder)
    store = os.path.join(folder, "solar.db")
    Account(store)
    new.command += ["--cosim-tcp", "127.0.0.1:18211"]
    mood[new.hostname] = "slow"  # so that there is time to see the first picture
    with Served([solarpds(), "serve", store, "--hostname", new.hostname, "--listen",
                 "127.0.0.1:0"], "listening on ", folder + ".log") as stranger, \
            display.Display(18211) as screen, new.start() as board:
        def says(words):
            if not board.until(words, 60):
                wrong.append(f"it does not say: {words}")
            if new.dids() or new.file()[1]:
                wrong.append(f"something was made before: {words}")

        says(f"https://{new.hostname} leads to something else than this board, which answers 404")
        mood[new.hostname] = "down"
        says("the router does not let the board reach its own public address")
        del mood[new.hostname]
        new.leads_to(int(re.search(r"listening on \S+:(\d+)", stranger.said())[1]))
        says(f"https://{new.hostname} leads to another server of this kind")
        new.leads_to(1)
        says("answers 502. It may not reach the board")
        new.world.texts[record] = "did=did:plc:somebodysomebodysomebody"
        new.leads_to(new.port)
        says(f"{new.handle} leads to did:plc:somebodysomebodysomebody")
        mood[new.plc] = "down"
        del new.world.texts[record]
        says("there is no account yet: " + "asking the PLC directory")
        mood[new.plc] = "refuses"
        if not board.until("not today", 60):
            wrong.append("it does not say why the directory refuses")
        mood[new.plc] = "slow"
        wrong += has_gone_well(board, new)
        shown = [("waking", new.handle, "checking names"),
                 ("trouble", "", f"{new.hostname} does not lead here yet"),
                 ("trouble", "", f"{new.handle} is somebody's already"),
                 ("trouble", "", "the directory does not answer"),
                 ("waking", new.handle, "publishing"),
                 ("trouble", "", "the directory refuses the account"),
                 ("posted", "", "account made: its password is on the card")]
        screen.until(drawn(*shown[-1]))
        seen = [picture for _, picture in screen.seen]
        for number, look in enumerate(shown):
            if drawn(*look) not in seen:
                wrong.append(f"after the last one it does not show {look}")
                break
            seen = seen[seen.index(drawn(*look)):]
            display.png(f"{folder}-{number}.png", seen[0])
        wrong += screen.wrong
        posts = [new.signs_in()]
        print("first: with all in the way:", *lows(board.said()))
        for line in re.findall("^there is no account yet: .*", board.said(), re.M):
            print("   ", line)
        if "cannot be found out" in board.said():
            wrong.append("a name without an address is not known to be nobody's")
    return wrong + new.wrong(posts)


def first_with_a_directory_that(mood, port):
    new = Newcomer(mood, port, same=True)
    new.leads_to(port)
    new.world.moods[new.plc] = mood
    with new.start() as board:
        wrong = has_gone_well(board, new)
        posts = [new.signs_in()] if not wrong else []
        led = Connection(port, new.hostname).ask("/.well-known/atproto-did")[2].decode()
        if led not in new.dids():
            wrong.append(f"the handle leads to {led!r}")
    return [f"{mood}: {one}" for one in wrong + new.wrong(posts)]


def first_cut_off(number, port):
    """A board that is cut off or killed up to three times while it makes its store and its account.
    Returns how often that was, how often the DID was public by then and had no account yet, and
    what is wrong."""
    chance, new, wrong = random.Random(f"first, again, {number}"), Newcomer(
        f"cut-{number}", port, same=number % 2 == 0), []
    new.leads_to(port)
    made = f"^the account is made: |{IT_IS_THERE}"
    cuts, between, was_public = 0, 0, False
    for _ in range(chance.randint(1, 3)):
        how = chance.choice(("from_start", "from_serving", "from_serving", "killed"))
        new.world.moods[new.plc] = chance.choice(("", "", "slow", "loses", "late"))
        noise = chance.choice(list(NOISE))
        # An empty store is some 3,400 sectors, and an account and the settings some 400.
        cut = {} if how == "killed" else {
            f"cut_{how}": chance.randint(1, 3500 if how == "from_start" else 450), "noise": noise}
        ends = f"^CUT: |{made}" if cut else f"^the new account|^going on with|{made}"
        with new.start("memory at the start", **cut) as board:
            until = time.monotonic() + 90
            while not re.search(ends, board.said(), re.M):
                if time.monotonic() > until or board.process.poll() is not None:
                    wrong.append("it came to nothing: " + board.said()[-1000:])
                    break
                time.sleep(0.05)
            if not cut:
                time.sleep(chance.uniform(0, 6))
            said = board.said()
        new.last = said if cut and noise else ""
        wrong += fell(said) + re.findall("^DONE: .*", said, re.M)
        between += was_public and "\ngoing on with " in said
        dids, (file, _) = new.dids(), new.file()
        was_public = bool(dids)
        # Whatever is public has its keys on the card by then.
        if dids and file.get("DID") not in dids or len(dids) > 1:
            wrong.append(f"the file is about {file.get('DID')}, and public are {list(dids)}")
        if wrong or re.search(made, said, re.M):
            break
        cuts += 1
    del new.world.moods[new.plc]
    with new.start() as board:
        # It may have been done by then, and not have come to say so.
        wrong += has_gone_well(board, new, made)
        between += was_public and "\ngoing on with " in board.said()
        try:
            posts = [new.signs_in()]
        except (OSError, IndexError, KeyError, ValueError) as error:
            posts = []
            wrong.append(f"nobody can sign in: {error!r}")
        MENDED.extend(re.findall("^the store: sector .*", board.said(), re.M))
    wrong += new.wrong(posts)
    if wrong:
        os.rename(new.card, new.card + ".wrong")
    else:
        os.remove(new.card)
    return cuts, between, wrong


def first(rounds):
    begun = time.monotonic()

    def tried(trial):
        try:
            return trial()
        except Exception as error:  # whatever it is, the others are to be heard too
            return ["".join(traceback.format_exception(error)[-3:])]

    sure = [first_as_it_should_go, first_with_all_in_the_way,
            lambda: first_with_a_directory_that("loses", 18112)
            + first_with_a_directory_that("late", 18112) + first_with_an_old_card(),
            first_with_a_phone]
    the_world()
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        wrong = [one for some in pool.map(tried, sure) for one in some]
    print("\n".join(wrong) or "first: the account was made once each time, with its keys in the "
          "file and in the store, and somebody signed in with the password in the file and posted",
          f"({time.monotonic() - begun:.0f} s)")

    def lane(number):
        return [first_cut_off(one, 18110 + number) for one in range(number, rounds, 3)]

    begun = time.monotonic()
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        results = [one for some in pool.map(lane, range(3)) for one in some]
    bad = [wrong for _, _, wrong in results if wrong]
    print(f"first: {len(results)} cards, cut off or killed {sum(cuts for cuts, _, _ in results)} "
          f"times while the board made its account, {sum(some for _, some, _ in results)} of them "
          "with the DID public and no account yet: something was wrong with "
          f"{len(bad)} ({time.monotonic() - begun:.0f} s)")
    say_mended()
    for one in bad:
        print("   ", "; ".join(one)[:1500])
    return not wrong and not bad


def code_at(key, step):
    """What an authenticator app shows for a key in one of its steps of 30 seconds: RFC 6238."""
    made = hmac.digest(base64.b32decode(key), struct.pack(">Q", step), "sha1")
    from_there = struct.unpack_from(">I", made, made[-1] & 15)[0] & 0x7FFF_FFFF
    return f"{from_there % 1_000_000:06}"


def on_the_settings_page(page, account, connection, world, made):
    """Changes all that whoever has an account can change in a browser. What is wrong is given
    back, and `account` is as it is afterwards. `page` opens one with the password."""
    path, wrong = "/account/settings", []

    def value(said, name):
        return re.search(rf'name="{name}"[^>]* value="([^"]*)"', said)[1]

    def change(what, new="", **more):
        said = page(path, ticket=value(page(path), "ticket"), do=what, new=new, **more)
        _, is_refused, why = said.partition('role="alert"')
        if is_refused:
            wrong.append(f"{what}: {re.sub('<[^>]*>', '', why)[:300]}")
        return said

    def is_active():
        return json.loads(connection.ask(
            f"/xrpc/com.atproto.sync.getRepoStatus?did={account.did}")[2])["active"]

    change("off")
    if is_active():
        wrong.append("the account is not off")
    change("on")
    if not is_active():
        wrong.append("the account is not on again")
    handle, before = f"alice.{HOSTNAME}", len(world.operations[account.did])
    change("handle", handle)
    operations = [one["operation"] for one in world.operations[account.did][before:]]
    if [one["alsoKnownAs"] for one in operations] != [[f"at://{handle}"]]:
        wrong.append(f"the directory was sent {operations}")
    account.handle = handle
    old, shown = account.password, change("password")
    new = re.search(r'<b class="n">([^<]+)</b>', shown)[1]
    page(path, ticket=value(shown, "ticket"), offer=value(shown, "offer"), do="count", new=new)
    account.password = new

    def is_let_in(**fields):
        body = urllib.parse.urlencode({"handle": account.did, **fields}).encode()
        return connection.ask("/account", f"Origin: https://{HOSTNAME}", method="POST", body=body,
                              kind="application/x-www-form-urlencoded")[0] == 200

    if is_let_in(password=old) or not is_let_in(password=new):
        wrong.append("the new password does not count, or the old one still does")
    shown = change("key")
    key = re.search(r"<pre>([A-Z2-7 ]+)</pre>", shown)[1].replace(" ", "")
    # The emulator has the chip's time go by at a pace of its own, so these go by what the chip has
    # for the time, as the name of a new record says it.
    session = Session(connection, account)
    session.sign_in()
    while True:
        made.append(session.create(text="to know the time"))
        there = time.time() + on_a_board.ahead(made[-1][0].rsplit("/", 1)[1])
        if there % 30 < 15:
            break
        time.sleep(30 - there % 30)
    step = int(there) // 30
    page(path, ticket=value(shown, "ticket"), offer=value(shown, "offer"), do="codes",
         new=code_at(key, step))
    if is_let_in(password=new) or is_let_in(password=new, code=code_at(key, step)):
        wrong.append("codes are not on, or the same one was good twice")
    if not is_let_in(password=new, code=code_at(key, step + 1)):
        wrong.append("the next code was not good")
    return wrong


def home_and_back(card, settings, firmware, port, account, made, blobs, world):
    """What whoever has a board does for want of a command line there. The card comes to this
    computer, a copy is made of it, `solarpds` does something with the store, and the card goes
    back with new settings."""
    mounted, home = os.path.join(WORK, "mounted"), os.path.join(WORK, "home")
    store, wrong = os.path.join(home, "solar.db"), []
    os.mkdir(mounted)
    os.mkdir(home)
    names = run.run(["mdir", "-b", "-i", card, "::"], stdout=subprocess.PIPE, text=True).stdout
    run.run(["mcopy", "-s", "-n", "-i", card, *(name.rstrip("/") for name in names.split()), mounted])
    copied, cars = os.path.join(WORK, "copied"), []
    card_tool.copy(mounted, copied, anywhere=True)
    card_tool.take(mounted, store, anywhere=True)
    for number, one in enumerate((os.path.join(copied, "solar.db"), store)):
        cars.append(os.path.join(home, f"{number}.car"))
        command("export", one, account.did, cars[-1])
    if not filecmp.cmp(*cars, shallow=False):
        wrong.append("the copy of the store does not have what the store has")
    command("wake", store)
    record = os.path.join(WORK, "record.json")
    with open(record, "w") as file:
        json.dump({"$type": "app.bsky.feed.post", "text": "written at home",
                   "createdAt": "2026-12-29T00:00:00.000Z"}, file)
    said = command("write", store, account.did, "create", "app.bsky.feed.post", record)
    made.append((re.search(r"at://\S+", said)[0], re.search(r"\bbafy\w+", said)[0]))
    account.password = command("password", store, account.did).split("\n")[0].split(": ")[-1]
    command("owner", store, account.did)
    command("wind-down", store)
    card_tool.put(store, mounted, anywhere=True)
    os.remove(os.path.join(mounted, "solarpds.txt"))
    with contextlib.redirect_stdout(io.StringIO()):  # not all of them are usual
        card_tool.settings(mounted, [f"{name}={value}" for name, value in settings.items()],
                           anywhere=True)
    run.make_card(card, {})
    run.run(["mdel", "-i", card, "::solarpds.txt"])
    fill(card, mounted)

    with Served(firmware, "writes are open", os.path.join(WORK, "live-again.log")) as board:
        def page(path, **fields):
            """Opens one of the account's own pages with its password."""
            body = urllib.parse.urlencode(
                {"handle": account.handle, "password": account.password, **fields}).encode()
            status, _, said = connection.ask(
                path, f"Origin: https://{HOSTNAME}", "Sec-Fetch-Site: same-origin", method="POST",
                body=body, kind="application/x-www-form-urlencoded")
            if status != 200:
                wrong.append(f"{path}: {status}")
            return said.decode()

        connection = Connection(port)
        box = page("/box")
        if "T-Dongle-C5" not in box and "XIAO ESP32-C5" not in box:
            wrong.append("the page about the box does not say what it is")
        new = re.search(r"\b\w{4}-\w{4}-\w{4}-\w{4}\b", page("/account/passwords", new="from the page"))
        page("/account")
        page("/account/apps")
        page("/power")
        if new:
            # The one from before, and the one that the chip has just made.
            for account.app_password in (account.app_password, new[0]):
                session = Session(connection, account)
                session.sign_in()
                made.append(session.create(text="after the card was at home"))
        else:
            wrong.append("no app password came from the page")
        print("live: started again, after the pages:", *lows(board.said()))
        wrong += on_the_settings_page(page, account, connection, world, made)
        session = Session(connection, account)
        session.sign_in()
        made.append(session.create(text="with another handle and another password"))
        said = board.said()
        print("live: after the page of the settings:", *lows(said))
    wrong += fell(said) + re.findall("^DONE: .*|^WRITES STAY.*", said, re.M)
    with finished(card):
        wrong += check_card(card, stopped=True)
        wrong += check_store(card, home + "-back", account, made, blobs)
    print("\n".join(wrong) or "live: the card was at home and is back: what was written there and "
          f"since is on it, {len(made)} records in all. On the chip the account was switched off "
          "and on, and was given another handle, another password and sign-in codes")
    return not wrong


def clock():
    """Writes stay closed while the clock is behind the store, and open once it is right."""
    folder, card, port = os.path.join(WORK, "clock"), os.path.join(WORK, "clock.img"), 18091
    world, wrong = the_world(), []
    os.mkdir(folder)
    account = Account(os.path.join(folder, "solar.db"), world.directory)
    settings = {"job": "serve", "hostname": HOSTNAME, "ssid": run.SSID, "password": run.PASSWORD,
                "time_server": "time.example.com", "plc": "https://plc.example.com"}
    run.make_card(card, settings)
    put_on(card, folder)

    def tried():
        """Whether somebody can sign in and post."""
        session = Session(Connection(port), account)
        try:
            session.sign_in()
            return session.create(text="is it time?")
        except ValueError as error:
            if " 503 " not in str(error):
                wrong.append(f"it was refused otherwise: {error}")
            return None
        finally:
            session.connection.close()

    # First whoever is asked does not know the time, and then it is an hour behind.
    world.clock.knows, world.clock.ahead = False, -3600
    threading.Timer(20, setattr, (world.clock, "knows", True)).start()
    log = os.path.join(WORK, "clock.log")
    with Served(in_the_world(card, port), "WRITES STAY CLOSED until", log, 120) as board:
        if "does not know the time" not in board.said():
            wrong.append("it did not notice that the time server does not know the time")
        if tried():
            wrong.append("a post was taken an hour before the newest one")
        world.clock.ahead = 0
        begun = time.monotonic()
        if not board.until("writes are open", 200):
            wrong.append("writes were not opened when the time was right")
        print(f"clock: writes were open {time.monotonic() - begun:.0f} s after the time was right")
        if "so it is asked again" not in board.said():
            wrong.append("a large step of the clock was taken on one answer")
        if not tried():
            wrong.append("no post was taken after that")
        said = board.said()
    wrong += fell(said) + re.findall("^DONE: .*", said, re.M)
    # The clock stays an hour behind, and somebody knows that this is no reason.
    tell(card, {**settings, "trust_clock": "yes"})
    world.clock.ahead = -3600
    with Served(in_the_world(card, port), "SERVING: ", log) as board:
        if not board.until("writes are open", 60) or not tried():
            wrong.append("`trust_clock = yes` did not open writes")
        said = board.said()
    world.clock.ahead = 0
    wrong += fell(said) + re.findall("^DONE: .*", said, re.M)
    print("\n".join(wrong) or "clock: nothing was taken before the clock was right, and all after that")
    return not wrong


def damaged():
    """Pages of the store are noise. The server has to say so, and to answer as it can."""
    folder, wrong = os.path.join(WORK, "damaged"), []
    a_store(folder)
    store = os.path.join(folder, "solar.db")
    account = Account(store)
    with contextlib.closing(sqlite3.connect(store)) as database:
        database.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    with open(store, "rb") as file:
        whole = file.read()
    size = int.from_bytes(whole[16:18])
    # Pages that hold rows of a table, in the first, second and last third of the store.
    leaves = [at for at in range(size, len(whole), size) if whole[at] == 13]
    chance = random.Random("damaged")

    def one(number):
        at = leaves[len(leaves) * (2 * number + 1) // 6]
        card, port = os.path.join(WORK, f"damaged-{number}.img"), 18092 + number
        mounted = f"{folder}-{number}"
        os.mkdir(mounted)
        with open(os.path.join(mounted, "solar.db"), "wb") as file:
            file.write(whole[:at] + chance.randbytes(512) + whole[at + 512:])
        run.make_card(card, {"job": "serve", "hostname": HOSTNAME, "ssid": run.SSID,
                             "password": run.PASSWORD, "time": int(time.time())})
        fill(card, mounted)
        with Served(run.emulator(card, net=f"user,hostfwd=tcp:127.0.0.1:{port}-:80"), "SERVING: ",
                    os.path.join(WORK, f"damaged-{number}.log")) as board:
            if not board.until("WRITES STAY CLOSED: ", 120):
                wrong.append(f"page {at // size}: it did not say that the store is damaged")
            session = Session(Connection(port), account)
            if session.connection.ask("/xrpc/com.atproto.server.describeServer")[0] != 200:
                wrong.append(f"page {at // size}: it does not serve")
            session.sign_in()
            try:
                session.create(text="into a damaged store")
                wrong.append(f"page {at // size}: somebody could write")
            except ValueError as error:
                if " 503 " not in str(error):
                    wrong.append(f"page {at // size}: a post was refused otherwise: {error}")
            session.connection.close()
            time.sleep(12)  # longer than it would take to start again
            wrong.extend(fell(board.said()) + re.findall("^DONE: .*", board.said(), re.M))
            return re.search("WRITES STAY CLOSED: .*|$", board.said())[0]

    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        print("\n".join(f"damaged: {line[:150]}" for line in pool.map(one, range(3))))
    print("\n".join(wrong) or "damaged: it served whoever reads, and nobody could write")
    return not wrong


def refused():
    """A card that was in use takes no writes at the next start, so that nobody can write down
    that the store is not to be written to yet. The server answers whoever reads, and keeps it
    to itself."""
    folder, wrong = os.path.join(WORK, "refused"), []
    a_store(folder)
    shutil.rmtree(os.path.join(folder, "solar.db.blobs"))  # no card has names like those in it
    account = Account(os.path.join(folder, "solar.db"))
    card, port = os.path.join(WORK, "refused.img"), 18095
    settings = {"job": "serve", "hostname": HOSTNAME, "ssid": run.SSID, "password": run.PASSWORD,
                "time": int(time.time())}
    run.make_card(card, settings)
    fill(card, folder)
    chip = run.emulator(card, net=f"user,hostfwd=tcp:127.0.0.1:{port}-:80")
    with Served(chip, "writes are open", os.path.join(WORK, "refused-before.log")):
        pass
    tell(card, {**settings, "refuse_writes": 40})

    def opened(connection):
        answer = connection.ask("/xrpc/_status")
        return json.loads(answer[2])["writes"]

    with Served(chip, "SERVING: ", os.path.join(WORK, "refused.log")) as board:
        if "WRITES STAY CLOSED: the card takes none" not in board.said():
            wrong.append("it did not say that the card takes no writes")
        connection, refusals = Connection(port), 0
        if connection.ask("/xrpc/com.atproto.server.describeServer")[0] != 200:
            wrong.append("it does not serve whoever reads")
        if opened(connection):
            wrong.append("it says that writes are open")
        connection.close()
        until, posted = time.monotonic() + 150, False
        while not posted and time.monotonic() < until:
            session = Session(Connection(port), account)
            try:
                session.sign_in()
                session.create(text="as soon as it can be")
                posted = True
            except ValueError as error:
                if not re.search(" 50[03] ", str(error)):
                    wrong.append(f"it was refused otherwise: {error}")
                refusals += 1
                time.sleep(2)
            finally:
                session.connection.close()
        if not posted:
            wrong.append("writes were not opened when the card took them again")
        elif not board.until("writes are open", 3):
            wrong.append("a post was taken before writes were open")
        else:
            connection = Connection(port)
            if not opened(connection):
                wrong.append("it does not say that writes are open")
            connection.close()
        said = board.said()
    wrong += fell(said) + re.findall("^DONE: .*", said, re.M)
    print("\n".join(wrong) or f"refused: {refusals} posts were refused until the card took writes and "
          "they were open, and then one was taken")
    return not wrong


def fill_up(card, name, free):
    """Puts a file on a card's image that leaves so many bytes free."""
    said = subprocess.run(["mdir", "-i", card, "::"], stdout=subprocess.PIPE, text=True).stdout
    there = int(re.sub(r"\D", "", re.search(r"([\d ]+) bytes free", said)[1]))
    run.run(["mcopy", "-i", card, "-", f"::{name}"], input=bytes(max(there - free, 0)))


def full():
    """A server that is stopped with three megabytes in the store's log finds no room for them at
    its next start, and has to use the room that the store keeps for a full card. At the start
    after that there is no room at all. Both times it has to open writes and to have all that it
    had."""
    folder, wrong, answered = os.path.join(WORK, "full"), [], []
    a_store(folder)
    shutil.rmtree(os.path.join(folder, "solar.db.blobs"))  # no card has names like those in it
    account = Account(os.path.join(folder, "solar.db"))
    card, port = os.path.join(WORK, "full.img"), 18096
    run.make_card(card, {
        "job": "serve", "hostname": HOSTNAME, "ssid": run.SSID, "password": run.PASSWORD,
        "time": int(time.time())}, megabytes=160, cluster=4)
    fill(card, folder)
    chip = run.emulator(card, net=f"user,hostfwd=tcp:127.0.0.1:{port}-:80")
    with Served(chip, "writes are open", os.path.join(WORK, "full-before.log")):
        time.sleep(2)
    copy = folder + "-copy"
    copy_store(card, copy)
    store = os.path.join(copy, "solar.db")
    with contextlib.closing(sqlite3.connect(store)) as database:
        database.execute("PRAGMA wal_autocheckpoint = 0")
        for does in ("CREATE TABLE much(bytes)", "INSERT INTO much VALUES(randomblob(3000000))",
                     "DROP TABLE much"):
            database.execute(does)
            database.commit()
        run.run(["mcopy", "-o", "-i", card, store, store + "-wal", "::"])
    for turn, free in enumerate((300_000, 0)):
        fill_up(card, f"filler-{turn}", free)
        with Served(chip, "SERVING: ", os.path.join(WORK, f"full-{turn}.log")) as board:
            if not board.until("writes are open", 60):
                wrong.append(f"with {free} bytes free writes stay closed")
                break
            # At the second start the log itself can give enough.
            if turn == 0 and "the card is full: some of the room" not in board.said():
                wrong.append(f"with {free} bytes free no room was given up")
            session = Session(Connection(port), account)
            try:
                session.sign_in()
                answered.append(session.create(text=f"on a full card, {turn}"))
            except ValueError as error:
                wrong.append(f"with {free} bytes free: {error}")
            session.connection.close()
            wrong += fell(board.said())
        wrong += check_card(card, stopped=True)
    wrong += check_store(card, copy, account, answered, [])
    spare = os.path.join(copy, "solar.db.spare")
    left_of_it = os.path.getsize(spare) >> 20 if os.path.exists(spare) else 0
    print("\n".join(wrong) or f"full: {len(answered)} starts on a full card, and a post was taken "
          f"after each; {left_of_it} of 16 MB are left of the room for that")
    return not wrong


@functools.cache
def drawn(mood, name, words, *battery):
    """What a display has to get for this, as the drawing gives it on this computer."""
    return run.run([ON_A_COMPUTER, "face", mood, name, words, *battery],
                   stdout=subprocess.PIPE).stdout


class Scene:
    """The firmware on a card, with a display, an LED and a button for it. `wrong` is what was not
    as it should be."""

    def __init__(self, name, port, settings, begun, card=None, battery=(), more=(), outside=False):
        self.name, self.port, self.wrong, self.account = name, port, [], None
        self.outside = outside  # whether it has the small internet around it
        self.card = card or os.path.join(WORK, f"face-{name}.img")
        if not card:
            run.make_card(self.card, {})
        if battery is not None:
            folder = os.path.join(WORK, f"face-{name}")
            os.mkdir(folder)
            self.account = Account(os.path.join(folder, "solar.db"))
            if battery:
                command("power", os.path.join(folder, "solar.db"), "--battery", *battery)
            put_on(self.card, folder)
        if settings is not None:
            settings = {"job": "serve", "hostname": HOSTNAME, "ssid": run.SSID,
                        "password": run.PASSWORD, "watch": "yes",
                        **({} if outside else {"time": int(time.time())}), **settings}
            run.tell(self.card, settings)
        self.begun, self.more = begun, more
        self.round = (settings or {}).get("turned") == "yes"
        # What may be seen without being waited for: the steps of the start.
        self.looks = {drawn("waking", "", step) for step in
                      ("starting", "looking for Wi-Fi", "asking the time", "opening the store")}
        # And which networks it tries: names without a dot, as no handle is.
        names = [str((settings or {}).get(name) or "") for name in ("ssid", "ssid2", "ssid5")]
        self.looks |= {drawn("waking", one, "joining Wi-Fi") for one in (run.SSID, *names) if one}
        if self.account:
            self.looks |= {drawn(state, "alice.example.com", state, *battery)
                           for state in ("waking", "awake")}

    def __enter__(self):
        self.screen = display.Display(self.port + 100)
        more = ["--cosim-tcp", f"127.0.0.1:{self.port + 100}", *self.more]
        chip = in_the_world(self.card, self.port, *more) if self.outside else run.emulator(
            self.card, *more, net=f"user,hostfwd=tcp:127.0.0.1:{self.port}-:80")
        if not os.path.exists(self.card):
            at = chip.index("--sd")
            del chip[at:at + 2]
        self.board = Served(chip, self.begun, os.path.join(WORK, f"face-{self.name}.log"), 120)
        return self

    def __exit__(self, *_):
        said = self.board.said()
        self.board.__exit__()
        self.screen.close()
        self.wrong += self.screen.wrong
        if self.account:
            self.wrong += fell(said) + re.findall("^DONE: .*|^the screen: .*", said, re.M)
            self.wrong += check_card(self.card, stopped=True)
        for count, (_, picture) in enumerate(self.screen.seen):
            if picture:
                picture = display.round_(picture) if self.round else picture
                if picture not in self.looks:
                    self.wrong.append(f"picture {count} is none that was to be seen")
                display.png(os.path.join(WORK, "face", f"{self.name}-{count:02}.png"), picture)

    def shows(self, when, *look, patience=60):
        """Whether this comes to be on the screen. Nothing is for the dark."""
        picture = drawn(*look) if look else None
        self.looks.add(picture)
        if not self.screen.until(
                display.round_(picture) if picture and self.round else picture, patience):
            self.wrong.append(f"{when}: it does not show {look or 'nothing'}")

    def lit_for(self, when, least, most):
        """Whether it was dark so many of the chip's seconds after the last picture."""
        (since, _), (until, picture) = self.screen.seen[-2:]
        if picture or not least <= until - since <= most:
            self.wrong.append(f"{when}: it was lit from {since:.1f} s to {until:.1f} s")

    def is_at_rest(self, when, seconds):
        """Whether for so long neither the display is told anything nor the face is awake."""
        def so_far():
            return len(self.screen.commands), self.board.said().count("the face: its stack")

        time.sleep(1)  # for the last that it was at
        before = so_far()
        time.sleep(seconds)
        if so_far() != before:
            self.wrong.append(f"{when}: it does something: {before}, {so_far()}")


GLOW = (1, 255, 110, 0)  # how bright of 31, and the colour
NO_POST = "bafyreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"  # the CID of something


def face(rounds):
    if run.built_for() != "t-dongle":
        print("face: this board has no display, and the firmware for it does nothing with one")
        return True
    os.makedirs(os.path.join(WORK, "face"), exist_ok=True)
    name = "alice.example.com"

    def short(power="full"):
        """As it is if the settings say nothing of it."""
        port = {"full": 18100, "sleep": 18104}[power]
        with Scene(power, port, {"power": power}, "writes are open", battery=["80"]) as scene:
            screen = scene.screen
            scene.shows("at the start", "awake", name, "awake", "80")
            if drawn("waking", "", "looking for Wi-Fi") not in [one for _, one in screen.seen]:
                scene.wrong.append("it did not say that it looks for Wi-Fi")
            scene.shows("after the start")
            scene.lit_for("at the start", 19.5, 21)
            session = Session(Connection(scene.port), scene.account)
            session.sign_in()
            session.create("app.bsky.feed.like", subject={
                "uri": f"at://{scene.account.did}/app.bsky.feed.post/3lapp", "cid": NO_POST})
            time.sleep(5)
            if screen.picture() or screen.led[0]:
                scene.wrong.append("a like lit it")
            scene.is_at_rest("in the dark", 20)
            session.create(text="does it glow?")
            scene.shows("after a post", "posted", name, "posted!", "80")
            if screen.led != GLOW:
                scene.wrong.append(f"after a post the LED is {screen.led}")
            # Nobody waits for it: the server goes on.
            session.create(text="does it glow?")
            scene.shows("later")
            scene.lit_for("after a post", 19.5, 24)
            time.sleep(0.5)
            if screen.led[0]:
                scene.wrong.append("the LED still glows")
            screen.press()
            scene.shows("after the button", "awake", name, "awake", "80")
            scene.shows("later")
            scene.lit_for("after the button", 19.5, 21)
            scene.is_at_rest("in the dark again", 20)
            print(f"face: lit now and then, with `power = {power}`:", *lows(scene.board.said()))
            stacks = re.findall(r"^the face: its stack has (\d+) left", scene.board.said(), re.M)
            print(f"face: at least {min(map(int, stacks)):,} bytes of its stack were never used")
        return scene.wrong

    def short_and_asleep():
        return short("sleep")

    def on():
        # The other way up too, which nothing else here depends on.
        settings = {"screen": "on", "led": "off", "quiet": 40, "turned": "yes"}
        with Scene("on", 18101, settings, "writes are open") as scene:
            scene.shows("at the start", "awake", name, "awake")
            scene.shows("after a quiet while", "asleep", name, "napping")
            scene.is_at_rest("while it is lit", 40)
            session = Session(Connection(scene.port), scene.account)
            session.sign_in()
            session.create(text="does it glow?")
            scene.shows("after a post", "posted", name, "posted!")
            scene.shows("later", "awake", name, "awake")
            scene.shows("later still", "asleep", name, "napping")
            if any(led[0] for led in scene.screen.led_all):
                scene.wrong.append("the LED was lit, and is to be off")
            if len([1 for _, one in scene.screen.seen if not one]) > 0:
                scene.wrong.append("it was dark in between")
            if scene.screen.turned != display.TURNED_ROUND:
                scene.wrong.append("the display was not turned")
            print("face: with the screen on, and turned:", *lows(scene.board.said()))
        return scene.wrong

    def off():
        with Scene("off", 18102, {"screen": "off"}, "writes are open") as scene:
            session = Session(Connection(scene.port), scene.account)
            session.sign_in()
            session.create(text="does it glow?")
            time.sleep(5)
            if scene.screen.led != GLOW:
                scene.wrong.append(f"after a post the LED is {scene.screen.led}")
            if scene.screen.commands or scene.screen.seen:
                scene.wrong.append("the display was told something")
        with Scene("none", 18102, {"screen": "off", "led": "off"}, "writes are open") as none:
            session = Session(Connection(none.port), none.account)
            session.sign_in()
            session.create(text="does it glow?")
            time.sleep(5)
            if none.screen.commands or none.screen.seen or any(led[0] for led in none.screen.led_all):
                none.wrong.append("with all off something was lit")
            print("face: with the screen and the LED off:", *lows(none.board.said()))
        return scene.wrong + none.wrong

    def in_trouble():
        """What keeps the server from starting has to be on the screen, each time it tries."""
        wrong, empty = [], os.path.join(WORK, "face-empty.img")
        with open(empty, "wb") as file:
            file.truncate(64 << 20)
        for count, (what, settings, card) in enumerate((
                ("no card", None, os.path.join(WORK, "there is none")),
                ("the card cannot be read", None, empty),
                ("no Wi-Fi", {"ssid": "another"}, None), ("no store on the card", {}, None))):
            with Scene(f"trouble-{count}", 18103, settings, "DONE: ", card, None) as scene:
                scene.shows(what, "trouble", "", what)
                until = time.monotonic() + 90
                while scene.screen.starts < 2 and time.monotonic() < until:
                    time.sleep(0.1)
                # Once more, and only that: not each time that it starts.
                before = len(scene.screen.seen)
                scene.shows(f"{what}, again", "trouble", "", what)
                if len([1 for _, one in scene.screen.seen[before:] if one]) != 1:
                    scene.wrong.append(f"{what}: it was lit more than once after a start")
            wrong += scene.wrong
        return wrong

    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        wrong = [f"{one.__name__}: {what}" for one, some in
                 [(one, pool.submit(one)) for one in (short, short_and_asleep, in_trouble, on, off)]
                 for what in some.result()]
    print("\n".join(wrong) or "face: every picture was the one that it was to be, and it was lit "
          "and dark when it was to be")
    fine = [kill(max(3, rounds // 10), 18110), cut(max(3, rounds // 10), port=18110),
            cut(max(3, rounds // 10), noise=True, port=18110)]
    return not wrong and all(fine)


def networks():
    """What the board does with more than one network in its settings. It is in none but the one that
    the emulator has, whose name can be there twice."""
    os.makedirs(os.path.join(WORK, "face"), exist_ok=True)
    handle, secrets = "alice.example.com", ("not the password", "the secret of another")
    right, wrong_one = {"ssid": run.SSID, "password": run.PASSWORD}, secrets[0]

    def since_the_radio(said, words):
        """The chip's seconds from when the radio was there to the last line of ESP-IDF with this."""
        began, at = (re.findall(rf"^I \((\d+)\) .*{of}", said, re.M)[-1:] for of in
                     ("wifi:mode : sta", re.escape(words)))
        return (int(at[0]) - int(began[0])) / 1000 if began and at else None

    def joins(name, port, settings, tried):
        with Scene(name, port, settings, "SERVING: ") as scene:
            said = scene.board.said()
            scene.shows("once it serves", "awake", handle, "awake")
            order = re.findall(r'^wifi: joining "(.*)"$', said, re.M)
            if order != tried:
                scene.wrong.append(f"it tried {order}")
            print(f"wifi: {name}: it has an address {since_the_radio(said, 'sta ip: ')} s after the "
                  "radio began, by its own clock")
            print("\n".join("    " + line for line in re.findall("^wifi: .*", said, re.M)))
            if any(secret in said for secret in (run.PASSWORD, *secrets)):
                scene.wrong.append("a password is in the log")
        wrong = [f"{name}: {what}" for what in scene.wrong]
        # Once more: if that was the first network it goes there without a look at all there is.
        with Scene(f"{name}-again", port, None, "SERVING: ", scene.card, None) as again:
            again.looks |= {drawn(state, handle, state) for state in ("waking", "awake")}
            again.shows("once it serves", "awake", handle, "awake")
            took = since_the_radio(again.board.said(), "sta ip: ")
            print(f"wifi: {name}: at the next start {took} s after it")
            if (took is None or took > 3) != (len(tried) > 1 or "ssid5" in settings):
                again.wrong.append(f"it took {took} s")
        return wrong + [f"{name}, again: {what}" for what in again.wrong]

    def none_right():
        settings = {"password": wrong_one, "ssid2": "another", "password2": secrets[1]}
        # Where there is only WPA2 a wrong password takes ten seconds to be one.
        with Scene("none", 18120, settings, "DONE: ", battery=None,
                   more=("--wifi-auth", "wpa2-psk")) as scene:
            scene.shows("when there is none", "trouble", "", "no Wi-Fi: wrong password?", patience=90)
            until = time.monotonic() + 120
            while scene.screen.starts < 2 and time.monotonic() < until:
                time.sleep(0.1)
            if scene.screen.starts < 2:
                scene.wrong.append("it did not start again")
            said = scene.board.said()
            if "SETUP: " in said:
                scene.wrong.append("the setup opened since none was there")
            print("wifi: none:", *re.findall("^DONE: .*", said, re.M))
            if any(secret in said for secret in (wrong_one, *secrets)):
                scene.wrong.append("a password is in the log")
        return [f"none: {what}" for what in scene.wrong]

    def no_use():
        """Somebody says again and again that the network is of no use. Another one is known and is
        not there, so the board looks for it, once, and comes back, and goes on answering."""
        settings = {"ssid2": "another", "password2": secrets[1], "no_use_after": 25}
        with Scene("no-use", 18126, settings, "writes are open") as scene:
            scene.looks.add(drawn("posted", handle, "posted!"))
            session, made, gaps = None, [], []
            until = last = time.monotonic()
            until += 90
            while time.monotonic() < until:
                try:
                    if not session:
                        session = Session(Connection(scene.port), scene.account)
                        session.connection.socket.settimeout(3)
                        session.sign_in()
                    made.append(session.create(text=f"post {len(made)}"))
                    gaps.append(time.monotonic() - last)
                    last = time.monotonic()
                except (OSError, IndexError, ValueError):
                    # As in `lost`, a connection that there was does not outlive it.
                    session = session and session.connection.close()
                time.sleep(0.3)
            said = scene.board.said()
            if max(gaps) > 25 or len([gap for gap in gaps if gap > 5]) > 1:
                scene.wrong.append(f"nobody was answered for {sorted(gaps)[-3:]} s")
            times = said.count("is said to be of no use")
            if times < 3 or said.count("wifi: connected") != 2 or 'joining "another"' in said:
                scene.wrong.append("it did something else: " + "; ".join(
                    re.findall("^wifi: .*", said, re.M)))
            print(f"wifi: no use: said {times} times, and {len(made)} posts were answered, with one "
                  f"gap of {max(gaps):.1f} s;", *lows(said))
        folder = os.path.join(WORK, "wifi-no-use-read")
        os.mkdir(folder)
        with finished(scene.card):
            scene.wrong += check_store(scene.card, folder, scene.account, made, [])
        return [f"no use: {what}" for what in scene.wrong]

    def lost(name, port, seconds, is_told):
        """The network goes away for so long, soon after it was joined."""
        settings = {"screen": "on", "lose_after": 40, "lose_for": seconds,
                    "ssid2": "another", "password2": secrets[1]}
        made, count = [], 0
        with Scene(name, port, settings, "writes are open") as scene:
            session, reader = Session(Connection(port), scene.account), Connection(port)
            session.sign_in()
            reader.subscribe(0)
            scene.shows("before", "awake", handle, "awake")
            # A press shows the address, and another one the face again.
            scene.screen.press()
            scene.shows("after the button", "awake", "192.168.4.2", run.SSID)
            scene.screen.press()
            scene.shows("after another press", "awake", handle, "awake")
            scene.looks.add(drawn("posted", handle, "posted!"))
            session.connection.socket.settimeout(10)
            try:
                while "is lost" not in scene.board.said():
                    count += 1
                    made.append(session.create(text=f"post {count}"))
                    time.sleep(0.5)
                # One more on the connection that there was: it may be answered or not.
                made.append(session.create(text="on the old connection"))
                print(f"wifi: {name}: the old connection still answers")
            except (OSError, IndexError, ValueError) as error:
                print(f"wifi: {name}: after {len(made)} posts the connection ended with {error!r}")
            began = time.monotonic()
            if is_told:
                scene.shows("while it is lost", "trouble", "", "no Wi-Fi", patience=120)
            while len(re.findall("^wifi: connected", scene.board.said(), re.M)) < 2:
                if time.monotonic() > began + 300 or scene.board.process.poll() is not None:
                    scene.wrong.append("it did not join again")
                    return scene.wrong
                time.sleep(0.1)
            after = Session(Connection(port), scene.account)
            after.sign_in()
            for more in range(5):
                made.append(after.create(text=f"post {more} after that"))
            scene.shows("after that", "posted", handle, "posted!")
            scene.shows("later", "awake", handle, "awake")
            if not is_told and drawn("trouble", "", "no Wi-Fi") in [one for _, one in scene.screen.seen]:
                scene.wrong.append("it was said for a short loss")
            # As many connections as before it was lost: none of those that ended keeps its place.
            many = [Connection(port) for _ in range(11)]
            answers = [one.ask("/xrpc/_health")[0] for one in many]
            if answers != [200] * 11:
                scene.wrong.append(f"eleven more connections after that: {answers}")
            said = scene.board.said()
            print("\n".join("    " + line for line in re.findall("^wifi: .*", said, re.M)))
            print(f"wifi: {name}:", *lows(said))
        folder = os.path.join(WORK, f"wifi-{name}-read")
        os.mkdir(folder)
        with finished(scene.card):
            scene.wrong += check_store(scene.card, folder, scene.account, made, [])
        return [f"{name}: {what}" for what in scene.wrong]

    jobs = [
        lambda: joins("one", 18121, right, [run.SSID]),
        lambda: joins("last", 18122, {"ssid": "another", "password": secrets[1],
                                      "ssid5": run.SSID, "password5": run.PASSWORD}, [run.SSID]),
        lambda: joins("twice", 18123, {"password": wrong_one, "ssid2": run.SSID,
                                       "password2": run.PASSWORD}, [run.SSID] * 2),
        none_right, no_use,
        lambda: lost("short", 18124, 10, False), lambda: lost("long", 18125, 60, True)]
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        wrong = [what for one in [pool.submit(job) for job in jobs] for what in one.result()]
    print("\n".join(wrong) or "wifi: each time it was in the network that it was to be in")
    return not wrong


class Phone:
    """What a phone does with the page of the setup."""

    def __init__(self, port):
        self.port, self.page, self.status = port, "", None

    def ask(self, path="/", body=b"", host=None, method=None):
        """One request in a connection of its own. Returns the status, the headers and the page."""
        host = host or SETUP_AT
        connection = Connection(self.port)
        connection.socket.settimeout(20)
        try:
            head = [f"{method or ('POST' if body else 'GET')} {path} HTTP/1.1", f"Host: {host}"]
            if body:
                head += ["Content-Type: application/x-www-form-urlencoded",
                         f"Content-Length: {len(body)}"]
            connection.socket.sendall("\r\n".join([*head, "", ""]).encode() + body)
            return connection.answer()
        finally:
            connection.close()

    def look(self, patience=60):
        """Opens the page, as soon as it can be had."""
        until = time.monotonic() + patience
        while True:
            try:
                self.status, _, page = self.ask()
                self.page = page.decode()
                return self.page
            except (OSError, IndexError, ValueError):
                if time.monotonic() > until:
                    return ""
                time.sleep(0.5)

    def press(self, does, **fields):
        """Presses a button of the page that is there, with these fields filled in. Returns what
        the page says of it."""
        said = re.search('name=token value="([0-9a-f]+)".*?name=changes value=([0-9]+)', self.page)
        token, changes = said.groups() if said else ("", "")
        fields = {"name": "", "other": "", "password": "", **fields}
        body = urllib.parse.urlencode({"token": token, "changes": changes, "do": does, **fields})
        self.status, _, page = self.ask(body=body.encode())
        self.page = page.decode()
        return html.unescape(" ".join(re.findall("<p class=says.*?>(.*?)</p>", self.page)))

    def knows(self):
        """The networks that the page lists, in order."""
        return [html.unescape(name) for name in re.findall("<li><b>(.*?)</b>", self.page)]


SETUP_AT = "10.77.5.1"  # the board's address in its own network, if the settings say so


@functools.cache
def coded(*words):
    """The picture with a code that the display has to get for this."""
    return run.run([ON_A_COMPUTER, *words], stdout=subprocess.PIPE).stdout


def read_password(picture):
    """The password that a person would read off the screen: each letter is the one that is drawn
    like that."""
    signs = "abcdefghijkmnpqrstuvwxyz23456789"

    def letter(of, place):
        left = 88 + 6 * place
        return b"".join(of[2 * (160 * y + left):2 * (160 * y + left + 6)] for y in range(40, 58))

    drawn_as = {letter(coded("join", "Solar", sign * 9, "", ""), 0): sign for sign in signs}
    return "".join(drawn_as.get(letter(picture, place), "?") for place in range(9))


def setup():
    """The board's own network, and the page that is there."""
    os.makedirs(os.path.join(WORK, "face"), exist_ok=True)
    handle, secret = "alice.example.com", "phonetest"  # as long as those that the board makes
    join, page = coded("join", "Solar", secret, "then open", SETUP_AT), coded("open", SETUP_AT)
    stops = coded("join", "Solar", secret, "the button", "stops this")
    known = {"setup_password": secret, "setup_address": SETUP_AT}
    phone_joins = ("--wifi-fw-ap-password", secret)
    hints = [("waking", "", words) for words in
             ("looking for networks", "starting again", "the time is over", "hold on for Wi-Fi setup",
              "let go for Wi-Fi setup")]
    none_set = ("trouble", "", "no Wi-Fi is set: hold the button")

    def until(scene, words, count=1, patience=120):
        """Waits until the firmware has said this so often."""
        end = time.monotonic() + patience
        while len(re.findall(words, scene.board.said(), re.M)) < count:
            if time.monotonic() > end or scene.board.process.poll() is not None:
                scene.wrong.append(f"it did not say `{words}`")
                return False
            time.sleep(0.1)
        return True

    def has(scene, when, picture, patience=60):
        scene.looks.add(picture)
        if not scene.screen.until(picture, patience):
            scene.wrong.append(f"{when}: the screen has another picture")

    def hold(scene):
        scene.looks |= {drawn(*hint) for hint in hints}
        scene.screen.press(7)

    def expect(scene, what, is_so):
        if not is_so:
            scene.wrong.append(what)

    def no_secrets(scene, *secrets):
        said = scene.board.said()
        for one in (secret, run.PASSWORD, *secrets):
            expect(scene, f"the password {one} is in the log", one not in said)

    def while_it_serves():
        """Somebody holds the button, takes away the network and gives it again after another one, and
        goes on posting."""
        # Each start of the chip sets the clock to the same time, which is behind by then.
        settings = {"ssid2": "another", "password2": "the secret of another", "trust_clock": "yes",
                    **known}
        made = []
        with Scene("hold", 18130, settings, "writes are open", more=phone_joins) as scene:
            scene.looks |= {drawn("posted", handle, "posted!"), drawn("waking", "another", "joining Wi-Fi")}
            session = Session(Connection(scene.port), scene.account)
            session.sign_in()
            made += [session.create(text=f"post {n} before") for n in range(5)]
            # A short press does what it did.
            time.sleep(22)
            scene.screen.press()
            scene.shows("after a short press", "awake", handle, "awake")
            expect(scene, "a short press opened it", "SETUP: " not in scene.board.said())
            scene.looks.add(drawn("awake", "192.168.4.2", run.SSID))  # a press while it is lit
            scene.looks |= {drawn(*hint) for hint in hints}
            # Pressed again right after it was let go, while what is written is brought to its end.
            for level, seconds in ((0, 7), (1, 0.3), (0, 6)):
                scene.screen.button(level)
                time.sleep(seconds)
            expect(scene, "it started while the button was down", scene.board.said().count("rst:0x") == 1)
            scene.screen.button(1)
            if not until(scene, "^SETUP: open"):
                return [f"hold: {what}" for what in scene.wrong]
            scene.looks |= {join, stops}
            phone = Phone(scene.port)
            phone.look()
            has(scene, "once the phone is in", page)
            expect(scene, f"it lists {phone.knows()}", phone.knows() == [run.SSID, "another"])
            expect(scene, "the page does not have what was seen",
                   '<option value="myssid">myssid</option>' in phone.page)
            with open(os.path.join(WORK, "setup.html"), "w", encoding="utf-8") as file:
                file.write(phone.page)
            secrets = (run.PASSWORD, "the secret of another", secret)
            expect(scene, "the page has a password", not any(one in phone.page for one in secrets))
            # What phones ask for to see whether there is internet, and there is no server.
            for path, host in (("/hotspot-detect.html", "captive.apple.com"),
                               ("/generate_204", "connectivitycheck.gstatic.com")):
                status, headers, _ = phone.ask(path, host=host)
                expect(scene, f"{host}: {status}", (status, headers.get("location"))
                       == (303, f"http://{SETUP_AT}/"))
            for path in ("/xrpc/_health", "/xrpc/com.atproto.sync.listRepos", "/account"):
                expect(scene, f"{path} is answered", phone.ask(path)[0] == 404)
            # A form of another site's, without the token.
            phone.ask(body=b"do=remove-0&changes=0")
            phone.look()
            expect(scene, "a form without the token did something", phone.knows() == [run.SSID, "another"])
            kitchen = "K\u00fcche & <b>"
            steps = [
                ("remove-0", {}, ["another"], "myssid was removed."),
                ("add", {"name": run.SSID, "password": "not this"}, ["another", run.SSID], "was added"),
                ("add", {"other": kitchen, "password": "a = b # c"},
                 ["another", run.SSID, kitchen], f"{kitchen} was added."),
                ("add", {"name": run.SSID, "password": run.PASSWORD},
                 ["another", run.SSID, kitchen], "another password now"),
                ("up-2", {}, ["another", kitchen, run.SSID], "tried earlier"),
                ("add", {"name": run.SSID, "password": "x\nhostname = y"},
                 ["another", kitchen, run.SSID], "Not done: myssid: "),
            ]
            for does, fields, wanted, says in steps:
                said = phone.press(does, **fields)
                expect(scene, f"{does} {fields}: {phone.status}, {said}, {phone.knows()}",
                       phone.status == 200 and phone.knows() == wanted and says in said)
            # Several at once, and some that say nothing, as phones have them.
            silent = [Connection(scene.port) for _ in range(3)]
            with concurrent.futures.ThreadPoolExecutor(4) as pool:
                answers = [one[0] for one in pool.map(lambda _: phone.ask(), range(12))]
            expect(scene, f"at once: {answers}", answers == [200] * 12)
            for one in silent:
                one.close()
            phone.press("done")
            expect(scene, f"done: {phone.page}", "starts again" in phone.page)
            until(scene, "^writes are open", 2)
            scene.shows("after it", "awake", handle, "awake")
            session = Session(Connection(scene.port), scene.account)
            session.sign_in()
            made += [session.create(text=f"post {n} after") for n in range(5)]
            print("\n".join("    " + line for line in
                            re.findall("^(?:wifi|SETUP): .*", scene.board.said(), re.M)))
            memory = re.findall(r"^memory (?:with the setup open|as the setup ends): .*",
                                scene.board.said(), re.M)
            print("\n".join("    " + line.split("; this")[0] for line in memory))
            no_secrets(scene, "the secret of another", "a = b # c", "not this")
        folder = os.path.join(WORK, "setup-hold-read")
        os.mkdir(folder)
        with finished(scene.card):
            scene.wrong += check_store(scene.card, folder, scene.account, made, [])
            text = text_of(scene.card, "solarpds.txt").decode()
        expect(scene, f"the file is {text}", text.startswith(
            f"job = serve\nhostname = {HOSTNAME}\nssid = another\npassword = the secret of another\n"
            f"ssid2 = K\u00fcche & <b>\npassword2 = a = b # c\nssid3 = {run.SSID}\n"
            f"password3 = {run.PASSWORD}\nwatch = yes\ntime = ")
            and len(re.findall("^ssid", text, re.M)) == 3
            and text.rstrip("\n").endswith(f"\nsetup_address = {SETUP_AT}"))
        # It starts again for the setup and after it, and no more.
        starts = [what for what in scene.wrong if what.startswith("rst:0xc (SW_CPU)")]
        scene.wrong = [what for what in scene.wrong if what not in starts]
        expect(scene, f"it started again {len(starts)} times", len(starts) == 2)
        return [f"hold: {what}" for what in scene.wrong]

    def with_no_network():
        """It opens by itself, shuts by itself and stays so, and then somebody holds the button."""
        settings = {"ssid": "", "password": "", **known, "setup_for": 25}
        with Scene("none", 18131, settings, "SETUP: open", more=phone_joins) as scene:
            scene.looks |= {drawn(*hint) for hint in hints} | {page, stops}
            has(scene, "as it opens", join)
            until(scene, "^SETUP: shut, since its time is over")
            scene.shows("once it is shut", *none_set)
            until(scene, "^starting again", 2)
            expect(scene, "it opened again", len(re.findall("SETUP: open", scene.board.said())) == 1)
            scene.shows("after another start", *none_set)
            hold(scene)
            until(scene, "^SETUP: open", 2)
            has(scene, "once it was held", join)
            # A press ends it.
            time.sleep(1)
            scene.screen.press()
            until(scene, "^SETUP: shut by the button")
            scene.shows("once more", *none_set)
            hold(scene)
            until(scene, "^SETUP: open", 3)
            phone = Phone(scene.port)
            phone.look()
            expect(scene, f"it lists {phone.knows()}", phone.knows() == [])
            # It stays open while somebody uses the page, and with nothing to start with.
            for _ in range(3):
                time.sleep(10)
                said = phone.press("done")
                expect(scene, f"with no network: {said}", "knows no network yet" in said)
            phone.press("add", name=run.SSID, password=run.PASSWORD)
            phone.press("done")
            until(scene, "^writes are open")
            scene.looks.add(drawn(*none_set))
            scene.shows("after it", "awake", handle, "awake")
            no_secrets(scene)
            # This one is there on purpose, until it is set up.
            scene.wrong += [line for line in re.findall("^DONE: .*", scene.board.said(), re.M)
                            if "ssid" not in line]
            scene.account = None
        return [f"none: {what}" for what in scene.wrong]

    def with_a_wrong_password():
        """A card that says neither a network nor the server's name. The phone gives both, with a
        mistake in the password: the screen is lit until it says so. Then somebody does what the
        phone's last page says."""
        settings = {"ssid": "", "password": "", "hostname": "", **known}
        more = (*phone_joins, "--wifi-auth", "wpa2-psk")
        wrong = ("trouble", "", "no Wi-Fi: wrong password?")
        with Scene("wrong", 18134, settings, "SETUP: open", more=more) as scene:
            scene.looks |= {drawn(*hint) for hint in hints} | {join, stops, page}
            phone = Phone(scene.port)
            phone.look()
            expect(scene, "it does not ask for the name", "name=hostname" in phone.page)
            said = phone.press("done", name=run.SSID, password="mypasswort", hostname="")
            expect(scene, f"without a name: {said}", "cannot start without the server's name" in said
                   and phone.knows() == [run.SSID])
            phone.press("done", hostname=HOSTNAME)
            expect(scene, f"done: {phone.page}", "wrong password?" in phone.page)
            until(scene, '^wifi: joining "myssid"')
            scene.shows("as it joins", "waking", run.SSID, "joining Wi-Fi")
            scene.shows("once it was refused", *wrong)
            (joins, _), *between, (says, _) = scene.screen.seen[
                1 + max(at for at, (_, one) in enumerate(scene.screen.seen)
                        if one == drawn("waking", "", "looking for Wi-Fi")):]
            expect(scene, "it was dark before it said so", says - joins > 20 and not between)
            print(f"setup: {says - joins:.1f} s after it began to join it said that the password is wrong")
            hold(scene)
            until(scene, "^SETUP: open", 2)
            phone.look()
            expect(scene, "it asks for the name again", "name=hostname" not in phone.page)
            phone.press("done", name=run.SSID, password=run.PASSWORD)
            until(scene, "^writes are open")
            scene.shows("after it", "awake", handle, "awake")
            no_secrets(scene, "mypasswort")
            scene.wrong += [line for line in re.findall("^DONE: .*", scene.board.said(), re.M)
                            if "is the password right?" not in line]
            scene.account = None
        text = text_of(scene.card, "solarpds.txt").decode()
        expect(scene, f"the file is {text}", f"\nhostname = {HOSTNAME}\nssid = {run.SSID}\n" in text)
        return [f"wrong: {what}" for what in scene.wrong]

    def with_no_settings():
        """It opens by itself, each time at another address and with another password, which is on the
        screen and nowhere else."""
        passwords, addresses = [], []
        for turn in range(2):
            card = os.path.join(WORK, f"setup-no-settings-{turn}.img")
            run.make_card(card, {})
            run.run(["mdel", "-i", card, "::solarpds.txt"])
            # The emulator tries to join with a password that is none: the code has to stay.
            with Scene(f"no-settings-{turn}", 18132, None, "SETUP: open", card, None) as scene:
                time.sleep(15)
                picture = scene.screen.picture()
                passwords.append(read_password(picture))
                addresses.append(re.search("^SETUP: open .* at ([0-9.]+),", scene.board.said(), re.M)[1])
                for last in (("the button", "stops this"), ("then open", addresses[-1])):
                    has(scene, f"with the password {passwords[-1]}",
                        coded("join", "Solar", passwords[-1], *last), 12)
                scene.looks |= {drawn(*hint) for hint in hints}
                expect(scene, "the password is in the log", passwords[-1] not in scene.board.said())
            if scene.wrong:
                return [f"no settings: {what}" for what in scene.wrong]
        print(f"setup: with no settings it was at {' and '.join(addresses)}")
        return ([] if passwords[0] != passwords[1] and addresses[0] != addresses[1]
                else ["no settings: the same password or address twice"])

    def without_a_screen():
        """Then it stays shut, since nobody could be told the password."""
        with Scene("no-screen", 18133, {"ssid": "", "password": "", "screen": "off"}, "DONE: ",
                   battery=None) as scene:
            said = scene.board.said()
            expect(scene, f"it says {said[-500:]}", "SETUP: the screen is off, so it stays shut" in said)
            expect(scene, "it opened", "SETUP: open" not in said)
        return [f"without a screen: {what}" for what in scene.wrong]

    def cuts():
        """Cuts the writing of the file off after so many sectors, until there is nothing to cut."""
        old = {"job": "rewrite", "ssid": "Old", "password": "old secret", "hostname": HOSTNAME,
               "new": "New", "new_password": "new secret"}
        wrong, found = [], []
        for noise in NOISE:
            for sectors in range(1, 60):
                card = os.path.join(WORK, f"setup-cut-{sectors}-{noise or 'cut'}.img")
                settings = {**old, "cut_from_first_write": sectors, "noise": noise}
                settings = {name: value for name, value in settings.items() if value}
                run.make_card(card, settings)
                before = text_of(card, "solarpds.txt").decode()
                after = before.replace("ssid = Old", "ssid = New").replace("= old secret", "= new secret")
                said = emulate(card, 60, "CUT: ")
                cut_off = "CUT: " in said
                with finished(card):
                    text = (text_of(card, "solarpds.txt") or b"").decode(errors="replace")
                    damage = check_card(card, stopped=cut_off)
                if fell(said) or damage or text not in ((before, after) if cut_off else (after,)):
                    wrong.append(f"cut after {sectors} sectors, {noise}: {fell(said)} {damage} {text!r}")
                found.append(text == after)
                os.remove(card)
                if not cut_off:
                    break
        print(f"setup: the file was written {len(found)} times, and cut off in all but {len(NOISE)}: in "
              f"{found.count(True)} it was the new one, and else the old one, whole")
        return wrong

    jobs = [while_it_serves, with_no_network, with_a_wrong_password, with_no_settings,
            without_a_screen, cuts]
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        wrong = [what for one in [pool.submit(job) for job in jobs] for what in one.result()]
    print("\n".join(wrong) or "setup: it opened and shut when it was to, and the board joined what it "
          "was told to")
    return not wrong


PUBLIC = far.PUBLIC


class FromOutside(Connection):
    """A connection of somebody at this address to a server's public name, and so through its
    tunnel."""

    def __init__(self, who="198.51.100.5", patience=100, host=PUBLIC):
        there = socket.create_connection((far.ADDRESS, 443), timeout=patience)
        self.socket, self.hostname = far.client().wrap_socket(there, server_hostname=host), host
        self.file, self.who = self.socket.makefile("rb"), who

    def ask(self, path, *lines, **more):
        return super().ask(path, f"CF-Connecting-IP: {self.who}", *lines, **more)


def asked_once(path="/xrpc/_health", *lines, host=PUBLIC, **more):
    """The status and the body of one answer on a connection of its own, or none if it breaks off."""
    try:
        with contextlib.closing(FromOutside(host=host)) as connection:
            return connection.ask(path, *lines, **more)[::2]
    except (OSError, ValueError, IndexError) as error:
        return 0, repr(error).encode()


class Reader:
    """Somebody who reads the firehose, and comes back after each cut with the last number that they
    have. What they get twice or in another order is wrong, and so is what they do not get."""

    def __init__(self, who):
        self.who, self.at, self.wrong, self.posts, self.joins = who, 0, [], set(), 0
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        while True:
            with contextlib.suppress(OSError, ValueError, IndexError, EOFError), \
                    contextlib.closing(FromOutside(self.who, patience=100)) as connection:
                connection.subscribe(self.at)
                self.joins += 1
                while True:
                    self.take(*connection.frame())
            time.sleep(0.5)

    def take(self, kind, body):
        if kind == 8:
            raise EOFError
        # The number of an event is in its second part, under `seq`. The name of a post comes before it
        # and may have the same letters in it, but what follows them there is no number.
        found = re.search(rb"cseq([\x00-\x1b])", body)
        if kind != 2 or not found:
            return
        size, at = found[1][0] - 0x18, found.end()
        number = int.from_bytes(body[at:at + (1 << size)]) if size >= 0 else found[1][0]
        if number <= self.at:
            self.wrong.append(f"event {number} came after {self.at}")
        self.at = number
        # Each has 13 signs, and what comes next begins with a letter as well.
        self.posts.update(re.findall(rb"app\.bsky\.feed\.post/(\w{13})", body))


class Poster:
    """Somebody who posts through the tunnel, one after the other, and signs in again when it breaks
    off. Each text is sent once, so that it can be seen if something between sends it twice."""

    def __init__(self, account, name):
        self.account, self.name = account, name
        self.made, self.sent, self.ends = [], 0, False
        self.thread = threading.Thread(target=self.write, daemon=True)
        self.thread.start()

    def write(self):
        while not self.ends:
            try:
                session = Session(FromOutside("192.0.2.7"), self.account)
                with contextlib.closing(session.connection):
                    session.sign_in()
                    while not self.ends:
                        self.sent += 1
                        self.made.append(session.create(text=f"{self.name} {self.sent}"))
            except (OSError, ValueError, IndexError, KeyError):
                time.sleep(0.5)

    def stop(self):
        self.ends = True
        self.thread.join(200)


class Taker:
    """Somebody who takes the same answer over and over. One that looks whole has to be."""

    def __init__(self, path):
        self.path, self.whole, self.cut, self.wrong, self.ends = path, 0, 0, [], False
        status, self.wanted = asked_once(path)
        if status != 200:
            self.wrong.append(f"{path}: {status}")
        self.thread = threading.Thread(target=self.take, daemon=True)
        self.thread.start()

    def take(self):
        while not self.ends:
            status, said = asked_once(self.path)
            if status == 200 and said != self.wanted:
                self.wrong.append(f"an answer of {len(said)} bytes of {len(self.wanted)} looked whole")
            self.whole += status == 200
            self.cut += status != 200
            time.sleep(0.2 if status == 200 else 1)

    def stop(self):
        self.ends = True
        self.thread.join(200)
        print(f"tunnel: a repo of {len(self.wanted)} bytes came {self.whole} times whole, and "
              f"{self.cut} times not")
        return self.wrong


def tunnel(rounds):
    """The server behind its own tunnel: `far.py` has the other end of it."""
    world = the_world(at=("127.0.0.1", 8443))
    ports = {far.TUNNEL: 8787, far.PUBLIC: 8787}
    for number in (2, 3):
        ports |= {f"tunnel{number}.example.com": 8786 + number, f"pds{number}.example.com": 8786 + number}
    ports |= {"tunnel4.example.com": 8789, "tunnel5.example.com": 8789, "tunnel6.example.com": 8790,
              "tunnel7.example.com": 8791, "tunnel9.example.com": 8792, "pds9.example.com": 8792}
    link = far.Link(ports, 8443)
    far.on_to_tls(link)
    os.makedirs(os.path.join(WORK, "face"), exist_ok=True)
    jobs = [lambda: what_the_screen_says(link), lambda: leads_nowhere(link, True),
            lambda: leads_nowhere(link, False), is_only_refused, lambda: is_only_away(link),
            against_the_rules, with_a_short_key, in_a_network_again,
            lambda: makes_its_account(world, link)]
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        wrong = [what for one in [pool.submit(job) for job in jobs] for what in one.result()]
    print("\n".join(wrong) or "tunnel: each board said and did what it was to", flush=True)
    return served_from_afar(rounds, world, link) and not wrong


SILENT = "1.2.3.5"  # an address that nobody has, for a time server


def behind(number, port, name, *begun, **settings):
    """A board with a tunnel to the far end of this number, a display and a button. No time server
    answers it unless the settings say so, and there is another network that it knows."""
    return Scene(f"tunnel-{name}", port, {
        "hostname": f"pds{number}.example.com", "tunnel": f"tunnel{number}.example.com",
        "tunnel_key": far.KEY, "time_server": SILENT, "ssid2": "another",
        "password2": "the secret of another", **settings}, *(begun or ["writes are open"]), outside=True)


def while_the_name_is_there(name, *words):
    """What the name's page can show for a moment: how the tunnel is is newer there than the face."""
    return {drawn(mood, name, what) for mood in ("waking", "awake", "trouble") for what in words}


def what_the_screen_says(link):
    """The far end goes, comes back with another key and with the right one, and another board has the
    name for a while. This one serves its own network as well."""
    there, name = far.FarEnd(os.path.join(WORK, "far2"), 8788), "pds2.example.com"
    cut, key = "the tunnel was cut", "the tunnel's key is refused"
    other = "another board has the name. If you have only one, change the key"
    with behind(2, 18131, "screen", home="yes") as scene:
        scene.looks.add(drawn("trouble", "", "the clock is not known"))
        scene.looks |= while_the_name_is_there(name, "dialling", cut, "connected", other)
        if "from tunnel2.example.com, until a time server answers" not in scene.board.said():
            scene.wrong.append("it did not ask the far end for the time")
        scene.shows("at first", "awake", name, "connected")
        if (found := Connection(scene.port).ask("/xrpc/_health")[0]) != 200:
            scene.wrong.append(f"in its own network it answers {found}")
        scene.shows("later", patience=40)
        there.stop()
        scene.shows("a minute after the far end went", "trouble", "", cut, patience=120)
        scene.shows("after that", patience=40)
        there.start("another-key-of-a-tunnel-that-is-a-test")
        if not scene.board.until(key, 100):
            scene.wrong.append("it was not refused for its key")
        scene.screen.press()
        scene.shows("with another key", "trouble", "", key)
        there.stop()
        there.start()
        scene.shows("with the right one again", "awake", name, "connected", patience=120)
        twin = far.Other("tunnel2.example.com")
        scene.shows("with another board", "trouble", "", other)
        if not scene.board.until("the tunnel: " + other, 1) or asked_once(host=name)[0] == 200:
            scene.wrong.append("the other board has not got the name")
        time.sleep(95)  # by then this one has asked for it again, and was told to wait
        if scene.board.said().count("the tunnel: " + other) < 2 or not twin.stays:
            scene.wrong.append("it took the name back")
        twin.go()
        scene.shows("once that is gone", "awake", name, "connected", patience=120)
        if asked_once(host=name)[0] != 200:
            scene.wrong.append("it is connected, and does not answer")
        said = scene.board.said()
        if "of no use" in said:
            scene.wrong.append("it blamed the network for that")
    there.stop()
    return [f"screen: {what}" for what in scene.wrong]


def leads_nowhere(link, at_once):
    """The Wi-Fi is there, and behind it is nothing: from the start, or later. The board looks for
    another network, comes back, and serves once there is a way out."""
    number = 3 if at_once else 6
    tunnel_, name = f"tunnel{number}.example.com", f"pds{number}.example.com"
    link.ports[name] = link.ports[tunnel_]
    there, said_so = far.FarEnd(os.path.join(WORK, f"far{number}"), link.ports[tunnel_]), "is said to be of no use"
    if at_once:
        link.silent.add(tunnel_)
    with behind(number, 18134 if at_once else 18140, "nowhere" if at_once else "nowhere-later",
                "wifi: connected" if at_once else "writes are open") as scene:
        scene.looks |= {drawn("trouble", "", what) for what in (
            "the clock is not known", "the tunnel does not answer", "the tunnel was cut")}
        scene.looks |= while_the_name_is_there(name, "connected")
        if not at_once:
            scene.shows("at first", "awake", name, "connected")
            link.silent.add(tunnel_)
        begun = time.monotonic()
        if not scene.board.until(said_so, 420):
            scene.wrong.append("the network was not said to be of no use")
        took = time.monotonic() - begun
        if took < 170:
            scene.wrong.append(f"it was said after {took:.0f} s")
        until = time.monotonic() + 60
        while len(re.findall("^wifi: connected", scene.board.said(), re.M)) < 2:
            if time.monotonic() > until:
                scene.wrong.append("it did not come back")
                break
            time.sleep(0.2)
        link.silent.discard(tunnel_)
        begun = time.monotonic()
        while asked_once(host=name)[0] != 200:
            if time.monotonic() > begun + 150:
                scene.wrong.append("it did not answer when there was a way out")
                break
            time.sleep(0.5)
        print(f"tunnel: nowhere {'at once' if at_once else 'later'}: that was said after {took:.0f} s, and "
              f"it answered {time.monotonic() - begun:.0f} s after there was a way out", flush=True)
    there.stop()
    return [f"nowhere, {at_once}: {what}" for what in scene.wrong]


def not_of_no_use(scene, words, *more):
    """Keeps to this for five minutes, in which the network is not to be blamed."""
    with scene:
        scene.looks |= {drawn("trouble", "", what) for what in ("the clock is not known", words, *more)}
        time.sleep(300)
        said = scene.board.said()
        if words not in said or "of no use" in said or "nobody has answered" in said:
            scene.wrong.append("; ".join(re.findall("^(?:wifi|the tunnel): .*", said, re.M)))
    return [f"{scene.name}: {what}" for what in scene.wrong]


def is_only_refused():
    there = far.FarEnd(os.path.join(WORK, "far4"), 8789)
    wrong = not_of_no_use(behind(4, 18135, "refused", tunnel_key="a-key-that-the-far-end-does-not-know"),
                          "the tunnel's key is refused")
    there.stop()
    return wrong


def is_only_away(link):
    link.silent.add("tunnel5.example.com")
    return not_of_no_use(behind(5, 18136, "away", time_server="time.example.com"),
                         "the tunnel does not answer")


def against_the_rules():
    """A far end that says what it may not, or that the key is another."""
    head = b"GET /xrpc/_health HTTP/1.1\r\nHost: a.test\r\n\r\n"
    says = {
        "another key": (b"\x88\x02\x0f\xa3", 1000),
        "a message of nothing": (b"\x82\x00", 1002),
        "one that is too long": (b"\x82\x7e\x40\x05" + bytes(16_389), 1002),
        "one that is longer than all memory": (b"\x82\x7f" + b"\xff" * 8, 1002),
        "a kind that there is not": (far.message(9, 0, 1), 1002),
        "packed": (b"\xc2\x04" + far.message(2, 0, 1)[2:], 1002),
        "masked": (b"\x82\x84\0\0\0\0" + bytes([6, 0, 0, 1]), 1002),
        # Against the rules of one stream only, and after it all goes on.
        "a stream twice, and far too much credit": (
            far.message(2, 0, 1, head) * 2 + far.message(2, 0, 2, head)
            + far.message(6, 0, 2, b"\x7f\xff\xff\xff") * 2 + b"\x88\x02\x03\xe8", 1000),
    }
    odd = far.Odd(8791, [said for said, _ in says.values()])
    with behind(7, 18137, "rules") as scene:
        scene.looks |= {drawn("trouble", "", what) for what in (
            "the clock is not known", "the tunnel is out of step", "the tunnel's key was changed",
            "the tunnel was cut")}
        scene.looks |= while_the_name_is_there(
            "pds7.example.com", "connected", "dialling", "the tunnel is out of step",
            "the tunnel's key was changed", "the tunnel was cut")
        until = time.monotonic() + 300
        while len(odd.heard) < len(says) and time.monotonic() < until:
            time.sleep(0.2)
        for (what, (_, wanted)), heard in itertools.zip_longest(says.items(), odd.heard):
            if heard != wanted:
                scene.wrong.append(f"{what}: it closed with {heard}, and not with {wanted}")
        if "the tunnel's key was changed" not in scene.board.said():
            scene.wrong.append("it did not say that the key was changed")
        if scene.board.process.poll() is not None or "DONE: " in scene.board.said():
            scene.wrong.append("it did not go on")
    return [f"rules: {what}" for what in scene.wrong]


def in_a_network_again():
    """Wi-Fi is lost for a while. To the board that is another network, and it dials at once."""
    there, name = far.FarEnd(os.path.join(WORK, "far9"), 8792), "pds9.example.com"
    with behind(9, 18139, "again", time_server="time.example.com", lose_after=40,
                lose_for=15) as scene:
        scene.looks.add(drawn("trouble", "", "no Wi-Fi"))
        scene.looks |= while_the_name_is_there(name, "connected", "dialling", "the tunnel was cut")
        scene.shows("at first", "awake", name, "connected")
        again = '^wifi: connected.*(?s:.*)^wifi: connected'
        until = time.monotonic() + 120
        while not re.search(again, scene.board.said(), re.M) and time.monotonic() < until:
            time.sleep(0.05)
        begun = time.monotonic()
        while asked_once(host=name)[0] != 200 and time.monotonic() < begun + 60:
            time.sleep(0.2)
        took = time.monotonic() - begun
        if took > 20 or "of no use" in scene.board.said():
            scene.wrong.append(f"it answered only after {took:.0f} s")
        print(f"tunnel: in a network again, it answered within {took:.1f} s", flush=True)
    there.stop()
    return [f"again: {what}" for what in scene.wrong]


def with_a_short_key():
    """It serves its own network, and says why no other."""
    with behind(8, 18138, "short", tunnel_key=far.KEY[:31], time_server="time.example.com") as scene:
        scene.shows("with a short key", "trouble", "", "no tunnel: its key is too short")
        if (found := Connection(scene.port).ask("/xrpc/_health")[0]) != 200:
            scene.wrong.append(f"in its own network it answers {found}")
        if "dialling" in scene.board.said():
            scene.wrong.append("it dialled all the same")
    return [f"short key: {what}" for what in scene.wrong]


def makes_its_account(world, link):
    """A card with nothing but settings, and one name for the server, the tunnel and the handle. The far
    end is not there yet. Once it is the board makes the account, and sees for that through its own
    tunnel that the name leads to it."""
    new = Newcomer("mia", 18141, same=True, world=world)
    del new.settings["try_again"]
    link.ports[new.hostname] = 8793
    there = far.FarEnd(os.path.join(WORK, "far10"), 8793)
    there.stop()
    with new.start(tunnel_key=far.KEY) as board:
        wrong = []
        if not board.until("there is no tunnel: ", 120) or new.dids():
            wrong.append("it does not say that there is no tunnel: " + board.said()[-1000:])
        there.start()
        begun = time.monotonic()
        wrong += has_gone_well(board, new)
        print(f"tunnel: the account was there {time.monotonic() - begun:.0f} s after the far end:",
              *lows(board.said()), flush=True)
        if far.KEY in board.said():
            wrong.append("the key is in the log")
        if not wrong:
            with contextlib.closing(FromOutside(host=new.hostname)) as browser:
                posts = [new.signs_in(browser)]
    there.stop()
    return [f"a first account: {what}" for what in wrong or new.wrong(posts)]


def served_from_afar(rounds, world, link):
    """One board for a long time, with much to do and a way out that is slow, silent and cut."""
    there = far.FarEnd(os.path.join(WORK, "far"), 8787)
    folder, card, port = os.path.join(WORK, "tunnel"), os.path.join(WORK, "tunnel.img"), 18130
    a_store(folder)
    store = os.path.join(folder, "solar.db")
    account = Account(store, world.directory, PUBLIC)
    give_pages(store, account.did)
    settings = {
        "job": "serve", "hostname": PUBLIC, "ssid": run.SSID, "password": run.PASSWORD,
        "tunnel_key": far.KEY, "tunnel": far.TUNNEL, "time_server": "time.example.com",
        "plc": "https://plc.example.com", "relays": "relay.example.com", "watch": "yes"}
    run.make_card(card, settings)
    put_on(card, folder)
    wrong, made, blobs = [], [], []

    def answers(since, patience=120):
        """In how many seconds after this moment it answers at its public name."""
        while time.monotonic() < since + patience:
            if asked_once()[0] == 200:
                return time.monotonic() - since
            time.sleep(0.2)
        wrong.append(f"it did not answer again within {patience} s")
        return patience

    def joined():
        return board.said().count(f"the tunnel: {far.TUNNEL} is there")

    def say(what):
        opened = re.findall("^open: (.*) at most", board.said(), re.M)[-1:]
        print(f"tunnel: {what}:", *lows(board.said()), *opened, flush=True)

    with Served(in_the_world(card, port), "writes are open", os.path.join(WORK, "tunnel.log")) as board:
        print(f"tunnel: it answers {answers(time.monotonic()):.1f} s after writes are open")
        say("with the tunnel open")
        # Nobody in the same Wi-Fi is answered, who could say that they are anybody.
        with contextlib.suppress(OSError, IndexError):
            wrong.append(f"port 80 is open: {Connection(port).ask('/xrpc/_health')[0]}")

        session = Session(FromOutside(), account)
        session.sign_in()
        readers = [Reader(f"203.0.113.{n}") for n in range(2)]
        made += [session.create(text=f"post {n}") for n in range(30)]
        took = sorted(session.took)
        print(f"tunnel: half of 30 posts were answered within {took[15] * 1000:.0f} ms")
        for number, size in enumerate((20_000, 900_000)):
            begun = time.monotonic()
            post, blob = session.create_with_image(size, number)
            middle = time.monotonic()
            status, said = asked_once(
                f"/xrpc/com.atproto.sync.getBlob?did={account.did}&cid={blob[0]}")
            if (status, said) != (200, blob[1]):
                wrong.append(f"an image of {size} bytes does not come back: {status}, {len(said)}")
            print(f"tunnel: an image of {size} bytes went in within {middle - begun:.2f} s and came out "
                  f"within {time.monotonic() - middle:.2f} s")
            made.append(post)
            blobs.append(blob)
        # An app that signs in with OAuth.
        browser, origin = FromOutside(), f"https://{PUBLIC}"
        let_in(world.app, browser, origin, account)
        app = Session(browser, account, lambda connection, path, method, body, kind:
                      world.app.ask(connection, origin, path, method, body, kind))
        made.append(app.create(text="from an app that signed in with OAuth"))
        say("after writing, and with two readers")

        # More at once than it has places for.
        begun = time.monotonic()
        with concurrent.futures.ThreadPoolExecutor(36) as pool:
            got = list(pool.map(lambda _: asked_once()[0], range(36)))
        print(f"tunnel: of 36 at once, {got.count(200)} were answered, in "
              f"{time.monotonic() - begun:.1f} s; the others: {sorted(set(got) - {200})}")
        # Some who ask for a lot and take nothing, and some who begin and say no more.
        slow = [FromOutside(f"198.51.100.{n}") for n in range(20, 24)]
        for one in slow[:2]:
            one.socket.sendall(f"GET /xrpc/com.atproto.sync.getRepo?did={IMPORTED} HTTP/1.1\r\n"
                               f"Host: {PUBLIC}\r\n\r\n".encode())
        for one in slow[2:]:
            one.socket.sendall(f"POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: {PUBLIC}"
                               "\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{"
                               .encode())
        time.sleep(1)
        begun = time.monotonic()
        got = [asked_once()[0] for _ in range(10)]
        if got != [200] * 10:
            wrong.append(f"beside some who are slow: {got}")
        print(f"tunnel: beside four who are slow, ten answers took {time.monotonic() - begun:.1f} s")
        for one in slow:
            one.close()
        # Who may not send much is told before all of it was sent.
        begun = time.monotonic()
        status, _ = asked_once("/xrpc/com.atproto.repo.uploadBlob", method="POST",
                               body=bytes(5_000_000), kind="image/png")
        print(f"tunnel: 5 MB from a stranger: {status} after {time.monotonic() - begun:.1f} s")
        if status not in (0, 401, 413):
            wrong.append(f"5 MB from a stranger: {status}")
        say("after all that")
        sessions = joined()
        if sessions != 1:
            wrong.append(f"the tunnel was opened {sessions} times so far")

        for _ in range(4):
            with concurrent.futures.ThreadPoolExecutor(8) as pool:
                got = list(pool.map(lambda _: asked_once()[0], range(100)))
            if got != [200] * 100:
                wrong.append(f"100 one after another, eight at a time: {sorted(set(got))}")
            time.sleep(1)
            say("after a hundred more")
        wrong += finished_reading(readers, made, "before the cuts")

        # The way is slow, or silent, or cut. Meanwhile some write and some read.
        posters = [Poster(account, f"poster {n}") for n in range(2)]
        link.rate = 2000
        time.sleep(1)
        begun = time.monotonic()
        status, said = asked_once()
        print(f"tunnel: at 2 KB/s an answer took {time.monotonic() - begun:.1f} s: {status}")
        time.sleep(60)
        link.rate = None
        answers(time.monotonic())
        link.silent.add(far.TUNNEL)
        time.sleep(5)
        link.silent.clear()
        print(f"tunnel: it answers {answers(time.monotonic()):.1f} s after a silence of 5 s")
        if joined() != sessions:
            wrong.append("a slow link or a short silence ended the tunnel")
        for seconds in (70, 200):
            link.silent.add(far.TUNNEL)
            time.sleep(seconds)
            link.silent.clear()
            print(f"tunnel: it answers {answers(time.monotonic()):.1f} s after one of {seconds} s",
                  flush=True)
        taker = Taker(f"/xrpc/com.atproto.sync.getRepo?did={IMPORTED}")
        took = []
        for number in range(rounds):
            time.sleep(random.uniform(0, 10))
            link.cut(random.choice(("rst", "fin")))
            took.append(answers(time.monotonic()))
        print(f"tunnel: {rounds} cuts, and it answered again after {statistics.median(took):.0f} s at the "
              f"median and {max(took):.0f} s at most")
        if max(took) > 92:
            wrong.append("it took longer than 90 s after a cut")
        wrong += taker.stop()
        say("after the cuts")
        there.stop()
        time.sleep(5)
        there.start()
        print(f"tunnel: it answers {answers(time.monotonic(), 150):.1f} s after the far end started again")
        for one in posters:
            one.stop()
            made += one.made
        print(f"tunnel: {sum(len(one.made) for one in posters)} of {sum(one.sent for one in posters)} "
              "posts were answered meanwhile")
        wrong += finished_reading(readers, made, "after the cuts")
        said = board.said()
        print("tunnel: of its stack,", re.findall("the tunnel: its stack has (.*)", said)[-1])
        if re.search(r"secret|" + re.escape(far.KEY), said):
            wrong.append("the key is in the log")
    there.stop()
    wrong += fell(said) + re.findall("^DONE: .*", said, re.M)
    read = os.path.join(WORK, "tunnel-read")
    os.mkdir(read)
    with finished(card):
        wrong += check_card(card, stopped=True)
        wrong += check_store(card, read, account, made, blobs)
        wrong += sent_twice(os.path.join(read, "solar.db"), account)
    print("\n".join(wrong) or "tunnel: what was answered is there, once, and the readers missed nothing")
    return not wrong


def finished_reading(readers, made, when):
    """What is wrong with what the readers got, once they had time to get all of it."""
    wanted = {uri.rsplit("/", 1)[1].encode() for uri, _ in made if "feed.post" in uri}
    until, wrong = time.monotonic() + 30, []
    while time.monotonic() < until and any(wanted - one.posts for one in readers):
        time.sleep(0.2)
    for one in readers:
        if wanted - one.posts:
            wrong.append(f"{when}: a reader lacks {len(wanted - one.posts)} posts of {len(wanted)}")
        wrong += one.wrong
    print(f"tunnel: {when}: {len(readers)} readers, who came", *[one.joins for one in readers], "times")
    return wrong


def sent_twice(store, account):
    """Texts that are in the store more than once."""
    car = os.path.join(os.path.dirname(store), "repo.car")
    with open(car, "rb") as file:
        texts = re.findall(rb"dtext[\x60-\x7b](?:[\x18-\x1b].)?(poster \d+ \d+)", file.read())
    return [f"{text.decode()} is there {count} times"
            for text, count in collections.Counter(texts).items() if count > 1]


def card_use(said):
    """How many sectors the card gave and took, by the last line that says so."""
    return [int(number) for number in re.search(
        r"card gave (\d+) sectors in \d+ reads, took (\d+) in", MEMORY.findall(said)[-1]).groups()]


def alone(trial):
    """Runs a trial in a process and a network of its own, and returns whether it went well. What
    one has started there keeps its ports until its process ends, and `tunnel` has another small
    internet than the others."""
    sys.stdout.flush()
    if child := os.fork():
        return os.waitpid(child, 0)[1] == 0
    run.shut_in()
    sys.exit(0 if trial() else 1)


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("trials", nargs="*", metavar="trial")
    parser.add_argument("--rounds", type=int, default=60, help="how often to kill, cut and fail")
    parser.add_argument("--power", choices=("full", "slower", "sleep"), default="full",
                        help="what `serve` has the chip do while it has nothing to do")
    given = parser.parse_args()
    known = {
        "files": lambda: files(given.rounds), "card": lambda: test_card.passes(solarpds()),
        "same": same, "rename": rename, "kill": lambda: kill(given.rounds),
        "cut": lambda: cut(given.rounds), "noise": lambda: cut(given.rounds, noise=True),
        "fail": lambda: fail(given.rounds), "posts": lambda: posts(given.rounds // 2),
        "live": live, "clock": clock, "damaged": damaged, "refused": refused, "full": full,
        "pulled": pulled, "face": lambda: face(given.rounds),
        "wifi": networks, "setup": setup, "tunnel": lambda: tunnel(given.rounds // 6),
        "first": lambda: first(given.rounds // 4), "serve": lambda: serve(given.power)}
    trials = given.trials or list(known)
    for trial in trials:
        if trial not in known:
            parser.error(f"there is no trial `{trial}`")
    prepare()
    if {"live", "clock", "first", "tunnel"} & set(trials):
        board = run.built_for()
        with run.for_tests():
            run.build(board, run.an_authority_more())
    bad = [trial for trial in trials if not alone(known[trial])]
    if bad:
        sys.exit(f"not all went well: {', '.join(bad)}")


if __name__ == "__main__":
    main()
