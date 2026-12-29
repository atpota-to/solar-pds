#!/usr/bin/env python3
"""Puts the firmware through its trials in the emulator, and compares with a computer.

    firmware/esp32-c5/trials.py [same] [rename] [kill] [cut] [noise] [fail] [serve]
                                [posts] [live] [--rounds N]

Needs `run.py setup` and `run.py build` first, and builds what it compares with itself.

    same    the store on the card: a repo comes in and goes out, an account is made and
            written in, all is read back. Every CID, signature and digest has to be the one
            that this computer comes to.
    rename  a file is renamed, onto another or not, open or not; deleted while it is open; made
            shorter. Each is cut off after its first sector, its second, and so on to the end.
            A name has to have what it had or what it was to have, and the file system to be
            whole, then and after the next start.
    kill    the emulator is killed at any moment while the firmware writes, over and over.
            What was said to be written has to be there, and nothing be damaged. All that
            the firmware had given to the card by then is on it, in order, so this is
            weaker than a cut of the power.
    cut     the same, with the card's last write cut off between two sectors, wherever in
            the writing that is. This is what a good card does when the power goes.
    noise   the same, and the sector that it was at is full of noise. A bad card can do this,
            and worse.
    fail    the card fails now and then while the firmware writes: often once, and sometimes
            more often in a row than it is asked again. The firmware has to go on.
    posts   somebody posts to the server over Wi-Fi, and the card is cut off meanwhile, as in
            `cut` and `noise`. Every post that was answered has to be in the store.
    live    the server as it would live, with a small internet of its own (`world.py`): it asks
            for the time, has a relay read it, and an account that was made on this computer
            writes, with an app password and through an app that signs in with OAuth. What it
            asks of others goes over TLS. For this a firmware is built that trusts the
            authority of the repository's tests as well.
    serve   the server over Wi-Fi, with writes closed. It and the Linux server get the same
            store and the same requests, and every answer has to be the same. Then many ask
            at once. Says how little memory was left.

Nothing here can reach the internet: see `run.py`.
"""

import argparse
import concurrent.futures
import contextlib
import glob
import html
import json
import os
import random
import re
import shutil
import signal
import socket
import sqlite3
import struct
import subprocess
import sys
import threading
import time
import urllib.parse
import zlib

import run

WORK = os.path.join(run.BUILD, "trials")
HOST = "x86_64-unknown-linux-gnu"
ON_A_COMPUTER = os.path.join(
    run.HERE, "app", "target", HOST, "release", "examples", "on_a_computer")
REPOCHECK = os.path.join(run.ROOT, "target", "release", "repocheck")
MEMORY = re.compile(r"^memory .*$", re.M)
FOUND = re.compile(r"^FOUND (\d+) (\S+)$", re.M)
# What the chip says when it falls over, and as what else starts it again after that. It says
# `rst:` once at each start.
FELL = re.compile(r"Guru Meditation|panicked at|abort\(\)|assert failed|stack overflow|^rst:.*", re.M)


def prepare():
    """Builds what the emulator is compared with, and makes the repo that comes in."""
    os.umask(0o077)
    shutil.rmtree(WORK, ignore_errors=True)
    os.makedirs(WORK)
    run.run(["cargo", f"+{run.rust()}", "build", "--quiet", "--release", "--locked", "--example",
             "on_a_computer", "--target", HOST, "--config", "unstable.build-std=[]"],
            cwd=os.path.join(run.HERE, "app"), env={**os.environ, "RUSTC_BOOTSTRAP": "1"})
    run.run(["cargo", "build", "--quiet", "--release", "--locked", "-p", "solarpds-repocheck"],
            cwd=run.ROOT)
    run.run([REPOCHECK, "--make", "2000", repo_car()], stdout=subprocess.DEVNULL)


def repo_car():
    return os.path.join(WORK, "repo.car")


def here(*words):
    """Runs the trials' program on this computer, and returns what it says."""
    return run.run([ON_A_COMPUTER, *words], stdout=subprocess.PIPE, text=True).stdout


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


def fell(said):
    """The lines that show that the firmware fell over, but not its first start."""
    found = FELL.findall(said)
    return found[1:] if found and found[0].startswith("rst:") else found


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

        head = sector(16)
        is_one, volume, count, *places = struct.unpack("<16s17I", head[:84])
        before = {}
        if is_one.rstrip(b"\0") == b"solarpds change" and 0 < count <= 15 \
                and volume == int.from_bytes(sector(0)[67:71], "little"):
            changes = [sector(17 + n) for n in range(count)]
            if zlib.crc32(b"".join(changes), zlib.crc32(head[:84])) \
                    == int.from_bytes(head[84:88], "little"):
                before = {place: sector(place) for place in places[:count]}
                for place, change in zip(places, changes):
                    sector(place, change)
        try:
            yield
        finally:
            for place, old in before.items():
                sector(place, old)


def tell(card, settings):
    """`run.tell`, on a card that may have been cut off while its folder was being written."""
    with finished(card):
        run.tell(card, settings)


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
    "new": ((NEW, b"", None), (NEW, b"", None)),
    "open": ((NEW, b"", None), (NEW, b"", None)),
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


def rename():
    def one(kind, sectors, noise):
        """Cuts this off after so many sectors. Says whether there were as many, and what is
        wrong."""
        name = f"{kind}, after {sectors} sectors" + (" and noise" if noise else "")
        card = os.path.join(WORK, f"rename-{kind}-{sectors}-{'noise' if noise else 'cut'}.img")
        run.make_card(card, {"job": "rename", "kind": kind, "noise": "yes" if noise else "",
                             "cut_from_first_write": sectors})
        said = emulate(card, 60, "CUT: ")
        cut_off = "CUT: " in said
        wrong = fell(said) + ([] if cut_off or "DONE: well" in said else ["it had no end"])
        with finished(card):
            found = tuple(text_of(card, name) for name in ("from", "to"))
            damage = check_card(card, stopped=cut_off)
        wrong += damage
        if cut_off:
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
                places = [(n, noise) for n in range(sectors, sectors + 8) for noise in (0, 1)]
                some = list(pool.map(lambda place, kind=kind: one(kind, *place), places))
                sectors += 8
                more = all(cut_off for cut_off, _ in some)
                count += sum(cut_off for cut_off, _ in some)
                wrong += [line for _, lines in some for line in lines]
    print(f"rename: cut off at {count} places, in {time.monotonic() - begun:.0f} s: "
          f"{len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    return not wrong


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
        os.rename(os.path.join(blobs, name), os.path.join(blobs, name.replace("\uf03a", ":")))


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

    def __init__(self, name, expected):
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

    def run(self, settings, seconds, cut=False):
        """Starts the firmware and reads what it says until it says `CUT`, if it is to be cut
        off, or, this many seconds after its first write, is killed. It is never asked to
        stop."""
        tell(self.card, {"job": "write", **settings})
        process = subprocess.Popen(run.emulator(self.card, "--timeout", "300s"),
                                   stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                   text=True, errors="replace")
        killer = threading.Timer(seconds, process.kill)
        wrong, begun, starts, was_cut = [], self.last, 0, False
        for line in process.stdout:
            if not line.endswith("\n"):
                break
            starts += line.startswith("rst:")
            if line.startswith("FOUND "):
                wrong += self.compare(int(line.split()[1]), line.split()[2])
                self.last = int(line.split()[1])
            elif line.startswith("WROTE "):
                self.last = int(line.split()[1])
                if not killer.ident:
                    killer.start()
                if self.expected[self.last] != line.split()[2]:
                    wrong.append(f"step {self.last} came to another commit")
            elif line.startswith("FAILED "):
                self.failures += 1
                if "fail_one_in" not in settings:
                    wrong.append(line.strip())
            elif line.startswith("DONE: ") or starts > 1 or (FELL.search(line) and starts < 1):
                wrong.append(line.strip())
                break
            elif line.startswith("CUT: "):
                was_cut = True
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
        process.wait()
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


def many(name, rounds, one):
    """Has some writers do `one` round after round, and says how it went."""
    expected = steps(4000)
    at_once = max(1, (os.cpu_count() or 2) - 1)
    begun = time.monotonic()

    def work(number):
        writer = Writer(f"{name}-{number}", expected)
        results = []
        for _ in range(number, rounds, at_once):
            wrong, wrote = one(writer)
            damage, more = writer.look()
            results.append((wrote, damage, wrong + more))
            if damage or wrong or more:
                os.rename(writer.card, f"{writer.card}.{len(results)}.wrong")
                writer.start_again()
        return results, writer.failures

    with concurrent.futures.ThreadPoolExecutor(at_once) as pool:
        parts = list(pool.map(work, range(at_once)))
    results = [one for some, _ in parts for one in some]
    wrote, failures = sum(wrote for wrote, _, _ in results), sum(some for _, some in parts)
    print(f"{name}: {len(results)} times, with {wrote} steps written"
          + (f" and {failures} that failed first" if failures else "") + f", in {time.monotonic() - begun:.0f} s: the store was wrong "
          f"{sum(bool(wrong) for _, _, wrong in results)} times, the file system "
          f"{sum(bool(damage) for _, damage, _ in results)} times")
    for _, damage, wrong in results:
        if damage or wrong:
            print("   ", "; ".join(wrong) or "the store is whole", "|", "; ".join(damage)[:300])
    if not wrote:
        print("    nothing was written at all")
    return bool(wrote) and all(not damage and not wrong for _, damage, wrong in results)


def kill(rounds):
    # Counted from its first write, so that the moment falls anywhere among them.
    return many("kill", rounds, lambda writer: writer.run({}, writer.random.uniform(0, 1.0)))


def cut(rounds, noise=False):
    def one(writer):
        # One in five as it starts, when the files are opened or made and an earlier cut is
        # put right, and the others anywhere in some 25 steps.
        if writer.random.random() < 0.2:
            settings = {"cut_from_start": writer.random.randint(1, 60)}
        else:
            settings = {"cut_from_first_write": writer.random.randint(1, 5000)}
        return writer.run({**settings, "noise": "yes" if noise else ""}, 60, cut=True)

    return many("noise" if noise else "cut", rounds, one)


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

    def __init__(self, port):
        self.socket = socket.create_connection(("127.0.0.1", port), timeout=60)
        self.file = self.socket.makefile("rb")

    def ask(self, path, *lines, method="GET", body=b"", kind=None):
        """Sends a request, and returns the answer's status, its headers and its body."""
        head = [f"{method} {path} HTTP/1.1", f"Host: {HOSTNAME}", *lines]
        if body:
            head += [f"Content-Type: {kind or 'application/json'}", f"Content-Length: {len(body)}"]
        self.socket.sendall("\r\n".join([*head, "", ""]).encode() + body)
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
        return status, headers, self.file.read(int(headers.get("content-length", 0)))

    def subscribe(self, cursor):
        """Becomes a reader of the firehose, from now on if there is no cursor."""
        after = "" if cursor is None else f"?cursor={cursor}"
        status, _, _ = self.ask(
            f"/xrpc/com.atproto.sync.subscribeRepos{after}", "Connection: Upgrade",
            "Upgrade: websocket", "Sec-WebSocket-Version: 13",
            "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==")
        if status != 101:
            sys.exit(f"serve: the firehose answered {status}")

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


def put_on(card, folder):
    """Copies the store to a card, with the names as `files.c` has them."""
    copy = folder + "-names"
    shutil.copytree(folder, copy)
    blobs = os.path.join(copy, "solar.db.blobs")
    for name in os.listdir(blobs) if os.path.isdir(blobs) else []:
        os.rename(os.path.join(blobs, name), os.path.join(blobs, name.replace(":", "\uf03a")))
    run.run(["mcopy", "-s", "-i", card, *(os.path.join(copy, name) for name in os.listdir(copy)),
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
    linux.close()
    return asked


class Served:
    """A server that was started here, stopped at the end."""

    def __init__(self, command, begun, log):
        with open(log, "wb") as to:
            self.process = subprocess.Popen(command, stdout=to, stderr=subprocess.STDOUT)
        self.log = log
        until = time.monotonic() + 60
        while begun not in self.said():
            if self.process.poll() is not None or "DONE: " in self.said() or time.monotonic() > until:
                self.process.kill()
                sys.exit(f"serve: it did not start:\n{self.said()[-3000:]}")
            time.sleep(0.1)

    def said(self):
        with open(self.log, encoding="utf-8", errors="replace") as file:
            return file.read()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.process.kill()
        self.process.wait()


def serve():
    run.run(["cargo", "build", "--release", "--locked", "-p", "solarpds"], cwd=run.ROOT)
    folder = os.path.join(WORK, "served")
    a_store(folder)
    card = os.path.join(WORK, "serve.img")
    run.make_card(card, {"job": "serve", "hostname": HOSTNAME, "ssid": run.SSID, "watch": "yes",
                         "password": run.PASSWORD, "time": int(time.time()), "writes": "closed"})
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
        return int(re.search(r"chip free (\d+)", MEMORY.findall(board.said())[-1])[1])

    def some():
        for _ in range(200):
            connection = Connection(chip)
            connection.ask("/xrpc/com.atproto.server.describeServer", "Connection: close")
            connection.close()

    some()  # the network stack remembers the last few dozen for two minutes
    before = free()
    some()
    after = free()
    print(f"serve: 200 connections one after another took {before - after} bytes on the chip "
          "that did not come back;", *lows(board.said()))
    return before - after < 200 * 8


def solarpds():
    return os.path.join(run.ROOT, "target", "release", "solarpds")


def command(*words):
    """Runs `solarpds` on this computer, and returns what it says."""
    return run.run([solarpds(), *words], stdout=subprocess.PIPE, text=True).stdout


class Account:
    """An account made on this computer, as whoever has a board would."""

    def __init__(self, store, directory=None):
        self.handle = "alice.example.com"
        if directory:
            made = command("create-account", store, "--handle", self.handle, "--hostname",
                           HOSTNAME, "--plc", directory, "--any-handle")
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
    run.run(["cargo", "build", "--quiet", "--release", "--locked", "-p", "solarpds"], cwd=run.ROOT)
    at_once = max(1, (os.cpu_count() or 2) - 1)
    begun = time.monotonic()

    def work(number):
        chance, results = random.Random(f"posts-{number}"), []
        folder, card = (os.path.join(WORK, f"posts-{number}{end}") for end in ("", ".img"))
        os.mkdir(folder)
        account = Account(os.path.join(folder, "solar.db"))
        run.make_card(card, {})
        put_on(card, folder)
        made, blobs, port, count = [], [], 18080 + number, 0
        for turn in range(number, rounds, at_once):
            tell(card, {
                "job": "serve", "hostname": HOSTNAME, "ssid": run.SSID, "password": run.PASSWORD,
                # The emulator can be ahead of the clock here, and what is written is dated.
                "time": int(time.time()) + 600 * turn, "noise": "yes" if turn % 2 else "",
                "cut_from_serving": chance.randint(1, 3000)})
            log, wrong, before = os.path.join(WORK, f"posts-{number}.log"), [], len(made)
            with Served(run.emulator(card, net=f"user,hostfwd=tcp:127.0.0.1:{port}-:80"),
                        "SERVING: ", log) as board:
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
            wrong += fell(said) + re.findall("^DONE: .*", said, re.M)
            if "CUT: " not in said:
                wrong.append("it was not cut off")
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
    for _, damage, wrong in results:
        if damage or wrong:
            print("   ", "; ".join(wrong)[:600], "|", "; ".join(damage)[:300])
    return bool(sum(count for count, _, _ in results)) \
        and not any(damage or wrong for _, damage, wrong in results)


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


def live():
    sys.path += glob.glob(os.path.join(run.VENV, "lib", "python*", "site-packages"))
    from world import APPVIEW, TIMELINE, World
    folder, card = os.path.join(WORK, "live"), os.path.join(WORK, "live.img")
    world = World("atproto repo:app.bsky.feed.post blob:image/* "
                  f"rpc:app.bsky.feed.getTimeline?aud={APPVIEW}#bsky_appview")
    a_store(folder)
    account = Account(os.path.join(folder, "solar.db"), world.directory)
    with contextlib.closing(sqlite3.connect(os.path.join(folder, "solar.db"))) as database:
        old = sum(b"#commit" in frame[:40] for frame, in database.execute("SELECT frame FROM event"))
    run.make_card(card, {
        "job": "serve", "hostname": HOSTNAME, "ssid": run.SSID, "password": run.PASSWORD,
        "time_server": "time.example.com", "plc": "https://plc.example.com",
        "relays": "relay.example.com", "watch": "yes",
        "services": f"{APPVIEW}#bsky_appview=https://appview.example.com"})
    put_on(card, folder)
    port, origin = 18090, f"https://{HOSTNAME}"
    with run.for_tests():
        firmware = run.emulator(
            card, net=f"user,dns=127.0.0.1,hostfwd=tcp:127.0.0.1:{port}-:80")
    made, blobs, wrong = [], [], []
    with Served(firmware, "SERVING: ", os.path.join(WORK, "live.log")) as board:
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

        # All at once.
        def busy(number):
            some = Session(Connection(port), account)
            some.tokens = session.tokens
            for n in range(6):
                if number < 3:
                    made.append(some.create(text=f"at once, {number}, {n}"))
                elif number < 5:
                    some.get("app.bsky.feed.getTimeline")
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
        print("live: after posts, timelines and exports at once:", *lows(board.said()))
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
    return not wrong


def card_use(said):
    """How many sectors the card gave and took, by the last line that says so."""
    return [int(number) for number in re.search(
        r"card gave (\d+) sectors in \d+ reads, took (\d+) in", MEMORY.findall(said)[-1]).groups()]


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("trials", nargs="*", metavar="trial")
    parser.add_argument("--rounds", type=int, default=60, help="how often to kill, cut and fail")
    given = parser.parse_args()
    known = {"same": same, "rename": rename, "kill": lambda: kill(given.rounds),
             "cut": lambda: cut(given.rounds), "noise": lambda: cut(given.rounds, noise=True),
             "fail": lambda: fail(given.rounds), "posts": lambda: posts(given.rounds // 2),
             "live": live, "serve": serve}
    trials = given.trials or list(known)
    for trial in trials:
        if trial not in known:
            parser.error(f"there is no trial `{trial}`")
    prepare()
    if "live" in trials:
        board = run.built_for()
        with run.for_tests():
            run.build(board, run.an_authority_more())
    run.shut_in()
    if not all([known[trial]() for trial in trials]):
        sys.exit("not all went well")


if __name__ == "__main__":
    main()
