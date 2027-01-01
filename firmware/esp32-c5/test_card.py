#!/usr/bin/env python3
"""Tests of `card.py`, with folders of this computer in place of cards.

    test_card.py [PATH OF solarpds]

Needs the program to make stores with: `cargo build --release -p solarpds`. `trials.py card`
runs these as well.
"""

import base64
import contextlib
import hashlib
import io
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import card

HERE = os.path.dirname(os.path.abspath(__file__))
SOLARPDS = [os.path.join(HERE, "../../target/release/solarpds")]
DID = "did:plc:cardcardcardcardcardcard"
VFAT = "36 25 8:1 / {} rw,nosuid shared:1 - vfat /dev/sdx1 rw,fmask=0077,codepage=437{}\n"


def program(*words, code=0):
    done = subprocess.run([*SOLARPDS, *words], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True)
    if (done.returncode == 0) != (code == 0):
        raise AssertionError(f"{words}: {done.returncode} {done.stdout}")
    return done.stdout


class Cards(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.addCleanup(os.umask, os.umask(0o077))
        self.home, self.card = (os.path.join(folder.name, name) for name in ("home", "card"))
        os.mkdir(self.home)
        os.mkdir(self.card)
        self.store = os.path.join(self.home, "solar.db")
        program("create-account", self.store, DID)
        self.post("the first")
        # An image, as an upload leaves it: the next post would clear it away.
        self.image = os.urandom(5000)
        cid = b"\x01\x55\x12\x20" + hashlib.sha256(self.image).digest()
        self.name = "b" + base64.b32encode(cid).decode().lower().rstrip("=")
        os.makedirs(os.path.join(self.store + ".blobs", DID))
        with open(os.path.join(self.store + ".blobs", DID, self.name), "wb") as file:
            file.write(self.image)
        with contextlib.closing(sqlite3.connect(self.store)) as database, database:
            database.execute(
                "INSERT INTO blob (account, cid, mime, size) SELECT id, ?, 'image/jpeg', 5000 FROM account",
                (cid,))

    def post(self, text, store=None, code=0):
        record = os.path.join(self.home, "record.json")
        with open(record, "w") as file:
            json.dump({"$type": "app.bsky.feed.post", "text": text,
                       "createdAt": "2026-12-29T00:00:00.000Z"}, file)
        return program("write", store or self.store, DID, "create", "app.bsky.feed.post", record,
                       code=code)

    def posts(self, store):
        """How many there are, for whoever can open the store."""
        with contextlib.closing(sqlite3.connect(store)) as database:
            return database.execute("SELECT count(*) FROM record").fetchone()[0]

    def refuses(self, words, does, *given, **more):
        with self.assertRaises(SystemExit) as stopped:
            does(*given, anywhere=True, **more)
        self.assertRegex(str(stopped.exception), words)

    def on_card(self, *names):
        return os.path.join(self.card, *names)

    def put(self):
        return card.put(self.store, self.card, anywhere=True)

    def test_there_and_back(self):
        self.put()
        self.assertEqual(sorted(os.listdir(self.card)), ["solar.db", "solar.db.blobs"])
        account = "did\uf03aplc\uf03a" + DID[8:]
        with open(self.on_card("solar.db.blobs", account, self.name), "rb") as file:
            self.assertEqual(file.read(), self.image)
        # Nothing at home goes by the store's name any more. The copy there is asleep.
        kept, = (name for name in os.listdir(self.home) if name.startswith("solar.db"))
        self.assertRegex(kept, "put-on-a-card")
        kept = os.path.join(self.home, kept, "solar.db")
        self.assertIn("writes are closed", self.post("in the copy", kept, code=1))
        self.assertTrue(os.path.isfile(os.path.join(kept + ".blobs", DID, self.name)))
        card.take(self.card, self.store, anywhere=True)
        self.assertEqual(sorted(name for name in os.listdir(self.home) if name.startswith("solar.db")
                                and "card" not in name), ["solar.db", "solar.db.blobs"])
        self.assertEqual(sorted(os.listdir(self.card)), ["taken"])
        with open(os.path.join(self.store + ".blobs", DID, self.name), "rb") as file:
            self.assertEqual(file.read(), self.image)
        self.post("the second")
        self.assertEqual(self.posts(self.store), 2)
        # The next `put` takes away what the last `take` left.
        self.put()
        self.assertEqual(sorted(os.listdir(self.card)), ["solar.db", "solar.db.blobs"])

    def test_never_over_a_store(self):
        self.put()
        os.mkdir(os.path.join(self.home, "other"))
        other = os.path.join(self.home, "other", "solar.db")
        program("create-account", other, DID)
        self.refuses("there is a store on the card already", card.put, other, self.card)
        self.assertEqual(self.posts(self.on_card("solar.db")), 1)
        self.refuses("is a .*solar.db here already", card.take, self.card, other)
        self.assertTrue(os.path.exists(self.on_card("solar.db")))

    def test_what_was_taken_is_not_put(self):
        self.put()
        card.take(self.card, self.store, anywhere=True)
        self.refuses("on the card itself", card.put, self.on_card("taken", "solar.db"), self.card)
        self.assertEqual(self.posts(self.on_card("taken", "solar.db")), 1)
        self.refuses("taken from the card before", card.take, self.card, self.store + "-2")
        self.assertFalse([name for name in os.listdir(self.home) if "from-a-card" in name])

    def test_what_is_only_in_the_log(self):
        """The board's plug is pulled, so its last writes are in `solar.db-wal` alone."""
        self.put()
        with contextlib.closing(sqlite3.connect(self.on_card("solar.db"))) as database:
            database.execute("UPDATE blob SET mime = 'image/png'")
            database.commit()
            for name in ("solar.db", "solar.db-wal"):
                with open(self.on_card(name), "rb") as file:
                    data = file.read()
                with open(self.on_card("pulled-" + name), "wb") as file:
                    file.write(data)
        for name in ("solar.db", "solar.db-wal"):
            os.replace(self.on_card("pulled-" + name), self.on_card(name))
        copy = os.path.join(self.home, "copy")
        card.copy(self.card, copy, anywhere=True)
        card.take(self.card, self.store, anywhere=True)
        for store in (os.path.join(copy, "solar.db"), self.store, self.on_card("taken", "solar.db")):
            with contextlib.closing(sqlite3.connect(store)) as database:
                self.assertEqual(database.execute("SELECT mime FROM blob").fetchall(), [("image/png",)])

    def test_a_copy(self):
        self.put()
        copy = os.path.join(self.home, "copy")
        card.copy(self.card, copy, anywhere=True)
        self.assertEqual(sorted(os.listdir(self.card)), ["solar.db", "solar.db.blobs"])
        self.assertIn("writes are closed", self.post("in the copy", os.path.join(copy, "solar.db"), code=1))
        program("wake", os.path.join(copy, "solar.db"))
        self.post("in the copy", os.path.join(copy, "solar.db"))
        self.refuses("already", card.copy, self.card, copy)

    def test_a_copy_that_is_cut_off(self):
        self.put()
        copy = os.path.join(self.home, "copy")
        with mock.patch.object(card.Copies, "blobs", side_effect=OSError(28, "no space")):
            for does, to in ((card.copy, copy), (card.take, self.store)):
                before = os.listdir(self.home)
                with self.assertRaises(OSError):
                    does(self.card, to, anywhere=True)
                self.assertEqual(os.listdir(self.home), before)
        self.assertEqual(self.posts(self.on_card("solar.db")), 1)

    def test_a_put_that_is_cut_off(self):
        """The store stays where it was, and the next `put` clears what there is of the last."""
        with mock.patch.object(card.Copies, "look", side_effect=KeyboardInterrupt):
            with self.assertRaises(KeyboardInterrupt):
                self.put()
        self.assertEqual(self.posts(self.store), 1)
        self.assertEqual(os.listdir(self.card), [])  # nor is there a copy with the keys
        said = io.StringIO()
        with mock.patch.object(card.Copies, "look", side_effect=OSError(5, "input/output error")), \
             mock.patch("os.remove", side_effect=OSError(5, "input/output error")), \
             contextlib.redirect_stderr(said), self.assertRaises(OSError):
            self.put()
        self.assertIn("still on the card, with the accounts' keys in it", said.getvalue())
        self.assertIn("solar.db.new", os.listdir(self.card))
        self.put()
        self.assertEqual(sorted(os.listdir(self.card)), ["solar.db", "solar.db.blobs"])

    def stopped_at(self, sync, does, *given):
        """What is said if it is stopped while it waits for the disk, this many times later."""
        said, synced = io.StringIO(), mock.Mock(side_effect=[None] * sync + [KeyboardInterrupt])
        with mock.patch.object(card, "synced", synced), contextlib.redirect_stderr(said):
            with self.assertRaises(KeyboardInterrupt):
                does(*given, anywhere=True)
        return said.getvalue()

    def test_a_take_that_is_cut_off(self):
        """Before the store has left the card nothing has changed. After that it says where it is."""
        self.put()
        before = os.listdir(self.home)
        self.assertEqual(self.stopped_at(0, card.take, self.card, self.store), "")
        self.assertEqual(os.listdir(self.home), before)
        self.assertEqual(sorted(os.listdir(self.card)), ["solar.db", "solar.db.blobs"])
        said = self.stopped_at(1, card.take, self.card, self.store)
        folder = re.search(r"All of the store is in (\S+)\. ", said)[1]
        self.assertEqual(self.posts(os.path.join(folder, "solar.db")), 1)
        self.assertEqual(os.listdir(self.card), ["taken"])

    def test_a_put_that_is_cut_off_late(self):
        """The store has left its place, and may be on the card or not. What is said is true."""
        for sync, on_card in ((0, False), (1, True)):
            said = self.stopped_at(sync, card.put, self.store, self.card)
            kept = re.search(r"card.py put (\S+) ", said)[1]
            self.assertEqual(os.path.exists(self.on_card("solar.db")), on_card)
            self.assertFalse(os.path.exists(self.store))
            if on_card:
                break
            self.refuses("did not get to its end", card.take, self.card, self.store)
            card.put(kept, self.card, anywhere=True)
            card.take(self.card, self.store, anywhere=True)
            self.assertEqual(self.posts(self.store), 1)
            self.assertTrue(os.path.isfile(os.path.join(self.store + ".blobs", DID, self.name)))

    def test_a_card_that_takes_no_writes(self):
        """It is refused before anything is copied, and so is the store's move once it is."""
        self.put()
        before, rename = os.listdir(self.home), os.rename

        def not_the_images(here, there):
            if here == self.on_card("solar.db.blobs"):
                raise OSError(5, "input/output error")
            rename(here, there)

        with mock.patch("os.mkdir", side_effect=OSError(30, "read-only file system")):
            self.refuses("takes no writes", card.take, self.card, self.store)
        self.assertEqual(os.listdir(self.home), before)
        said = io.StringIO()
        with mock.patch("os.rename", not_the_images), self.assertRaises(SystemExit) as stopped, \
             contextlib.redirect_stderr(said):
            card.take(self.card, self.store, anywhere=True)
        self.assertIn("Only one of the two may ever be used", said.getvalue())
        self.assertEqual(sorted(os.listdir(self.card)), ["solar.db", "solar.db.blobs"])
        # What the card gave is kept, since it may not give it again, and asleep.
        self.assertFalse(os.path.exists(self.store))
        here = re.search(r"`solarpds wake (\S+)`", str(stopped.exception))[1]
        with open(os.path.join(here + ".blobs", DID, self.name), "rb") as file:
            self.assertEqual(file.read(), self.image)
        self.assertIn("writes are closed", self.post("in the copy", here, code=1))
        program("wake", here)
        self.post("the second", here)
        self.assertEqual(self.posts(here), 2)

    def test_a_card_and_a_computer_that_fail(self):
        """Whoever has the store twice is told, whatever else goes wrong."""
        self.put()
        refuses = mock.patch.object(card, "move", side_effect=OSError(5, "input/output error"))
        stopped = mock.patch.object(card, "move", side_effect=KeyboardInterrupt)
        for first, then in ((refuses, mock.patch.object(card, "put_to_sleep", side_effect=KeyboardInterrupt)),
                            (stopped, mock.patch("shutil.rmtree"))):
            said = io.StringIO()
            with first, then, contextlib.redirect_stderr(said), self.assertRaises(KeyboardInterrupt):
                card.take(self.card, self.store, anywhere=True)
            self.assertIn("nly one of the two may ever be used", said.getvalue())
            folder = re.search(r"(/\S*-from-a-card-\w+)", said.getvalue())[1]
            self.assertEqual(self.posts(os.path.join(folder, "solar.db")), 1)
            self.assertEqual(self.posts(self.on_card("solar.db")), 1)

    def test_a_card_that_fails_half_way(self):
        """The store on it is in two parts by then, so the copy at home is kept."""
        self.put()
        rename, said = os.rename, io.StringIO()

        def only_the_store(here, there):
            if here != self.on_card("solar.db"):
                raise OSError(30, "read-only file system")
            rename(here, there)

        with mock.patch("os.rename", only_the_store), contextlib.redirect_stderr(said):
            with self.assertRaises(OSError):
                card.take(self.card, self.store, anywhere=True)
        folder = re.search(r"All of the store is in (\S+)\. ", said.getvalue())[1]
        self.assertEqual(self.posts(os.path.join(folder, "solar.db")), 1)
        self.assertTrue(os.path.isfile(os.path.join(folder, "solar.db.blobs", DID, self.name)))

    def test_a_store_that_cannot_be_put_aside(self):
        """It stays where it was, and what is said has it take writes again."""
        rename, said = os.rename, io.StringIO()

        def not_the_images(here, there):
            if here == self.store + ".blobs":
                raise OSError(16, "device or resource busy")
            rename(here, there)

        before = os.listdir(self.home)
        with mock.patch("os.rename", not_the_images), contextlib.redirect_stderr(said):
            with self.assertRaises(OSError):
                self.put()
        self.assertEqual(sorted(os.listdir(self.home)), sorted(before))
        self.assertFalse(os.path.exists(self.on_card("solar.db")))
        program(*re.search(r"`solarpds (wake \S+)`", said.getvalue())[1].split())
        self.post("after that")
        with mock.patch("os.path.ismount", lambda path: path == self.store + ".blobs"):
            self.refuses("something is mounted", card.put, self.store, self.card)

    def test_a_copy_is_put(self):
        """The board does not go by its being asleep, so that is said."""
        self.assertNotIn("asleep. The board", self.put())
        copy = os.path.join(self.home, "copy")
        card.copy(self.card, copy, anywhere=True)
        os.mkdir(self.on_card("other"))
        said = card.put(os.path.join(copy, "solar.db"), self.on_card("other"), anywhere=True)
        self.assertIn("asleep. The board will write in it all the same", said)

    def test_a_card_with_too_little_room(self):
        self.put()
        card.take(self.card, self.store, anywhere=True)
        usage = mock.Mock(free=1000)
        with mock.patch("shutil.disk_usage", return_value=usage):
            self.refuses("0 MB free.*`taken`", card.put, self.store, self.card)
        self.assertEqual(self.posts(self.store), 1)
        self.assertEqual(os.listdir(self.card), ["taken"])

    def test_a_card_that_spoils_what_it_gets(self):
        real = card.digest_of
        with mock.patch.object(card, "digest_of", lambda path: b"" if ".new" in path else real(path)):
            self.refuses("does not read as it was written", card.put, self.store, self.card)
        self.assertEqual(self.posts(self.store), 1)

    def test_a_store_in_use(self):
        with contextlib.closing(sqlite3.connect(self.store)) as other:
            other.execute("SELECT count(*) FROM record").fetchone()
            self.refuses("in use", card.put, self.store, self.card)
        # And nobody can begin to use it while it is copied, or after its file was read again.
        tried, real = [], card.Copies.file

        def and_try(copies, here, there, **more):
            real(copies, here, there, **more)
            done = subprocess.run([sys.executable, "-c", (
                "import sqlite3, sys\n"
                "sqlite3.connect(sys.argv[1], timeout=0).execute('SELECT count(*) FROM record')")
                , self.store], stderr=subprocess.PIPE, text=True)
            tried.append(done.stderr)

        with mock.patch.object(card.Copies, "file", and_try):
            self.put()
        self.assertEqual(len(tried), 2)
        for said in tried:
            self.assertIn("database is locked", said)

    def test_links(self):
        link = os.path.join(self.home, "link.db")
        os.symlink(self.store, link)
        self.refuses("is a link", card.put, link, self.card)
        os.rename(self.store + ".blobs", os.path.join(self.home, "images"))
        os.symlink("images", self.store + ".blobs")
        self.refuses("is a link", card.put, self.store, self.card)
        self.assertEqual(os.listdir(self.card), [])

    def test_a_damaged_store(self):
        with open(self.store, "r+b") as file:
            file.seek(4096 * 3)
            file.write(os.urandom(2000))
        self.refuses("damaged", card.put, self.store, self.card)
        self.assertEqual(os.listdir(self.card), [])
        # On the card it stays where it is, and a copy has all that there was.
        shutil.copy(self.store, self.on_card("solar.db"))
        self.refuses("damaged, and is still on the card. `copy`", card.take, self.card, self.store + "-2")
        self.assertEqual(os.listdir(self.card), ["solar.db"])
        with self.assertRaises(SystemExit) as stopped:
            card.copy(self.card, os.path.join(self.home, "copy"), anywhere=True)
        folder = re.search(r"What there is of it is in (\S+), ", str(stopped.exception))[1]
        self.assertEqual(card.digest_of(os.path.join(folder, "solar.db")), card.digest_of(self.store))

    def test_a_damaged_store_with_a_log(self):
        """The copy has both as they were: SQLite would put the one into the other."""
        self.put()
        store, log = self.on_card("solar.db"), self.on_card("solar.db-wal")
        with contextlib.closing(sqlite3.connect(store)) as database:
            database.execute("UPDATE blob SET mime = 'image/png'")
            database.commit()
            shutil.copy(log, self.on_card("log"))
        os.replace(self.on_card("log"), log)
        with open(store, "r+b") as file:
            file.seek(4096 * 5)
            file.write(os.urandom(4096 * 30))
        before = [card.digest_of(path) for path in (store, log)]
        with self.assertRaises(SystemExit) as stopped:
            card.copy(self.card, os.path.join(self.home, "copy"), anywhere=True)
        folder = re.search(r"What there is of it is in (\S+), ", str(stopped.exception))[1]
        self.assertEqual(sorted(os.listdir(folder)), ["solar.db", "solar.db-wal", "solar.db.blobs"])
        self.assertEqual([card.digest_of(os.path.join(folder, name))
                          for name in ("solar.db", "solar.db-wal")], before)

    def test_a_long_name(self):
        """An account whose name is too long for a folder has one that is named by its hash."""
        did = "did:web:" + "a" * 60 + "." + "b" * 60 + "." + "c" * 60 + "." + "d" * 60 + ".example"
        folder = "did-" + hashlib.sha256(did.encode()).hexdigest()
        with contextlib.closing(sqlite3.connect(self.store)) as database, database:
            database.execute("UPDATE account SET did = ?", (did,))
        os.rename(os.path.join(self.store + ".blobs", DID), os.path.join(self.store + ".blobs", folder))
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            self.put()
            card.take(self.card, self.store, anywhere=True)
        self.assertNotIn("is not there", said.getvalue())
        with open(os.path.join(self.store + ".blobs", folder, self.name), "rb") as file:
            self.assertEqual(file.read(), self.image)

    @contextlib.contextmanager
    def unread(self, *places):
        """Within this these places cannot be read: each is a file on the card and where in it."""
        class Raw(io.FileIO):
            def read(self, size=-1):
                at = self.tell()
                bad = [place - place % 512 for name, place in places if self.name.endswith(name)]
                if any(one <= at < one + 512 for one in bad):
                    raise OSError(5, "Input/output error")
                # As Linux does it: what comes before the sector is given.
                return super().read(min([size, *(one - at for one in bad if one > at)]))

        def opens(path, mode="r", buffering=-1, **more):
            return Raw(path) if buffering == 0 else open(path, mode, buffering, **more)

        with mock.patch.object(card, "open", opens, create=True):
            yield

    def test_a_sector_that_cannot_be_read(self):
        self.put()
        with open(self.on_card("solar.db"), "rb") as file:
            before = file.read()
        with self.unread(("solar.db", 4096 * 3 + 700)):
            self.refuses("damaged, and is still on the card.*places of 512 bytes, the first at 12800",
                         card.take, self.card, self.store)
            self.assertFalse(os.path.exists(self.store))
            with self.assertRaises(SystemExit) as stopped:
                card.copy(self.card, os.path.join(self.home, "copy"), anywhere=True)
        self.assertRegex(str(stopped.exception), "It is not asleep.*in 1 places .* the first at 12800$")
        folder = re.search(r"What there is of it is in (\S+), ", str(stopped.exception))[1]
        with open(os.path.join(folder, "solar.db"), "rb") as file:
            self.assertEqual(file.read(), before[:12800] + bytes(512) + before[13312:])
        images = os.path.join(folder, "solar.db.blobs", DID, self.name)
        self.assertEqual(card.digest_of(images), hashlib.sha256(self.image).digest())
        # And nothing has changed on the card.
        self.assertEqual(card.digest_of(self.on_card("solar.db")), hashlib.sha256(before).digest())
        card.take(self.card, self.store, anywhere=True)
        self.assertEqual(self.posts(self.store), 1)

    def test_the_end_of_an_image_that_cannot_be_read(self):
        self.put()
        said = io.StringIO()
        with self.unread((self.name, 4999)), contextlib.redirect_stdout(said):
            card.take(self.card, self.store, anywhere=True)
        self.assertIn(self.name, said.getvalue())
        self.assertEqual(self.posts(self.store), 1)
        with open(os.path.join(self.store + ".blobs", DID, self.name), "rb") as file:
            self.assertEqual(file.read(), self.image[:4608] + bytes(5000 - 4608))

    def test_a_card_that_goes_away(self):
        self.put()
        places = [("solar.db", at) for at in range(8192, os.path.getsize(self.on_card("solar.db")), 512)]
        with self.unread(*places), mock.patch.object(card, "MOST_UNREAD", 5):
            with self.assertRaises(OSError):
                card.take(self.card, self.store, anywhere=True)
            self.assertEqual(os.listdir(self.home).count("solar.db"), 0)
            self.refuses("did not get to its end", card.copy, self.card, os.path.join(self.home, "copy"))
        kept, = [name for name in os.listdir(self.home) if name.startswith("copy-not-whole-")]
        self.assertGreaterEqual(os.path.getsize(os.path.join(self.home, kept, "solar.db")), 8192)
        card.take(self.card, self.store, anywhere=True)
        self.assertEqual(self.posts(self.store), 1)

    def test_a_missing_image(self):
        os.remove(os.path.join(self.store + ".blobs", DID, self.name))
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            self.put()
        self.assertIn(self.name, said.getvalue())

    def test_too_many_images(self):
        with mock.patch.object(card, "MOST_BLOBS", 0):
            self.refuses("1 images and videos", card.put, self.store, self.card)
        self.assertEqual(self.posts(self.store), 1)

    def test_folders_with_other_names(self):
        """As a card gives them that is not mounted with utf8."""
        self.put()
        blobs = self.on_card("solar.db.blobs")
        os.rename(os.path.join(blobs, os.listdir(blobs)[0]), os.path.join(blobs, "did?plc?card"))
        self.refuses("utf8", card.take, self.card, self.store)
        self.assertFalse(os.path.exists(self.store))
        self.assertTrue(os.path.exists(self.on_card("solar.db")))

    def test_what_is_a_card(self):
        self.assertEqual(card.card_of(self.card, False, VFAT.format(self.card, ",utf8")), self.card)
        self.assertEqual(
            card.card_of(self.card, False, VFAT.format(self.card, ",iocharset=utf8")), self.card)
        for words, mounts in (
                ("nothing is mounted", VFAT.format("/elsewhere", ",utf8")),
                ("utf8", VFAT.format(self.card, ",iocharset=iso8859-1")),
                ("exfat", VFAT.format(self.card, ",utf8").replace("vfat", "exfat"))):
            with self.assertRaises(SystemExit) as stopped:
                card.card_of(self.card, False, mounts)
            self.assertIn(words, str(stopped.exception))
        # And with what this computer has: the folder is not where anything is mounted.
        with self.assertRaises(SystemExit):
            card.put(self.store, self.card)
        self.assertEqual(self.posts(self.store), 1)

    def asks(self, text):
        with open(self.on_card("solarpds.txt"), "wb") as file:
            file.write(text)

    def settings(self):
        with open(self.on_card("solarpds.txt"), "rb") as file:
            return file.read()

    def test_a_store_that_comes_or_goes_ends_the_asking(self):
        """The line that has the board make an account would have it make another one later."""
        before, after = b"# mine\r\nssid = Home\r\n", b"\r\npassword = new_account = x # \xc3\xa9"
        line = b"new_account=alice.example.com"
        for does, words in ((self.put, "was put on this card"),
                            (lambda: card.take(self.card, self.store, anywhere=True),
                             "was taken from this card")):
            self.asks(b"\xef\xbb\xbf" + before + line + after)
            said = does()
            self.assertIn("alice.example.com", said)
            there = self.settings()
            self.assertTrue(there.startswith(b"\xef\xbb\xbf" + before) and there.endswith(after), there)
            note = there[3 + len(before):-len(after)].decode()
            self.assertRegex(note, "^# .*alice.example.com.*" + words + "[^\r\n]*$")
            self.assertFalse(os.path.exists(self.on_card("solarpds.txt.new")))
        # Nothing is written where nobody asks, whatever is in the file.
        for text in (b"\xff\xfe no text", b"", b"# new_account = a.example.com\n"):
            self.asks(text)
            self.put()
            self.assertEqual(self.settings(), text)
            card.take(self.card, self.store, anywhere=True)
            self.assertEqual(self.settings(), text)

    def test_a_card_that_keeps_its_settings_keeps_its_store(self):
        line = b"new_account = alice.example.com\n"
        self.asks(line)
        replace = os.replace

        def refuses(here, there):
            if there.endswith("solarpds.txt"):
                raise OSError(30, "Read-only file system")
            replace(here, there)

        with mock.patch("os.replace", refuses), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(OSError):
                self.put()
        self.assertEqual(sorted(os.listdir(self.card)), ["solarpds.txt"])
        self.assertEqual(self.posts(self.store), 1)
        self.put()
        self.asks(line)
        with mock.patch("os.replace", refuses), contextlib.redirect_stderr(io.StringIO()):
            self.refuses("Read-only", card.take, self.card, self.store)
        self.assertTrue(os.path.exists(self.on_card("solar.db")))

    def test_keys_that_are_still_on_the_card_are_named(self):
        words, said = "account-keys.txt is on the card", io.StringIO()
        self.assertNotIn(words, self.put())
        with open(self.on_card("account-keys.txt"), "w") as file:
            file.write("recovery key: z3v\n")
        self.assertIn(words, card.copy(self.card, os.path.join(self.home, "copy"), anywhere=True))
        self.assertIn(words, card.take(self.card, self.store, anywhere=True))
        self.assertIn(words, self.put())
        with contextlib.redirect_stdout(said):
            card.settings(self.card, ["ssid=home"], anywhere=True)
        self.assertIn(words, said.getvalue())
        self.assertNotIn("z3v", said.getvalue())

    def test_asking_for_an_account_where_one_was(self):
        def said(given):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                card.settings(self.card, [given], anywhere=True)
            return out.getvalue()

        asks = "new_account=alice.example.com"
        self.assertNotIn("note", said(asks))
        for left in ("solar.db-wal", "SOLAR.DB.old", "account-keys.txt"):
            with open(self.on_card(left), "w") as file:
                file.write("x")
            self.assertIn(f"`{left}` is on the card", said(asks))
            self.assertNotIn(f"`{left}` is", said("led=off"))
            os.remove(self.on_card(left))
        os.mkdir(self.on_card("taken"))
        self.assertIn("`taken` is on the card", said(asks))

    def test_settings(self):
        path, said = self.on_card("solarpds.txt"), io.StringIO()

        def lines():
            with open(path) as file:
                return [line for line in file.read().splitlines() if not line.startswith("#")]

        with contextlib.redirect_stdout(said):
            card.settings(self.card, ["ssid=home", "password = with = and spaces "], anywhere=True)
            self.assertEqual(lines(), ["job = serve", "ssid = home", "password = with = and spaces"])
            card.settings(self.card, ["ssid=other", "password=", "power=slower"], anywhere=True)
            self.assertEqual(lines(), ["job = serve", "ssid = other", "power = slower"])
            with mock.patch("getpass.getpass", return_value="typed in secret"):
                card.settings(self.card, ["password"], anywhere=True)
            card.settings(self.card, [], anywhere=True)
        self.assertIn("password = typed in secret", lines())
        self.assertIn("ssid = other", said.getvalue())
        self.assertNotIn("typed", said.getvalue())
        self.refuses("cannot be set", card.settings, self.card, ["ssid=a\nb"])
        self.refuses("without https://", card.settings, self.card, ["hostname=https://pds.example.com"])
        for handle in ("alice", "@alice.example.com", "https://alice.example.com", "alice.example.com/"):
            self.refuses("a handle like", card.settings, self.card, [f"new_account={handle}"])
        with contextlib.redirect_stdout(said):
            card.settings(self.card, ["new_account=Alice-2.example.com"], anywhere=True)
        self.assertIn("new_account = Alice-2.example.com", lines())
        # With a mark at the start, as some editors make it.
        with open(path, "w", encoding="utf-8-sig") as file:
            file.write("ssid = home\nled = off\n")
        card.settings(self.card, ["ssid=other"], anywhere=True)
        self.assertEqual(lines(), ["ssid = other", "led = off"])
        self.refuses("full, slower or sleep", card.settings, self.card, ["power=slow"])
        self.refuses("short, on or off", card.settings, self.card, ["screen=yes"])
        self.refuses("on or off", card.settings, self.card, ["led=dim"])
        self.refuses("yes or no", card.settings, self.card, ["turned=left"])

    def test_a_tunnel(self):
        def set_(*given):
            said = io.StringIO()
            with contextlib.redirect_stdout(said):
                card.settings(self.card, list(given), anywhere=True)
            return said.getvalue()

        key = "0123456789abcdef" * 2
        # The key is asked for as a password is, and never shown.
        self.assertIn("there is no `tunnel_key`", set_("tunnel=tunnel.example.com"))
        with mock.patch("getpass.getpass", return_value=key) as asked:
            self.assertEqual(set_("tunnel_key"), "")
        self.assertIn("tunnel_key, the secret", asked.call_args[0][0])
        with open(self.on_card("solarpds.txt")) as file:
            self.assertIn(f"\ntunnel_key = {key}\n", file.read())
        said = set_()
        self.assertIn("tunnel_key = (not shown)", said)
        self.assertIn("tunnel = tunnel.example.com", said)
        self.assertNotIn(key, said)
        self.assertEqual(set_("home=yes"), "")
        for given, why in ((f"tunnel_key={key[1:]}", "32 signs or more"),
                           (f"tunnel_key={key} {key}", "no space"), (f"tunnel_key={key}é", "ASCII"),
                           ("tunnel=https://tunnel.example.com", "without https://"),
                           ("home=true", "yes or no")):
            self.refuses(why, card.settings, self.card, [given])

    def test_several_networks(self):
        def set_(*given):
            said = io.StringIO()
            with contextlib.redirect_stdout(said):
                card.settings(self.card, list(given), anywhere=True)
            return said.getvalue()

        self.assertEqual(set_("ssid=home", "password=the first secret"), "")
        # Half of one is taken, so that the other can be given by itself, and said.
        self.assertIn("there is no `password3`", set_("ssid3=cafe"))
        with mock.patch("getpass.getpass", return_value="the third secret") as asked:
            self.assertEqual(set_("password3"), "")
        self.assertIn("password3, and its password", asked.call_args[0][0])
        # The same name with another password, and a name and a key as long as they can be.
        self.assertEqual(set_("ssid2=home", "password2=the second secret"), "")
        self.assertEqual(set_("ssid5=" + "x" * 32, "password5=" + "aB" * 32), "")
        said = set_()
        self.assertIn("ssid3 = cafe", said)
        self.assertIn("password3 = (not shown)", said)
        self.assertNotIn("secret", said)
        self.assertNotIn("aBaB", said)
        self.assertIn("there is no `ssid`", set_("ssid="))
        for given, why in (("ssid2=" + "é" * 17, "32 bytes"), ("password2=seven77", "8 to 63"),
                           ("password5=" + "x" * 64, "8 to 63")):
            self.refuses(why, card.settings, self.card, [given])
        self.assertIn("`ssid6` is not among", set_("ssid6=one too many"))


def passes(program_there):
    SOLARPDS[0] = program_there
    tests = unittest.defaultTestLoader.loadTestsFromTestCase(Cards)
    done = unittest.TextTestRunner(verbosity=0).run(tests)
    print(f"card: {done.testsRun} tests of `card.py`, "
          f"{len(done.failures) + len(done.errors)} went wrong")
    return done.wasSuccessful()


if __name__ == "__main__":
    sys.exit(not passes(sys.argv[1] if len(sys.argv) > 1 else SOLARPDS[0]))
