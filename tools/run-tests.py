#!/usr/bin/env python3
"""Builds every test and runs the programs that they are in, several at once.

    tools/run-tests.py [--at-once N] [--threads N] [--without-reviews]
                       [what cargo test takes ...]

`cargo test` runs these programs one after another, and there are some four
hundred. Many of them spend most of their time waiting, so several at once are
done much sooner. What is run is the same: every program from its own crate's
folder, and then the tests in the documentation, which cargo runs itself.

With --without-reviews the tests that reviewers left are not run: the files and
the modules whose names begin with `review`.

`SOLARPDS_TEST_RUNNER` names what the programs are to be run by, as
`tools/test-arm.sh` sets it for an emulator. What a program prints is shown only
if a test in it fails, and at the end which programs took the longest.
"""

import argparse
import concurrent.futures
import json
import os
import re
import shlex
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
COUNTS = re.compile(rb"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", re.M)


def built(arguments):
    """The programs that hold the tests, and the folder of the crate of each. Those
    of the crates themselves come first, since one of them takes the longest."""
    command = ["cargo", "test", *arguments, "--no-run", "--message-format=json-render-diagnostics"]
    done = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE)
    if done.returncode != 0:
        sys.exit(done.returncode)
    programs = []
    for line in done.stdout.splitlines():
        try:
            said = json.loads(line)
        except ValueError:
            continue
        if said.get("reason") == "compiler-artifact" and said["profile"]["test"]:
            if said.get("executable"):
                own = "test" not in said["target"]["kind"]
                folder = os.path.dirname(said["manifest_path"])
                programs.append((not own, said["target"]["name"], folder, said["executable"]))
    return [program[1:] for program in sorted(programs, key=lambda program: program[0])]


def run(program, options):
    """Runs one, and returns its name, whether all went well, how long it took and
    what it printed."""
    name, folder, path = program
    command = [*shlex.split(os.environ.get("SOLARPDS_TEST_RUNNER", "")), path]
    command.append(f"--test-threads={options.threads}")
    if options.without_reviews:
        command += ["--skip", "::review"]
    began = time.monotonic()
    done = subprocess.run(
        command,
        cwd=folder,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    name = f"{os.path.basename(folder)}/{name}"
    return name, done.returncode, time.monotonic() - began, done.stdout


def documentation(arguments):
    """Has cargo run the tests in the documentation, and returns what it ended with. A
    package without a library, as the command is, has none, and cargo calls it an error to
    ask."""
    done = subprocess.run(
        ["cargo", "test", *arguments, "--doc"], cwd=ROOT, stderr=subprocess.PIPE, text=True
    )
    sys.stderr.write(done.stderr)
    return 0 if "error: no library targets found" in done.stderr else done.returncode


def main():
    cores = os.cpu_count() or 1
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--at-once", type=int, default=max(2, cores - 1))
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--without-reviews", action="store_true")
    options, arguments = parser.parse_known_args()

    programs = built(arguments)
    if options.without_reviews:
        programs = [program for program in programs if not program[0].startswith("review")]
    print(f"{len(programs)} programs, {options.at_once} at once", flush=True)
    took, wrong, counts = [], [], [0, 0, 0]
    began = time.monotonic()
    with concurrent.futures.ThreadPoolExecutor(options.at_once) as pool:
        going = [pool.submit(run, program, options) for program in programs]
        for one in concurrent.futures.as_completed(going):
            name, code, seconds, printed = one.result()
            took.append((seconds, name))
            for found in COUNTS.findall(printed):
                counts = [count + int(more) for count, more in zip(counts, found)]
            if code != 0:
                wrong.append(name)
                print(f"\n== {name} ended with {code}", flush=True)
                sys.stdout.buffer.write(printed)
                sys.stdout.flush()

    passed, failed, ignored = counts
    print(f"{passed} passed, {failed} failed, {ignored} ignored", end=" ")
    print(f"in {time.monotonic() - began:.0f} s. The longest:")
    for seconds, name in sorted(took, reverse=True)[:12]:
        print(f"{seconds:7.0f} s  {name}")
    print(flush=True)
    documented = documentation(arguments)
    if wrong:
        print("went wrong:", ", ".join(sorted(wrong)))
    sys.exit(1 if wrong or passed == 0 else documented)


if __name__ == "__main__":
    main()
