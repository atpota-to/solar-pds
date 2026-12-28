"""Bluesky's reference PDS (TypeScript, @atproto/pds), set up as its container image runs it.

src/ref-app holds the package from npm (a copy of src/ref with better-sqlite3's own prebuilt binary for
Node 24 instead of the one for Node 22) and index.ts, the image's /app/index.ts unchanged. It is started
with the command, the environment and the Node version of ghcr.io/bluesky-social/pds (0.4.7001, revision
8265d0f8, whose own package is 0.7.1), and with the settings its installer.sh writes to pds.env. What
differs from the installer's is marked below.
"""
import json, os, secrets, subprocess, sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from common import HERE, HOST, ask, stop, wait_http

NAME = "reference"
TITLE = "Bluesky's reference PDS"
NODE = os.path.join(HERE, "src", "node-ref", "bin", "node")
APP = os.path.join(HERE, "src", "ref-app")
VERSION = json.load(open(os.path.join(APP, "node_modules", "@atproto", "pds", "package.json")))["version"]
MAX_ACCOUNTS = 0


def settings(folder, port, plc):
    with open(os.path.join(folder, "secrets.json")) as f:
        env = json.load(f)
    data = os.path.join(folder, "pds")
    env.update({
        # The image's environment
        "NODE_ENV": "production",
        "UV_USE_IO_URING": "0",
        "PDS_SPACES_MIGRATION_JITTER_WINDOW_MS": "0",
        "PDS_PORT": str(port),
        # What installer.sh writes to pds.env
        "PDS_HOSTNAME": HOST,
        "PDS_DATA_DIRECTORY": data,
        "PDS_BLOBSTORE_DISK_LOCATION": os.path.join(data, "blocks"),
        "PDS_BLOB_UPLOAD_LIMIT": "314572800",
        "PDS_DID_PLC_URL": plc,
        "LOG_ENABLED": "true",
        # The same settings as the installer's with names that lead nowhere: Bluesky's AppView and moderation
        "PDS_BSKY_APP_VIEW_URL": "https://appview.bench.test",
        "PDS_BSKY_APP_VIEW_DID": "did:web:appview.bench.test",
        "PDS_REPORT_SERVICE_URL": "https://mod.bench.test",
        "PDS_REPORT_SERVICE_DID": "did:web:mod.bench.test",
        # Not as the installer has them: it turns rate limits on, asks for invite codes and names a relay
        # (PDS_CRAWLERS, left out here)
        "PDS_RATE_LIMITS_ENABLED": "false",
        "PDS_UNSAFE_DISABLE_INVITE_CODES": "true",
        "PATH": os.path.dirname(NODE) + ":/usr/bin:/bin",
        "HOME": folder,
    })
    return env


def start(folder, port, plc, cpus, log):
    cmd = (["taskset", "-c", cpus] if cpus else []) + [NODE, "--enable-source-maps", "index.ts"]
    with open(log, "a") as out:
        proc = subprocess.Popen(cmd, cwd=APP, env=settings(folder, port, plc), stdin=subprocess.DEVNULL,
                                stdout=out, stderr=subprocess.STDOUT)
    try:
        wait_http(port, "/xrpc/_health", proc)
    except BaseException:
        stop(proc)
        raise
    return proc


def prepare(folder, port, plc, handles, password):
    os.mkdir(os.path.join(folder, "pds"), 0o700)
    with open(os.path.join(folder, "secrets.json"), "w") as f:
        json.dump({
            "PDS_JWT_SECRET": secrets.token_hex(16),
            "PDS_ADMIN_PASSWORD": secrets.token_hex(16),
            # Any 32 bytes below the order of the curve, which this one's first byte sees to
            "PDS_PLC_ROTATION_KEY_K256_PRIVATE_KEY_HEX": "7f" + secrets.token_hex(31),
        }, f)
    proc = start(folder, port, plc, None, os.path.join(folder, "prepare.log"))
    try:
        people = []
        for handle in handles:
            made = ask(port, "POST", "com.atproto.server.createAccount", body={
                "handle": handle, "email": handle.split(".")[0] + "@bench.test", "password": password})
            people.append({"did": made["did"], "handle": made["handle"]})
        return people
    finally:
        stop(proc)
