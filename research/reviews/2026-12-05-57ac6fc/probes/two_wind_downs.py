#!/usr/bin/env python3
"""Two `wind-down`s at once, while a reader holds the log for a second, and
a `wind-down` stopped part way (killed while a reader holds the log): what
each says, the state left, and what `wake` does next.

    two_wind_downs.py <solarpds binary>
"""
import os
import sqlite3
import subprocess
import sys
import tempfile
import time

B = sys.argv[1]
DID = "did:plc:cccccccccccccccccccccccc"


def start(d, *args):
    return subprocess.Popen([B, *args], cwd=d, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)


def said(p):
    out, _ = p.communicate()
    return p.returncode, out.strip().replace("\n", " | ")


def state(d):
    c = sqlite3.connect(os.path.join(d, "s.db"))
    s = c.execute("SELECT state FROM power").fetchone()[0]
    c.close()
    return s


def hold_reader(d):
    c = sqlite3.connect(os.path.join(d, "s.db"), isolation_level=None)
    c.execute("BEGIN")
    c.execute("SELECT count(*) FROM account").fetchone()
    return c


with tempfile.TemporaryDirectory() as d:
    subprocess.run([B, "create-account", "s.db", DID], cwd=d, capture_output=True)
    keep = sqlite3.connect(os.path.join(d, "s.db"))  # so the log is not emptied on close
    reader = hold_reader(d)
    first = start(d, "wind-down", "s.db")
    time.sleep(0.3)
    second = start(d, "wind-down", "s.db")
    time.sleep(0.7)
    reader.execute("COMMIT")
    print("two at once, first: ", said(first))
    print("two at once, second:", said(second))
    print("two at once, state: ", state(d))

with tempfile.TemporaryDirectory() as d:
    subprocess.run([B, "create-account", "s.db", DID], cwd=d, capture_output=True)
    keep = sqlite3.connect(os.path.join(d, "s.db"))
    reader = hold_reader(d)
    w = start(d, "wind-down", "s.db")
    time.sleep(0.5)
    w.kill()
    w.wait()
    reader.execute("COMMIT")
    print("killed part way, state:", state(d))
    p = start(d, "wake", "s.db")
    print("then wake:", said(p), "->", state(d))
    p = start(d, "wind-down", "s.db")
    print("then wind-down:", said(p), "->", state(d))
    p = start(d, "wake", "s.db")
    print("then wake:", said(p), "->", state(d))
