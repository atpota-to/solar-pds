//! The listener, over real sockets on this machine.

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
use solarpds_testkit::run::patience;
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

struct Server {
    address: SocketAddr,
    repo: Repo,
    whole: Vec<u8>,
    store: PathBuf,
    _dir: TempDir,
}

/// Starts a server on a port of its own with one repo in its store. The
/// thread serving it lives until the test process ends.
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
        repo,
        whole,
        store: path,
        _dir: dir,
    }
}

fn start(name: &str, limits: Limits) -> Server {
    start_with(name, Repo::build(DID, 200, 21), limits)
}

/// A repo of a few hundred large records, about thirty megabytes: several
/// times what the kernel will hold on a connection nobody is reading from.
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
    stream.set_read_timeout(Some(patience())).unwrap();
    stream
}

/// A connection that will take in very little unless it is read from.
///
/// Left alone, the kernel may let megabytes pile up on a connection nobody
/// reads: how many depends on the machine. Fixing the buffer's size makes a
/// reader that has stopped look the same everywhere.
fn connect_reluctantly(server: &Server) -> TcpStream {
    use socket2::{Domain, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(16 * 1024).unwrap();
    socket.connect(&server.address.into()).unwrap();
    let stream: TcpStream = socket.into();
    stream.set_read_timeout(Some(patience())).unwrap();
    stream
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// Whether the body ended the way its framing said it would.
    complete: bool,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

/// Reads exactly `n` bytes, or as many as come before the connection ends.
fn read_n(stream: &mut TcpStream, pending: &mut Vec<u8>, n: usize) -> Vec<u8> {
    let mut piece = [0u8; 16 * 1024];
    while pending.len() < n {
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => break,
            Ok(got) => pending.extend_from_slice(&piece[..got]),
        }
    }
    let take = n.min(pending.len());
    pending.drain(..take).collect()
}

fn read_line(stream: &mut TcpStream, pending: &mut Vec<u8>) -> Option<String> {
    let mut piece = [0u8; 4096];
    loop {
        if let Some(at) = pending.windows(2).position(|w| w == b"\r\n") {
            let line: Vec<u8> = pending.drain(..at + 2).collect();
            return Some(String::from_utf8(line[..at].to_vec()).unwrap());
        }
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => return None,
            Ok(got) => pending.extend_from_slice(&piece[..got]),
        }
    }
}

/// Reads one response. `pending` holds what has been read past the last
/// one. Returns `None` if the connection ended before a response began.
fn read_reply(stream: &mut TcpStream, pending: &mut Vec<u8>, head_only: bool) -> Option<Reply> {
    let status_line = read_line(stream, pending)?;
    let mut words = status_line.splitn(3, ' ');
    assert_eq!(words.next(), Some("HTTP/1.1"), "{status_line:?}");
    let status: u16 = words.next().unwrap().parse().unwrap();
    let mut headers = Vec::new();
    loop {
        let line = read_line(stream, pending).expect("the head was cut short");
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(": ").unwrap();
        headers.push((name.to_owned(), value.to_owned()));
    }
    let find = |name: &str| {
        headers
            .iter()
            .find(|(n, _): &&(String, String)| n == name)
            .map(|(_, v)| v.as_str())
    };
    let (mut body, mut complete) = (Vec::new(), true);
    if head_only || status == 204 {
    } else if let Some(length) = find("content-length") {
        let length: usize = length.parse().unwrap();
        body = read_n(stream, pending, length);
        complete = body.len() == length;
    } else if find("transfer-encoding") == Some("chunked") {
        loop {
            let Some(size) = read_line(stream, pending) else {
                complete = false;
                break;
            };
            let size = usize::from_str_radix(&size, 16).unwrap();
            if size == 0 {
                complete = read_line(stream, pending).as_deref() == Some("");
                break;
            }
            let data = read_n(stream, pending, size);
            let short = data.len() < size;
            body.extend_from_slice(&data);
            if short || read_line(stream, pending).as_deref() != Some("") {
                complete = false;
                break;
            }
        }
    } else {
        assert_eq!(find("connection"), Some("close"));
        body = read_n(stream, pending, usize::MAX);
    }
    Some(Reply {
        status,
        headers,
        body,
        complete,
    })
}

fn ask(stream: &mut TcpStream, pending: &mut Vec<u8>, target: &str) -> Reply {
    write!(stream, "GET {target} HTTP/1.1\r\nHost: pds.test\r\n\r\n").unwrap();
    read_reply(stream, pending, false).expect("no reply")
}

/// One request on a connection of its own.
fn once(server: &Server, target: &str) -> Reply {
    ask(&mut connect(server), &mut Vec::new(), target)
}

/// Whether the server has closed the connection: with nothing left unread,
/// the next read finds the end of the connection, or that it was reset.
/// Waiting five seconds and hearing nothing is not the connection closing.
fn closed(stream: &mut TcpStream, pending: &[u8]) -> bool {
    let mut byte = [0u8; 1];
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let ended = match stream.read(&mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) => matches!(
            e.kind(),
            ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
        ),
    };
    pending.is_empty() && ended
}

fn latest(server: &Server) -> String {
    format!(
        "{{\"cid\":\"{}\",\"rev\":\"{}\"}}",
        server.repo.commit_cid, server.repo.commit.rev
    )
}

const LATEST: &str = "/xrpc/com.atproto.sync.getLatestCommit?did=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const REPO: &str = "/xrpc/com.atproto.sync.getRepo?did=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn requests_follow_one_another_on_a_connection() {
    let server = start("keep-alive", Limits::default());
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    for _ in 0..5 {
        let reply = ask(&mut stream, &mut pending, LATEST);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, latest(&server).as_bytes());
        assert_eq!(reply.header("content-type"), Some("application/json"));
        assert_eq!(reply.header("access-control-allow-origin"), Some("*"));
        assert_eq!(reply.header("connection"), None);
        // A date in the one format HTTP uses.
        let date = reply.header("date").unwrap();
        assert!(date.ends_with(" GMT") && date.len() == 29, "{date}");
    }
    // Three sent at once, with stray empty lines between, are answered in
    // order.
    let three = format!(
        "GET {LATEST} HTTP/1.1\r\nHost: a\r\n\r\n\r\nGET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n\
         GET /nothing HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(three.as_bytes()).unwrap();
    let statuses: Vec<u16> = (0..3)
        .map(|_| read_reply(&mut stream, &mut pending, false).unwrap().status)
        .collect();
    assert_eq!(statuses, [200, 200, 404]);
    // The last asked for the connection to end, and it has.
    assert!(closed(&mut stream, &pending));
}

#[test]
fn a_repo_arrives_in_chunks_or_until_the_connection_ends() {
    let limits = Limits {
        piece: 3000,
        ..Limits::default()
    };
    let server = start("chunks", limits);
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    // Twice on one connection: the end of the first body is found exactly.
    for _ in 0..2 {
        let reply = ask(&mut stream, &mut pending, REPO);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.header("transfer-encoding"), Some("chunked"));
        assert_eq!(reply.header("content-length"), None);
        assert_eq!(
            reply.header("content-type"),
            Some("application/vnd.ipld.car")
        );
        assert!(reply.complete);
        assert_eq!(reply.body, server.whole);
    }
    assert_eq!(ask(&mut stream, &mut pending, LATEST).status, 200);

    // An HTTP/1.0 client knows nothing of chunks, and a body that ends with
    // the connection could not show that an export was cut short. It is
    // told to ask again with HTTP/1.1, whether it asked for the body or
    // only the head.
    for method in ["GET", "HEAD"] {
        let mut old = connect(&server);
        write!(old, "{method} {REPO} HTTP/1.0\r\n\r\n").unwrap();
        let mut pending = Vec::new();
        let reply = read_reply(&mut old, &mut pending, method == "HEAD").unwrap();
        assert_eq!(reply.status, 426, "{method}");
        assert_eq!(reply.header("upgrade"), Some("HTTP/1.1"));
        assert_eq!(reply.header("transfer-encoding"), None);
        // Whoever sends Upgrade names it in Connection too (RFC 9110).
        assert_eq!(reply.header("connection"), Some("upgrade, close"));
        if method == "GET" {
            assert_eq!(reply.json()["error"], "InvalidRequest");
        }
        assert!(closed(&mut old, &pending), "{method}");
    }
    // And any other answer to it ends the connection too.
    let mut old = connect(&server);
    write!(
        old,
        "GET {LATEST} HTTP/1.0\r\nConnection: keep-alive\r\n\r\n"
    )
    .unwrap();
    let mut pending = Vec::new();
    let reply = read_reply(&mut old, &mut pending, false).unwrap();
    assert_eq!(
        (reply.status, reply.header("connection")),
        (200, Some("close"))
    );
    assert!(closed(&mut old, &pending));
}

#[test]
fn a_head_request_gets_the_head_and_nothing_more() {
    let server = start("head", Limits::default());
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    for target in [LATEST, REPO, "/nothing"] {
        let full = ask(&mut stream, &mut pending, target);
        write!(stream, "HEAD {target} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
        let head = read_reply(&mut stream, &mut pending, true).unwrap();
        assert_eq!(head.status, full.status);
        assert_eq!(head.header("content-length"), full.header("content-length"));
        assert_eq!(
            head.header("transfer-encoding"),
            full.header("transfer-encoding")
        );
        assert_eq!(head.header("content-type"), full.header("content-type"));
        // If any of a body had been sent, the next reply would not parse.
        let after = ask(&mut stream, &mut pending, "/xrpc/_health");
        assert_eq!(after.status, 200);
        assert!(pending.is_empty());
    }
}

#[test]
fn a_bad_request_is_told_so_and_the_connection_ends() {
    let limits = Limits {
        max_head: 2000,
        ..Limits::default()
    };
    let server = start("bad", limits);
    let long = format!(
        "GET / HTTP/1.1\r\nHost: a\r\nX: {}\r\n\r\n",
        "v".repeat(3000)
    );
    for (request, status) in [
        ("GET / HTTP/1.1\nHost: a\n\n\r\n\r\n", 400),
        ("GET / HTTP/1.1\r\n\r\n", 400),
        ("GET http://a/ HTTP/1.1\r\nHost: a\r\n\r\n", 400),
        (
            "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\nx",
            400,
        ),
        (
            "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            400,
        ),
        (
            "POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip\r\n\r\n",
            501,
        ),
        ("PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n", 505),
        (long.as_str(), 431),
    ] {
        let mut stream = connect(&server);
        stream.write_all(request.as_bytes()).unwrap();
        // A second request behind the bad one must never be answered.
        let _ = stream.write_all(format!("GET {LATEST} HTTP/1.1\r\nHost: a\r\n\r\n").as_bytes());
        let mut pending = Vec::new();
        let reply = read_reply(&mut stream, &mut pending, false).unwrap();
        assert_eq!(reply.status, status, "{request:?}");
        assert_eq!(reply.header("connection"), Some("close"));
        assert_eq!(reply.json()["error"], "InvalidRequest");
        assert!(closed(&mut stream, &pending), "{request:?}");
    }
    // Something that is not HTTP at all, and never ends its first line.
    let mut stream = connect(&server);
    stream
        .write_all(&[0x16, 0x03, 0x01, 0x02, 0x00].repeat(500))
        .unwrap();
    let mut pending = Vec::new();
    assert_eq!(
        read_reply(&mut stream, &mut pending, false).unwrap().status,
        431
    );
}

/// A request whose body is not read, because nothing here takes it or
/// because the request is refused first, is answered and then the
/// connection ends, since what follows could not be told apart from the
/// body.
#[test]
fn a_request_with_a_body_is_answered_and_the_connection_ends() {
    let server = start("body", Limits::default());
    for (head, body) in [
        ("Content-Length: 5\r\n", "hello".to_owned()),
        (
            "Transfer-Encoding: chunked\r\n",
            "5\r\nhello\r\n0\r\n\r\n".to_owned(),
        ),
        // Far more than the server will sit and read. The answer must still
        // arrive.
        ("Content-Length: 4000000\r\n", "z".repeat(4_000_000)),
    ] {
        for (target, status, error) in [
            // Not answered here, so for the AppView, as in the reference,
            // which needs a token: refused before the body is read.
            ("app.bsky.video.uploadVideo", 401, "AuthMissing"),
            // Not answered here, and nobody else's to answer.
            (
                "com.atproto.server.createAccount",
                501,
                "MethodNotImplemented",
            ),
            // Taken, but not without a token: refused before it is read.
            ("com.atproto.repo.createRecord", 401, "AuthMissing"),
        ] {
            let mut stream = connect(&server);
            let request = format!("POST /xrpc/{target} HTTP/1.1\r\nHost: a\r\n{head}\r\n{body}");
            // The server may close before all of a large body is taken.
            let _ = stream.write_all(request.as_bytes());
            let _ =
                stream.write_all(format!("GET {LATEST} HTTP/1.1\r\nHost: a\r\n\r\n").as_bytes());
            let mut pending = Vec::new();
            let reply = read_reply(&mut stream, &mut pending, false).unwrap();
            assert_eq!(reply.status, status, "{target} {head}");
            assert_eq!(reply.json()["error"], error);
            assert_eq!(reply.header("connection"), Some("close"));
            assert!(closed(&mut stream, &pending), "{head}");
        }
    }
    // A length of nothing is no body, and the connection carries on, here
    // after a refusal for want of a token.
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    write!(
        stream,
        "POST /xrpc/x.y.z HTTP/1.1\r\nHost: a\r\nContent-Length: 0\r\n\r\n"
    )
    .unwrap();
    assert_eq!(
        read_reply(&mut stream, &mut pending, false).unwrap().status,
        401
    );
    assert_eq!(ask(&mut stream, &mut pending, LATEST).status, 200);
}

#[test]
fn a_request_that_dawdles_is_given_up_on() {
    let limits = Limits {
        head: Duration::from_millis(400),
        first: Duration::from_millis(900),
        idle: Duration::from_millis(2500),
        ..Limits::default()
    };
    let server = start("slow", limits);
    // A head that starts and does not finish, a byte at a time.
    let mut stream = connect(&server);
    let began = Instant::now();
    let mut reply = None;
    for byte in b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\nX-Slow: "
        .iter()
        .cycle()
    {
        if stream.write_all(&[*byte]).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        stream.set_nonblocking(true).unwrap();
        let mut seen = [0u8; 1];
        let ready = !matches!(stream.peek(&mut seen), Err(e) if e.kind() == ErrorKind::WouldBlock);
        stream.set_nonblocking(false).unwrap();
        if ready {
            reply = read_reply(&mut stream, &mut Vec::new(), false);
            break;
        }
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "never given up on"
        );
    }
    let reply = reply.expect("closed without a word");
    assert_eq!(reply.status, 408);
    assert_eq!(reply.json()["error"], "RequestTimeout");
    // Sending slowly did not buy more time than one request is allowed.
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "{:?}",
        began.elapsed()
    );

    // A connection with nothing on it is closed without a word: a new one
    // after the wait for a first request, one that has been used after the
    // longer wait between requests.
    for (used, least, most) in [(false, 700, 2000), (true, 2200, 5000)] {
        let mut stream = connect(&server);
        let mut pending = Vec::new();
        if used {
            assert_eq!(ask(&mut stream, &mut pending, LATEST).status, 200);
        }
        let began = Instant::now();
        assert!(read_reply(&mut stream, &mut pending, false).is_none());
        let waited = began.elapsed();
        assert!(
            waited > Duration::from_millis(least) && waited < Duration::from_millis(most),
            "used {used}: {waited:?}"
        );
    }
}

/// Opens a connection and sends the start of a request, so that it is busy
/// reading a request and holds its place.
fn connect_mid_request(server: &Server) -> TcpStream {
    let mut stream = connect(server);
    stream
        .write_all(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n")
        .unwrap();
    stream
}

/// Sends a request on a new connection and reads the answer, if there is
/// one. The server may have answered and closed before the request is
/// written, so a failed write is not a failure.
fn try_once(server: &Server, target: &str) -> Option<Reply> {
    let mut stream = connect(server);
    let _ = write!(stream, "GET {target} HTTP/1.1\r\nHost: a\r\n\r\n");
    read_reply(&mut stream, &mut Vec::new(), false)
}

#[test]
fn more_connections_than_there_is_room_for() {
    // Only a connection part way through an answer keeps its place against
    // a newcomer; one waiting on its client for a request, whole or in part,
    // gives way. So the places are filled with exports whose readers have
    // stopped, and their places for long answers are not up for taking.
    let limits = Limits {
        max_connections: 3,
        max_streams: 3,
        stall: Duration::from_secs(60),
        ..Limits::default()
    };
    let server = start_with("full", large_repo(), limits);
    let mut held: Vec<TcpStream> = (0..3)
        .map(|_| {
            let mut stream = connect_reluctantly(&server);
            write!(stream, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
            stream
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    // A fourth is told there is no room, at once, and let go, whether or not
    // it has asked anything yet.
    for asks in [false, true, true] {
        let mut extra = connect(&server);
        if asks {
            let _ = write!(extra, "GET {LATEST} HTTP/1.1\r\nHost: a\r\n\r\n");
        }
        let mut pending = Vec::new();
        let reply = read_reply(&mut extra, &mut pending, false).unwrap();
        assert_eq!(reply.status, 503);
        assert_eq!(reply.json()["error"], "ServiceUnavailable");
        assert!(closed(&mut extra, &pending));
    }
    // When one leaves, there is room again. The server notices on its own
    // time, so allow it a moment.
    held.pop();
    let began = Instant::now();
    while !matches!(try_once(&server, LATEST), Some(reply) if reply.status == 200) {
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "no room was ever made"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(held);
}

/// A connection that is only waiting for its next request does not keep its
/// place from someone who needs it, and the one that has waited longest
/// gives way first. One whose request is arriving counts as waiting from
/// when it began, so one that has only just begun goes last.
#[test]
fn a_connection_waiting_for_nothing_gives_up_its_place() {
    let limits = Limits {
        max_connections: 3,
        ..Limits::default()
    };
    let server = start("displaced", limits);
    // The oldest has never asked anything; the next has asked one thing and
    // is waiting; the third is part way through a request.
    let mut silent = connect(&server);
    std::thread::sleep(Duration::from_millis(50));
    let mut used = connect(&server);
    let mut used_pending = Vec::new();
    assert_eq!(ask(&mut used, &mut used_pending, LATEST).status, 200);
    std::thread::sleep(Duration::from_millis(50));
    let mut busy = connect_mid_request(&server);
    std::thread::sleep(Duration::from_millis(50));

    // A newcomer is served, and the silent one has lost its place. The
    // newcomer stays, waiting, so the places stay full.
    let mut newcomers = Vec::new();
    let mut newcomer = connect(&server);
    assert_eq!(ask(&mut newcomer, &mut Vec::new(), LATEST).status, 200);
    newcomers.push(newcomer);
    assert!(closed(&mut silent, &[]));
    // Another: now the used one, which has waited longest of those left.
    let mut newcomer = connect(&server);
    assert_eq!(ask(&mut newcomer, &mut Vec::new(), LATEST).status, 200);
    newcomers.push(newcomer);
    assert!(closed(&mut used, &used_pending));
    // The one part way through a request kept its place throughout, and is
    // answered when it finishes.
    busy.write_all(b"\r\n").unwrap();
    assert_eq!(
        read_reply(&mut busy, &mut Vec::new(), false)
            .unwrap()
            .status,
        200
    );

    // A crowd that only ever opens connections and waits cannot keep anyone
    // out.
    let crowd: Vec<TcpStream> = (0..20).map(|_| connect(&server)).collect();
    // A connection is open before the server has taken it in. Under load the
    // last of the crowd could otherwise still be waiting to be taken in when
    // a newcomer's request is sent, and take its place before it is read.
    std::thread::sleep(Duration::from_millis(300));
    for _ in 0..5 {
        assert_eq!(try_once(&server, LATEST).unwrap().status, 200);
    }
    drop((crowd, newcomers));
}

/// While thrifty, what can wait, waits: one long answer at a time, however
/// many places there are. Awake again, the places come back.
#[test]
fn one_export_at_a_time_while_thrifty() {
    let limits = Limits {
        stall: Duration::from_secs(60),
        ..Limits::default()
    };
    assert!(limits.max_streams > 1);
    let server = start_with("exports-thrifty", large_repo(), limits);
    let owner = Store::open(&server.store).unwrap();
    owner
        .set_power(solarpds_store::PowerState::Thrifty, None, 1)
        .unwrap();
    let mut stalled = connect_reluctantly(&server);
    write!(stalled, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    let refused = ask(&mut stream, &mut pending, REPO);
    assert_eq!(refused.status, 503);
    assert_eq!(refused.json()["error"], "ServiceUnavailable");
    // Small answers are not held back.
    assert_eq!(ask(&mut stream, &mut pending, LATEST).status, 200);
    owner
        .set_power(solarpds_store::PowerState::Awake, None, 2)
        .unwrap();
    let mut other = connect_reluctantly(&server);
    write!(other, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    let mut piece = [0u8; 1024];
    let n = other.read(&mut piece).unwrap();
    assert!(
        String::from_utf8_lossy(&piece[..n]).starts_with("HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&piece[..n])
    );
    drop((stalled, other));
}

/// Exports are capped below the number of connections, so that clients
/// reading them slowly leave room for everything else.
#[test]
fn exports_at_once_are_limited() {
    // A reader that stops would give up its place after `stall`; this is
    // about the cap, so it is set long.
    let limits = Limits {
        max_streams: 1,
        stall: Duration::from_secs(60),
        ..Limits::default()
    };
    let server = start_with("exports", large_repo(), limits);
    let mut stalled = connect_reluctantly(&server);
    write!(stalled, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    // A second export is refused for now; the connection stays usable.
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    let refused = ask(&mut stream, &mut pending, REPO);
    assert_eq!(refused.status, 503);
    assert_eq!(refused.json()["error"], "ServiceUnavailable");
    assert_eq!(ask(&mut stream, &mut pending, LATEST).status, 200);
    // Asking only for the head of one needs no place, and nor does an
    // answer that is the commit alone.
    write!(stream, "HEAD {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    assert_eq!(
        read_reply(&mut stream, &mut pending, true).unwrap().status,
        200
    );
    let since_head = format!("{REPO}&since={}", server.repo.commit.rev);
    let commit_only = ask(&mut stream, &mut pending, &since_head);
    assert_eq!(commit_only.status, 200);
    assert!(commit_only.complete);
    // When the first is done, the place is free again.
    drop(stalled);
    let began = Instant::now();
    loop {
        let reply = ask(&mut stream, &mut pending, REPO);
        if reply.status == 200 {
            assert!(reply.complete);
            assert_eq!(reply.body, server.whole);
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(5), "{}", reply.status);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A client that asks for a large export and then reads none of it must not
/// stop anyone else being served, and must not be waited on for ever.
#[test]
fn a_client_that_stops_reading_holds_nobody_up() {
    let limits = Limits {
        write: Duration::from_millis(700),
        ..Limits::default()
    };
    let server = start_with("stalled", large_repo(), limits);
    assert!(server.whole.len() > 30_000_000);
    let mut stalled = connect_reluctantly(&server);
    write!(stalled, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    // Give the server time to fill the connection and block on it.
    std::thread::sleep(Duration::from_millis(200));
    for _ in 0..20 {
        let began = Instant::now();
        assert_eq!(once(&server, LATEST).body, latest(&server).as_bytes());
        assert!(
            began.elapsed() < Duration::from_millis(500),
            "{:?}",
            began.elapsed()
        );
    }
    // A whole export alongside it, too.
    let other = once(&server, REPO);
    assert!(other.complete);
    assert_eq!(other.body, server.whole);

    // Past the time a write may stall, the server has let the first go:
    // what it sent stops short of the whole export and of a proper end.
    std::thread::sleep(Duration::from_millis(1200));
    let reply = read_reply(&mut stalled, &mut Vec::new(), false).unwrap();
    assert_eq!(reply.status, 200);
    assert!(!reply.complete);
    assert!(reply.body.len() < server.whole.len());
    assert!(server.whole.starts_with(&reply.body));
}

/// If the repo is changed part way through an export by somebody the server
/// does not hear of, such as another process, the pieces would not make one
/// repo. The client must be able to tell: the body stops with no final chunk.
/// The server's own writes do not end an export: see `exports_go_on.rs`.
#[test]
fn an_export_overtaken_from_outside_ends_without_its_last_chunk() {
    let server = start_with("overtaken", large_repo(), Limits::default());
    let mut stream = connect_reluctantly(&server);
    write!(stream, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    // The server sends until the connection is full, then waits for us.
    std::thread::sleep(Duration::from_millis(300));
    // Stand in for another process: another commit becomes the account's head.
    let other = Repo::build(DID, 3, 99);
    let conn = rusqlite::Connection::open(&server.store).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn.execute(
        "UPDATE account SET commit_cid = ?1",
        [other.commit_cid.as_bytes().as_slice()],
    )
    .unwrap();
    drop(conn);
    let reply = read_reply(&mut stream, &mut Vec::new(), false).unwrap();
    assert_eq!(reply.status, 200);
    assert!(!reply.complete);
    assert!(reply.body.len() < server.whole.len());
    assert!(server.whole.starts_with(&reply.body));
    // The server itself is fine.
    assert_eq!(once(&server, "/xrpc/_health").status, 200);
}

#[test]
fn many_clients_at_once() {
    // Room for every client's export at once: the cap on exports has a test
    // of its own.
    let limits = Limits {
        max_streams: 16,
        ..Limits::default()
    };
    let server = std::sync::Arc::new(start("crowd", limits));
    let paths: Vec<String> = server.repo.records.keys().cloned().collect();
    let threads: Vec<_> = (0..16)
        .map(|t| {
            let server = server.clone();
            let paths = paths.clone();
            std::thread::spawn(move || {
                let mut stream = connect(&server);
                let mut pending = Vec::new();
                for i in 0..60 {
                    let path = &paths[(t * 31 + i * 7) % paths.len()];
                    let (collection, rkey) = path.split_once('/').unwrap();
                    let target = format!(
                        "/xrpc/com.atproto.repo.getRecord?repo={DID}&collection={collection}&rkey={rkey}"
                    );
                    let reply = ask(&mut stream, &mut pending, &target);
                    assert_eq!(reply.status, 200);
                    let body = reply.json();
                    assert_eq!(body["uri"], format!("at://{DID}/{path}"));
                    assert_eq!(body["cid"], server.repo.records[path].0.to_string());
                    if i % 20 == 0 {
                        let export = ask(&mut stream, &mut pending, REPO);
                        assert!(export.complete);
                        assert_eq!(export.body, server.whole);
                    }
                }
                let _ = stream.shutdown(Shutdown::Both);
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
}

/// Starts a server whose repo shows these blobs, all of them taken in.
fn start_with_blobs(name: &str, blobs: &[(Vec<u8>, &str)], limits: Limits) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let repo = Repo::build_with_blobs(DID, 20, 41, blobs);
    let mut store = Store::open(&path).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    for (bytes, _) in blobs {
        store.add_blob(&account, &mut &bytes[..]).unwrap();
    }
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
        repo,
        whole,
        store: path,
        _dir: dir,
    }
}

fn blob_target(bytes: &[u8]) -> String {
    format!(
        "/xrpc/com.atproto.sync.getBlob?did={DID}&cid={}",
        Cid::of_raw(bytes)
    )
}

#[test]
fn a_blob_arrives_whole() {
    let small = b"\x89PNG a small image".to_vec();
    let large: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    let server = start_with_blobs(
        "blob-whole",
        &[(small.clone(), "image/png"), (large.clone(), "video/mp4")],
        Limits::default(),
    );
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    for (bytes, mime) in [(&small, "image/png"), (&large, "video/mp4")] {
        let target = blob_target(bytes);
        let reply = ask(&mut stream, &mut pending, &target);
        assert_eq!(reply.status, 200);
        assert!(reply.complete);
        assert_eq!(reply.body, *bytes);
        assert_eq!(reply.header("content-type"), Some(mime));
        assert_eq!(
            reply.header("content-length"),
            Some(bytes.len().to_string().as_str())
        );
        assert_eq!(reply.header("x-content-type-options"), Some("nosniff"));
        write!(stream, "HEAD {target} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
        let head = read_reply(&mut stream, &mut pending, true).unwrap();
        assert_eq!(
            head.header("content-length"),
            reply.header("content-length")
        );
        // An HTTP/1.0 client is told the length, so it can tell a whole blob
        // from part of one.
        let mut old = connect(&server);
        write!(old, "GET {target} HTTP/1.0\r\n\r\n").unwrap();
        let reply = read_reply(&mut old, &mut Vec::new(), false).unwrap();
        assert!(reply.complete);
        assert_eq!(reply.body, *bytes);
    }
    assert_eq!(ask(&mut stream, &mut pending, LATEST).status, 200);
}

/// A large blob shares the places for long answers with exports. A small
/// one goes out in one slice and needs none.
#[test]
fn large_blobs_share_the_places_for_long_answers() {
    let small = b"small".to_vec();
    let large = vec![3u8; 20_000_000];
    let limits = Limits {
        max_streams: 1,
        stall: Duration::from_secs(60),
        ..Limits::default()
    };
    let server = start_with_blobs(
        "blob-places",
        &[(small.clone(), "image/png"), (large.clone(), "image/jpeg")],
        limits,
    );
    // Each target is worked out before connecting: hashing 20 MB under
    // emulation can take longer than a new connection is given to begin.
    let (large_target, small_target) = (blob_target(&large), blob_target(&small));
    let mut stalled = connect_reluctantly(&server);
    write!(stalled, "GET {large_target} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    assert_eq!(ask(&mut stream, &mut pending, REPO).status, 503);
    assert_eq!(ask(&mut stream, &mut pending, &large_target).status, 503);
    let reply = ask(&mut stream, &mut pending, &small_target);
    assert_eq!((reply.status, reply.body), (200, small));
    drop(stalled);
}

/// If a blob's file is shorter than the store says, the answer stops short
/// of the length it gave, which the client can see.
#[test]
fn a_blob_cut_short_on_disk_is_seen_to_be_short() {
    let bytes = vec![9u8; 200_000];
    let server = start_with_blobs(
        "blob-short",
        &[(bytes.clone(), "image/png")],
        Limits::default(),
    );
    let file = PathBuf::from(format!(
        "{}.blobs/{DID}/{}",
        server.store.display(),
        Cid::of_raw(&bytes)
    ));
    std::fs::write(&file, &bytes[..1000]).unwrap();
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    let reply = ask(&mut stream, &mut pending, &blob_target(&bytes));
    assert_eq!(reply.status, 200);
    assert!(!reply.complete);
    assert!(closed(&mut stream, &pending));
    // Gone altogether: an error, before anything is promised.
    std::fs::remove_file(&file).unwrap();
    let reply = once(&server, &blob_target(&bytes));
    assert_eq!(reply.status, 500);
}

/// When every place for long answers is taken, a newcomer takes the place
/// of the one whose reader has stopped, and that connection ends. One whose
/// reader is keeping up keeps its place.
#[test]
fn a_stalled_export_gives_its_place_to_the_next() {
    let limits = Limits {
        max_streams: 1,
        stall: Duration::from_millis(300),
        ..Limits::default()
    };
    let server = start_with("stalled-gives-way", large_repo(), limits);
    let mut stalled = connect_reluctantly(&server);
    write!(stalled, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(1000));
    let reply = once(&server, REPO);
    assert_eq!(reply.status, 200);
    assert!(reply.complete);
    assert_eq!(reply.body, server.whole);
    let cut = read_reply(&mut stalled, &mut Vec::new(), false).unwrap();
    assert!(!cut.complete);

    // A reader that keeps up, slowly, is not given up on.
    let keeping_up = {
        let address = server.address;
        std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream.set_read_timeout(Some(patience())).unwrap();
            write!(stream, "GET {REPO} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
            let mut piece = vec![0u8; 64 * 1024];
            let mut taken = 0usize;
            let began = Instant::now();
            // At most 64 KiB every 15 ms, for two seconds.
            while began.elapsed() < Duration::from_secs(2) {
                match stream.read(&mut piece) {
                    Ok(0) | Err(_) => return taken,
                    Ok(n) => taken += n,
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            taken
        })
    };
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(once(&server, REPO).status, 503);
    assert!(keeping_up.join().unwrap() > 1_000_000);
}
