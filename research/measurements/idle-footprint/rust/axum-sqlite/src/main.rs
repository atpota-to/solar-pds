// tokio + axum + rusqlite(bundled). GET /health runs one SQLite query.
// TOKIO_FLAVOR=current_thread selects the single-threaded runtime;
// TOKIO_WORKERS=n overrides the worker count of the multi-thread runtime.
use axum::{extract::State, routing::get, Router};
use rusqlite::Connection;
use std::sync::{Arc, Mutex};

type Db = Arc<Mutex<Connection>>;

async fn health(State(db): State<Db>) -> String {
    // A real server would move this to spawn_blocking or a DB thread; kept inline
    // here so the measurement shows the runtime itself, not the blocking pool.
    let n: i64 = db
        .lock()
        .unwrap()
        .query_row("SELECT count(*) FROM kv", [], |r| r.get(0))
        .unwrap();
    format!("{{\"ok\":true,\"rows\":{n}}}\n")
}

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
    let flavor = std::env::var("TOKIO_FLAVOR").unwrap_or_default();
    let rt = if flavor == "current_thread" {
        tokio::runtime::Builder::new_current_thread().enable_all().build()
    } else {
        let mut b = tokio::runtime::Builder::new_multi_thread();
        if let Some(n) = std::env::var("TOKIO_WORKERS").ok().and_then(|n| n.parse().ok()) {
            b.worker_threads(n);
        }
        b.enable_all().build()
    }
    .unwrap();
    let db: Db = Arc::new(Mutex::new(open_db()));
    rt.block_on(async move {
        let app = Router::new().route("/health", get(health)).with_state(db);
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        axum::serve(listener, app).await.unwrap();
    });
}
