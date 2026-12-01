//! tools/extract-lexicons.mjs strips every key named `description` from
//! the lexicon documents, to drop the prose; but it strips them inside
//! `properties` too, where `description` is the name of a field. So the
//! lexicons in crates/lexicon/src/lexicons.txt have no `description`
//! field in app.bsky.actor.profile, app.bsky.feed.generator,
//! app.bsky.graph.list, app.bsky.graph.starterpack,
//! app.bsky.embed.external#external or
//! com.atproto.label.defs#labelValueDefinitionStrings, and whatever a
//! record holds there is taken as `valid`. The reference refuses each of
//! these (probes/reference-records.py, run against @atproto/pds 0.6.1).
//!
//! The finding tests write what the reference refuses; the control writes
//! what both take.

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

const DID: &str = "did:plc:dddddddddddddddddddddddd";
const HOST: &str = "pds.test";
const NOW: u64 = 1_800_000_000_000_000;
const AT: &str = "2026-12-01T00:00:00.000Z";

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
    fn start(name: &str) -> Writer {
        let dir = TempDir::new(&format!("review12-descriptions-{name}"));
        let store = Store::open(&dir.file("s.db")).unwrap();
        let key = SigningKey::from_bytes(Curve::K256, &[0x5d; 32]).unwrap();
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

    /// Writes a record, with `rkey` by putRecord or without by
    /// createRecord; returns the status and validationStatus.
    fn write(&self, collection: &str, rkey: Option<&str>, record: Value) -> (u16, Value) {
        let mut body = json!({"repo": DID, "collection": collection, "record": record});
        let nsid = match rkey {
            Some(rkey) => {
                body["rkey"] = json!(rkey);
                "com.atproto.repo.putRecord"
            }
            None => "com.atproto.repo.createRecord",
        };
        let (status, answer) = call(
            self.address,
            &format!(
                "POST /xrpc/{nsid} HTTP/1.1\r\nAuthorization: Bearer {}\r\n\
                 Content-Type: application/json\r\n",
                self.access
            ),
            &body.to_string(),
        );
        (status, answer["validationStatus"].clone())
    }
}

fn profile(description: Value) -> Value {
    json!({"$type": "app.bsky.actor.profile", "description": description})
}

fn link_card(description: Value) -> Value {
    json!({"$type": "app.bsky.feed.post", "text": "hi", "createdAt": AT,
           "embed": {"$type": "app.bsky.embed.external",
                     "external": {"uri": "https://example.com", "title": "t", "description": description}}})
}

fn generator(description: Value) -> Value {
    json!({"$type": "app.bsky.feed.generator", "did": "did:web:feed.test", "displayName": "F",
           "description": description, "createdAt": AT})
}

#[test]
fn a_profile_description_past_its_limit_is_refused() {
    let writer = Writer::start("profile-long");
    // The lexicon allows 256 graphemes; the reference answers 400.
    let (status, checked) = writer.write(
        "app.bsky.actor.profile",
        Some("self"),
        profile(json!("x".repeat(300))),
    );
    assert_eq!(
        status, 400,
        "a profile description of 300 graphemes is taken ({checked}); \
         the reference refuses it: maxGraphemes is 256"
    );
}

#[test]
fn a_profile_description_that_is_not_text_is_refused() {
    let writer = Writer::start("profile-number");
    let (status, checked) = writer.write("app.bsky.actor.profile", Some("self"), profile(json!(5)));
    assert_eq!(
        status, 400,
        "a profile description that is a number is taken ({checked}); the reference refuses it"
    );
}

#[test]
fn a_feed_generator_description_past_its_limit_is_refused() {
    let writer = Writer::start("generator");
    let (status, checked) = writer.write(
        "app.bsky.feed.generator",
        None,
        generator(json!("y".repeat(301))),
    );
    assert_eq!(
        status, 400,
        "a feed generator description of 301 graphemes is taken ({checked}); \
         the reference refuses it: maxGraphemes is 300"
    );
}

#[test]
fn a_link_card_description_that_is_not_text_is_refused() {
    let writer = Writer::start("card");
    let (status, checked) = writer.write("app.bsky.feed.post", None, link_card(json!({"a": 1})));
    assert_eq!(
        status, 400,
        "a link card whose description is an object is taken ({checked}); \
         the reference refuses it"
    );
}

#[test]
fn descriptions_within_their_lexicons_are_taken() {
    // The control: what both servers take.
    let writer = Writer::start("control");
    assert_eq!(
        writer.write(
            "app.bsky.actor.profile",
            Some("self"),
            profile(json!("x".repeat(256)))
        ),
        (200, json!("valid"))
    );
    assert_eq!(
        writer.write(
            "app.bsky.feed.generator",
            None,
            generator(json!("y".repeat(300)))
        ),
        (200, json!("valid"))
    );
    assert_eq!(
        writer.write("app.bsky.feed.post", None, link_card(json!("fine"))),
        (200, json!("valid"))
    );
}
