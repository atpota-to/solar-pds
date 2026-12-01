//! Second review: what the fixes for the first review left open, each as a
//! test that fails while it stands. Copy into `crates/server/tests/` to run.
//! The helpers are copied so that the file stands alone.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::{Repo, TempDir};
use solarpds_drisl::{Cid, Encoder};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::{ImportOptions, Store};
use solarpds_syntax::Tid;
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const HEALTH: &str = "/xrpc/_health";
const REPO: &str = "/xrpc/com.atproto.sync.getRepo?did=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

struct Server {
    address: SocketAddr,
    _dir: TempDir,
}

fn start_with(name: &str, repo: Repo, limits: Limits) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let mut store = Store::open(&path).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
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
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    Server { address, _dir: dir }
}

/// About thirty megabytes: far more than the kernel holds for a connection.
fn large_repo() -> Repo {
    let mut records = BTreeMap::new();
    for n in 0..400u64 {
        let mut bytes = Vec::new();
        Encoder::new(&mut bytes)
            .map(3)
            .text("n")
            .int(n as i64)
            .text("text")
            .text(&"y".repeat(80_000))
            .text("$type")
            .text("app.bsky.feed.post");
        let rkey = Tid::from_parts(1_700_000_000_000_000 + n, 0).unwrap();
        records.insert(
            format!("app.bsky.feed.post/{rkey}"),
            (Cid::of_drisl(&bytes), bytes),
        );
    }
    Repo::from_records(
        DID,
        records,
        Tid::from_parts(1_800_000_000_000_000, 0).unwrap(),
    )
}

fn connect(server: &Server) -> TcpStream {
    let stream = TcpStream::connect(server.address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

/// Reads one response with a `content-length`: its status, or `None` if the
/// connection ended (or failed) first. Whatever follows stays in the socket.
fn read_one(stream: &mut TcpStream) -> Option<u16> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8(head).unwrap();
    let status = head[9..12].parse().unwrap();
    let length: usize = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "))
        .map_or(0, |v| v.trim().parse().unwrap());
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).ok()?;
    Some(status)
}

/// A new client's one request: the status it got, if any.
fn newcomer(server: &Server, target: &str) -> Option<u16> {
    let mut stream = connect(server);
    let _ = write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"
    );
    read_one(&mut stream)
}

/// FINDING (first review's finding 2, not fixed): a connection that always
/// has the first byte of its next request in hand is never "waiting", so it
/// is never displaced, and each request only has to arrive within the head
/// limit. Two such connections fill two places for as long as they like, at
/// one 40-byte request per connection per head limit. With the default
/// limits that is 64 places for about 85 bytes a second (see
/// `probes/probe_hold.py`).
///
/// A connection should not be able to keep its place for ever. With these
/// limits, a newcomer should get in within six seconds: fifteen head limits,
/// six idle limits.
#[test]
fn a_connection_that_always_has_a_request_coming_cannot_keep_its_place_for_ever() {
    let limits = Limits {
        max_connections: 2,
        first: Duration::from_millis(400),
        head: Duration::from_millis(400),
        idle: Duration::from_secs(1),
        ..Limits::default()
    };
    let server = Arc::new(start_with(
        "review2-pipelined-hold",
        Repo::build(DID, 5, 1),
        limits,
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let sent = Arc::new(AtomicUsize::new(0));
    let holders: Vec<_> = (0..2)
        .map(|_| {
            let (server, stop, sent) = (server.clone(), stop.clone(), sent.clone());
            std::thread::spawn(move || {
                let mut stream = connect(&server);
                stream.write_all(b"G").unwrap();
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(250));
                    let rest = b"ET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\nG";
                    // Changed from the reviewer's, which asserted every
                    // request was answered: a holder that loses its place,
                    // which is what the test asks for, finds its connection
                    // closed, and stops.
                    if stream.write_all(rest).is_err() {
                        break;
                    }
                    sent.fetch_add(rest.len(), Ordering::Relaxed);
                    match read_one(&mut stream) {
                        Some(status) => assert_eq!(status, 200),
                        None => break,
                    }
                }
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(100));
    let began = Instant::now();
    let mut refused = 0;
    let got_in = loop {
        if newcomer(&server, HEALTH) == Some(200) {
            break true;
        }
        refused += 1;
        if began.elapsed() > Duration::from_secs(6) {
            break false;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    stop.store(true, Ordering::Relaxed);
    for holder in holders {
        holder.join().unwrap();
    }
    assert!(
        got_in,
        "for {:?} all {refused} newcomers were refused, while two connections sent {} bytes \
         between them",
        began.elapsed(),
        sent.load(Ordering::Relaxed)
    );
}

/// FINDING (new, and the most serious): the write limit is meant to give up
/// on a client that takes less than 64 KiB per `write`. What it measures is
/// the time between the kernel waking a writer that is waiting for room,
/// and Linux only does that once a third of the socket's send buffer has
/// drained. The send buffer grows by itself, to 4 MiB by default, so a
/// writer waits for about 1.3 MB to drain however small the slice it is
/// trying to write. With the default 30 s that cuts off any reader slower
/// than about 45 kB/s, twenty times the floor the limit documents; in
/// `probes/probe_steady_reader.py` a reader taking a steady 30 kB/s is cut
/// off after 31.7 s, where the code before the fix (60 s per piece) kept
/// serving it.
///
/// Here the limit is one second, a floor of 64 KiB/s, and the client reads
/// at 300 kB/s, never pausing, for six seconds, then takes the rest as fast
/// as it can. It should get the whole export.
#[test]
fn a_reader_well_above_the_floor_gets_the_whole_export() {
    let write = Duration::from_secs(1);
    let limits = Limits {
        write,
        ..Limits::default()
    };
    let server = start_with("review2-steady-reader", large_repo(), limits);
    let mut stream = connect(&server);
    write!(stream, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    let rate = 300_000.0;
    let began = Instant::now();
    let mut taken = 0usize;
    let mut piece = vec![0u8; 16 * 1024];
    let mut tail: Vec<u8> = Vec::new();
    let keep = |data: &[u8], tail: &mut Vec<u8>| {
        tail.extend_from_slice(data);
        let cut = tail.len().saturating_sub(7);
        tail.drain(..cut);
    };
    while began.elapsed() < Duration::from_secs(6) {
        let n = stream.read(&mut piece).unwrap();
        assert!(
            n > 0,
            "ended after {taken} bytes, while being read at {rate} B/s"
        );
        taken += n;
        keep(&piece[..n], &mut tail);
        let due = Duration::from_secs_f64(taken as f64 / rate);
        if let Some(wait) = due.checked_sub(began.elapsed()) {
            std::thread::sleep(wait);
        }
    }
    let steady = taken;
    // Now everything that is left, as fast as it comes. A complete export
    // ends with the last chunk, and the connection stays open after it.
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut big = vec![0u8; 1 << 20];
    let ended = loop {
        match stream.read(&mut big) {
            Ok(0) => break "the server closed the connection".to_owned(),
            Ok(n) => {
                taken += n;
                keep(&big[..n], &mut tail);
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                break "nothing more came".to_owned();
            }
            Err(e) => break e.to_string(),
        }
    };
    assert!(
        tail == b"\r\n0\r\n\r\n",
        "a client that took {steady} bytes in 6 s at a steady {rate} B/s ({:.1} times the floor \
         of 64 KiB per {write:?}) got {taken} bytes in all, then {ended}, with no last chunk: \
         the export was cut short",
        rate / (65536.0 / write.as_secs_f64()),
    );
}

/// FINDING (minor; the displacement part is new): an empty line sent after a
/// request is allowed before the next request-line, and is skipped when the
/// next request is read. But it counts as the start of a request: the
/// connection is never "waiting", so it cannot be displaced, and after the
/// head limit it is sent an unrequested 408 and closed, where a connection
/// with nothing on it would be closed quietly after `idle`.
#[test]
fn an_empty_line_after_a_request_is_not_the_start_of_another() {
    let limits = Limits {
        max_connections: 1,
        head: Duration::from_millis(1500),
        ..Limits::default()
    };
    let server = start_with("review2-trailing-crlf", Repo::build(DID, 5, 1), limits);
    let mut first = connect(&server);
    first
        .write_all(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n\r\n")
        .unwrap();
    assert_eq!(read_one(&mut first), Some(200));
    std::thread::sleep(Duration::from_millis(100));
    // The first connection is only waiting for its next request: its place
    // is free for the taking.
    let second = newcomer(&server, HEALTH);
    // And it is not told off for a request it never began.
    first
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut rest = Vec::new();
    let _ = first.read_to_end(&mut rest);
    assert!(
        second == Some(200) && !rest.starts_with(b"HTTP/1.1 408"),
        "a newcomer got {second:?}; the connection that sent an empty line then got {:?}",
        String::from_utf8_lossy(&rest[..rest.len().min(40)])
    );
}

/// FINDING (minor): the 426 sent to an HTTP/1.0 `getRepo` carries an
/// `upgrade` header, and RFC 9110 section 7.8 says a sender of `Upgrade`
/// MUST also list "upgrade" in `Connection`, so that intermediaries do not
/// pass it on.
#[test]
fn an_upgrade_header_is_named_in_connection() {
    let server = start_with("review2-426", Repo::build(DID, 5, 1), Limits::default());
    let mut stream = connect(&server);
    write!(stream, "GET {REPO} HTTP/1.0\r\n\r\n").unwrap();
    let mut reply = Vec::new();
    match stream.read_to_end(&mut reply) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::ConnectionReset => {}
        Err(e) => panic!("{e}"),
    }
    let reply = String::from_utf8_lossy(&reply).to_ascii_lowercase();
    let head = reply.split("\r\n\r\n").next().unwrap();
    assert!(head.starts_with("http/1.1 426"), "{head}");
    assert!(head.contains("\r\nupgrade: http/1.1"), "{head}");
    let connection = head
        .lines()
        .find_map(|l| l.strip_prefix("connection: "))
        .unwrap_or_default();
    assert!(
        connection.split(',').any(|o| o.trim() == "upgrade"),
        "Upgrade is sent but Connection is {connection:?}"
    );
}
