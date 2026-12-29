#!/usr/bin/env python3
"""Tries a real board from this computer: how long its writes take, and what is left when the
power goes in the middle of them. docs/esp32-c5.md has the whole test and what comes first.

    on_a_board.py make FOLDER             makes a store with a made-up account to try it with
    on_a_board.py time ADDRESS FOLDER     writes some posts and says how long they took
    on_a_board.py cuts ADDRESS FOLDER     writes on and on, until you pull the plug, and once
                                          the board is back looks for all that it had answered

ADDRESS is the board's, such as http://192.168.1.20: it says so on its USB port as it starts.
FOLDER is where `make` put the store. What the board has answered is written down there as
well, so that `cuts` can be stopped and started again.

The account is made up: no directory knows it, and nobody follows it. Do not try this with an
account that you want to keep. What it posts goes over the network as it is, password too.

Needs nothing but Python 3.9, and `make` needs the `solarpds` program
(`cargo build --release -p solarpds`).
"""

import argparse
import hashlib
import http.client
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
DID, HANDLE = "did:plc:poststotheboard222222222", "alice.example.com"
POST = "app.bsky.feed.post"
FAST = 2.0  # seconds: the longest that a write should mostly take


def make(folder, program):
    """Makes a store with one account, and writes down how to sign in to it."""
    def command(*words, **more):
        return subprocess.run([program, *words], check=True, text=True, stdout=subprocess.PIPE,
                              **more).stdout

    if not shutil.which(program):
        sys.exit(f"there is no {program}: build it first, with `cargo build --release -p solarpds`")
    if os.path.lexists(folder):
        sys.exit(f"there is a {folder} already. Name another, or delete it if there is nothing in it "
                 "that you want to keep")
    os.mkdir(folder, 0o700)
    store = os.path.join(folder, "solar.db")
    key = re.search(r"^signing key did:key:(\S+)", command("create-account", store, DID), re.M)[1]
    document = os.path.join(folder, "document.json")
    with open(document, "w", encoding="utf-8") as file:
        json.dump({"id": DID, "alsoKnownAs": [f"at://{HANDLE}"], "verificationMethod": [{
            "id": f"{DID}#atproto", "type": "Multikey", "controller": DID,
            "publicKeyMultibase": key}]}, file)
    command("identity", store, document)
    made = command("app-password", store, DID, "create", "trying the board")
    with open(os.path.join(folder, "password"), "w", encoding="utf-8") as file:
        file.write(made.split("\n")[0].split(": ")[-1])


class Enough(ValueError):
    """The server takes only so many writes in an hour. It forgets how many when it starts."""


class Board:
    """The board, and what it has answered so far."""

    def __init__(self, address, folder):
        parts = urllib.parse.urlsplit(address if "://" in address else f"http://{address}")
        self.host, self.port = parts.hostname, parts.port or 80
        with open(os.path.join(folder, "password"), encoding="utf-8") as file:
            self.password = file.read().strip()
        self.token = self.connection = None
        self.answered, self.count = [], 0
        self.notes = os.path.join(folder, "answered")
        if os.path.exists(self.notes):
            with open(self.notes, encoding="utf-8") as file:
                self.answered = [json.loads(line) for line in file]

    def ask(self, path, body=None, kind="application/json"):
        """Makes a request, and returns what it says. Raises `OSError` if nobody answers and
        `ValueError` if the answer is a refusal."""
        if not self.connection:
            self.connection = http.client.HTTPConnection(self.host, self.port, timeout=30)
        headers = {"Content-Type": kind} if body else {}
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        try:
            self.connection.request("GET" if body is None else "POST", path, body, headers)
            answer = self.connection.getresponse()
            said = answer.read()
        except (OSError, http.client.HTTPException) as error:
            self.connection.close()
            self.connection = None
            raise ConnectionError(f"{path}: {error!r}") from error
        if answer.will_close:
            self.connection = None
        if answer.status == 429:
            raise Enough(path)
        if answer.status != 200:
            raise ValueError(f"{path}: {answer.status} {said[:200].decode(errors='replace')}")
        return said

    def sign_in(self, patience=300):
        """Waits until the board answers and takes writes, and signs in. Returns since when it takes
        them, which is another time after each start."""
        until = time.monotonic() + patience
        while True:
            self.token = None
            try:
                self.token = json.loads(self.ask(
                    "/xrpc/com.atproto.server.createSession",
                    json.dumps({"identifier": HANDLE, "password": self.password})))["accessJwt"]
                status = json.loads(self.ask("/xrpc/_status"))
                if status["writes"]:
                    return status["since"]
                error = "writes are closed. It says why on its USB port"
            except (OSError, ValueError) as raised:
                error = raised
            if time.monotonic() > until:
                sys.exit(f"the board does not let anybody in: {error}")
            time.sleep(1)

    def write(self, image=0):
        """Writes a post, with an image of so many bytes if that is not 0. It is written down
        here once the board has said that it has it."""
        self.count += 1
        record = {"$type": POST, "createdAt": "2026-12-29T00:00:00.000Z",
                  "text": f"{self.count}, tried at {time.time()}"}
        note = {}
        if image:
            data = b"\xff\xd8\xff\xe0" + os.urandom(image)
            blob = json.loads(self.ask("/xrpc/com.atproto.repo.uploadBlob", data, "image/jpeg"))["blob"]
            record["embed"] = {"$type": "app.bsky.embed.images", "images": [{"alt": "", "image": blob}]}
            note = {"blob": blob["ref"]["$link"], "sha256": hashlib.sha256(data).hexdigest()}
        made = json.loads(self.ask("/xrpc/com.atproto.repo.createRecord", json.dumps(
            {"repo": DID, "collection": POST, "record": record})))
        note = {"uri": made["uri"], "cid": made["cid"], "rev": made["commit"]["rev"], **note}
        self.answered.append(note)
        with open(self.notes, "a", encoding="utf-8") as file:
            file.write(json.dumps(note) + "\n")

    def missing(self):
        """What the board has answered and does not have any more, or has otherwise."""
        wrong = []
        for note in self.answered:
            rkey = note["uri"].rsplit("/", 1)[1]
            try:
                has = json.loads(self.ask(f"/xrpc/com.atproto.repo.getRecord?repo={DID}"
                                          f"&collection={POST}&rkey={rkey}"))
                if has["cid"] != note["cid"]:
                    wrong.append(f"{note['uri']} is another one")
                if "blob" in note:
                    data = self.ask(f"/xrpc/com.atproto.sync.getBlob?did={DID}&cid={note['blob']}")
                    if hashlib.sha256(data).hexdigest() != note["sha256"]:
                        wrong.append(f"the image of {note['uri']} is damaged")
            except ValueError as error:
                wrong.append(f"{note['uri']}: {error}")
        if self.answered:
            latest = json.loads(self.ask(f"/xrpc/com.atproto.sync.getLatestCommit?did={DID}"))["rev"]
            if latest < max(note["rev"] for note in self.answered):
                wrong.append(f"the repo is back at {latest}")
        return wrong


def ahead(tid):
    """By how many seconds a server's clock is ahead of this computer's, by the name that it has
    just given a record: the time in microseconds, with ten bits after it that say nothing."""
    number = 0
    for letter in tid:
        number = number * 32 + "234567abcdefghijklmnopqrstuvwxyz".index(letter)
    return (number >> 10) / 1e6 - time.time()


def took(what, times):
    times = sorted(times)
    print(f"{what}: {len(times)}, half of them within {statistics.median(times):.2f} s, nine in "
          f"ten within {times[max(0, -(-len(times) * 9 // 10) - 1)]:.2f} s, the slowest "
          f"{times[-1]:.2f} s; {sum(one < FAST for one in times)} under {FAST:.0f} s")


def time_it(board, count):
    """Writes posts, small images and one large image, and exports all of it."""
    def measured(does):
        begun = time.monotonic()
        does()
        return time.monotonic() - begun

    board.sign_in()
    board.write()
    begun, first = time.time(), ahead(board.answered[-1]["rev"])
    took("posts", [measured(board.write) for _ in range(count)])
    took("posts with an image of 50 KB", [measured(lambda: board.write(50_000)) for _ in range(5)])
    took("posts with an image of 1 MB", [measured(lambda: board.write(1_000_000))])
    took("exports of the repo", [measured(
        lambda: board.ask(f"/xrpc/com.atproto.sync.getRepo?did={DID}"))])
    board.write()
    print(f"the board's clock is ahead of this computer's by {first:.1f} s after the first post, "
          f"and by {ahead(board.answered[-1]['rev']):.1f} s {time.time() - begun:.0f} s later")


def cuts(board, count):
    """Writes until the board is gone, `count` times, and looks each time it is back."""
    lost, turn, started = 0, -1, None
    while turn < count:
        since = board.sign_in()
        try:
            wrong = board.missing()
        except OSError:
            print("it is gone before all posts were looked at, so this cut does not count", flush=True)
            continue
        if since == started:
            print("the board was out of reach and did not start again. That was the network and no "
                  "cut, so it does not count", flush=True)
        else:
            turn, started = turn + 1, since
        lost += bool(wrong)
        print(f"after {turn} cuts: all {len(board.answered)} posts that were answered are there"
              if not wrong else f"after {turn} cuts: WRONG: " + "; ".join(wrong[:5]), flush=True)
        if turn == count or wrong:
            break
        before = len(board.answered)
        print("writing now: pull the plug whenever you like, and put it back after a few "
              "seconds", flush=True)
        try:
            while True:
                try:
                    board.write(20_000 if board.count % 5 == 0 else 0)
                except Enough:
                    print("the server has taken all it takes in an hour. Pull the plug now, and "
                          "it begins anew", flush=True)
                    while True:
                        time.sleep(5)
                        board.ask("/xrpc/_health")
        except OSError:
            print(f"it is gone, after {len(board.answered) - before} posts", flush=True)
    return not lost


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True, metavar="COMMAND")
    one = commands.add_parser("make")
    one.add_argument("FOLDER")
    one.add_argument("--solarpds", default=os.path.join(HERE, "../../target/release/solarpds"),
                     help="where the program is")
    for name, option, usual in ("time", "--posts", 50), ("cuts", "--cuts", 20):
        one = commands.add_parser(name)
        one.add_argument("ADDRESS")
        one.add_argument("FOLDER")
        one.add_argument(option, dest="count", type=int, default=usual)
    given = parser.parse_args()
    if given.command == "make":
        os.umask(0o077)
        make(given.FOLDER, given.solarpds)
        print(f"the store is {os.path.join(given.FOLDER, 'solar.db')}: `card.py put` puts it on a card")
        return
    board = Board(given.ADDRESS, given.FOLDER)
    if given.command == "time":
        time_it(board, given.count)
    elif not cuts(board, given.count):
        sys.exit("something that the board had answered is not there")


if __name__ == "__main__":
    main()
