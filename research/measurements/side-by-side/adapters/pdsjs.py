"""pds.js 2.5.2 (Chad Miller), its Node server: @pdsjs/node on Node 22 with better-sqlite3.

It is a library: the author's own way to run it is a few lines that call createServer({dbPath,
blobsDir, jwtSecret, ...}) and listen(). Those lines are written to serve.mjs in the folder.
One server holds one account; its first-run sign-up (/account/onboarding/create) makes it.
"""
import http.client, json, os, secrets, subprocess, sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from common import HERE, HOST, stop, wait_http

NAME = "pdsjs"
TITLE = "pds.js"
NODE = "/opt/node22/bin/node"
PACKAGE = os.path.join(HERE, "src", "pdsjs", "node_modules", "@pdsjs", "node")
VERSION = json.load(open(os.path.join(PACKAGE, "package.json")))["version"]
MAX_ACCOUNTS = 1  # core/src/handlers/xrpc-server.js: "This server already hosts an account"

# Every option left out here has the library's default: no relay, no mailer, no backups, no
# account application, no spaces, none of the optional extensions.
SERVE = """import { createServer } from %s;

const { listen } = await createServer({
  dbPath: process.env.PDS_DB_PATH,
  blobsDir: process.env.PDS_BLOBS_DIR,
  jwtSecret: process.env.JWT_SECRET,
  password: process.env.PDS_PASSWORD,
  hostname: process.env.PDS_HOSTNAME,
  plcUrl: process.env.PLC_URL,
  port: Number(process.env.PORT),
});
await listen();
""" % json.dumps("file://" + os.path.join(PACKAGE, "src", "index.js"))


def start(folder, port, plc, cpus, log):
    with open(os.path.join(folder, "settings.json")) as f:
        env = json.load(f)
    env.update(PATH=os.environ.get("PATH", "/usr/bin:/bin"), HOME=folder, NODE_ENV="production",
               PDS_DB_PATH=os.path.join(folder, "pds.db"), PDS_BLOBS_DIR=os.path.join(folder, "blobs"),
               PDS_HOSTNAME=HOST, PLC_URL=plc, PORT=str(port))
    cmd = (["taskset", "-c", cpus] if cpus else []) + [NODE, os.path.join(folder, "serve.mjs")]
    with open(log, "a") as out:
        proc = subprocess.Popen(cmd, cwd=folder, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    try:
        wait_http(port, "/xrpc/_health", proc)
    except BaseException:
        stop(proc)
        raise
    return proc


def prepare(folder, port, plc, handles, password):
    if len(handles) != 1:
        raise SystemExit("pds.js holds one account")
    with open(os.path.join(folder, "serve.mjs"), "w") as f:
        f.write(SERVE)
    with open(os.path.join(folder, "settings.json"), "w") as f:
        json.dump({"JWT_SECRET": secrets.token_hex(32), "PDS_PASSWORD": password}, f)
    os.mkdir(os.path.join(folder, "blobs"))
    proc = start(folder, port, plc, None, os.path.join(folder, "prepare.log"))
    try:
        people = []
        for handle in handles:
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
            c.request("POST", "/account/onboarding/create", json.dumps({"handle": handle, "password": password}),
                      {"Host": HOST, "Content-Type": "application/json"})
            r = c.getresponse()
            body = r.read()
            c.close()
            if r.status != 200:
                raise SystemExit(f"no account: {r.status} {body[:300]!r}")
            made = json.loads(body)
            people.append({"did": made["did"], "handle": made["handle"]})
        return people
    finally:
        stop(proc)
