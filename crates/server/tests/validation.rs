//! Records checked against their lexicons as they are written, as the
//! reference checks them: `valid` for a known type, `unknown` for another,
//! nothing said when the client asked for no check, and a record its
//! lexicon refuses refused with `InvalidRequest`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use serde_json::{Value, json};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

const DID: &str = "did:plc:vvvvvvvvvvvvvvvvvvvvvvvv";
const HOST: &str = "pds.test";
const NOW: u64 = 1_800_000_000_000_000;

/// Sends one request and returns the status and the body as JSON.
fn call(address: SocketAddr, head: &str, body: &str) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "{head}Host: {HOST}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut got = Vec::new();
    stream.read_to_end(&mut got).unwrap();
    let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&got[9..12]).parse().unwrap();
    let json = serde_json::from_slice(&got[end + 4..]).unwrap_or(Value::Null);
    (status, json)
}

struct Writer {
    address: SocketAddr,
    access: String,
    _dir: TempDir,
}

impl Writer {
    fn start() -> Writer {
        // A directory of its own for each test in this file.
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = TempDir::new(&format!("validation-{n}"));
        let store = Store::open(&dir.file("s.db")).unwrap();
        let key = SigningKey::from_bytes(Curve::K256, &[0x5e; 32]).unwrap();
        store.create_account(DID, &key, NOW).unwrap();
        let account = store.account(DID).unwrap().unwrap();
        let password = store
            .create_app_password(&account, "phone", false, NOW)
            .unwrap();
        let app = App::new(
            store,
            Config {
                hostname: HOST.into(),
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
        let (status, session) = call(
            address,
            "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nContent-Type: application/json\r\n",
            &json!({"identifier": DID, "password": password}).to_string(),
        );
        assert_eq!(status, 200, "{session}");
        Writer {
            address,
            access: session["accessJwt"].as_str().unwrap().to_owned(),
            _dir: dir,
        }
    }

    fn post(&self, nsid: &str, body: &Value) -> (u16, Value) {
        call(
            self.address,
            &format!(
                "POST /xrpc/{nsid} HTTP/1.1\r\nAuthorization: Bearer {}\r\n\
                 Content-Type: application/json\r\n",
                self.access
            ),
            &body.to_string(),
        )
    }

    fn create(&self, collection: &str, record: Value, validate: Option<Value>) -> (u16, Value) {
        let mut body = json!({"repo": DID, "collection": collection, "record": record});
        if let Some(validate) = validate {
            body["validate"] = validate;
        }
        self.post("com.atproto.repo.createRecord", &body)
    }

    fn get(&self, target: &str) -> (u16, Value) {
        call(
            self.address,
            &format!("GET /xrpc/{target} HTTP/1.1\r\n"),
            "",
        )
    }
}

fn post(text: &str) -> Value {
    json!({"$type": "app.bsky.feed.post", "text": text, "createdAt": "2026-12-01T00:00:00.000Z"})
}

/// The status, error name and message of a refusal.
fn refused((status, body): (u16, Value)) -> (u16, String, String) {
    let text = |name: &str| body[name].as_str().unwrap_or_default().to_owned();
    (status, text("error"), text("message"))
}

#[test]
fn records_checked_as_written() {
    let writer = Writer::start();

    // A known type, valid; asked for or not.
    for validate in [None, Some(json!(true))] {
        let (status, made) = writer.create("app.bsky.feed.post", post("hi"), validate);
        assert_eq!(status, 200, "{made}");
        assert_eq!(made["validationStatus"], "valid");
    }
    // Not checked when the client says so: nothing said of it.
    let (status, made) = writer.create("app.bsky.feed.post", post("hi"), Some(json!(false)));
    assert_eq!(status, 200, "{made}");
    assert_eq!(made.get("validationStatus"), None, "{made}");

    // A known type its lexicon refuses: 301 graphemes, or no createdAt.
    let long = writer.create("app.bsky.feed.post", post(&"a".repeat(301)), None);
    let (status, error, message) = refused(long);
    assert_eq!(
        (status, error.as_str()),
        (400, "InvalidRequest"),
        "{message}"
    );
    assert!(
        message.starts_with("Invalid app.bsky.feed.post record:"),
        "{message}"
    );
    let undated = json!({"$type": "app.bsky.feed.post", "text": "hi"});
    assert_eq!(
        refused(writer.create("app.bsky.feed.post", undated.clone(), None)).0,
        400
    );
    // Taken as it is when the client asks for no check.
    let (status, made) = writer.create("app.bsky.feed.post", undated, Some(json!(false)));
    assert_eq!(status, 200, "{made}");

    // A type no lexicon here describes: unknown, or refused if a check was
    // asked for.
    let thing = json!({"$type": "com.example.thing", "anything": [1, 2, 3]});
    let (status, made) = writer.create("com.example.thing", thing.clone(), None);
    assert_eq!(status, 200, "{made}");
    assert_eq!(made["validationStatus"], "unknown");
    let (status, error, message) =
        refused(writer.create("com.example.thing", thing, Some(json!(true))));
    assert_eq!(
        (status, error.as_str(), message.as_str()),
        (
            400,
            "InvalidRequest",
            "Unknown lexicon type: com.example.thing"
        )
    );

    // The record key its lexicon names: a profile is only ever `self`.
    let profile = json!({"$type": "app.bsky.actor.profile", "displayName": "v"});
    let (status, _, message) = refused(writer.post(
        "com.atproto.repo.putRecord",
        &json!({"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "other", "record": profile}),
    ));
    assert_eq!(status, 400, "{message}");
    let (status, made) = writer.post(
        "com.atproto.repo.putRecord",
        &json!({"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self", "record": profile}),
    );
    assert_eq!(status, 200, "{made}");
    assert_eq!(made["validationStatus"], "valid");

    // No `$type`: the collection is taken as one, and kept with the record.
    let (status, made) = writer.create(
        "app.bsky.feed.post",
        json!({"text": "untyped", "createdAt": "2026-12-01T00:00:00.000Z"}),
        None,
    );
    assert_eq!(status, 200, "{made}");
    assert_eq!(made["validationStatus"], "valid");
    let rkey = made["uri"].as_str().unwrap().rsplit('/').next().unwrap();
    let (_, got) = writer.get(&format!(
        "com.atproto.repo.getRecord?repo={DID}&collection=app.bsky.feed.post&rkey={rkey}"
    ));
    assert_eq!(got["value"]["$type"], "app.bsky.feed.post", "{got}");
    // Another `$type` than the collection: refused, checked or not.
    for validate in [None, Some(json!(false))] {
        let (status, _, message) =
            refused(writer.create("app.bsky.feed.like", post("hi"), validate));
        assert_eq!(
            (status, message.as_str()),
            (
                400,
                "Invalid $type: expected app.bsky.feed.like, got app.bsky.feed.post"
            )
        );
    }

    // What is not a record, and a `validate` that is not a boolean.
    assert_eq!(
        refused(writer.create("app.bsky.feed.post", json!("text"), None)).0,
        400
    );
    assert_eq!(
        refused(writer.create("app.bsky.feed.post", post("hi"), Some(json!("yes")))).0,
        400
    );

    // A batch: each result says what its check found, and one record its
    // lexicon refuses refuses the whole batch.
    let batch = |writes: Value| {
        writer.post(
            "com.atproto.repo.applyWrites",
            &json!({"repo": DID, "writes": writes}),
        )
    };
    let (status, done) = batch(json!([
        {"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post", "value": post("one")},
        {"$type": "com.atproto.repo.applyWrites#create", "collection": "com.example.thing", "value": {"x": 1}},
    ]));
    assert_eq!(status, 200, "{done}");
    assert_eq!(done["results"][0]["validationStatus"], "valid");
    assert_eq!(done["results"][1]["validationStatus"], "unknown");
    let (_, before) = writer.get(&format!("com.atproto.sync.getLatestCommit?did={DID}"));
    let (status, _, message) = refused(batch(json!([
        {"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post", "value": post("fine")},
        {"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post", "value": post(&"b".repeat(400))},
    ])));
    assert_eq!(status, 400, "{message}");
    let (_, after) = writer.get(&format!("com.atproto.sync.getLatestCommit?did={DID}"));
    assert_eq!(before, after, "a refused batch wrote something");
}

#[test]
fn a_batch_of_more_than_200_and_integers_past_53_bits() {
    let writer = Writer::start();
    let create = |text: &str| json!({"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.post", "value": post(text)});
    let batch = |n: usize| {
        writer.post(
            "com.atproto.repo.applyWrites",
            &json!({"repo": DID, "writes": (0..n).map(|i| create(&format!("{i}"))).collect::<Vec<_>>()}),
        )
    };
    let (status, done) = batch(200);
    assert_eq!(status, 200, "{done}");
    let (status, _, message) = refused(batch(201));
    assert_eq!(
        (status, message.as_str()),
        (400, "Too many writes. Max: 200")
    );

    // A facet's byte index, an integer: as far as a JavaScript number holds
    // exactly, and no further, as the reference checks it.
    let faceted = |at: i64| {
        let mut record = post("hi");
        record["facets"] = json!([{
            "index": {"byteStart": 0, "byteEnd": at},
            "features": [{"$type": "app.bsky.richtext.facet#tag", "tag": "x"}],
        }]);
        writer.create("app.bsky.feed.post", record, None)
    };
    assert_eq!(faceted((1 << 53) - 1).0, 200);
    assert_eq!(refused(faceted(1 << 53)).0, 400);
}
