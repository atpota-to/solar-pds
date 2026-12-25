//! For the tests of review 40 that need a relay: a server with one account,
//! posts written to its store from outside, and a reader of its firehose that
//! says which posts it heard of.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../../store/tests/common/mod.rs"]
pub mod common;

use common::TempDir;
use solarpds_drisl::{Encoder, Value};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Crawl, Limits, serve};
use solarpds_store::{RecordWrite, Store};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DID: &str = "did:plc:ffffffffffffffffffffffff";
pub const MINUTE: u64 = 60 * 1_000_000;

/// The machine's clock, in microseconds since 1970: what the server goes by.
pub fn clock() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

pub struct Server {
    pub address: SocketAddr,
    path: PathBuf,
    _dir: TempDir,
}

/// A server with one account, that asks relays as `crawl` has it.
pub fn start(name: &str, crawl: Option<Crawl>) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap();
    store.create_account(DID, &key, clock() - MINUTE).unwrap();
    let config = Config {
        hostname: "pds.test".into(),
    };
    let mut app = App::new(store, config).unwrap();
    if let Some(crawl) = crawl {
        app.set_crawl(crawl);
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        panic!(
            "the listener stopped: {}",
            serve(listener, app, Limits::default())
        )
    });
    Server {
        address,
        path,
        _dir: dir,
    }
}

impl Server {
    /// Writes a post now, as another process would, with this record key.
    pub fn post(&self, rkey: &str) {
        let store = Store::open_existing(&self.path).unwrap();
        let mut record = Vec::new();
        Encoder::new(&mut record)
            .map(1)
            .text("$type")
            .text("app.bsky.feed.post");
        let create = RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey,
            record: &record,
        };
        store.write(DID, &[create], clock()).unwrap();
    }

    /// `solarpds number-past` with this number, as another process.
    pub fn number_past(&self, event: u64) {
        let store = Store::open_existing(&self.path).unwrap();
        store.number_past(i64::try_from(event).unwrap()).unwrap();
    }

    /// A reader of the firehose, with the cursor it comes with if it has one.
    pub fn reader(&self, cursor: Option<u64>) -> Reader {
        let mut stream = TcpStream::connect(self.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let query = cursor.map(|c| format!("?cursor={c}")).unwrap_or_default();
        write!(
            stream,
            "GET /xrpc/com.atproto.sync.subscribeRepos{query} HTTP/1.1\r\nHost: a\r\n\
             Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut one = [0];
            stream.read_exact(&mut one).unwrap();
            head.push(one[0]);
        }
        assert!(head.starts_with(b"HTTP/1.1 101"));
        Reader(stream)
    }
}

pub struct Reader(TcpStream);

impl Reader {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let mut bytes = [0; N];
        self.0.read_exact(&mut bytes).unwrap();
        bytes
    }

    /// What comes next: the record key of a post, or the name of the message
    /// or error if it is something else.
    pub fn hears(&mut self) -> String {
        let [first, second] = self.take();
        assert_eq!(first, 0x82, "one binary frame");
        let length = match second {
            126 => usize::from(u16::from_be_bytes(self.take())),
            127 => panic!("a large frame"),
            n => usize::from(n),
        };
        let mut payload = vec![0; length];
        self.0.read_exact(&mut payload).unwrap();
        let split = (1..payload.len())
            .find(|&n| Value::decode(&payload[..n]).is_ok())
            .unwrap();
        let header = Value::decode(&payload[..split]).unwrap();
        let body = Value::decode(&payload[split..]).unwrap();
        let text = |value: Option<&Value>| match value {
            Some(Value::Text(text)) => text.clone(),
            other => panic!("{other:?}"),
        };
        match (header.get("t"), body.get("ops")) {
            // The first commit of an account has none.
            (Some(_), Some(Value::Array(ops))) if !ops.is_empty() => {
                let path = text(ops[0].get("path"));
                path.rsplit('/').next().unwrap().to_owned()
            }
            (Some(kind), _) => text(Some(kind)),
            (None, _) => text(body.get("error")),
        }
    }
}
