// The reference PDS, @atproto/pds, and the reference PLC directory,
// @did-plc/server with its in-memory database, on this machine, for Solar PDS
// to move accounts to and from in tests. The PDS is in development mode, so it
// speaks plain HTTP; its handles end in .test; it has an AppView address that
// answers nothing, so that it keeps preferences itself; and it sends no email:
// the codes it would send are in its account database.
//
//   node run.mjs <data directory>
//
// With ORACLE_HOSTNAME set, the PDS believes that it is https://<that name>,
// as OAuth needs it to: it still listens on this machine, without TLS.
//
// Prints `plc <url> pds <url>` once both are listening. Test use only.
import crypto from 'node:crypto'
import net from 'node:net'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import { PDS, envToCfg, envToSecrets, readEnv } from '@atproto/pds'
const require = createRequire(import.meta.url)
const { Database, PlcServer } = require('@did-plc/server')

const freePort = () => new Promise((resolve) => {
  const s = net.createServer()
  s.listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => resolve(port)) })
})
const dir = process.argv[2]
fs.mkdirSync(`${dir}/blobs`, { recursive: true })
const plc = PlcServer.create({ db: Database.mock(), port: await freePort() })
const plcServer = await plc.start()
const plcUrl = `http://127.0.0.1:${plcServer.address().port}`
const port = await freePort()
const hostname = process.env.ORACLE_HOSTNAME
Object.assign(process.env, {
  PDS_HOSTNAME: hostname ?? 'localhost',
  PDS_PORT: String(port),
  PDS_DEV_MODE: String(!hostname),
  PDS_DATA_DIRECTORY: dir,
  PDS_BLOBSTORE_DISK_LOCATION: `${dir}/blobs`,
  PDS_DID_PLC_URL: plcUrl,
  PDS_JWT_SECRET: crypto.randomBytes(16).toString('hex'),
  PDS_ADMIN_PASSWORD: 'admin-pass',
  PDS_PLC_ROTATION_KEY_K256_PRIVATE_KEY_HEX: crypto.randomBytes(32).toString('hex'),
  PDS_INVITE_REQUIRED: 'false',
  PDS_SERVICE_HANDLE_DOMAINS: '.test',
  PDS_BSKY_APP_VIEW_URL: 'http://127.0.0.1:9',
  PDS_BSKY_APP_VIEW_DID: 'did:web:appview.invalid',
  LOG_ENABLED: 'false',
})
const env = readEnv()
const pds = await PDS.create(envToCfg(env), envToSecrets(env))
await pds.start()
console.log(`plc ${plcUrl} pds http://localhost:${port}`)
