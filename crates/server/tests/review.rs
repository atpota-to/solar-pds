//! Review findings against the server, each as a test that fails while the
//! finding stands. The helpers are the ones `serve.rs` and `respond.rs` use,
//! copied so that this file stands alone.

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
use solarpds_http::parse;
use solarpds_server::{App, Body, Config, Limits, respond, serve};
use solarpds_store::{ImportOptions, Store};
use solarpds_syntax::Tid;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const REPO: &str = "/xrpc/com.atproto.sync.getRepo?did=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

struct Server {
    address: SocketAddr,
    whole: Vec<u8>,
    store: PathBuf,
    _dir: TempDir,
}

fn start_with(name: &str, repo: Repo, limits: Limits) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let mut store = Store::open(&path).unwrap();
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
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    Server {
        address,
        whole,
        store: path,
        _dir: dir,
    }
}

/// About thirty megabytes: several times what the kernel will hold on a
/// connection nobody is reading from.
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

/// A connection that takes in very little unless it is read from.
fn connect_reluctantly(server: &Server) -> TcpStream {
    use socket2::{Domain, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(16 * 1024).unwrap();
    socket.connect(&server.address.into()).unwrap();
    let stream: TcpStream = socket.into();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

/// Everything the server sends until the connection ends, and how it ended:
/// `Ok` for an orderly close, `Err` for anything a client would see as a
/// failure.
fn read_to_end(stream: &mut TcpStream) -> (Vec<u8>, std::io::Result<()>) {
    let mut all = Vec::new();
    let mut piece = [0u8; 64 * 1024];
    loop {
        match stream.read(&mut piece) {
            Ok(0) => return (all, Ok(())),
            Ok(n) => all.extend_from_slice(&piece[..n]),
            Err(e) => return (all, Err(e)),
        }
    }
}

fn split(reply: &[u8]) -> (&str, &[u8]) {
    let at = reply
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("no end of head");
    (std::str::from_utf8(&reply[..at]).unwrap(), &reply[at + 4..])
}

/// FINDING: `listRecords?...&cursor=` (a cursor that is there but empty)
/// answers 200 with no records and no cursor, for a collection that has
/// records. The reference implementation drops an empty parameter before it
/// is looked at (`decodeQueryParam`: `if (!value) return undefined`), so it
/// gives the first page. A client that always writes `cursor=` into its URL
/// sees an empty collection here and has no way to know better.
///
/// Newest-first is the default order, and there the empty string is "before
/// every key", so nothing is before it.
#[test]
fn an_empty_cursor_is_the_first_page() {
    let dir = TempDir::new("review-empty-cursor");
    let repo = Repo::build(DID, 60, 31);
    let mut store = Store::open(&dir.file("s.db")).unwrap();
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
    let ask = |target: &str| -> serde_json::Value {
        let bytes = format!("GET {target} HTTP/1.1\r\nHost: pds.test\r\n\r\n");
        let (request, _) = parse(bytes.as_bytes(), 16 * 1024).unwrap().unwrap();
        let response = respond(&app, &request);
        assert_eq!(response.status, 200, "{target}");
        let Body::Bytes(body) = &response.body else {
            panic!("not bytes");
        };
        serde_json::from_slice(body).unwrap()
    };
    let base = format!(
        "/xrpc/com.atproto.repo.listRecords?repo={DID}&collection=app.bsky.feed.post&limit=5"
    );
    let first = ask(&base);
    assert_eq!(first["records"].as_array().unwrap().len(), 5);
    let with_empty_cursor = ask(&format!("{base}&cursor="));
    assert_eq!(
        with_empty_cursor, first,
        "an empty cursor did not give the first page"
    );
}

/// FINDING: a refusal made before routing (bad syntax, too many headers, a
/// head that is too large or too slow) is always written with a body, even
/// when the request was `HEAD`. A response to `HEAD` never has one. The
/// connection closes afterwards, so nothing is misframed for long, but a
/// strict client or proxy is entitled to call it a protocol error.
///
/// `HEAD /x#y` is refused here for its fragment; a proxy that passed sixty-five
/// header lines through would meet the same thing with a 431.
#[test]
fn a_refused_head_request_gets_no_body() {
    let server = start_with(
        "review-head-refusal",
        Repo::build(DID, 5, 32),
        Limits::default(),
    );
    for request in [
        "HEAD /x#y HTTP/1.1\r\nHost: a\r\n\r\n".to_owned(),
        format!(
            "HEAD / HTTP/1.1\r\nHost: a\r\n{}\r\n",
            "X: y\r\n".repeat(70)
        ),
    ] {
        let mut stream = connect(&server);
        stream.write_all(request.as_bytes()).unwrap();
        let (reply, _) = read_to_end(&mut stream);
        let (head, body) = split(&reply);
        assert!(
            head.starts_with("HTTP/1.1 400") || head.starts_with("HTTP/1.1 431"),
            "{head}"
        );
        assert!(
            body.is_empty(),
            "a HEAD request was answered with a body: {:?}",
            String::from_utf8_lossy(body)
        );
    }
}

/// FINDING: an export to an HTTP/1.0 client has no length and no chunks: it
/// ends when the connection does. If the export fails part way (the repo was
/// written to, the store failed) the server closes the connection in the
/// ordinary way, and the client sees exactly what a complete export looks
/// like: status 200 and an orderly end. nginx speaks HTTP/1.0 to what is
/// behind it unless told otherwise, and would pass the short CAR on as whole.
///
/// The HTTP/1.1 path is covered by the existing test, where the missing last
/// chunk gives it away. Here something has to as well: the connection must
/// end in a way a client takes for failure (a reset), or the server must not
/// have started an export it cannot end properly.
#[test]
fn an_export_cut_short_is_noticed_by_an_http_1_0_client() {
    let server = start_with("review-http10-cut", large_repo(), Limits::default());
    let mut stream = connect_reluctantly(&server);
    write!(stream, "GET {REPO} HTTP/1.0\r\n\r\n").unwrap();
    // The server sends until the connection is full, then waits for us.
    std::thread::sleep(Duration::from_millis(300));
    // Stand in for a write, as the existing test does: another commit
    // becomes the account's head.
    let other = Repo::build(DID, 3, 99);
    let conn = rusqlite::Connection::open(&server.store).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn.execute(
        "UPDATE account SET commit_cid = ?1",
        [other.commit_cid.as_bytes().as_slice()],
    )
    .unwrap();
    drop(conn);
    let (reply, ended) = read_to_end(&mut stream);
    let (head, body) = split(&reply);
    if !head.starts_with("HTTP/1.1 200") {
        // Declining to send an export this way at all would also do.
        return;
    }
    assert!(body.len() < server.whole.len());
    assert!(
        ended.is_err(),
        "the export stopped after {} of {} bytes and the connection then closed in good order: \
         nothing tells an HTTP/1.0 client that this is not the whole repo",
        body.len(),
        server.whole.len()
    );
}

/// FINDING: `Limits::write` is documented as how long a client may take to
/// accept each 64 KiB. The allowance is worked out as `write * (1 + len /
/// 64 KiB)`, so a piece of an export, which is just over 64 KiB, is given
/// twice the limit: with the default 30 s, a reader that takes nothing holds
/// its place for 60 s, and the slowest reader that is never given up on moves
/// about 1.1 kB/s, not 2.2.
///
/// With one place in all, the moment the stalled reader is let go is the
/// moment anyone else can get in.
#[test]
fn a_stalled_reader_is_let_go_within_the_write_limit() {
    let write = Duration::from_millis(1000);
    let limits = Limits {
        write,
        max_connections: 1,
        ..Limits::default()
    };
    let server = start_with("review-write-limit", large_repo(), limits);
    let mut stalled = connect_reluctantly(&server);
    write!(stalled, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    let began = Instant::now();
    let freed = loop {
        std::thread::sleep(Duration::from_millis(20));
        let mut probe = connect(&server);
        // Reading before writing: a place that is taken answers 503 unasked.
        let _ = write!(
            probe,
            "GET /xrpc/_health HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"
        );
        let (reply, _) = read_to_end(&mut probe);
        if reply.starts_with(b"HTTP/1.1 200") {
            break began.elapsed();
        }
        assert!(
            began.elapsed() < Duration::from_secs(15),
            "never let go: {:?}",
            String::from_utf8_lossy(&reply)
        );
    };
    drop(stalled);
    // The limit, and half as much again for the time it takes to fill the
    // connection and to notice.
    assert!(
        freed < write + write / 2,
        "a reader that took nothing held its place for {freed:?}; the limit is {write:?}"
    );
}
