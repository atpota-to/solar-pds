"""Solar PDS, this project's own server, as docs/trying-it.md and deploy/solarpds.service run it.

What differs from there, each because the benchmark has no internet and no systemd:
  --crawl bsky.network is left out (no relay to ask: one thread fewer), --plc is given (the
  stub in the place of https://plc.directory, by its address: the server refuses plain http
  to a directory whose name is not localhost or a loopback address), --listen has the
  benchmark's port and not 583, and nothing of the unit's sandbox (its system call filter, its
  capabilities) is there. Its UMask=0077 and LimitCORE=0 are. It sets no environment
  variables, so none are set here.

There is no password that one can choose. An app signs in with an app password, which the
program makes up and prints once; common.sign_in with the benchmark's password is answered
with 401. So sign in with sign_in(port, handle) of this file. What it needs is also in the
"password" of each account that prepare gives, which common.sign_in(port, handle, password)
takes. That is the ordinary com.atproto.server.createSession in either case.

Writes are limited, without a switch: see LIMITS.
"""
import json, os, re, resource, socket, subprocess, sys, urllib.parse

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import common

BINARY = os.path.join(common.BIN, "solarpds")
NAME = "ours"
TITLE = "Solar PDS"
VERSION = "0.0.0, commit 99b0ecdb186f, static musl x86-64"
MAX_ACCOUNTS = 0

# What one account may write over the network, counted in the server's memory alone: it begins
# anew when the server is started again, and otherwise an hour (a day) after the first write
# that was counted. A write over that is answered with 429 and changes nothing.
LIMITS = {
    "points_an_hour": 5_000, "points_a_day": 35_000, "create": 3, "update": 2, "delete": 1,
    "bytes_an_hour": 64 * 1024 * 1024, "bytes_a_day": 256 * 1024 * 1024,
    "creates_an_hour": 1_666, "for_each": "account", "anew": "restart",
}

STORE, PASSWORDS = "store.db", "app-passwords.json"
_folders = {}


class _Server(subprocess.Popen):
    """The server's own process. It leaves its Unix socket, store.db.poke, in the folder when it
    is ended, and takes it away itself at the next start. shutil.copytree fails at a socket, so
    it goes here once the process is over: a folder that is stopped can be copied."""
    socket = None

    def wait(self, timeout=None):
        code = super().wait(timeout)
        if self.socket and os.path.exists(self.socket):
            os.unlink(self.socket)
        return code


def _as_the_unit():
    os.umask(0o077)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))


def _environment(folder):
    return {"PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": folder, "LANG": "C.UTF-8"}


def _command(folder, *words):
    done = subprocess.run([BINARY, *words], cwd=folder, env=_environment(folder), preexec_fn=_as_the_unit,
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=180)
    if done.returncode:
        raise RuntimeError(f"solarpds {words[0]}: {done.returncode} {done.stdout[-600:]}")
    return done.stdout


def _directory(plc):
    """The same directory by its address, if it is on this machine."""
    there = urllib.parse.urlsplit(plc)
    address = socket.gethostbyname(there.hostname)
    return f"{there.scheme}://{address}:{there.port}" if address.startswith("127.") else plc


def prepare(folder, port, plc, handles, password):
    """The accounts, by the command line. `password` is not used: there is no choosing one."""
    store = os.path.join(folder, STORE)
    recovery = re.search(r"did:key:\w+", _command(folder, "plc", "key", os.path.join(folder, "recovery.key"))).group()
    people, passwords = [], {}
    for handle in handles:
        _command(folder, "create-account", store, "--handle", handle, "--hostname", common.HOST, "--plc", _directory(plc), "--recovery-key", recovery)
        listed = [line.split() for line in _command(folder, "accounts", store).splitlines()]
        did = next(words[0] for words in listed if len(words) > 1 and words[1] == handle and words[0].startswith("did:plc:"))
        said = _command(folder, "app-password", store, did, "create", "bench")
        passwords[handle] = re.search(r"\b[a-z2-7]{4}(?:-[a-z2-7]{4}){3}\b", said).group()
        people.append({"did": did, "handle": handle, "password": passwords[handle]})
    with open(os.path.join(folder, PASSWORDS), "w") as f:
        json.dump(passwords, f)
    return people


def start(folder, port, plc, cpus, log):
    command = ["taskset", "-c", cpus] if cpus else []
    command += [BINARY, "serve", os.path.join(folder, STORE), "--hostname", common.HOST, "--listen", f"127.0.0.1:{port}", "--plc", _directory(plc)]
    with open(log, "a") as out:
        proc = _Server(command, cwd=folder, env=_environment(folder), preexec_fn=_as_the_unit,
                       stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    proc.socket = os.path.join(folder, STORE + ".poke")
    common.wait_http(port, "/xrpc/_health", proc)
    _folders[port] = folder
    return proc


def sign_in(port, handle, password=None):
    """An access token: createSession with the app password that prepare had made for the handle."""
    with open(os.path.join(_folders[port], PASSWORDS)) as f:
        return common.sign_in(port, handle, json.load(f)[handle])
