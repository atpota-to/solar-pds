"""rustproto 0.4.0 (Rust), a PDS for one account.

prepare() does what its operator does: InstallDb and InstallConfig on the command line, then
its admin pages (/admin/config, /admin/actions) for the names, the key pair, the repo and
the activation. Two things are not done there, because the server cannot do them:
  - it never writes to a DID directory, so the did:plc is made and registered here, with the
    signing key the server made;
  - its "generate user password" button only makes a random password, so the one asked for is
    put into its ConfigProperty table, hashed the way the server hashes it.
The public key it writes down is not compressed (65 bytes, where atproto wants 33), so the one
registered is worked out from the private key. The server never reads it to sign.

Its createSession never looks at its own UserHandle: it asks https://AppViewHostName (by
default public.api.bsky.app) which DID the handle has. In a closed network that has no
answer, and it says 200 with an empty accessJwt. So start() keeps a small stand-in for that
one call on https://localhost:2599, as a thread of the calling Python process, and
AppViewHostName points there. The server uses it only to sign in with a handle.
sign_in() below does without it: createSession takes the DID as the identifier too.
"""
import base64, hashlib, http.client, http.server, json, os, re, secrets, shutil, sqlite3, ssl
import subprocess, sys, threading, urllib.parse

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import common

NAME, TITLE, VERSION, MAX_ACCOUNTS = "rustproto", "rustproto", "0.4.0", 1
EXE = os.path.join(common.BIN, "rustproto")
APPVIEW_PORT = 2599
SYSTEM_CAS = "/etc/ssl/certs/ca-certificates.crt"


# ── the stand-in for the AppView's resolveHandle ─────────────────────────────

class _AppView(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        url = urllib.parse.urlsplit(self.path)
        handle = urllib.parse.parse_qs(url.query).get("handle", [""])[0]
        did = self.server.dids.get(handle) if url.path == "/xrpc/com.atproto.identity.resolveHandle" else None
        body = json.dumps({"did": did} if did else {"error": "InvalidRequest", "message": "Unable to resolve handle"}).encode()
        self.send_response(200 if did else 400)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_): pass


def _appview(folder):
    """One per Python process, kept on `common` because an adapter can be loaded twice."""
    server = getattr(common, "_rustproto_appview", None)
    if server is None:
        server = http.server.ThreadingHTTPServer(("127.0.0.1", APPVIEW_PORT), _AppView)
        server.dids, server.tls = {}, ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        server.socket = server.tls.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        common._rustproto_appview = server
    server.tls.load_cert_chain(os.path.join(folder, "appview.crt"), os.path.join(folder, "appview.key"))
    with open(os.path.join(folder, "accounts.json")) as f:
        server.dids.update({p["handle"]: p["did"] for p in json.load(f)})


def _certificate(folder):
    """A certificate for the stand-in, and the system's list of CAs with it added. The list
    stays whole because the server reads all of it again at every sign-in."""
    crt, key = os.path.join(folder, "appview.crt"), os.path.join(folder, "appview.key")
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-days", "3650",
                    "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost", "-keyout", key, "-out", crt],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    with open(os.path.join(folder, "cas.crt"), "wb") as out:
        for name in (SYSTEM_CAS, crt):
            with open(name, "rb") as f: shutil.copyfileobj(f, out)


# ── a did:plc with the server's own key ──────────────────────────────────────

P = 2**256 - 2**224 + 2**192 + 2**96 - 1
N = 0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551
G = (0x6B17D1F2E12C4247F8BCE6E563A440F277037D812DEB33A0F4A13945D898C296, 0x4FE342E2FE1A7F9B8EE7EB4A7C0F9E162BCE33576B315ECECBB6406837BF51F5)


def _add(a, b):
    if a is None: return b
    if b is None: return a
    if a[0] == b[0] and (a[1] + b[1]) % P == 0: return None
    m = (3 * a[0] * a[0] - 3) * pow(2 * a[1], -1, P) if a == b else (b[1] - a[1]) * pow(b[0] - a[0], -1, P)
    x = (m * m - a[0] - b[0]) % P
    return x, (m * (a[0] - x) - a[1]) % P


def _times(k):
    at, point = None, G
    while k:
        if k & 1: at = _add(at, point)
        point, k = _add(point, point), k >> 1
    return at


def _sign(key, data):
    """ECDSA on P-256 over SHA-256, the lower S, as r || s."""
    z = int.from_bytes(hashlib.sha256(data).digest(), "big")
    while True:
        k = secrets.randbelow(N - 1) + 1
        r = _times(k)[0] % N
        s = pow(k, -1, N) * (z + r * key) % N
        if r and s: return r.to_bytes(32, "big") + min(s, N - s).to_bytes(32, "big")


def _cbor(v):
    """DAG-CBOR of what a PLC operation holds: maps, lists, text and null."""
    def head(kind, n): return bytes([kind << 5 | n]) if n < 24 else bytes([kind << 5 | 24, n]) if n < 256 else bytes([kind << 5 | 25]) + n.to_bytes(2, "big")
    if v is None: return b"\xf6"
    if isinstance(v, str): return head(3, len(v.encode())) + v.encode()
    if isinstance(v, list): return head(4, len(v)) + b"".join(map(_cbor, v))
    return head(5, len(v)) + b"".join(_cbor(k) + _cbor(v[k]) for k in sorted(v, key=lambda k: (len(k), k)))


B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def _private(multibase):
    n = 0
    for c in multibase[1:]: n = n * 58 + B58.index(c)
    return int.from_bytes(n.to_bytes(34, "big")[2:], "big")


def _did_key(private):
    x, y = _times(private)
    n, out = int.from_bytes(bytes([0x80, 0x24, 2 + y % 2]) + x.to_bytes(32, "big"), "big"), ""
    while n: n, i = divmod(n, 58); out = B58[i] + out
    return "did:key:z" + out


def _register(plc, handle, private):
    key = _did_key(private)
    op = {"type": "plc_operation", "rotationKeys": [key], "verificationMethods": {"atproto": key}, "alsoKnownAs": ["at://" + handle],
          "services": {"atproto_pds": {"type": "AtprotoPersonalDataServer", "endpoint": "https://" + common.HOST}}, "prev": None}
    op["sig"] = base64.urlsafe_b64encode(_sign(private, _cbor(op))).decode().rstrip("=")
    did = "did:plc:" + base64.b32encode(hashlib.sha256(_cbor(op)).digest()).decode().lower()[:24]
    to = urllib.parse.urlsplit(plc)
    c = http.client.HTTPConnection("127.0.0.1", to.port, timeout=30)
    c.request("POST", "/" + did, json.dumps(op), {"Host": to.netloc, "Content-Type": "application/json"})
    r = c.getresponse(); out = r.read(); c.close()
    if r.status != 200: raise RuntimeError(f"the DID directory: {r.status} {out[:300]!r}")
    return did


# ── the adapter ──────────────────────────────────────────────────────────────

def _run(folder, command, *more):
    r = subprocess.run([EXE, "/command", command, "/dataDir", folder, *more], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, check=True)
    if "[ERROR]" in r.stdout.upper(): raise RuntimeError(f"{command}: {r.stdout[-2000:]}")
    return r.stdout


def _config(folder, key, value=None):
    db = sqlite3.connect(os.path.join(folder, "pds", "pds.db"), timeout=30)
    try:
        if value is not None:
            with db: db.execute("INSERT OR REPLACE INTO ConfigProperty (Key, Value) VALUES (?, ?)", (key, value))
        row = db.execute("SELECT Value FROM ConfigProperty WHERE Key = ?", (key,)).fetchone()
        return row and row[0]
    finally: db.close()


def prepare(folder, port, plc, handles, password):
    [handle] = handles
    _certificate(folder)
    _run(folder, "InstallDb")
    said = _run(folder, "InstallConfig", "/listenScheme", "http", "/listenHost", "127.0.0.1", "/listenPort", str(port))
    admin = re.search(r"admin password: (\S+)", said).group(1)
    proc = _spawn(folder, port, None, os.path.join(folder, "prepare.log"))
    try:
        def form(path, cookie=None, **fields):
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
            headers = {"Host": common.HOST, "Content-Type": "application/x-www-form-urlencoded"}
            if cookie: headers["Cookie"] = cookie
            c.request("POST", path, urllib.parse.urlencode(fields), headers)
            r = c.getresponse(); r.read(); c.close()
            if r.status != 303 or (cookie and r.getheader("Location") == "/admin/login"): raise RuntimeError(f"{path} {fields}: {r.status}")
            for k, v in r.getheaders():
                if k.lower() == "set-cookie" and "_error=" in v: raise RuntimeError(f"{path} {fields}: {urllib.parse.unquote(v)}")
            return r.getheader("Set-Cookie")
        me = form("/admin/login", username="admin", password=admin).split(";")[0]
        names = {"PdsHostname": common.HOST, "PdsDid": "did:web:" + common.HOST, "PdsAvailableUserDomain": common.HOST,
                 "UserHandle": handle, "UserEmail": "owner@" + common.HOST, "AppViewHostName": f"localhost:{APPVIEW_PORT}"}
        for key, value in names.items(): form("/admin/config", me, key=key, value=value)
        form("/admin/actions", me, action="generatekeypair")
        did = _register(plc, handle, _private(_config(folder, "UserPrivateKeyMultibase")))
        form("/admin/config", me, key="UserDid", value=did)
        form("/admin/actions", me, action="installuserrepo", confirm_text="this will delete my repo")
        form("/admin/actions", me, action="activateaccount")
    finally: common.stop(proc)
    salt = os.urandom(16)
    _config(folder, "UserHashedPassword", base64.b64encode(salt + hashlib.pbkdf2_hmac("sha256", password.encode(), salt, 100_000, 32)).decode())
    people = [{"did": did, "handle": handle}]
    with open(os.path.join(folder, "accounts.json"), "w") as f: json.dump(people, f)
    return people


def _spawn(folder, port, cpus, log):
    env = {k: v for k, v in os.environ.items() if not k.lower().endswith("_proxy")}
    env["SSL_CERT_FILE"] = os.path.join(folder, "cas.crt")
    env.pop("SSL_CERT_DIR", None)
    cmd = (["taskset", "-c", cpus] if cpus else []) + [EXE, "/command", "RunPds", "/dataDir", folder]
    with open(log, "a") as out:
        proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT, env=env)
    common.wait_http(port, "/xrpc/_health", proc)
    return proc


def start(folder, port, plc, cpus, log):
    # plc is not used: the directory's address is written into the program as https://plc.directory.
    _appview(folder)
    return _spawn(folder, port, cpus, log)


def sign_in(port, handle, password=common.PASSWORD):
    """With the DID, which needs no answer from an AppView."""
    [repo] = common.ask(port, "GET", "com.atproto.sync.listRepos")["repos"]
    return common.sign_in(port, repo["did"], password)
