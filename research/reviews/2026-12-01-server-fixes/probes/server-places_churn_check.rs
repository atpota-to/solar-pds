//! Second review: the places do not drift. (Scratch check.)

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::{Repo, TempDir};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::{ImportOptions, Store};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

fn start(limits: Limits) -> (SocketAddr, TempDir) {
    let dir = TempDir::new("review2-places");
    let path = dir.file("s.db");
    let mut store = Store::open(&path).unwrap();
    store
        .import_repo(
            &mut &Repo::build(DID, 5, 1).car()[..],
            &ImportOptions::default(),
        )
        .unwrap();
    let app = App::new(
        store,
        Config {
            hostname: "pds.test".into(),
        },
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || panic!("{}", serve(listener, app, limits)));
    (address, dir)
}

fn status(stream: &mut TcpStream) -> Option<u16> {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut b) {
            Ok(1) => head.push(b[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8(head).unwrap();
    let length: usize = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "))
        .map_or(0, |v| v.trim().parse().unwrap());
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).ok()?;
    Some(head[9..12].parse().unwrap())
}

#[test]
fn places_do_not_drift_under_churn() {
    let max = 4;
    let limits = Limits {
        max_connections: max,
        first: Duration::from_millis(300),
        idle: Duration::from_millis(300),
        head: Duration::from_secs(2),
        ..Limits::default()
    };
    let (address, _dir) = start(limits);
    let threads: Vec<_> = (0..12)
        .map(|t| {
            std::thread::spawn(move || {
                let began = Instant::now();
                let mut n = 0u64;
                while began.elapsed() < Duration::from_secs(4) {
                    n += 1;
                    let Ok(mut s) = TcpStream::connect(address) else {
                        continue;
                    };
                    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                    match (n + t) % 6 {
                        // silent, closed at once
                        0 => {}
                        // silent for a while
                        1 => std::thread::sleep(Duration::from_millis(50)),
                        // one request
                        2 => {
                            let _ = s.write_all(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n");
                            let _ = status(&mut s);
                        }
                        // two pipelined, then idle a moment
                        3 => {
                            let _ = s.write_all(
                                b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\nGET / HTTP/1.1\r\nHost: a\r\n\r\n",
                            );
                            let _ = status(&mut s);
                            let _ = status(&mut s);
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        // half a request, then gone
                        4 => {
                            let _ = s.write_all(b"GET /xrpc/_he");
                        }
                        // a bad request
                        _ => {
                            let _ = s.write_all(b"BAD\r\n\r\n");
                            let _ = status(&mut s);
                        }
                    }
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    // Everything has gone (allow the server the head and idle limits and
    // the two-second linger to notice). Now exactly `max` busy connections
    // fit, and one more is refused.
    std::thread::sleep(Duration::from_millis(2600));
    let mut busy: Vec<TcpStream> = Vec::new();
    for i in 0..max {
        let mut s = TcpStream::connect(address).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        s.write_all(b"GET /xrpc/_health HTTP/1.1\r\n").unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let mut b = [0u8; 1];
        match s.read(&mut b) {
            Err(_) => {}
            other => panic!("busy connection {i} was answered or closed: {other:?}"),
        }
        busy.push(s);
    }
    let mut extra = TcpStream::connect(address).unwrap();
    extra.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    assert_eq!(status(&mut extra), Some(503));
    for s in &mut busy {
        s.write_all(b"Host: a\r\n\r\n").unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        assert_eq!(status(s), Some(200));
    }
}
