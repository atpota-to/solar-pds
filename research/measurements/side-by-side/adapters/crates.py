"""The PDS of atproto-crates (Rust, MIT, by Nick Gerakines), as Dockerfile.pds and
docs/deploy-railway.md say to run it: one process, everything under PDS_DATA_DIRECTORY, one
SQLite file for each account (its blobs in it) and one for the server, the log on stdout.

Settings are environment variables only, and the environment is made here: nothing of the
caller's reaches the server. What is set, and why:
  - what the deployment guide sets for every server: PDS_PRODUCTION=true, PDS_DURABILITY_PROFILE=sql
    (production refuses the other one; it says where the replay guard and the rate limits are
    counted, not how records are written), PDS_DATA_DIRECTORY, PDS_HOSTNAME, PDS_SERVICE_DID,
    PDS_SERVICE_HANDLE_DOMAINS, PDS_JWT_SECRET, PDS_ADMIN_PASSWORD, PDS_DID_PLC_URL (here the stub);
  - PDS_PORT and PDS_BIND for the benchmark (the image binds to 0.0.0.0);
  - for the benchmark only: every PDS_RATE_LIMIT* that is on by default is 0, which is off.
What the guide has and this does not, since there is no internet and nobody to ask: PDS_CRAWLERS,
mail, PDS_INVITE_REQUIRED=true (its default is false), PDS_TRUSTED_PROXY_HOPS, an AppView.
RUST_LOG is not set, so its own default is in force: "info,atproto_pds=debug", which the guide
calls verbose and says to quieten with RUST_LOG=info if one wants to.
"""
import json, os, secrets, subprocess, sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import common

BINARY = os.path.join(common.BIN, "pds")
NAME = "crates"
TITLE = "atproto-crates PDS (Rust)"
VERSION = "0.16.0-rc.2, commit d65d0899d2"
MAX_ACCOUNTS = 0

DATA, SECRETS = "data", "secrets.json"
RATE_LIMITS = ("PDS_RATE_LIMIT", "PDS_RATE_LIMIT_AUTH", "PDS_RATE_LIMIT_SPACE_WRITE_HOUR", "PDS_RATE_LIMIT_SPACE_WRITE_DAY",
               "PDS_RATE_LIMIT_NOTIFY_REPO_UPDATE_HOUR", "PDS_RATE_LIMIT_NOTIFY_REPO_UPDATE_DAY")


def _environment(folder, port, plc):
    with open(os.path.join(folder, SECRETS)) as f:
        kept = json.load(f)
    return {
        "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": folder,
        "PDS_PRODUCTION": "true",
        "PDS_DURABILITY_PROFILE": "sql",
        "PDS_DATA_DIRECTORY": os.path.join(folder, DATA),
        "PDS_HOSTNAME": common.HOST,
        "PDS_SERVICE_DID": "did:web:" + common.HOST,
        "PDS_SERVICE_HANDLE_DOMAINS": common.HOST,
        "PDS_DID_PLC_URL": plc,
        "PDS_BIND": "127.0.0.1",
        "PDS_PORT": str(port),
        **{name: "0" for name in RATE_LIMITS},
        **kept,
    }


def prepare(folder, port, plc, handles, password):
    os.mkdir(os.path.join(folder, DATA))  # production refuses to start without the volume
    with open(os.open(os.path.join(folder, SECRETS), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
        json.dump({"PDS_JWT_SECRET": secrets.token_hex(32), "PDS_ADMIN_PASSWORD": secrets.token_hex(16)}, f)
    log = os.path.join(folder, "prepare.log")
    proc = start(folder, port, plc, None, log)
    try:
        people = []
        for handle in handles:
            made = common.ask(port, "POST", "com.atproto.server.createAccount", body={
                "handle": handle, "email": handle.split(".")[0] + "@" + common.HOST, "password": password})
            people.append({"did": made["did"], "handle": made["handle"]})
    finally:
        common.stop(proc, 40)  # it gives itself 25 seconds to drain
    os.unlink(log)  # it names this folder's path, and the folder may be copied
    return people


def start(folder, port, plc, cpus, log):
    command = (["taskset", "-c", cpus] if cpus else []) + [BINARY]  # taskset execs: the pid stays
    with open(log, "ab") as out:
        proc = subprocess.Popen(command, cwd=folder, env=_environment(folder, port, plc),
                                stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    try:
        common.wait_http(port, "/xrpc/_health", proc)
    except BaseException:
        common.stop(proc)
        raise
    return proc
