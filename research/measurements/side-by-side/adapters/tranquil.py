"""Tranquil PDS (Rust, AGPL-3.0) with PostgreSQL, its default store, and blobs in a folder.

Its code was not read for this: the project that this comparison is made for is under another
licence. What is here comes from its README, docs/, example.toml, compose files, Dockerfile and
deploy/, and from what it answers and does when it runs. See also tranquil_store.py, which is
this same file with its embedded database.

Set as docs/2_INSTALL_CONTAINERS.md and docker-compose.prod.yaml have it: a config file with a
hostname, three secrets and the database's address, and everything else at its default. What
differs is marked in _config(). PostgreSQL is given the settings that their compose file and
quadlet give it, which are none but a user, a password and a database. It is version 16 and not
the 18 of their compose file. It is one HELPER, the postmaster; its other processes are children of
it, so count common.family([helper.pid]), and Pss instead of RSS, which has the shared memory in it
once for each of them.

It has no lexicons of its own: at the first write of a kind it asks DNS and https://plc.directory for
the lexicon, whatever [plc] says, and believes only the certificates built into it. In a closed
network it finds none, takes the record unchecked and answers validationStatus "unknown".
"""
import atexit, email, json, os, pwd, re, secrets, signal, socketserver, subprocess, sys, threading, time

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import common

NAME = "tranquil"
TITLE = "Tranquil PDS + PostgreSQL"
VERSION = "0.10.0, commit 56f0d0af7b64, PostgreSQL 16.16"
MAX_ACCOUNTS = 0
STORE = "postgres"  # tranquil_store.py sets "tranquil-store"
HELPERS = []

BINARY = os.path.join(common.BIN, "tranquil-server")
# Its web pages, built in its frontend/ with pnpm. The container image has them in /var/lib/tranquil-pds/frontend.
WEB = os.path.join(common.HERE, "src", "tranquil-pds", "frontend", "dist")
PG = "/usr/lib/postgresql/16/bin"
PG_USER, DB_USER, DB = "postgres", "tranquil_pds", "pds"  # the last two as in docker-compose.prod.yaml
ENV = {"PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "LANG": "C.UTF-8"}


def _pin(cpus):
    return ["taskset", "-c", cpus] if cpus else []


def _secret(folder, name):
    with open(os.path.join(folder, "secrets.json")) as f:
        return json.load(f)[name]


# ── PostgreSQL ───────────────────────────────────────────────────────────────

def _pg_port(port):
    return port + 2849  # 2583 -> 5432, its usual port


def _as_postgres(*more):
    """It refuses to run as root. The folders above this one are open to root alone, so it keeps the
    one right to read past that. setpriv execs, so the pid stays."""
    return ["setpriv", "--reuid", PG_USER, "--regid", PG_USER, "--clear-groups", "--bounding-set", "-all,+dac_read_search",
            "--inh-caps", "-all,+dac_read_search", "--ambient-caps", "-all,+dac_read_search", *more]


def _own(folder):
    """A copy made by root belongs to root."""
    who, top = pwd.getpwnam(PG_USER), os.path.join(folder, "postgres")
    if os.stat(os.path.join(top, "PG_VERSION")).st_uid != who.pw_uid:
        for d, _, files in os.walk(top):
            for f in [d] + [os.path.join(d, f) for f in files]:
                os.lchown(f, who.pw_uid, who.pw_gid)


def _make_postgres(folder, port):
    """What the postgres image does at its first start: initdb with a user and a password, then
    CREATE DATABASE. Nothing in postgresql.conf is changed."""
    who, data, pw = pwd.getpwnam(PG_USER), os.path.join(folder, "postgres"), os.path.join(folder, "pw")
    os.mkdir(data, 0o700)
    os.chown(data, who.pw_uid, who.pw_gid)
    with open(pw, "w") as f:
        f.write(_secret(folder, "database") + "\n")
    done = subprocess.run(_as_postgres(PG + "/initdb", "-D", data, "--username", DB_USER, "--pwfile", pw, "--auth-host", "scram-sha-256", "--auth-local", "trust"),
                          env=ENV, cwd="/", stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    os.unlink(pw)
    if done.returncode:
        raise RuntimeError(f"initdb: {done.stdout[-800:]}")
    proc = _start_postgres(folder, port, None, os.path.join(folder, "prepare.log.postgres"))
    try:
        subprocess.run([PG + "/createdb", "-h", "127.0.0.1", "-p", str(_pg_port(port)), "-U", DB_USER, DB],
                       env=ENV | {"PGPASSWORD": _secret(folder, "database")}, cwd="/", check=True, stdin=subprocess.DEVNULL)
    finally:
        common.stop(proc)


def _start_postgres(folder, port, cpus, log):
    data = os.path.join(folder, "postgres")
    _own(folder)
    # Over TCP, as in their compose file. No Unix socket: the path here is too long for one, and a
    # socket could not be copied with the folder. It ends with whoever started it, whatever happens.
    cmd = _pin(cpus) + _as_postgres("--pdeathsig", "INT", PG + "/postgres", "-D", data, "-p", str(_pg_port(port)),
                                    "-c", "listen_addresses=127.0.0.1", "-c", "unix_socket_directories=")
    with open(log, "a") as out:
        proc = subprocess.Popen(cmd, env=ENV, cwd="/", stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    began = time.monotonic()
    while True:  # as pg_ctl does: the last line of postmaster.pid says when it takes connections
        try:
            with open(os.path.join(data, "postmaster.pid")) as f:
                lines = f.read().split("\n")
            if int(lines[0]) == proc.pid and len(lines) > 7 and lines[7].strip() == "ready":
                return proc
        except (OSError, ValueError):
            pass
        if proc.poll() is not None or time.monotonic() - began > 90:
            common.stop(proc)
            raise SystemExit(f"PostgreSQL does not start, see {log}")
        time.sleep(0.005)


@atexit.register
def _stop_helpers():
    for h in HELPERS:
        common.stop(h)
    HELPERS.clear()


# ── the server ───────────────────────────────────────────────────────────────

def _config(folder, port, plc, mail=None):
    """config.toml, written at every start: the ports and the directory's address are the caller's."""
    s = lambda name: json.dumps(_secret(folder, name))
    out = f"""
[server]
hostname = "{common.HOST}"
host = "127.0.0.1"
port = {port}
# Not the defaults: the benchmark asks for these two everywhere.
invite_code_required = false
disable_rate_limiting = true
# Not its default either: the DID directory of the benchmark is on this machine, and no DID can be
# registered there without this.
allow_private_fetch = true

[secrets]
jwt_secret = {s("jwt")}
dpop_secret = {s("dpop")}
master_key = {s("master")}

[plc]
directory_url = "{plc}"

[firehose]
# Not the default, which is eight relays.
crawlers = []

[storage]
repo_backend = "{STORE}"
"""
    if STORE == "postgres":
        out += f"""
[database]
url = "postgres://{DB_USER}:{_secret(folder, "database")}@127.0.0.1:{_pg_port(port)}/{DB}"
"""
    if mail:
        out += f"""
[email]
from_address = "pds@bench.test"
[email.smarthost]
host = "127.0.0.1"
port = {mail}
tls = "none"
"""
    path = os.path.join(folder, "config.toml")
    with open(path, "w") as f:
        f.write(out)
    return path


def _serve(folder, port, plc, cpus, log, mail=None):
    env = ENV | {"HOME": folder, "BLOB_STORAGE_PATH": os.path.join(folder, "blobs")}
    if STORE != "postgres":
        env["TRANQUIL_STORE_DATA_DIR"] = os.path.join(folder, "store")
    if os.path.isdir(WEB):
        env["FRONTEND_DIR"] = WEB
    cmd = _pin(cpus) + [BINARY, "--config", _config(folder, port, plc, mail)]
    with open(log, "a") as out:
        proc = subprocess.Popen(cmd, cwd=folder, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    try:
        common.wait_http(port, "/xrpc/_health", proc)
    except BaseException:
        common.stop(proc)
        raise
    return proc


def start(folder, port, plc, cpus, log, mail=None):
    """The server. PostgreSQL is started before it, on the same processors, and is in HELPERS."""
    _stop_helpers()
    if STORE == "postgres":
        HELPERS.append(_start_postgres(folder, port, cpus, log + ".postgres"))
    try:
        return _serve(folder, port, plc, cpus, log, mail)
    except BaseException:
        _stop_helpers()
        raise


# ── the accounts ─────────────────────────────────────────────────────────────

class _Mail(socketserver.StreamRequestHandler):
    """A mail server that keeps what it is given. Only prepare() has one."""
    def handle(self):
        say = lambda line: (self.wfile.write(line.encode() + b"\r\n"), self.wfile.flush())
        say("220 mail.bench.test")
        while line := self.rfile.readline():
            word = line.strip().upper()
            if word.startswith((b"EHLO", b"HELO")): say("250 mail.bench.test")
            elif word == b"DATA":
                say("354 go on")
                text = b""
                while (line := self.rfile.readline()) not in (b".\r\n", b""): text += line
                self.server.letters.append(email.message_from_bytes(text))
                say("250 taken")
            elif word == b"QUIT": say("221 bye"); return
            else: say("250 ok")


def prepare(folder, port, plc, handles, password):
    """The accounts through its own API. It lets nobody sign in or write before they have confirmed
    their address, unless a switch is set that its authors advise against. So as not to change what a
    write has to pass, the switch is left alone: here, and here only, the server has a mail server, and
    each account sends back the code it was mailed. start() knows no mail."""
    with open(os.path.join(folder, "secrets.json"), "w") as f:
        json.dump({name: secrets.token_urlsafe(48) for name in ("jwt", "dpop", "master")} | {"database": secrets.token_hex(16)}, f)
    for name in ("blobs",) if STORE == "postgres" else ("blobs", "store"):
        os.mkdir(os.path.join(folder, name))
    if STORE == "postgres":
        _make_postgres(folder, port)
    post = socketserver.ThreadingTCPServer(("127.0.0.1", 0), _Mail)
    post.daemon_threads, post.letters = True, []
    threading.Thread(target=post.serve_forever, daemon=True).start()
    proc, people = None, []
    try:
        proc = start(folder, port, plc, None, os.path.join(folder, "prepare.log"), post.server_address[1])
        for handle in handles:
            address = handle.split(".")[0] + "@bench.test"
            made = common.ask(port, "POST", "com.atproto.server.createAccount", body={"handle": handle, "email": address, "password": password})
            began, code = time.monotonic(), None
            while not code:
                if time.monotonic() - began > 60:
                    raise RuntimeError(f"no code was mailed to {address}")
                time.sleep(0.05)
                code = next((re.search(r"code is:\s+(\S+)", m.get_payload(decode=True).decode()).group(1) for m in list(post.letters)
                             if m["To"] == address and m["Subject"].startswith("Verify your account")), None)
            common.ask(port, "POST", "com.atproto.server.confirmEmail", body={"email": address, "token": code}, token=made["accessJwt"])
            people.append({"did": made["did"], "handle": made["handle"]})
    finally:
        if proc:
            common.stop(proc)
        _stop_helpers()
        post.shutdown()
        post.server_close()
    return people
