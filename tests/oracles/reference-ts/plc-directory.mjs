// The reference PLC directory, `@did-plc/server`, with its in-memory
// database, on this machine: what Solar PDS sends a DID's operations to in
// tests, in place of plc.directory. It checks each operation as the real
// directory does, with the same library.
//
//   node plc-directory.mjs
//
// Prints `listening on <host:port>` once it is listening. Test use only.

import { createRequire } from 'node:module'

const require = createRequire(import.meta.url)
const { Database, PlcServer } = require('@did-plc/server')

const server = PlcServer.create({ db: Database.mock(), port: 0 })
const listening = await server.start()
console.log(`listening on 127.0.0.1:${listening.address().port}`)
