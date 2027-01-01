#!/usr/bin/env python3
"""Prepares a card for the board, and brings back what is on it.

    card.py put STORE CARD              moves a store from this computer to the card
    card.py take CARD STORE             moves it back from the card to this computer
    card.py copy CARD FOLDER            makes a copy of it, and leaves it where it is
    card.py set CARD [NAME=VALUE ...]   changes the settings on the card, or shows them

CARD is the folder where the card is mounted. STORE is the store's file, as every command of
`solarpds` takes it. The board has no command line, so what `solarpds` does with a store is
done on a computer: take it, run the command, put it back.

Unplug the board only to take the card out, and once its log says that writes are open, or
WRITES STAY CLOSED. If the power went at another moment, start it once more before.

A store may only be in use in one place. Two that both go on writing are two histories of
the same accounts, and others would believe neither. So `put` and `take` leave nothing that
could be started by mistake: what was in the old place is kept there under another name. On
the computer that is asleep, so `solarpds` writes nothing in it. A board asks nobody, and
writes in whatever store is on its card. So such a copy may go on a card only if the store
that it was made of is never used again.

A card can also have the board make an account, with the setting `new_account`. `put` and `take`
take that line out, so that an account that there is never leads to a second one.

`set` asks for a value that is left out, and does not show what is typed for a password or for
the tunnel's key. An empty value takes the setting away.

What is on the card can be read by whoever has it: the accounts' keys, the names and passwords
of the Wi-Fi networks, and the tunnel's key. The same goes for every copy.

Needs nothing but Python 3.9 with SQLite 3.37 or later in it. It has been tried on Linux only.
"""

import argparse
import base64
import contextlib
import errno
import getpass
import hashlib
import os
import re
import shutil
import sqlite3
import sys
import tempfile
import time

NAME = "solar.db"  # on the card
TAKEN = "taken"  # the folder there for what `take` has taken
SETTINGS = "solarpds.txt"
KEYS = "account-keys.txt"  # what the board writes of an account that it has made
ASKS = "new_account"  # the setting that has it make one
LARGEST = 2**31 - 1  # what the firmware can have in one file
# A folder has room for 65,536 entries on FAT, and the name of a blob takes six.
MOST_BLOBS = 10_900
SECTOR = 512  # what a card reads or does not read as a whole
PART = 1 << 20  # how much is copied at once
MOST_UNREAD = 2_000  # with more places in one file that cannot be read, the card is gone or broken
# What `main/files.c` puts in place of what FAT has no room for in a name.
SPECIAL = {character: chr(0xF000 + ord(character)) for character in '"*:<>?|\\'}

# What is worth setting, and what is said of it in a new file.
KNOWN = {
    "job": "what the board does: serve",
    "ssid": "the Wi-Fi network",
    "password": "and its password",
    "hostname": "the server's public name, without https://",
    ASKS: "the handle of an account that the board makes by itself, if the card never had a store",
    "relays": "relays to ask to read this server, with spaces between",
    "power": "while there is nothing to do: full, slower or sleep. Neither of the last two has been "
             "tried on a board",
    "screen": "the T-Dongle's screen: short, which is lit for a while when there is something to see, "
              "on or off; short if this is empty",
    "turned": "yes has the screen the other way up, for a USB port on the other side of the computer",
    "led": "its coloured LED: off, or on for a post, which it is if this is empty",
    "time_server": "who is asked for the time; pool.ntp.org if this is empty",
    "tunnel_key": "the secret that the board and its own tunnel share, the same as TUNNEL_KEY there, "
                  "32 signs or more. With it the board dials out, and no router has to let anything in",
    "tunnel": "the name that the board dials; `hostname` if this is empty",
    "home": "yes has a board with a tunnel serve the network that it is in as well, over plain HTTP",
    "trust_clock": "yes opens writes although something in the store is dated later than now",
}
# The same for more networks, in the order that the board tries them in (`app/src/which.rs`).
MORE = ("2", "3", "4", "5")
for which in MORE:
    KNOWN[f"ssid{which}"] = "another Wi-Fi network, for when those before it are not there"
    KNOWN[f"password{which}"] = "and its password"


def is_secret(name):
    """Whether what this setting says is not to be seen on a screen."""
    return name.startswith("password") or name == "tunnel_key"


def stop(why):
    sys.exit(f"card.py: {why}")


def to_card(name):
    return "".join(SPECIAL.get(character, character) for character in name)


def from_card(name):
    back = {there: here for here, there in SPECIAL.items()}
    return "".join(back.get(character, character) for character in name)


def card_of(path, anywhere, mounts=None):
    """The folder of a card, if it is one: a card that is not mounted is an empty folder on this
    computer. `mounts` is what Linux says is mounted, for a test."""
    path = os.path.realpath(path)
    if not os.path.isdir(path):
        stop(f"{path} is not a folder")
    if anywhere:
        return path
    if mounts is None and os.path.exists("/proc/self/mountinfo"):
        with open("/proc/self/mountinfo", encoding="utf-8", errors="replace") as file:
            mounts = file.read()
    if mounts is None:
        if not os.path.ismount(path):
            stop(f"nothing is mounted at {path}. `--folder` takes it for a card all the same")
        return path
    found = None
    for line in mounts.splitlines():
        before, _, after = line.partition(" - ")
        at = re.sub(r"\\(\d{3})", lambda octal: chr(int(octal[1], 8)), before.split(" ")[4])
        if at == path:
            found = after.split(" ")  # the last one is on top
    if not found:
        stop(f"nothing is mounted at {path}. `--folder` takes it for a card all the same")
    kind, options = found[0], found[-1].split(",")
    if kind in ("exfat", "ntfs", "ntfs3", "ext4"):
        stop(f"the card has {kind} on it, and the board reads FAT32 only")
    if kind == "vfat" and not {"utf8", "iocharset=utf8"} & set(options):
        stop("this card is mounted so that some of the names on it cannot be read. Mount it with "
             "the option utf8: sudo mount -o utf8,uid=$(id -u),umask=077 /dev/… " + path)
    return path


def digest_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        while some := file.read(1 << 20):
            digest.update(some)
    return digest.digest()


class Damaged(SystemExit):
    """A store in which something is wrong."""


class Copies:
    """Files that are copied, and looked at again once all of them are written."""

    def __init__(self):
        self.done = []
        self.held = []

    def file(self, here, there, hold=False):
        """Copies one. With `hold` what is read stays open until `close`: to close a store's file
        would let go of the locks that SQLite has on it.

        What cannot be read is zeros in the copy. All the rest is copied, and then this raises
        `Damaged`."""
        if os.path.getsize(here) > LARGEST:
            stop(f"{here} is larger than the 2 GB that the board can have in one file")
        digest, unread = hashlib.sha256(), []
        source = open(here, "rb", buffering=0)
        self.held.append(source)
        with open(there, "xb") as to:
            while some := self.some(source, unread):
                digest.update(some)
                to.write(some)
            to.flush()
            os.fsync(to.fileno())
            if hasattr(os, "posix_fadvise"):
                # So that it is read from the card and not from memory, below.
                os.posix_fadvise(to.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)
        if not hold:
            self.held.pop().close()
        self.done.append((there, digest.digest()))
        if unread:
            raise Damaged(f"card.py: {here} cannot be read in {len(unread)} places of {SECTOR} bytes, the "
                          f"first at {unread[0]}")

    @staticmethod
    def some(source, unread):
        """The next bytes of a file. A sector that cannot be read is zeros, and noted."""
        at = source.tell()
        try:
            # After one that could not be read, a sector at a time to the end of that part.
            return source.read(SECTOR if unread and at - unread[-1] < PART else PART)
        except OSError:
            pass
        source.seek(at)
        try:
            return source.read(SECTOR - at % SECTOR)
        except OSError:
            if len(unread) == MOST_UNREAD:
                raise  # the card may not be there any more
        unread.append(at)
        zeros = bytes(max(0, min(SECTOR - at % SECTOR, os.fstat(source.fileno()).st_size - at)))
        source.seek(at + len(zeros))
        return zeros

    def blobs(self, here, there, named, go_on=False):
        """Copies a folder of blobs, with a folder for each account in it. With `go_on` one that
        cannot be read stops nothing, since `missing` names it."""
        os.mkdir(there, 0o700)
        for account in sorted(os.listdir(here)):
            folder = os.path.join(here, account)
            if not os.path.isdir(folder) or account.startswith("."):
                continue
            if not re.match(f"did:|{to_card('did:')}|did-[0-9a-f]{{64}}$", named(account)):
                stop(f"{folder} is not named after an account. If it has a `?` or an odd letter in "
                     "its name, the card has to be mounted with the option utf8")
            blobs = sorted(name for name in os.listdir(folder) if not name.startswith("."))
            if len(blobs) > MOST_BLOBS:
                stop(f"{account} has {len(blobs)} images and videos here, and a card has room for "
                     f"{MOST_BLOBS} of one account")
            os.mkdir(os.path.join(there, named(account)), 0o700)
            for blob in blobs:
                try:
                    self.file(os.path.join(folder, blob),
                              os.path.join(there, named(account), named(blob)))
                except Damaged:
                    if not go_on:
                        raise

    def look(self):
        for path, digest in self.done:
            if digest_of(path) != digest:
                stop(f"{path} does not read as it was written: the card may be broken")

    def close(self):
        while self.held:
            self.held.pop().close()


@contextlib.contextmanager
def alone(store):
    """Opens a store that nobody else may have open meanwhile, and puts all of it in its one file.
    Stops if something is wrong with it."""
    if sqlite3.sqlite_version_info < (3, 37):
        stop(f"the SQLite in this Python is {sqlite3.sqlite_version}, and 3.37 or later is needed")
    try:
        with contextlib.closing(sqlite3.connect(store, timeout=0, isolation_level=None)) as database:
            database.execute("PRAGMA locking_mode = EXCLUSIVE")
            database.execute("BEGIN EXCLUSIVE")
            database.execute("COMMIT")
            found = database.execute("PRAGMA integrity_check").fetchone()[0]
            if found != "ok":
                raise Damaged(f"card.py: {store} is damaged: {found}")
            flush(database)
            yield database
    except sqlite3.OperationalError as error:
        if "locked" in str(error):
            stop(f"{store} is in use: stop the server first, and whatever starts it again")
        stop(f"{store}: {error}")
    except sqlite3.DatabaseError as error:
        raise Damaged(f"card.py: {store} is not a store, or is damaged: {error}") from None


def flush(database):
    if database.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()[0]:
        raise sqlite3.OperationalError("the database is locked")


def is_asleep(database):
    return database.execute("SELECT count(*) FROM power WHERE state = 'asleep'").fetchone()[0] > 0


def put_to_sleep(database):
    """What `solarpds wind-down` leaves: nobody can write in a copy before `solarpds wake`."""
    now = time.time_ns() // 1000
    database.execute(
        "INSERT INTO power (id, state, since, boot) VALUES (1, 'asleep', ?1, NULL) ON CONFLICT (id) "
        "DO UPDATE SET state = 'asleep', retry_after = NULL, since = ?1, boot = NULL", (now,))
    flush(database)


def missing(database, store):
    """Names the blobs that are not there or are not what the store says. They can be had again,
    which the rest cannot, so nothing stops for them."""
    lost = 0
    for did, cid in database.execute(
            "SELECT did, cid FROM blob JOIN account ON account.id = blob.account"):
        # A CID of a file: four bytes that say what it is, and its SHA-256.
        name = "b" + base64.b32encode(cid).decode().lower().rstrip("=")
        folder = did if len(did) <= 200 else "did-" + hashlib.sha256(did.encode()).hexdigest()
        path = os.path.join(store + ".blobs", folder, name)
        if not os.path.isfile(path) or digest_of(path) != cid[4:]:
            print(f"note: an image or video of {did} is not there, or is damaged: {name}")
            lost += 1
    return lost


def synced(*folders):
    """Waits until this computer has written all it has been given. What goes wrong with that is
    only said of single folders, so it is asked of those in which something got a new name."""
    if hasattr(os, "sync"):
        os.sync()
    for folder in folders:
        there = os.open(folder, os.O_RDONLY)
        try:
            os.fsync(there)
        finally:
            os.close(there)


def move(names, here, there):
    """Moves what there is of these from one folder to another: all, or none if it stops."""
    try:
        for name in names:
            if os.path.exists(os.path.join(here, name)):
                os.rename(os.path.join(here, name), os.path.join(there, name))
    except BaseException:
        for name in names:
            if os.path.exists(os.path.join(there, name)) and not os.path.exists(os.path.join(here, name)):
                os.rename(os.path.join(there, name), os.path.join(here, name))
        raise


def room_for(store, card):
    """Stops if the card has no room for the store and what is beside it."""
    unit, needed = 65_536, 0  # the most that FAT32 gives to a file of one byte
    for path in [store, *(os.path.join(folder, name) for folder, _, names in os.walk(store + ".blobs")
                          for name in names)]:
        needed += -(-os.path.getsize(path) // unit) * unit
    free = shutil.disk_usage(card).free
    if needed > free:
        taken = (f". What was taken from it before is still there, in the folder `{TAKEN}`: once you "
                 "are sure that this store has all of that, delete the folder"
                 if os.path.exists(os.path.join(card, TAKEN)) else "")
        stop(f"the card has {free >> 20} MB free, and the store needs {needed >> 20}{taken}")


def remove(path):
    if os.path.isdir(path):
        shutil.rmtree(path)
    elif os.path.exists(path):
        os.remove(path)


def clear_away(there):
    """Takes away what was copied to a card for nothing. The store is still where it was."""
    parts = [there + end for end in (".new", ".blobs.new")]
    for part in parts:
        with contextlib.suppress(OSError):
            remove(part)
    if any(os.path.lexists(part) for part in parts):
        print(f"card.py: what was copied is still on the card, with the accounts' keys in it: {parts[0]}. "
              "The next `put` clears it away", file=sys.stderr)


def in_place_of(path, text):
    """Puts this in the place of a file, which is all of the old one or all of the new one if the card
    is taken out meanwhile."""
    try:
        with open(path + ".new", "wb") as file:
            file.write(text)
            file.flush()
            os.fsync(file.fileno())
        os.replace(path + ".new", path)
    except OSError:
        with contextlib.suppress(OSError):
            os.remove(path + ".new")
        raise


def ask_no_more(card, what):
    """Takes the line out of the settings that has the board make an account, and leaves a comment there
    which says for whom that was and `what` has come between. All else in the file stays as it is.
    Returns what there is to say."""
    path, handles = os.path.join(card, SETTINGS), []
    if not os.path.exists(path):
        return ""
    with open(path, "rb") as file:
        lines = file.read().splitlines(keepends=True)
    for at, line in enumerate(lines):
        mark = b"\xef\xbb\xbf" if at == 0 and line.startswith(b"\xef\xbb\xbf") else b""
        name, equals, value = line[len(mark):].partition(b"=")
        if equals and name.strip() == ASKS.encode():
            handles.append(value.strip().decode(errors="replace"))
            end = line[len(line.rstrip(b"\r\n")):]
            lines[at] = mark + f"# `{ASKS}` was here, for {handles[-1]}, until a store {what}.".encode() + end
    if not handles:
        return ""
    in_place_of(path, b"".join(lines))
    synced(card)
    return (f"\nnote: the settings asked the board to make the account {handles[-1]}, and do not any more. "
            "To ask again is for a card that never had a store")


def keys_on(card):
    """What there is to say if the keys that the board writes down are still on the card."""
    path = os.path.join(card, KEYS)
    if not os.path.isfile(path) or not os.path.getsize(path):
        return ""
    return (f"\nnote: {KEYS} is on the card, with the recovery key of an account. Copy it to a place that "
            "only you can open, delete it from the card, and empty the Trash while the card is still in")


def trace(card):
    """What says that the card had a store before, if anything does: `trace` in `app/src/first.rs`."""
    for name in os.listdir(card):
        low = name.lower()
        if low.startswith(NAME) or low == TAKEN or low == KEYS and keys_on(card):
            return name
    return None


def put(store, card, anywhere=False):
    """Moves a store to a card. Returns what there is to say."""
    card, store = card_of(card, anywhere), os.path.abspath(store)
    there = os.path.join(card, NAME)
    if not os.path.isfile(store):
        stop(f"there is no {store}")
    for path in (store, store + ".blobs"):
        if os.path.islink(path):
            # The images are beside the name that a store is opened by, so to go by where the
            # link leads would leave them out.
            stop(f"{path} is a link. Put the store and its images in one place first, without one")
        if os.path.ismount(path):
            stop(f"something is mounted at {path}, so it cannot be moved aside. Copy what is in it to "
                 "a folder of that name first")
    if os.path.commonpath([os.path.realpath(store), card]) == card:
        stop(f"{store} is on the card itself. Copy it to this computer first, with what is beside it")
    if os.path.exists(there):
        stop("there is a store on the card already, which may be newer: take that first")
    copies, begun, moved = Copies(), False, False
    try:
        with alone(store) as database:
            missing(database, store)
            begun = True
            # What a `put` left that did not get to its end.
            for end in (".new", ".blobs.new"):
                remove(there + end)
            room_for(store, card)
            if os.path.isdir(store + ".blobs"):
                copies.blobs(store + ".blobs", there + ".blobs.new", to_card)
            copies.file(store, there + ".new", hold=True)
            copies.look()
            asked = ask_no_more(card, "was put on this card")
            home, name = os.path.split(store)
            kept = tempfile.mkdtemp(
                prefix=f"{name}-put-on-a-card-{time.strftime('%Y-%m-%d')}-", dir=home)
            slept = is_asleep(database)
            try:
                put_to_sleep(database)
                # From here on it is in one place or in none, and never in two.
                move([name + end for end in ("", "-wal", "-shm", ".blobs")], home, kept)
                moved = True
            except BaseException:
                with contextlib.suppress(OSError):
                    os.rmdir(kept)
                print("card.py: the store could not be put aside, and there is none on the card. "
                      + (f"Some of it is in {kept}: move that back to {home}. " if os.path.exists(kept)
                         else f"It is where it was, {store}. ")
                      + f"It is asleep, and `solarpds wake {store}` has it take writes again",
                      file=sys.stderr)
                raise
            try:
                synced(kept, home)
                # What the last `take` left, now that all of the new one is there.
                for end in ("-wal", "-shm", ".blobs"):
                    remove(there + end)
                remove(os.path.join(card, TAKEN))
                if os.path.isdir(there + ".blobs.new"):
                    os.rename(there + ".blobs.new", there + ".blobs")
                os.rename(there + ".new", there)
                synced(card)
            except BaseException:
                print(f"card.py: this did not get to its end. All of the store is in {kept}, asleep. Take "
                      f"the card out, put it back in and look at it. If it has no `{NAME}`, this does the "
                      f"rest: card.py put {os.path.join(kept, name)} {card}", file=sys.stderr)
                raise
    finally:
        copies.close()
        if begun and not moved:
            clear_away(there)
    said = (f"the store is on the card. What it was here is in {kept}: a copy, asleep, which is not "
            "to be used while the board has the store")
    if slept:
        said += ("\nnote: this store was asleep. The board will write in it all the same, so if it is a "
                 "copy of one that is still in use, do not start the board with this card")
    if not os.path.exists(os.path.join(card, SETTINGS)):
        said += "\nthe card has no settings yet: card.py set"
    return said + asked + keys_on(card)


def store_on(card):
    """The store on a card, which has to be there."""
    there = os.path.join(card, NAME)
    if not os.path.isfile(there):
        if os.path.isfile(there + ".new"):
            stop("the last `put` did not get to its end, so there is no store on the card. It is on the "
                 "computer it came from, whole, in a folder with `put-on-a-card` in its name")
        if os.path.isfile(os.path.join(card, TAKEN, NAME)):
            stop("the store was taken from the card before. The card still has what it was then, in "
                 f"the folder `{TAKEN}`: whoever has lost the one that was taken can use that")
        stop("there is no store on the card")
    return there


def bring(there, folder, name):
    """Copies the card's store into a folder. If this raises `Damaged`, what the card did give is
    there."""
    here, copies, damaged = os.path.join(folder, name), Copies(), None
    try:
        for end in ("", "-wal"):
            if os.path.exists(there + end):
                try:
                    copies.file(there + end, here + end)
                except Damaged as error:
                    damaged = damaged or error
        if os.path.isdir(there + ".blobs"):
            copies.blobs(there + ".blobs", here + ".blobs", from_card, go_on=True)
    finally:
        copies.close()
    for path, _, files in os.walk(folder):
        for file in files:
            os.chmod(os.path.join(path, file), 0o600)
    if damaged:
        raise damaged
    return here


def is_empty(folder):
    """Whether it is known that nothing is in it."""
    try:
        return not os.listdir(folder)
    except OSError:
        return False


def take(card, store, anywhere=False):
    """Moves the store from a card to this computer. Returns what there is to say."""
    card, store = card_of(card, anywhere), os.path.abspath(store)
    for end in ("", "-wal", "-shm", ".blobs"):
        if os.path.lexists(store + end):
            stop(f"there is a {store + end} here already")
    there, taken = store_on(card), os.path.join(card, TAKEN)
    try:
        # Now, and not once all is copied: a card that is full or worn out can refuse it.
        remove(taken)
        os.mkdir(taken)
    except OSError as error:
        stop(f"the card takes no writes, so the store cannot leave it: {error}. `copy` makes a copy of "
             "it. Use the card no more if you go on with that")
    home, name = os.path.split(store)
    try:
        folder, whole = tempfile.mkdtemp(prefix=name + "-from-a-card-", dir=home), False
        try:
            here = bring(there, folder, name)
            with alone(here) as database:
                missing(database, here)
            synced(folder)
            whole = True
            asked = ask_no_more(card, "was taken from this card")
            # As in `put`: in one place or in none.
            move([NAME + end for end in ("", "-wal", ".blobs")], card, taken)
        except BaseException as error:
            if whole and not is_empty(taken):
                print("card.py: the card failed while the store on it was put aside, so it may have that "
                      f"in two parts. All of the store is in {folder}. Go on with that, and use the card "
                      "no more", file=sys.stderr)
                raise
            if whole and isinstance(error, OSError):
                # The card may not give all of it once more. This is said first, since what comes
                # after it can fail as well.
                print("card.py: the card gave the store, and then did not let it be put aside. So it is "
                      f"on the card still, and all of it is in {folder} as well. Only one of the two may "
                      "ever be used. The card may be worn out: go on with the one here, and use the card "
                      "no more", file=sys.stderr)
                with contextlib.closing(sqlite3.connect(here, isolation_level=None)) as database:
                    put_to_sleep(database)
                stop(f"{error}. The one here is asleep, and `solarpds wake {here}` has it take writes")
            shutil.rmtree(folder, ignore_errors=True)
            if whole and os.path.exists(here):
                print(f"card.py: the store is still on the card, and a copy of it is in {folder}, which "
                      "could not be deleted. Delete it: only one of the two may ever be used",
                      file=sys.stderr)
            if isinstance(error, Damaged):
                stop(f"{there} is damaged, and is still on the card. `copy` brings what there is of it "
                     "to this computer. If the power went while the board was writing, start the board "
                     "with this card once more after that, since it can put right what a cut leaves, and "
                     f"try this again. What is wrong: {error}")
            raise
    except BaseException:
        with contextlib.suppress(OSError):
            os.rmdir(taken)
        raise
    try:
        synced(card, taken)
        move(os.listdir(folder), folder, home)
        os.rmdir(folder)
        synced(home)
    except BaseException:
        print("card.py: this did not get to its end. All of the store is in "
              f"{folder if os.path.exists(folder) else home}. Take the card out, put it back in and look at "
              f"it. If it still has `{NAME}`, delete one of the two before you use the other",
              file=sys.stderr)
        raise
    return (f"the store is {store}. The card still has all of it, keys too, in the folder `{TAKEN}`, "
            "until the next `put`" + asked + keys_on(card))


@contextlib.contextmanager
def as_it_was(store):
    """If a store turns out to be damaged within this, it is put back as it was before. SQLite puts
    the log into the store as it closes it, and deletes the log, and whoever wants to save what
    there is needs both."""
    names = [store, store + "-wal"]
    aside = tempfile.mkdtemp(dir=os.path.dirname(store))
    try:
        if os.path.exists(names[1]) and os.path.getsize(names[1]):
            for name in names:
                shutil.copy2(name, aside)
        yield
    except Damaged:
        for name in os.listdir(aside):
            os.replace(os.path.join(aside, name), os.path.join(os.path.dirname(store), name))
        remove(store + "-shm")
        raise
    finally:
        shutil.rmtree(aside, ignore_errors=True)


def copy(card, folder, anywhere=False):
    """Makes a copy of the card's store. Returns what there is to say."""
    card, folder = card_of(card, anywhere), os.path.abspath(folder)
    if os.path.lexists(folder):
        stop(f"there is a {folder} already")
    part = tempfile.mkdtemp(prefix=os.path.basename(folder) + "-not-whole-",
                            dir=os.path.dirname(folder))
    try:
        here = bring(store_on(card), part, NAME)
        with as_it_was(here), alone(here) as database:
            missing(database, here)
            put_to_sleep(database)
        synced(part)
        os.rename(part, folder)
        synced(os.path.dirname(folder))
    except Damaged as error:
        # The card may not give it a second time.
        stop(f"the store on the card is damaged. What there is of it is in {part}, as it was on the card, "
             "with the accounts' keys in it. It is not asleep, so whoever opens it can write in it: do "
             "that only if the board never gets this card again. What is wrong with it: "
             + str(error).removeprefix("card.py: "))
    except OSError as error:
        if is_empty(part) or error.errno in (errno.ENOSPC, errno.EDQUOT):
            shutil.rmtree(part, ignore_errors=True)
            raise  # this computer has no room, and the card can be asked again
        stop(f"this did not get to its end: {error}. What was copied until then is in {part}, with the "
             "accounts' keys in it. If the card still gives the store, delete that and try again")
    except BaseException:
        shutil.rmtree(part, ignore_errors=True)
        raise
    return (f"a copy of the store is in {folder}, with the accounts' keys in it. It is asleep: if you "
            "ever have to use it, docs/power.md says how, under `after a copy is put back`"
            + keys_on(card))


def settings(card, given, anywhere=False):
    card = card_of(card, anywhere)
    path, lines = os.path.join(card, SETTINGS), []
    if os.path.exists(path):
        # Some editors put a mark at the start.
        with open(path, encoding="utf-8-sig") as file:
            lines = file.read().splitlines()
        if not given:
            for line in lines:
                name = line.split("=")[0].strip()
                print(f"{name} = (not shown)" if is_secret(name) else line)
            return
    elif not any(one.split("=")[0].strip() == "job" for one in given):
        given = ["job=serve", *(given or ["ssid", "password", "hostname"])]
    for one in given:
        name, equals, value = one.partition("=")
        name = name.strip()
        if not equals:
            about = f"{name}, {KNOWN[name]}" if name in KNOWN else name
            asks = getpass.getpass if is_secret(name) else input
            value = asks(f"{about}: ")
        value = value.strip()
        if name not in KNOWN:
            print(f"note: `{name}` is not among the settings that are usual: {', '.join(KNOWN)}")
        # The board would pass over such a network.
        if re.fullmatch("ssid[2-5]?", name) and len(value.encode()) > 32:
            stop(f"`{name}` is longer than the 32 bytes that the name of a network can have")
        if re.fullmatch("password[2-5]?", name) and value and not (
                8 <= len(value.encode()) <= 63 or re.fullmatch("[0-9A-Fa-f]{64}", value)):
            stop(f"`{name}` is not 8 to 63 signs long, as the password of a network is")
        # The board would not start with these, and only its log would say why.
        if name in ("hostname", "tunnel") and value and not re.fullmatch(r"[A-Za-z0-9.-]+", value):
            stop(f"`{name}` is a name like pds.example.com, without https:// and with nothing after it")
        if name == "tunnel_key" and value and not re.fullmatch("[!-~]{32,}", value):
            stop("`tunnel_key` is 32 signs or more, all of them ASCII and with no space in it. A good one "
                 "comes from: openssl rand -hex 32")
        if name == "home" and value not in ("", "yes", "no"):
            stop("`home` is yes or no")
        # What the board makes of this is public for good.
        if name == ASKS and value and not re.fullmatch(
                r"([A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?\.)+[A-Za-z]([A-Za-z0-9-]*[A-Za-z0-9])?", value):
            stop("`new_account` is a handle like alice.example.com, without @")
        if name == ASKS and value and (found := trace(card)):
            print(f"note: `{found}` is on the card. The board makes no account where there was one before: "
                  "docs/esp32-c5.md says under `a first account` what it goes by")
        if name == "power" and value not in ("", "full", "slower", "sleep"):
            stop("`power` is full, slower or sleep")
        if name == "screen" and value not in ("", "short", "on", "off"):
            stop("`screen` is short, on or off")
        if name == "turned" and value not in ("", "yes", "no"):
            stop("`turned` is yes or no")
        if name == "led" and value not in ("", "on", "off"):
            stop("`led` is on or off")
        if "\n" in value or "\r" in value or not name or name.startswith("#"):
            stop(f"`{name}` cannot be set like that")
        old = [line for line in lines if line.split("=")[0].strip() == name]
        at = lines.index(old[0]) if old else len(lines)
        lines = [line for line in lines if line not in old]
        if value:
            about = [f"# {KNOWN[name]}"] if name in KNOWN and not old else []
            lines[at:at] = [*about, f"{name} = {value}"]
    in_place_of(path, "".join(line + "\n" for line in lines).encode())
    synced(card)
    if said := keys_on(card):
        print(said.strip())
    there = {line.split("=")[0].strip() for line in lines if line.partition("=")[2].strip()}
    for which in ("", *MORE):
        both = {f"ssid{which}", f"password{which}"}
        if len(both & there) == 1:
            print(f"note: there is no `{(both - there).pop()}`, and without it the board passes over that "
                  "network")
    if there & {"tunnel", "home"} and "tunnel_key" not in there:
        print("note: there is no `tunnel_key`, and without it there is no tunnel")


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True, metavar="COMMAND")
    for name, words in (("put", ("STORE", "CARD")), ("take", ("CARD", "STORE")),
                        ("copy", ("CARD", "FOLDER")), ("set", ("CARD",))):
        one = commands.add_parser(name)
        for word in words:
            one.add_argument(word)
        one.add_argument("--folder", action="store_true",
                         help="CARD is a folder like any other, and not where a card is mounted")
        if name == "set":
            one.add_argument("given", nargs="*", metavar="NAME=VALUE")
    given = parser.parse_args()
    os.umask(0o077)
    if given.command == "set":
        settings(given.CARD, given.given, given.folder)
        return
    does = {"put": lambda: put(given.STORE, given.CARD, given.folder),
            "take": lambda: take(given.CARD, given.STORE, given.folder),
            "copy": lambda: copy(given.CARD, given.FOLDER, given.folder)}
    try:
        print(does[given.command]())
    except OSError as error:
        stop(error)


if __name__ == "__main__":
    main()
