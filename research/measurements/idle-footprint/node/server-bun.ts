// Bun: Bun.serve + built-in bun:sqlite.
import { Database } from 'bun:sqlite';

const db = new Database(process.env.DB || 'bench.db');
db.exec(`PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
  CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v BLOB);
  INSERT OR IGNORE INTO kv VALUES ('hello', x'00');`);
const stmt = db.query('SELECT count(*) AS n FROM kv');

Bun.serve({
  hostname: '127.0.0.1',
  port: Number(process.env.PORT || 8080),
  fetch(req) {
    if (new URL(req.url).pathname === '/health') {
      const { n } = stmt.get() as { n: number };
      return new Response(`{"ok":true,"rows":${n}}\n`, { headers: { 'content-type': 'application/json' } });
    }
    return new Response('not found\n', { status: 404 });
  },
});
