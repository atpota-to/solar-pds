//! Measurement only: an export asked for with `Connection: close`, read
//! slowly through a small receive buffer, while idle connections keep
//! arriving, so that the export's connection is taken while the server
//! waits for the client to go. Does the client still get all of it?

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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

fn start(name: &str) -> (SocketAddr, Vec<u8>, TempDir) {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let mut store = Store::open(&path).unwrap();
    let repo = Repo::build(DID, 3000, 21);
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let mut whole = Vec::new();
    store.export_repo(DID, &mut whole).unwrap();
    let app = App::new(
        store,
        Config {
            hostname: "pds.test".into(),
        },
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        panic!(
            "the listener stopped: {}",
            serve(listener, app, Limits::default())
        )
    });
    (address, whole, dir)
}

fn dechunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = body.windows(2).position(|w| w == b"\r\n")?;
        let size = usize::from_str_radix(std::str::from_utf8(&body[..end]).ok()?, 16).ok()?;
        body = &body[end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

fn run(name: &str, crowd: bool) {
    let (address, whole, _dir) = start(name);
    eprintln!("the export is {} bytes", whole.len());
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(8 * 1024).unwrap();
    socket.connect(&address.into()).unwrap();
    let mut stream: TcpStream = socket.into();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.getRepo?did={DID} HTTP/1.1\r\nHost: pds.test\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flood = crowd.then(|| {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut held = std::collections::VecDeque::new();
            let mut opened = 0;
            while !stop.load(Ordering::Relaxed) {
                if let Ok(s) = TcpStream::connect(address) {
                    held.push_back(s);
                    opened += 1;
                }
                if held.len() > 200 {
                    held.pop_front();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            opened
        })
    });
    let began = Instant::now();
    let mut got = Vec::new();
    let mut piece = [0u8; 16 * 1024];
    let ended = loop {
        match stream.read(&mut piece) {
            Ok(0) => break "closed".to_owned(),
            Ok(n) => got.extend_from_slice(&piece[..n]),
            Err(e) => break format!("read failed: {e}"),
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    stop.store(true, Ordering::Relaxed);
    let opened = flood.map(|f| f.join().unwrap());
    let head_end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let body = dechunk(&got[head_end + 4..]);
    eprintln!(
        "{name}: {} bytes in {:?}, {ended}; whole: {}; crowd opened {opened:?}",
        got.len(),
        began.elapsed(),
        body.as_deref() == Some(&whole[..])
    );
    assert_eq!(body.as_deref(), Some(&whole[..]));
}

#[test]
fn an_export_that_ends_its_connection_with_a_crowd() {
    run("review10-tmp-export-crowd", true);
}

#[test]
fn an_export_that_ends_its_connection_alone() {
    run("review10-tmp-export-alone", false);
}
