"""millipds (Python, MIT, David Buchanan), as its docs/DEPLOY.md and docs/ACCOUNTS.md run it: a
virtual environment made with Ubuntu's own Python (3.12), millipds put into it with pip from its
git repository, `millipds init HOSTNAME` once, and then `millipds run` in the folder that has
data/millipds.sqlite3. One process, one thread that does the work, one SQLite file with the
pictures in it. Its README calls it a work in progress, for testing or experimentation. On 27
December 2026 the newest commit of its repository was the one used here. The packages are the
newest that pip found that day, since its pyproject.toml names hardly any versions; its own 79
tests pass with them. pip has to compile one of them (cbrrr), so GCC and Python's headers are
needed once, which its dockerfile says and docs/DEPLOY.md does not.

The accounts are made as docs/ACCOUNTS.md says: its test_data/create_identity.sh makes two keys
(P-256, its default) and a did:plc and sends that to the directory, and `millipds account create`
adds the account with the signing key. millipds has no createAccount and never has the
rotation key. The two keys are made in a temporary folder, "the local machine" of that document.

What differs from its author's instructions:
  --listen_host, --listen_port   its own switches, and how its dockerfile runs it, in place of
                      --sock_path. In production nginx has the TLS and speaks to a unix socket;
                      nginx is left out, as the proxy in front is for every server here
  no systemd, and no user of its own; the same command in the same kind of folder
  the PLC stub in place of https://plc.directory for create_identity.sh. The server
                      itself has that address written into the code (static_config.py) and no
                      setting for it. It asks there only for the DID of a service that a request
                      names in an atproto-proxy header, and nothing measured sends one
  --bsky_appview_pfx  its own setting, by `millipds config`: the stand-in for the AppView at
                      http://100.64.0.1:2590. It refuses to connect to any address that Python
                      calls private, 127.0.0.1 too (ssrf.py). 100.64.0.0/10 is not among those
                      and belongs to nobody on the internet; loup.py gives it to the loopback.
                      The AppView's DID stays did:web:api.bsky.app
  --unsafe_password   where a person would type the password twice
  no relay is asked for a crawl, and no handle is "changed" to itself, which the document has
                      one do so that a first #identity event goes out

Left as they are because there is no setting: every request is logged to stderr, with Python's
logging at DEBUG, and SQLite has synchronous=FULL (its library's default) with a write-ahead log.
Every change of records opens the database anew, so that a post has two forced writes: the log, and the
folder it is in. There are no rate limits, no limit of exports at once, and no record is checked
against a lexicon, even when the request says validate: true. An app that names the AppView in an
atproto-proxy header, as Bluesky's does, gets 500 in this closed network, because millipds then
looks up the AppView's DID on the internet; the timeline that is measured is asked for without one.
At SIGTERM it ends at once, since it has no handler for it: nothing is tidied up.
"""
import os, shutil, subprocess, sys, tempfile

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import common

NAME, TITLE, MAX_ACCOUNTS = "millipds", "millipds", 0
SOURCE = os.path.join(common.HERE, "src", "millipds")
VENV = os.path.join(common.HERE, "src", "millipds-venv")
VERSION = "commit faf0c36 (9 October 2025), CPython 3.12.3, aiohttp 3.14.5, apsw 3.55.0.0"
APPVIEW = "http://100.64.0.1:2590"  # round.py has its stand-in listen there for this server


def _environment(folder):
    """What `source ~/.venv/bin/activate` changes, for a user whose home is the folder."""
    return {"PATH": os.path.join(VENV, "bin") + ":/usr/local/bin:/usr/bin:/bin", "VIRTUAL_ENV": VENV, "HOME": folder, "LANG": "C.UTF-8"}


def _do(folder, *command, cwd=None):
    r = subprocess.run(command, cwd=cwd or folder, env=_environment(folder), stdin=subprocess.DEVNULL, capture_output=True, text=True)
    if r.returncode:
        raise SystemExit(f"{command[:3]}: {r.returncode} {(r.stderr or r.stdout)[-500:]}")
    return r.stdout


def start(folder, port, plc, cpus, log):
    command = (["taskset", "-c", cpus] if cpus else []) + [os.path.join(VENV, "bin", "millipds"), "run", "--listen_host=127.0.0.1", f"--listen_port={port}"]
    with open(log, "a") as out:
        proc = subprocess.Popen(command, cwd=folder, env=_environment(folder), stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    common.wait_http(port, "/xrpc/_health", proc)
    return proc


def prepare(folder, port, plc, handles, password):
    _do(folder, "millipds", "init", common.HOST)
    _do(folder, "millipds", "config", f"--bsky_appview_pfx={APPVIEW}")
    people, local = [], tempfile.mkdtemp(prefix="millipds-keys-")
    try:
        for handle in handles:
            _do(folder, "sh", os.path.join(SOURCE, "test_data", "create_identity.sh"), handle, f"https://{common.HOST}", plc, cwd=local)
            with open(os.path.join(local, f"{handle}_did.txt")) as f:
                did = f.read().strip()
            _do(folder, "curl", "-sSf", f"{plc}/{did}")  # the script does not notice when the directory says no
            _do(folder, "millipds", "account", "create", did, handle, f"--signing_key={local}/{handle}_repo_key.pem", f"--unsafe_password={password}")
            people.append({"did": did, "handle": handle})
    finally:
        shutil.rmtree(local, ignore_errors=True)
    return people
