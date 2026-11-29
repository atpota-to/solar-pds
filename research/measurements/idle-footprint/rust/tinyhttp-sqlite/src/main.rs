// tiny_http (no async runtime) + rusqlite(bundled). Requests are handled on the
// main thread; tiny_http runs its own acceptor thread and connection task pool.
use rusqlite::Connection;
use tiny_http::{Response, Server};

fn open_db() -> Connection {
    let path = std::env::var("DB").unwrap_or_else(|_| "bench.db".into());
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
         CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v BLOB);
         INSERT OR IGNORE INTO kv VALUES ('hello', x'00');",
    )
    .unwrap();
    conn
}

fn main() {
    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8080);
    let conn = open_db();
    let server = Server::http(("127.0.0.1", port)).unwrap();
    for req in server.incoming_requests() {
        if req.url() == "/health" {
            let n: i64 = conn.query_row("SELECT count(*) FROM kv", [], |r| r.get(0)).unwrap();
            let _ = req.respond(Response::from_string(format!("{{\"ok\":true,\"rows\":{n}}}\n")));
        } else {
            let _ = req.respond(Response::from_string("not found\n").with_status_code(404));
        }
    }
}
