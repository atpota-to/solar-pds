"""Pegasus (OCaml, github.com/futurGH/pegasus) for the benchmark.

One process, no helpers: a database for the server (data/pegasus.db), a SQLite file for each
account (data/store/did_plc_....db) and the blobs as files (data/blobs/). Run as its
docker-compose.yaml and README run it: the same variables with the same values, but for the
few named in _settings(). There it listens behind Caddy; here nothing is in front of it.

What the program leaves no choice about:
  - It listens on 0.0.0.0. Only the port can be set.
  - Writes are limited per account, in memory, anew at each start: see LIMITS. createSession
    is limited to 30 in five minutes and 300 a day for a handle from one address.
  - The DID directory's address is written into it as https://plc.directory, which cannot be
    reached here. createAccount takes a "did" that exists already and then asks no directory,
    so prepare registers each did:plc with the benchmark's directory itself: first an
    operation with the server's rotation key alone, then, once the account is there, one with
    what the server says of it (com.atproto.identity.getRecommendedDidCredentials), so that
    the directory has the key that signs the commits. Both are signed with the rotation key.
    The server does look for plc.directory, in vain, where it needs another's DID document:
    describeRepo, importRepo, proxying to an AppView. None of those is measured, but
    some reads of a record beside writes end there too and are answered with 400.

To know when reading its numbers: several writes at once to one account are not kept apart. Of
those, some are answered with 500 ("database is locked"), and some that are answered with 200
are missing from the signed tree afterwards. One writer to an account loses nothing.

The binary is built here from the source as it is, by its Dockerfile's `dune build --release`
with the pinned dune and OCaml 5.4.1. This network refuses three hosts and two links of its
dune.lock, so 26 of its packages come, in the same versions,
from their authors' repositories on GitHub or Ubuntu's source archive. The result is within
1,400 bytes of the authors' own binary of this commit (ghcr.io/futurgh/pegasus). It needs the
system's libsqlite3, libssl, libcrypto, libgmp, libev and libpcre (apt: libev4 libpcre3 ...).
"""
import base64, hashlib, http.client, json, os, secrets, subprocess, sys, urllib.parse

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import common

BINARY = os.path.join(common.BIN, "pegasus")
GEN_KEYS = os.path.join(common.BIN, "pegasus-gen-keys")
NAME = "pegasus"
TITLE = "Pegasus"
VERSION = "commit 95bb2c2 (2 December 2026)"
MAX_ACCOUNTS = 0
HELPERS = []

# In the source (bin/main.ml), without a switch.
LIMITS = {"points_an_hour": 5_000, "points_a_day": 35_000, "create": 3, "update": 2, "delete": 1,
          "creates_an_hour": 1_666, "for_each": "account", "anew": "restart"}

SECRETS = "secrets.json"


# ── the did:plc of an account ────────────────────────────────────────────────

P = 2**256 - 2**32 - 977
N = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBAAEDCE6AF48A03BBFD25E8CD0364141
G = (0x79BE667EF9DCBBAC55A06295CE870B07029BFCDB2DCE28D959F2815B16F81798, 0x483ADA7726A3C4655DA4FBFC0E1108A8FD17B448A68554199C47D08FFB10D4B8)
B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def _add(a, b):
    if a is None: return b
    if b is None: return a
    if a[0] == b[0] and (a[1] + b[1]) % P == 0: return None
    m = 3 * a[0] * a[0] * pow(2 * a[1], -1, P) if a == b else (b[1] - a[1]) * pow(b[0] - a[0], -1, P)
    x = (m * m - a[0] - b[0]) % P
    return x, (m * (a[0] - x) - a[1]) % P


def _times(k):
    at, point = None, G
    while k:
        if k & 1: at = _add(at, point)
        point, k = _add(point, point), k >> 1
    return at


def _private(multikey):
    """The number in a secp256k1 private key as gen-keys writes it: z, base58, two bytes of kind."""
    n = 0
    for c in multikey[1:]: n = n * 58 + B58.index(c)
    raw = n.to_bytes(34, "big")
    if raw[:2] != b"\x81\x26": raise RuntimeError(f"not a secp256k1 key: {raw[:2].hex()}")
    return int.from_bytes(raw[2:], "big")


def _did_key(private):
    x, y = _times(private)
    n, out = int.from_bytes(bytes([0xE7, 0x01, 2 + y % 2]) + x.to_bytes(32, "big"), "big"), ""
    while n: n, i = divmod(n, 58); out = B58[i] + out
    return "did:key:z" + out


def _cbor(v):
    """DAG-CBOR of what a PLC operation holds: maps, lists, text and null."""
    def head(kind, n): return bytes([kind << 5 | n]) if n < 24 else bytes([kind << 5 | 24, n]) if n < 256 else bytes([kind << 5 | 25]) + n.to_bytes(2, "big")
    if v is None: return b"\xf6"
    if isinstance(v, str): return head(3, len(v.encode())) + v.encode()
    if isinstance(v, list): return head(4, len(v)) + b"".join(map(_cbor, v))
    return head(5, len(v)) + b"".join(_cbor(k) + _cbor(v[k]) for k in sorted(v, key=lambda k: (len(k.encode()), k.encode())))


def _b32(raw): return base64.b32encode(raw).decode().lower().rstrip("=")


def _register(plc, private, credentials, did=None, prev=None):
    """Signs an operation and hands it to the directory: (did, the operation's CID)."""
    op = {"type": "plc_operation", **credentials, "prev": prev}
    z = int.from_bytes(hashlib.sha256(_cbor(op)).digest(), "big")
    r = s = 0
    while not (r and s):
        k = secrets.randbelow(N - 1) + 1
        r = _times(k)[0] % N
        s = pow(k, -1, N) * (z + r * private) % N
    op["sig"] = base64.urlsafe_b64encode(r.to_bytes(32, "big") + min(s, N - s).to_bytes(32, "big")).decode().rstrip("=")
    digest = hashlib.sha256(_cbor(op)).digest()
    did = did or "did:plc:" + _b32(digest)[:24]
    to = urllib.parse.urlsplit(plc)
    c = http.client.HTTPConnection("127.0.0.1", to.port, timeout=30)
    c.request("POST", "/" + did, json.dumps(op), {"Host": to.netloc, "Content-Type": "application/json"})
    answer = c.getresponse(); out = answer.read(); c.close()
    if answer.status != 200: raise RuntimeError(f"the DID directory: {answer.status} {out[:300]!r}")
    return did, "b" + _b32(b"\x01\x71\x12\x20" + digest)


# ── the adapter ──────────────────────────────────────────────────────────────

def _settings(folder, port):
    with open(os.path.join(folder, SECRETS)) as f: made = json.load(f)
    return {
        "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        **made,                                        # the keys of gen-keys and the admin's password
        "PDS_HOSTNAME": common.HOST,
        "PDS_LOG_LEVEL": "info",                       # the default
        "PDS_DATA_DIR": "./data",                      # the default, in the working directory
        "PDS_S3_BLOBS_ENABLED": "false",               # the default
        "PDS_S3_BACKUPS_ENABLED": "false",             # the default
        # Not as there:
        "PDS_PORT": str(port),                         # there 8008
        "PDS_INVITE_CODE_REQUIRED": "false",           # there true
        # There https://bsky.network. Empty means that too, so a relay cannot be left out: this
        # is an address where nothing listens. It is asked at the first write after a start and
        # then at most every 20 minutes, beside the write, and one line is logged.
        "PDS_CRAWLERS": "http://127.0.0.1:9",
    }


def prepare(folder, port, plc, handles, password):
    made = subprocess.run([GEN_KEYS], stdin=subprocess.DEVNULL, capture_output=True, text=True, check=True, timeout=60).stdout
    keys = dict(line.split("=", 1) for line in made.split())
    keys["PDS_ADMIN_PASSWORD"] = secrets.token_hex(16)
    with open(os.path.join(folder, SECRETS), "w") as f: json.dump(keys, f, indent=1)
    os.chmod(os.path.join(folder, SECRETS), 0o600)
    private = _private(keys["PDS_ROTATION_KEY_MULTIBASE"]); rotation = _did_key(private)
    people = []
    proc = start(folder, port, plc, None, os.path.join(folder, "prepare.log"))
    try:
        for handle in handles:
            did, cid = _register(plc, private, {"rotationKeys": [rotation], "verificationMethods": {"atproto": rotation}, "alsoKnownAs": ["at://" + handle],
                "services": {"atproto_pds": {"type": "AtprotoPersonalDataServer", "endpoint": "https://" + common.HOST}}})
            it = common.ask(port, "POST", "com.atproto.server.createAccount", body={"email": handle.split(".")[0] + "@" + common.HOST, "handle": handle, "password": password, "did": did})
            if it["did"] != did: raise RuntimeError(f"createAccount: {it['did']} and not {did}")
            _register(plc, private, common.ask(port, "GET", "com.atproto.identity.getRecommendedDidCredentials", token=it["accessJwt"]), did, cid)
            people.append({"did": did, "handle": it["handle"]})
    finally:
        common.stop(proc)
    return people


def start(folder, port, plc, cpus, log):
    # plc is not used: see above.
    command = (["taskset", "-c", cpus] if cpus else []) + [BINARY, "serve"]
    with open(log, "a") as out:
        proc = subprocess.Popen(command, cwd=folder, env=_settings(folder, port), stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    common.wait_http(port, "/xrpc/_health", proc)
    return proc
