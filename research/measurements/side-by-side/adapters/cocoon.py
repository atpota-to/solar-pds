"""Cocoon (Go, github.com/haileyok/cocoon) for the benchmark.

One process, one SQLite database with the blobs in it. Run as docker-compose.yaml and the
README run it: the same variables with the same values, but for the few named in settings().
The binary is built as the Dockerfile builds it (CGO_CFLAGS="-g -O2 -DHAVE_FDATASYNC=1",
-ldflags "-X main.Version=v0.17.1", nothing stripped).
"""
import os, secrets, subprocess
import common

NAME = "cocoon"
TITLE = "Cocoon"
VERSION = "v0.17.1"
MAX_ACCOUNTS = 0

BINARY = os.path.join(common.BIN, "cocoon")
# createAccount is limited to 100 in five minutes per address, and there is no switch for it.
# The server takes the address from X-Forwarded-For when a proxy on the loopback connects, so
# many accounts are made as from several clients. The addresses are for documentation only.
PER_CLIENT = 50


def secret(folder, name, size):
    """A secret that is made once and is the same at every start, as .env keeps it."""
    path = os.path.join(folder, "keys", name)
    if not os.path.exists(path):
        with open(path, "w") as f:
            f.write(secrets.token_hex(size))
    with open(path) as f:
        return f.read()


def settings(folder, port, plc):
    return {
        "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        "HOME": folder,
        # docker-compose.yaml's, with its defaults
        "COCOON_DID": f"did:web:{common.HOST}",
        "COCOON_HOSTNAME": common.HOST,
        "COCOON_ROTATION_KEY_PATH": os.path.join(folder, "keys", "rotation.key"),
        "COCOON_JWK_PATH": os.path.join(folder, "keys", "jwk.key"),
        "COCOON_CONTACT_EMAIL": "admin@bench.test",
        "COCOON_ADMIN_PASSWORD": secret(folder, "admin.password", 16),
        "COCOON_SESSION_SECRET": secret(folder, "session.secret", 32),
        "COCOON_SESSION_HS256": "false",
        "COCOON_DB_TYPE": "sqlite",
        "COCOON_DB_NAME": os.path.join(folder, "data", "cocoon.db"),
        "COCOON_BLOCKSTORE_VARIANT": "sqlite",
        "COCOON_S3_BACKUPS_ENABLED": "false",
        "COCOON_S3_BLOBSTORE_ENABLED": "false",
        # other than there
        "COCOON_ADDR": f"127.0.0.1:{port}",           # there ":8080"
        "COCOON_PLC_URL": plc,                        # there https://plc.directory
        "COCOON_REQUIRE_INVITE": "false",             # there true, the default
        "METRICS_LISTEN_ADDRESS": "127.0.0.1:6009",   # there 0.0.0.0:6009, the default
        # COCOON_RELAYS is left out, so nobody is notified; there https://bsky.network
    }


def start(folder, port, plc, cpus, log):
    pin = ["taskset", "-c", cpus] if cpus else []
    with open(log, "ab") as out:
        # The folder is the working directory, as godotenv would read an .env from there.
        proc = subprocess.Popen(pin + [BINARY, "run"], cwd=folder, env=settings(folder, port, plc),
                                stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    try:
        common.wait_http(port, "/xrpc/_health", proc)
    except BaseException:
        common.stop(proc)
        raise
    return proc


def create_account(port, handle, password, client):
    import http.client, json
    body = json.dumps({"handle": handle, "email": handle.split(".")[0] + "@bench.test", "password": password})
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
    c.request("POST", "/xrpc/com.atproto.server.createAccount", body,
              {"Host": common.HOST, "Content-Type": "application/json", "X-Forwarded-For": client})
    r = c.getresponse()
    out = r.read()
    c.close()
    if r.status != 200:
        raise RuntimeError(f"createAccount {handle}: {r.status} {out[:300]!r}")
    return json.loads(out)


def prepare(folder, port, plc, handles, password):
    for d in ("keys", "data"):
        os.makedirs(os.path.join(folder, d), exist_ok=True)
    # init-keys.sh
    for command, name in (("create-rotation-key", "rotation.key"), ("create-private-jwk", "jwk.key")):
        subprocess.run([BINARY, command, "--out", os.path.join(folder, "keys", name)], check=True, cwd=folder,
                       env={"PATH": "/usr/bin:/bin", "HOME": folder}, stdout=subprocess.DEVNULL)
    proc = start(folder, port, plc, None, os.path.join(folder, "prepare.log"))
    try:
        people = []
        for i, handle in enumerate(handles):
            a = create_account(port, handle, password, f"198.51.100.{1 + i // PER_CLIENT % 250}")
            people.append({"did": a["did"], "handle": a["handle"]})
        return people
    finally:
        common.stop(proc)
