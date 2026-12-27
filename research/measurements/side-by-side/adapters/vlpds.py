"""vlpds (Rust, by jazware) on one machine, with MinIO on the same disk as its object store.

vlpds keeps every durable byte in an S3 bucket. It has two stores and no third: an S3 endpoint, or
--memory, which keeps nothing. There is no "folder" store. So that a write is on this machine's
disk when it is answered, and nothing leaves the machine, the bucket is a MinIO server: the store
its own docker-compose, tests and benchmarks use. MinIO is a second process, given by helpers().
THIS IS NOT HOW ITS AUTHORS RUN IT IN PRODUCTION: there the bucket is at S3, R2 or GCS, and their
docs/operations/object-store.md lists MinIO as "For development and benchmarks".

THE NUMBERS OF VLPDS ALONE ARE NOT THE WHOLE COST. Memory, processor time and disk of
helpers(folder)[0] have to be added, and a bucket at S3 or R2 would be slower and not on this
machine at all (their own figures: about 30 ms and 255 ms for the PUT each write waits for).

Settings: the "tiny" profile of docs/operations/deploy.md and deploy/ansible, for "a personal or
small community PDS on a small VM", plus request limits off, no relay, no invites, no lookups at
bgp.tools. Production mode: no --dev-mode, real secrets, signing keys wrapped under a KEK, DIDs
registered at the directory.
"""
import atexit, datetime, hashlib, hmac, http.client, json, os, secrets, select, signal, subprocess, sys, threading, time

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from common import BIN, HERE, HOST, ask, stop, wait_http

NAME = "vlpds"
TITLE = "vlpds (Rust) + MinIO"
VERSION = "1.5.1 (0f579555807b, the published image), MinIO RELEASE.2025-10-15T17-29-55Z"
MAX_ACCOUNTS = 0
DURABLE = True  # because of MinIO on the disk; with --memory it would be False

VLPDS = os.environ.get("BENCH_VLPDS") or os.path.join(HERE, "src", "vlpds-image", "usr", "local", "bin", "vlpds")  # what its authors publish, for any x86-64
MINIO = os.path.join(HERE, "src", "vlpds-minio", "minio")
# The web pages of their own image ghcr.io/jazware/vlpds:1.5.1, which it reads into memory when it
# starts, as in production. Without them it serves a placeholder and is some megabytes smaller.
UI = os.path.join(HERE, "src", "vlpds-image", "usr", "share", "vlpds", "ui")
BUCKET, REGION = "vlpds", "us-east-1"

# The store of the last start(): {"proc", "folder", "watch"}. It lives as long as its vlpds.
_store = None
HELPERS = []
STORE_SECONDS = 0.0  # how much of the last start() went into starting MinIO


def _s3_port(port):
    return port + 6417  # 2583 -> 9000, MinIO's usual port


def _pin(cpus):
    return ["taskset", "-c", cpus] if cpus else []


def _read(folder, name):
    with open(os.path.join(folder, "secrets", name)) as f:
        return f.read().strip()


def _base_env(folder):
    return {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": folder, "TMPDIR": folder}


def _env(folder, port, plc):
    at = lambda name: os.path.join(folder, "secrets", name)
    env = _base_env(folder) | {
        # what every installation sets
        "VLPDS_LISTEN": f"127.0.0.1:{port}",
        "VLPDS_PUBLIC_URL": f"https://{HOST}",
        "VLPDS_HANDLE_DOMAIN": HOST,
        "VLPDS_SERVICE_DID": f"did:web:{HOST}",
        "VLPDS_NODE_ID": "single",
        "VLPDS_S3_ENDPOINT": f"http://127.0.0.1:{_s3_port(port)}",
        "VLPDS_S3_REGION": REGION,
        "VLPDS_S3_BUCKET": BUCKET,
        "VLPDS_PREFIX": "bench",
        "VLPDS_S3_ACCESS_KEY_FILE": at("s3-access-key"),
        "VLPDS_S3_SECRET_KEY_FILE": at("s3-secret-key"),
        "VLPDS_JWT_SECRET_FILE": at("jwt-secret"),
        "VLPDS_ADMIN_TOKEN_FILE": at("admin-token"),
        "VLPDS_INTERNAL_TOKEN_FILE": at("internal-token"),
        "VLPDS_KEK_FILE": at("kek"),
        "VLPDS_PLC_URL": plc,
        "VLPDS_PLC_MODE": "directory",
        "VLPDS_PLC_ROTATION_KEY_FILE": at("plc-rotation.key"),
        "VLPDS_CACHE_DIR": os.path.join(folder, "cache"),
        "RUST_LOG": "info,slatedb=warn",
        "VLPDS_LOG_FORMAT": "json",
        # the tiny profile (deploy.md "Profiles", roles/vlpds/defaults/main.yml)
        "VLPDS_SHARDS": "1",
        "VLPDS_LEASE_TTL_MS": "120000",
        "VLPDS_LEASE_RENEW_MS": "12000",
        "VLPDS_LEASE_SKEW_MS": "12000",
        "VLPDS_SLATEDB_MANIFEST_POLL": "60s",
        "VLPDS_DISK_CACHE_MB": "4096",
        "VLPDS_MEMORY_BUDGET_MB": "2560",  # the profile's container limit, which it reads from the cgroup
        "VLPDS_MAX_EXPORTS": "4",
        "VLPDS_FIREHOSE_MAX_BACKFILLS": "4",
        "VLPDS_LAZY_MST_NODE_CACHE_MB": "64",
        "VLPDS_FIREHOSE_MERGE_QUEUE_MB": "32",
        "VLPDS_FIREHOSE_MAX_LAG_MB": "64",
        "VLPDS_LIVE_RING_MB": "32",
        "VLPDS_BACKFILL_READAHEAD_MB": "16",
        "VLPDS_BACKFILL_CACHE_MB": "32",
        "VLPDS_FIREHOSE_THREADS": "1",
        # for the benchmark
        "VLPDS_NO_RATE_LIMITS": "true",
        "VLPDS_BLOB_UPLOADS_PER_DAY": "0",  # a limit of its own (500 for an account), which the above leaves on
        "VLPDS_CRAWLERS": "",
        "VLPDS_ASN_LOOKUP": "off",
    }
    if os.path.isdir(UI):
        env["VLPDS_UI_DIR"] = UI
    return env


def _s3(folder, port, method, path):
    """One signed request (AWS signature 4) with an empty body: its status and answer."""
    key, secret = _read(folder, "s3-access-key"), _read(folder, "s3-secret-key")
    host, empty = f"127.0.0.1:{_s3_port(port)}", hashlib.sha256(b"").hexdigest()
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    scope = f"{now[:8]}/{REGION}/s3/aws4_request"
    names = "host;x-amz-content-sha256;x-amz-date"
    asked = f"{method}\n{path}\n\nhost:{host}\nx-amz-content-sha256:{empty}\nx-amz-date:{now}\n\n{names}\n{empty}"
    text = f"AWS4-HMAC-SHA256\n{now}\n{scope}\n{hashlib.sha256(asked.encode()).hexdigest()}"
    k = ("AWS4" + secret).encode()
    for part in (now[:8], REGION, "s3", "aws4_request"):
        k = hmac.new(k, part.encode(), hashlib.sha256).digest()
    sign = hmac.new(k, text.encode(), hashlib.sha256).hexdigest()
    c = http.client.HTTPConnection("127.0.0.1", _s3_port(port), timeout=30)
    c.request(method, path, headers={
        "Host": host, "x-amz-content-sha256": empty, "x-amz-date": now,
        "Authorization": f"AWS4-HMAC-SHA256 Credential={key}/{scope}, SignedHeaders={names}, Signature={sign}"})
    r = c.getresponse(); out = r.read(); c.close()
    return r.status, out


def _start_store(folder, port, cpus, log):
    global _store, STORE_SECONDS
    _stop_store()
    began = time.monotonic()
    env = _base_env(folder) | {
        "MINIO_ROOT_USER": _read(folder, "s3-access-key"),
        "MINIO_ROOT_PASSWORD": _read(folder, "s3-secret-key"),
        "MINIO_BROWSER": "off",  # the web console, which nothing here opens
        "MINIO_UPDATE": "off",  # asks dl.min.io for a newer version, which is not reachable here
    }
    with open(log, "a") as out:
        proc = subprocess.Popen(
            _pin(cpus) + [MINIO, "server", "--address", f"127.0.0.1:{_s3_port(port)}", os.path.join(folder, "minio")],
            env=env, cwd=folder, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    _store = {"proc": proc, "folder": folder, "watch": None}
    # "live" answers before it can store anything, and "cluster" before it knows its keys.
    wait_http(_s3_port(port), "/minio/health/cluster", proc)
    while _s3(folder, port, "GET", "/")[0] != 200:
        if time.monotonic() - began > 60:
            raise RuntimeError("MinIO does not get ready")
        time.sleep(0.01)
    STORE_SECONDS = time.monotonic() - began


def _stop_store():
    global _store
    if _store:
        stop(_store["proc"])
        if _store["watch"]:
            _store["watch"].join(5)
        _store = None


def _watch(server, store):
    """Ends the store when its vlpds has ended, however that was stopped, so that it is not in the
    way of the next server. It sleeps in the kernel until then and does not reap the process."""
    fd = os.pidfd_open(server.pid)
    def wait():
        p = select.poll(); p.register(fd, select.POLLIN)
        while True:
            if p.poll():
                break
        os.close(fd)
        if store.poll() is None:
            store.send_signal(signal.SIGTERM)
    t = threading.Thread(target=wait, daemon=True, name="vlpds-store"); t.start()
    return t


atexit.register(_stop_store)


def start(folder, port, plc, cpus, log):
    global HELPERS
    """vlpds itself is returned. Its store runs on the same processors, and is in helpers(folder)."""
    _start_store(folder, port, cpus, log + ".minio")
    with open(log, "a") as out:
        proc = subprocess.Popen(
            _pin(cpus) + [VLPDS, "--firehose-ring-mb", "64"],  # the profile's one setting without a variable
            env=_env(folder, port, plc), cwd=folder, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    _store["watch"] = _watch(proc, _store["proc"])
    # After a clean stop it has its shard before it answers here. After a kill -9 it answers here in
    # about 12 seconds, but answers every account with 503 until its old lease (LEASE_TTL_MS) has run
    # out, some 119 seconds after the start. So no kill -9 between measurements.
    wait_http(port, "/xrpc/_health", proc)
    HELPERS = [_store["proc"]]
    return proc


def helpers(folder):
    """The MinIO of the last start(), if that was for this folder and it still runs."""
    return [_store["proc"]] if _store and _store["folder"] == folder and _store["proc"].poll() is None else []


def prepare(folder, port, plc, handles, password):
    for name in ("secrets", "cache", "minio"):
        os.mkdir(os.path.join(folder, name))
    def keep(name, value):
        with open(os.open(os.path.join(folder, "secrets", name), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o400), "w") as f:
            f.write(value + "\n")
    for name in ("jwt-secret", "admin-token", "internal-token", "kek"):
        keep(name, secrets.token_hex(32))
    keep("s3-access-key", "bench" + secrets.token_hex(6))
    keep("s3-secret-key", secrets.token_hex(20))
    # as in their "First deploy": a new rotation key, wrapped under the KEK
    made = subprocess.run([VLPDS, "--wrap-plc-rotation-key"], stdin=subprocess.DEVNULL, capture_output=True, text=True,
                          env=_base_env(folder) | {"VLPDS_KEK_FILE": os.path.join(folder, "secrets", "kek")})
    if made.returncode != 0:
        raise RuntimeError(f"--wrap-plc-rotation-key: {made.stderr[-400:]}")
    keep("plc-rotation.key", made.stdout.strip())

    log = os.path.join(folder, "prepare.log")
    _start_store(folder, port, None, log + ".minio")
    status, out = _s3(folder, port, "PUT", f"/{BUCKET}")
    if status != 200:
        raise RuntimeError(f"MinIO makes no bucket: {status} {out[:300]!r}")
    proc = start(folder, port, plc, None, log)
    people = []
    try:
        for handle in handles:
            out = ask(port, "POST", "com.atproto.server.createAccount",
                      body={"handle": handle, "email": handle.split(".")[0] + "@mail.bench.test", "password": password})
            people.append({"did": out["did"], "handle": out["handle"]})
    finally:
        stop(proc)
        _stop_store()
    return people
