#!/usr/bin/env python3
"""Each power state, left by an earlier boot (a battery that ran out) or
set in this one (a restart in the same boot), with an image taken in ten
hours ago for a post not yet written: what `serve --waking`, `wake` and the
clearing at opening do, and `power thrifty` before the server starts.

    boot_paths.py <solarpds binary>
"""
import os
import sqlite3
import subprocess
import sys
import tempfile
import time

B = sys.argv[1]
DID = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
HOUR = 3_600_000_000
THIS_BOOT = open("/proc/sys/kernel/random/boot_id").read().strip()


def run(d, *args):
    p = subprocess.run([B, *args], cwd=d, capture_output=True, text=True)
    return p.returncode, (p.stdout + p.stderr).strip().replace("\n", " | ")


def serve_waking(d):
    s = subprocess.Popen(
        [B, "serve", "s.db", "--hostname", "pds.test", "--listen", "127.0.0.1:0", "--waking"],
        cwd=d, stdout=subprocess.PIPE, text=True)
    line = s.stdout.readline()
    assert line.startswith("listening on"), line
    s.kill()
    s.wait()


def look(d):
    c = sqlite3.connect(os.path.join(d, "s.db"))
    state, boot = c.execute("SELECT state, boot FROM power").fetchone()
    blobs = c.execute("SELECT count(*) FROM blob").fetchone()[0]
    c.close()
    where = "none" if boot is None else ("this" if boot == THIS_BOOT else "earlier")
    return f"{state}/{where} blobs={blobs}"


def setup(d, state, boot):
    run(d, "create-account", "s.db", DID)
    img = os.path.join(d, "img.png")
    with open(img, "wb") as f:
        f.write(b"\x89PNG" + os.urandom(2000))
    code, out = run(d, "blobs", "s.db", DID, img, "--mime", "image/png")
    assert code == 0, out
    c = sqlite3.connect(os.path.join(d, "s.db"))
    now = int(time.time() * 1e6)
    c.execute("UPDATE blob SET added = ?", (now - 10 * HOUR,))
    c.execute("INSERT INTO power (id, state, since, boot) VALUES (1, ?, ?, ?)",
              (state, now - 9 * HOUR, boot))
    c.commit()
    c.close()


for state in ["awake", "thrifty", "winding-down", "asleep", "waking"]:
    for boot, label in [("an earlier boot", "earlier"), (THIS_BOOT, "this")]:
        for flow in ["serve-waking,wake", "wake", "power-thrifty,serve-waking,wake"]:
            with tempfile.TemporaryDirectory() as d:
                setup(d, state, boot)
                said = []
                if flow.startswith("power"):
                    code, _ = run(d, "power", "s.db", "thrifty")
                    said.append(f"power thrifty exit {code}: {look(d)}")
                if "serve" in flow:
                    serve_waking(d)
                    said.append(f"serve --waking: {look(d)}")
                code, out = run(d, "wake", "s.db")
                said.append(f"wake exit {code}: {look(d)}" + ("" if code == 0 else f" [{out[-90:]}]"))
                print(f"{state:12} set {label:7} | {flow:31} | " + "; ".join(said))
