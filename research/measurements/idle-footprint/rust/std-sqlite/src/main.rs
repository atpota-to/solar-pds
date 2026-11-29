// std::net only: N worker threads each block in accept() on a shared listener,
// hand-rolled HTTP/1.1 (keep-alive, GET only), one shared rusqlite connection.
// No async runtime, no timers; every thread sleeps in a blocking syscall when idle.
use rusqlite::Connection;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

fn handle(mut s: TcpStream, db: &Mutex<Connection>) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = s.set_nodelay(true);
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];
    loop {
        // read one request head
        let end = loop {
            if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break p + 4;
            }
            if buf.len() > 16 * 1024 {
                return;
            }
            match s.read(&mut tmp) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        };
        let head = String::from_utf8_lossy(&buf[..end]).into_owned();
        buf.drain(..end);
        let mut parts = head.lines().next().unwrap_or("").split(' ');
        let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let close = head.to_ascii_lowercase().contains("connection: close");
        let (status, body) = if method == "GET" && path == "/health" {
            let n: i64 = db
                .lock()
                .unwrap()
                .query_row("SELECT count(*) FROM kv", [], |r| r.get(0))
                .unwrap();
            ("200 OK", format!("{{\"ok\":true,\"rows\":{n}}}\n"))
        } else {
            ("404 Not Found", "not found\n".to_string())
        };
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: {}\r\n\r\n{body}",
            body.len(),
            if close { "close" } else { "keep-alive" }
        );
        if s.write_all(resp.as_bytes()).is_err() || close {
            return;
        }
    }
}

fn main() {
    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8080);
    let workers: usize = std::env::var("WORKERS").ok().and_then(|p| p.parse().ok()).unwrap_or(4);
    let db = Arc::new(Mutex::new(open_db()));
    let listener = Arc::new(TcpListener::bind(("127.0.0.1", port)).unwrap());
    let mut handles = Vec::new();
    for _ in 0..workers {
        let (l, db) = (listener.clone(), db.clone());
        handles.push(
            std::thread::Builder::new()
                .stack_size(256 * 1024)
                .spawn(move || loop {
                    if let Ok((s, _)) = l.accept() {
                        handle(s, &db);
                    }
                })
                .unwrap(),
        );
    }
    for h in handles {
        let _ = h.join();
    }
}
