// Node 22: node:http + built-in node:sqlite (DatabaseSync).
import http from 'node:http';
import { DatabaseSync } from 'node:sqlite';

const db = new DatabaseSync(process.env.DB || 'bench.db');
db.exec(`PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
  CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v BLOB);
  INSERT OR IGNORE INTO kv VALUES ('hello', x'00');`);
const stmt = db.prepare('SELECT count(*) AS n FROM kv');

http.createServer((req, res) => {
  if (req.url === '/health') {
    const { n } = stmt.get();
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(`{"ok":true,"rows":${n}}\n`);
  } else {
    res.writeHead(404); res.end('not found\n');
  }
}).listen(Number(process.env.PORT || 8080), '127.0.0.1');
