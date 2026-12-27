"""zds (Zig, MIT), as its Dockerfile and docs/operations.md run it: the one program, one SQLite
file and a folder of blobs, set by ZDS_* environment variables. Not in a container here: the
image's command, zds-start, does nothing but `exec zds` when no Litestream replica is set.

What docs/operations.md and docs/configuration.md ask of a public host is set as there:
ZDS_PUBLIC_URL, the JWT secret and the PLC rotation key from files (32 random bytes as hex
each, as its openssl lines make them), ZDS_ADMIN_TOKEN, ZDS_HANDLE_DOMAINS, and ZDS_DB and
ZDS_BLOBSTORE_PATH under one data folder, as the image has them under /data.

What differs from production, each because the benchmark has no internet:
  ZDS_CRAWLERS=""     no relay to ask for a crawl; the documented off switch
  ZDS_PLC_DIRECTORY   the stub in the place of https://plc.directory
  ZDS_HOST=127.0.0.1  the program's own default; the image says 0.0.0.0
  no mail settings    a mail would fail; none of what is measured sends one
  no Litestream and no blob mirror: both are optional and off unless a bucket is named
  no proxy for HTTPS in front: the benchmark speaks to port `port` directly
Everything else is the default: log level info (to stderr, here the log file), 4 reading
connections, 32 MiB of cache for whole-repo exports, invites not required, spaces off.
There is no switch for rate limits, and none is on repo writes or on createSession.
"""
import json, os, secrets, subprocess, sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import common

BINARY = os.path.join(common.BIN, "zds")
NAME = "zds"
TITLE = "zds"
VERSION = "0.31.12, commit c514cbcf3c24, ReleaseSafe, x86_64-linux-gnu"
MAX_ACCOUNTS = 0

HELPERS = []  # nothing runs beside it


def _environment(folder, port, plc):
    """Only names of files are kept in the folder: every path is made anew at each start."""
    data, kept = os.path.join(folder, "data"), os.path.join(folder, "secrets")
    return {
        "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": folder, "LANG": "C.UTF-8",
        "ZDS_HOST": "127.0.0.1",
        "ZDS_PORT": str(port),
        "ZDS_DB": os.path.join(data, "zds.sqlite3"),
        "ZDS_BLOBSTORE_PATH": os.path.join(data, "blobs"),
        "ZDS_PUBLIC_URL": f"https://{common.HOST}",
        "ZDS_HANDLE_DOMAINS": f".{common.HOST}",
        "ZDS_JWT_SECRET_FILE": os.path.join(kept, "jwt_secret"),
        "ZDS_PLC_ROTATION_KEY_FILE": os.path.join(kept, "plc_rotation_key"),
        "ZDS_ADMIN_TOKEN_FILE": os.path.join(kept, "admin_token"),
        "ZDS_PLC_DIRECTORY": plc,
        "ZDS_CRAWLERS": "",
    }


def start(folder, port, plc, cpus, log):
    command = (["taskset", "-c", cpus] if cpus else []) + [BINARY]
    with open(log, "a") as out:
        proc = subprocess.Popen(command, cwd=folder, env=_environment(folder, port, plc),
                                stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    common.wait_http(port, "/xrpc/_health", proc)
    return proc


def prepare(folder, port, plc, handles, password):
    """The secrets, then the accounts over the public API (invites are not required by default)."""
    os.mkdir(os.path.join(folder, "data"))
    os.mkdir(os.path.join(folder, "secrets"), 0o700)
    for name in ("jwt_secret", "plc_rotation_key", "admin_token"):
        with open(os.path.join(folder, "secrets", name), "w") as f:
            f.write(secrets.token_hex(32) + "\n")
    proc = start(folder, port, plc, None, os.path.join(folder, "prepare.log"))
    people = []
    try:
        for handle in handles:
            made = common.ask(port, "POST", "com.atproto.server.createAccount", body={
                "handle": handle, "email": handle.split(".")[0] + "@bench.test", "password": password})
            people.append({"did": made["did"], "handle": made["handle"]})
    finally:
        common.stop(proc)
    return people
