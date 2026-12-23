// The reference PDS and the reference PLC directory, for a test that runs
// several servers inside itself (`../spaces`). `run.mjs` runs one of each as
// a program instead. Whoever uses this puts their own `fetch` in place
// first, since the PDS takes it up as it is loaded, and says in LOG_ENABLED
// whether it is to keep a log. Test use only.
import crypto from 'node:crypto'
import fs from 'node:fs'
import net from 'node:net'
import { createRequire } from 'node:module'
import { PDS, envToCfg, envToSecrets, readEnv } from '@atproto/pds'
const require = createRequire(import.meta.url)
const { Database, PlcServer } = require('@did-plc/server')
// Makes a DID, and changes one.
export const plc = require('@did-plc/lib')

const freePort = () => new Promise((resolve) => {
  const s = net.createServer()
  s.listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => resolve(port)) })
})

// The address of a new directory, which forgets everything when it stops.
export const startDirectory = async () => {
  const server = PlcServer.create({ db: Database.mock(), port: await freePort() })
  const { port } = (await server.start()).address()
  return `http://127.0.0.1:${port}`
}

// A PDS that is https://<hostname> to the world and listens here without
// TLS, with what it keeps in `folder`. It is not in development mode, which
// would have it take plain HTTP for good and check its own answers; only its
// guard against addresses inside a network is off, since every name leads to
// this machine. Accounts have handles under `domain`. It sends no email: the
// codes it would send are in its account database. To start one again on the
// folder it had, give it the `secrets` it had too, which are given back.
export const startPds = async ({ hostname, domain, folder, directory, secrets }) => {
  fs.mkdirSync(`${folder}/blobs`, { recursive: true })
  const port = await freePort()
  secrets ??= {
    PDS_JWT_SECRET: crypto.randomBytes(16).toString('hex'),
    PDS_PLC_ROTATION_KEY_K256_PRIVATE_KEY_HEX: crypto.randomBytes(32).toString('hex'),
  }
  Object.assign(process.env, secrets, {
    PDS_HOSTNAME: hostname,
    PDS_PORT: String(port),
    PDS_DEV_MODE: 'false',
    PDS_DISABLE_SSRF_PROTECTION: 'true',
    PDS_DATA_DIRECTORY: folder,
    PDS_BLOBSTORE_DISK_LOCATION: `${folder}/blobs`,
    PDS_DID_PLC_URL: directory,
    PDS_ADMIN_PASSWORD: 'admin-pass',
    PDS_INVITE_REQUIRED: 'false',
    PDS_SERVICE_HANDLE_DOMAINS: domain,
    PDS_BSKY_APP_VIEW_URL: 'http://127.0.0.1:9',
    PDS_BSKY_APP_VIEW_DID: 'did:web:appview.invalid',
  })
  const env = readEnv()
  const pds = await PDS.create(envToCfg(env), envToSecrets(env))
  await pds.start()
  return { address: `http://127.0.0.1:${port}`, pds, secrets }
}
