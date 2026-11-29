// std::net only, same server as std-sqlite but with redb (pure-Rust B-tree KV store) instead of SQLite.
// hand-rolled HTTP/1.1 (keep-alive, GET only), one shared rusqlite connection.
// No async runtime, no timers; every thread sleeps in a blocking syscall when idle.
use redb::{Database, ReadableDatabase, ReadableTableMetadata, TableDefinition};
const KV: TableDefinition<&str, &[u8]> = TableDefinition::new("kv");
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn open_db() -> Database {
    let path = std::env::var("DB").unwrap_or_else(|_| "bench.redb".into());
    let db = Database::create(path).unwrap();
    let w = db.begin_write().unwrap();
    {
        let mut t = w.open_table(KV).unwrap();
        t.insert("hello", &[0u8][..]).unwrap();
    }
    w.commit().unwrap();
    db
}

fn handle(mut s: TcpStream, db: &Mutex<Database>) {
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
            let n: u64 = {
                let r = db.lock().unwrap().begin_read().unwrap();
                r.open_table(KV).unwrap().len().unwrap()
            };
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
