"""What the adapters, the self-test and the measuring script share."""
import base64, http.client, importlib.util, json, os, signal, socket, struct, subprocess, time, urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
BIN = os.path.join(HERE, "bin")
PLC_PORT = 2582
PLC = f"http://plc.bench.test:{PLC_PORT}"
HOST = "pds.bench.test"
PASSWORD = "bench-Password-1234"


def adapter(name):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, "adapters", name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def start_plc(folder, cpus=None):
    """The directory of DIDs, in memory, with a log so that it knows them after a restart."""
    cmd = (["taskset", "-c", cpus] if cpus else []) + [os.path.join(BIN, "plcstub"), "-addr", f"127.0.0.1:{PLC_PORT}", "-log", os.path.join(folder, "plc.jsonl")]
    proc = subprocess.Popen(cmd, stdout=open(os.path.join(folder, "plc.log"), "a"), stderr=subprocess.STDOUT)
    wait_http(PLC_PORT, "/_health", proc)
    return proc


def wait_http(port, path, proc=None, seconds=90, every=0.001, host=HOST):
    began = time.monotonic()
    while True:
        try:
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            c.request("GET", path, headers={"Host": host})
            r = c.getresponse(); r.read(); c.close()
            if r.status == 200:
                return time.monotonic() - began
        except OSError:
            pass
        except http.client.HTTPException:
            pass
        if proc is not None and proc.poll() is not None:
            raise SystemExit(f"it ended with {proc.returncode} before it answered")
        if time.monotonic() - began > seconds:
            raise SystemExit(f"no answer on {port}{path}")
        time.sleep(every)


def stop(proc, seconds=20):
    if proc.poll() is None:
        proc.send_signal(signal.SIGTERM)
        try:
            proc.wait(seconds)
        except subprocess.TimeoutExpired:
            proc.kill(); proc.wait()


def stop_all(module, proc):
    """The server, and then what runs beside it."""
    if proc is not None: stop(proc)
    for h in getattr(module, "HELPERS", []): stop(h)
    module.HELPERS = []


def family(pids):
    """These processes and all that they started."""
    parents = {}
    for p in os.listdir("/proc"):
        if p.isdigit():
            try: parents[int(p)] = int(open(f"/proc/{p}/stat").read().rpartition(")")[2].split()[1])
            except OSError: pass
    out, new = set(pids), set(pids)
    while new:
        new = {p for p, up in parents.items() if up in new} - out; out |= new
    return sorted(out)


def enter(module, port, who, password=PASSWORD):
    """A token by the server's own way to one, or by createSession."""
    return module.sign_in(port, who, password) if hasattr(module, "sign_in") else sign_in(port, who, password)


def call(port, method, nsid, params=None, body=None, token=None, raw=None, ctype=None, timeout=180):
    """One request on a connection of its own: (status, headers, bytes)."""
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    path = "/xrpc/" + nsid + ("?" + urllib.parse.urlencode(params, doseq=True) if params else "")
    headers = {"Host": HOST}
    if token: headers["Authorization"] = "Bearer " + token
    data = None
    if raw is not None: data, headers["Content-Type"] = raw, ctype or "application/octet-stream"
    elif body is not None: data, headers["Content-Type"] = json.dumps(body).encode(), "application/json"
    c.request(method, path, data, headers)
    r = c.getresponse(); out = r.read(); h = {k.lower(): v for k, v in r.getheaders()}
    c.close()
    return r.status, h, out


def ask(port, method, nsid, **more):
    status, _, out = call(port, method, nsid, **more)
    if status != 200:
        raise RuntimeError(f"{nsid}: {status} {out[:300]!r}")
    return json.loads(out) if out[:1] in (b"{", b"[") else out


def sign_in(port, who, password=PASSWORD):
    return ask(port, "POST", "com.atproto.server.createSession", body={"identifier": who, "password": password})["accessJwt"]


def post(n, text=None):
    """The n-th post, the same for every server."""
    words = "the sun was out all day and the battery is full again so the little server stays awake tonight".split()
    s = text or " ".join(words[(n * 7 + i * 3) % len(words)] for i in range(8 + n % 23)) + f" {n}"
    t = 1_780_000_000 + n * 37
    return {"$type": "app.bsky.feed.post", "text": s[:300], "langs": ["en"], "createdAt": time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(t))}


class Firehose:
    def __init__(self, port, cursor=None):
        self.s = socket.create_connection(("127.0.0.1", port), timeout=20)
        q = f"?cursor={cursor}" if cursor is not None else ""
        self.s.sendall(f"GET /xrpc/com.atproto.sync.subscribeRepos{q} HTTP/1.1\r\nHost: {HOST}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {base64.b64encode(os.urandom(16)).decode()}\r\n\r\n".encode())
        self.buf = b""
        while b"\r\n\r\n" not in self.buf:
            piece = self.s.recv(65536)
            if not piece: raise RuntimeError("firehose closed")
            self.buf += piece
        head, self.buf = self.buf.split(b"\r\n\r\n", 1)
        if b" 101 " not in head.split(b"\r\n")[0]: raise RuntimeError(head[:200])
    def _need(self, n):
        while len(self.buf) < n:
            piece = self.s.recv(65536)
            if not piece: raise RuntimeError("firehose closed")
            self.buf += piece
    def frame(self):
        while True:
            self._need(2); op, n, at = self.buf[0] & 15, self.buf[1] & 127, 2
            if n == 126: self._need(4); n, at = struct.unpack(">H", self.buf[2:4])[0], 4
            elif n == 127: self._need(10); n, at = struct.unpack(">Q", self.buf[2:10])[0], 10
            self._need(at + n); body, self.buf = self.buf[at:at + n], self.buf[at + n:]
            if op in (1, 2, 0): return body
    def until(self, needle, seconds=20):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            f = self.frame()
            if needle in f: return f
        raise RuntimeError("the event did not come")
    def close(self): self.s.close()
