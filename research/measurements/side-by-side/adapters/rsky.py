"""rsky-pds (Rust, by Blacksky), as its README and Dockerfile say to run it on one machine:
one process, SQLite files and a blob folder under PDS_DATA_DIRECTORY, JSON logs at info.

Settings are environment variables only. What is set here and why:
  - the seven the Dockerfile calls "Required env": PDS_DATA_DIRECTORY, PDS_HOSTNAME, PDS_SERVICE_DID,
    PDS_JWT_KEY_K256_PRIVATE_KEY_HEX, PDS_REPO_SIGNING_KEY_K256_PRIVATE_KEY_HEX,
    PDS_PLC_ROTATION_KEY_K256_PRIVATE_KEY_HEX, PDS_DPOP_SECRET (and PDS_ADMIN_PASS);
  - PDS_BLOBSTORE_DISK_LOCATION, because blobs need a disk folder or S3;
  - for the closed network and the benchmark: PDS_PORT, PDS_DID_PLC_URL (the stub),
    PDS_INVITE_REQUIRED=false, PDS_UPLOAD_SPOOL_DIR (its default is under /tmp, the same disk here).
Everything else is left unset and so at its default: no rate limits (PDS_RATE_LIMITS_ENABLED is
false by default), no relay (PDS_CRAWLERS), no mail, no OTLP export, no AppView, RUST_LOG info.
"""
import json, os, secrets, subprocess

import common

NAME = "rsky"
TITLE = "rsky-pds (Blacksky, Rust)"
VERSION = "1.16.0 (e4ba62d46ac1)"
MAX_ACCOUNTS = 0

BINARY = os.path.join(common.BIN, "rsky-pds")


def _settings(folder, port, plc):
    with open(os.path.join(folder, "keys.json")) as f:
        keys = json.load(f)
    # a clean environment: nothing of the caller's (RUST_LOG, ROCKET_*, OTEL_*, proxies) reaches it
    return {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": folder,
        **keys,
        "PDS_PORT": str(port),
        "PDS_HOSTNAME": common.HOST,
        "PDS_SERVICE_DID": "did:web:" + common.HOST,
        "PDS_DATA_DIRECTORY": os.path.join(folder, "data"),
        "PDS_BLOBSTORE_DISK_LOCATION": os.path.join(folder, "data", "blobs"),
        "PDS_UPLOAD_SPOOL_DIR": os.path.join(folder, "spool"),
        "PDS_DID_PLC_URL": plc,
        "PDS_INVITE_REQUIRED": "false",
    }


def prepare(folder, port, plc, handles, password):
    os.makedirs(os.path.join(folder, "data"), exist_ok=True)
    path = os.path.join(folder, "keys.json")
    with open(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as f:
        json.dump({
            "PDS_JWT_KEY_K256_PRIVATE_KEY_HEX": _k256(),
            "PDS_REPO_SIGNING_KEY_K256_PRIVATE_KEY_HEX": _k256(),
            "PDS_PLC_ROTATION_KEY_K256_PRIVATE_KEY_HEX": _k256(),
            "PDS_DPOP_SECRET": secrets.token_hex(32),
            "PDS_ADMIN_PASS": secrets.token_hex(16),
        }, f)
    proc = start(folder, port, plc, None, os.path.join(folder, "prepare.log"))
    try:
        people = []
        for handle in handles:
            made = common.ask(port, "POST", "com.atproto.server.createAccount", body={
                "handle": handle, "password": password,
                "email": handle.split(".")[0] + "@" + common.HOST})
            people.append({"did": made["did"], "handle": made["handle"]})
        return people
    finally:
        common.stop(proc)


def start(folder, port, plc, cpus, log):
    cmd = (["taskset", "-c", cpus] if cpus else []) + [BINARY]  # taskset execs: the pid stays
    with open(log, "ab") as out:
        proc = subprocess.Popen(cmd, cwd=folder, env=_settings(folder, port, plc),
                                stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    try:
        common.wait_http(port, "/xrpc/_health", proc)
    except BaseException:
        common.stop(proc)
        raise
    return proc


def _k256():
    """A private key of secp256k1: 1 <= key < order."""
    order = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBAAEDCE6AF48A03BBFD25E8CD0364141
    return f"{1 + secrets.randbelow(order - 1):064x}"
