//! The firehose, over a real socket: the handshake, replay from a cursor,
//! events as they happen, and what a client may and may not do.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_drisl::{Encoder, Value};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::{RecordWrite, Store};
use solarpds_syntax::Tid;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

const DID: &str = "did:plc:ffffffffffffffffffffffff";
const START: u64 = 1_800_000_000_000_000;

struct Server {
    address: SocketAddr,
    path: PathBuf,
    _dir: TempDir,
}

/// `path` with `suffix` on the end of its name.
fn path_with(path: &std::path::Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x31; 32]).unwrap()
}

fn start(name: &str, limits: Limits) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    store.create_account(DID, &key(), START).unwrap();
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
        path,
        _dir: dir,
    }
}

/// Writes `count` posts through a second connection to the store, as another
/// process would. Returns the last event's number.
fn write_posts(server: &Server, from: u64, count: u64) -> i64 {
    let store = Store::open_existing(&server.path).unwrap();
    let mut last = 0;
    for n in from..from + count {
        let mut record = Vec::new();
        Encoder::new(&mut record)
            .map(2)
            .text("text")
            .text(&format!("post {n}"))
            .text("$type")
            .text("app.bsky.feed.post");
        let rkey = Tid::from_parts(START + n, 0).unwrap().to_string();
        last = store
            .write(
                DID,
                &[RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: &rkey,
                    record: &record,
                }],
                START + 1000 * n,
            )
            .unwrap()
            .seq
            .unwrap();
    }
    last
}

#[derive(Debug)]
struct Client {
    stream: TcpStream,
    pending: Vec<u8>,
}

fn subscribe(server: &Server, query: &str) -> Result<Client, String> {
    subscribe_as(server, query, "")
}

/// A subscription with `extra` header lines in the handshake.
fn subscribe_as(server: &Server, query: &str, extra: &str) -> Result<Client, String> {
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos{query} HTTP/1.1\r\nHost: a\r\n{extra}\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .unwrap();
    let mut pending = Vec::new();
    let mut piece = [0u8; 4096];
    let end = loop {
        if let Some(at) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "closed during the handshake");
        pending.extend_from_slice(&piece[..n]);
    };
    let head = String::from_utf8(pending[..end].to_vec()).unwrap();
    pending.drain(..end + 4);
    if !head.starts_with("HTTP/1.1 101") {
        // The head and the body, which says why.
        let length: usize = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length: ")
                    .map(str::to_owned)
            })
            .and_then(|l| l.trim().parse().ok())
            .unwrap_or(0);
        while pending.len() < length {
            match stream.read(&mut piece) {
                Ok(0) | Err(_) => break,
                Ok(n) => pending.extend_from_slice(&piece[..n]),
            }
        }
        return Err(format!(
            "{head}\r\n\r\n{}",
            String::from_utf8_lossy(&pending)
        ));
    }
    let lower = head.to_ascii_lowercase();
    assert!(
        lower.contains("sec-websocket-accept: s3pplmbitxaq9kygzzhzrbk+xoo="),
        "{head}"
    );
    assert!(lower.contains("upgrade: websocket"), "{head}");
    Ok(Client { stream, pending })
}

impl Client {
    fn fill(&mut self, n: usize) -> bool {
        let mut piece = [0u8; 65536];
        while self.pending.len() < n {
            match self.stream.read(&mut piece) {
                Ok(0) | Err(_) => return false,
                Ok(got) => self.pending.extend_from_slice(&piece[..got]),
            }
        }
        true
    }

    /// The next frame from the server: its opcode and payload, or `None` if
    /// the connection ended.
    fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        if !self.fill(2) {
            return None;
        }
        assert_eq!(
            self.pending[0] & 0xf0,
            0x80,
            "a final frame, no reserved bits"
        );
        assert_eq!(
            self.pending[1] & 0x80,
            0,
            "a server's frames are not masked"
        );
        let opcode = self.pending[0] & 0x0f;
        let (len, at) = match self.pending[1] & 0x7f {
            126 => {
                assert!(self.fill(4));
                (
                    u16::from_be_bytes([self.pending[2], self.pending[3]]) as usize,
                    4,
                )
            }
            127 => {
                assert!(self.fill(10));
                (
                    u64::from_be_bytes(self.pending[2..10].try_into().unwrap()) as usize,
                    10,
                )
            }
            n => (n as usize, 2),
        };
        assert!(self.fill(at + len));
        let payload = self.pending[at..at + len].to_vec();
        self.pending.drain(..at + len);
        Some((opcode, payload))
    }

    /// The next firehose message: its header and body.
    fn message(&mut self) -> (Value, Value) {
        let (opcode, payload) = self.frame().expect("the connection ended");
        assert_eq!(opcode, 2, "binary");
        let split = (1..payload.len().min(64))
            .find(|&n| Value::decode(&payload[..n]).is_ok())
            .expect("no header");
        (
            Value::decode(&payload[..split]).unwrap(),
            Value::decode(&payload[split..]).unwrap(),
        )
    }

    fn send(&mut self, opcode: u8, payload: &[u8]) {
        let mask = [7, 1, 3, 9];
        let mut out = vec![0x80 | opcode, 0x80 | payload.len() as u8];
        out.extend_from_slice(&mask);
        out.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
        self.stream.write_all(&out).unwrap();
    }
}

fn seq(body: &Value) -> i64 {
    match body.get("seq") {
        Some(Value::Int(seq)) => *seq,
        other => panic!("{other:?}"),
    }
}

fn kind(header: &Value) -> String {
    match header.get("t") {
        Some(Value::Text(t)) => t.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_cursor_replays_and_then_events_arrive_as_they_happen() {
    let server = start("firehose-replay", Limits::default());
    let last = write_posts(&server, 0, 30);
    let mut client = subscribe(&server, "?cursor=0").unwrap();
    // The account's three events, then thirty commits, in order.
    let mut seen = Vec::new();
    while seen.last() != Some(&last) {
        let (header, body) = client.message();
        if seen.len() < 3 {
            assert_eq!(
                kind(&header),
                ["#identity", "#account", "#commit"][seen.len()]
            );
        } else {
            assert_eq!(kind(&header), "#commit");
        }
        seen.push(seq(&body));
    }
    assert_eq!(seen, (1..=last).collect::<Vec<_>>());
    // A write by another connection, as by another process, reaches the
    // subscriber at once: the store tells the server through its socket.
    let next = write_posts(&server, 30, 1);
    assert_eq!(seq(&client.message().1), next);
    // Without the socket, a write is found when the client next says
    // anything: here, a ping, which is answered.
    std::fs::remove_file(path_with(&server.path, ".poke")).unwrap();
    let after = write_posts(&server, 31, 2);
    client
        .stream
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    assert!(
        client.frame().is_none(),
        "the subscriber heard of a write nobody told the server about"
    );
    client
        .stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    client.send(0x9, b"are you there");
    let mut got = Vec::new();
    let mut pong = false;
    // The events and the pong may come in either order.
    while got.last() != Some(&after) || !pong {
        let (opcode, payload) = client.frame().unwrap();
        if opcode == 0xa {
            assert_eq!(payload, b"are you there");
            pong = true;
        } else {
            let split = (1..payload.len())
                .find(|&n| Value::decode(&payload[..n]).is_ok())
                .unwrap();
            got.push(seq(&Value::decode(&payload[split..]).unwrap()));
        }
    }
    assert!(pong);
    assert_eq!(got, vec![after - 1, after]);
    // The client says goodbye; the server answers and closes.
    client.send(0x8, &1000u16.to_be_bytes());
    let (opcode, _) = client.frame().unwrap();
    assert_eq!(opcode, 0x8);
    assert!(client.frame().is_none());
}

#[test]
fn without_a_cursor_only_what_is_new() {
    let server = start("firehose-live", Limits::default());
    write_posts(&server, 0, 5);
    let mut client = subscribe(&server, "").unwrap();
    let next = write_posts(&server, 5, 1);
    assert_eq!(seq(&client.message().1), next);
}

/// A subscriber whose client says nothing for longer than the quiet limit
/// gives its place to a newcomer when every place is taken. One that has
/// spoken more recently keeps it.
#[test]
fn a_quiet_subscriber_gives_its_place_to_a_newcomer() {
    let limits = Limits {
        max_subscribers: 1,
        quiet: Duration::from_millis(500),
        ..Limits::default()
    };
    let server = start("firehose-quiet", limits);
    let mut first = subscribe(&server, "").unwrap();
    // Every place taken, and the first has not been quiet long enough.
    let refused = subscribe(&server, "").unwrap_err();
    assert!(refused.starts_with("HTTP/1.1 503"), "{refused}");
    // Speaking keeps the place.
    std::thread::sleep(Duration::from_millis(400));
    first.send(0x9, b"still here");
    assert_eq!(first.frame().unwrap().0, 0xa);
    std::thread::sleep(Duration::from_millis(200));
    let refused = subscribe(&server, "").unwrap_err();
    assert!(refused.starts_with("HTTP/1.1 503"), "{refused}");
    // Quiet for longer than the limit: the newcomer takes the place, and
    // the first connection ends.
    std::thread::sleep(Duration::from_millis(600));
    let mut second = subscribe(&server, "").unwrap();
    assert!(first.frame().is_none());
    let next = write_posts(&server, 0, 1);
    assert_eq!(seq(&second.message().1), next);
}

/// One address, as the proxy in front gives it, holds at most two places.
/// A third from it is refused while both are in use, and takes the place of
/// one that has gone quiet, most likely the same client after its
/// connection died. When every place is taken, a group of addresses holding
/// two more than the newcomer's gives up its least lately heard place,
/// however often its clients ping.
#[test]
fn one_address_cannot_keep_others_out() {
    let limits = Limits {
        max_subscribers: 3,
        quiet: Duration::from_secs(2),
        ..Limits::default()
    };
    let server = start("firehose-addresses", limits);
    let from = |ip: &str| format!("X-Forwarded-For: 198.51.100.7, {ip}\r\n");
    let ping = |client: &mut Client| {
        client.send(0x9, b"here");
        assert_eq!(client.frame().unwrap().0, 0xa);
    };
    let mut a1 = subscribe_as(&server, "", &from("203.0.113.1")).unwrap();
    let mut a2 = subscribe_as(&server, "", &from("203.0.113.1")).unwrap();
    let refused = subscribe_as(&server, "", &from("203.0.113.1")).unwrap_err();
    assert!(refused.contains("from one address"), "{refused}");
    // a1 goes quiet; a2 does not.
    std::thread::sleep(Duration::from_millis(2200));
    ping(&mut a2);
    let mut a3 = subscribe_as(&server, "", &from("203.0.113.1")).unwrap();
    assert!(a1.frame().is_none(), "the quiet place of the address");
    // An IPv6 address counts by its /64, and every place is now taken.
    let mut b = subscribe_as(&server, "", &from("2001:db8:1:2::5")).unwrap();
    ping(&mut a2);
    ping(&mut a3);
    ping(&mut b);
    // A newcomer from an address with none: the crowded group gives up the
    // place heard from least recently, here a2.
    let mut c = subscribe_as(&server, "", &from("192.0.2.4")).unwrap();
    assert!(
        a2.frame().is_none(),
        "the crowded group's least lately heard place"
    );
    ping(&mut a3);
    ping(&mut b);
    ping(&mut c);
    // One place to each group now: nobody gives way to a second from one.
    let refused = subscribe_as(&server, "", &from("192.0.2.5")).unwrap_err();
    assert!(refused.starts_with("HTTP/1.1 503"), "{refused}");
}

/// Every integer the lexicon allows is a cursor; one below zero is before
/// every event.
#[test]
fn a_negative_cursor_replays_from_the_start() {
    let server = start("firehose-negative", Limits::default());
    write_posts(&server, 0, 2);
    let mut client = subscribe(&server, "?cursor=-5").unwrap();
    assert_eq!(seq(&client.message().1), 1);
}

#[test]
fn cursors_from_the_future_and_the_past() {
    let server = start("firehose-cursors", Limits::default());
    let last = write_posts(&server, 0, 10);
    // Ahead of every event: an error, and the end.
    let mut client = subscribe(&server, &format!("?cursor={}", last + 1)).unwrap();
    let (header, body) = client.message();
    assert_eq!(header.get("op"), Some(&Value::Int(-1)));
    assert_eq!(body.get("error"), Some(&Value::Text("FutureCursor".into())));
    let (opcode, _) = client.frame().unwrap();
    assert_eq!(opcode, 0x8);
    // Behind the oldest kept: told so, then everything that is kept.
    let conn = rusqlite::Connection::open(&server.path).unwrap();
    conn.execute("DELETE FROM event WHERE seq <= 5", [])
        .unwrap();
    drop(conn);
    let mut client = subscribe(&server, "?cursor=2").unwrap();
    let (header, body) = client.message();
    assert_eq!(kind(&header), "#info");
    assert_eq!(
        body.get("name"),
        Some(&Value::Text("OutdatedCursor".into()))
    );
    assert_eq!(seq(&client.message().1), 6);
    // At the newest: nothing until there is something.
    let mut client = subscribe(&server, &format!("?cursor={last}")).unwrap();
    let next = write_posts(&server, 10, 1);
    assert_eq!(seq(&client.message().1), next);
}

#[test]
fn what_is_refused() {
    let limits = Limits {
        max_subscribers: 1,
        ..Limits::default()
    };
    let server = start("firehose-refused", limits);
    let _first = subscribe(&server, "").unwrap();
    let second = subscribe(&server, "").unwrap_err();
    assert!(second.starts_with("HTTP/1.1 503"), "{second}");
    for (request, status) in [
        (
            "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: a\r\n\r\n",
            "426",
        ),
        (
            "GET /xrpc/com.atproto.sync.subscribeRepos?cursor=x HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
            "400",
        ),
        (
            "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Version: 8\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
            "400",
        ),
        (
            "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: nonsense\r\n\r\n",
            "400",
        ),
    ] {
        let mut stream = TcpStream::connect(server.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = [0u8; 12];
        stream.read_exact(&mut reply).unwrap();
        assert_eq!(&reply[9..12], status.as_bytes(), "{request}");
    }
    // A frame a client may not send ends the subscription.
    drop(_first);
    std::thread::sleep(Duration::from_millis(100));
    let mut client = subscribe(&server, "").unwrap();
    client.stream.write_all(&[0x82, 0x01, b'x']).unwrap();
    let (opcode, payload) = client.frame().unwrap();
    assert_eq!((opcode, &payload[..2]), (0x8, &1002u16.to_be_bytes()[..]));
}
