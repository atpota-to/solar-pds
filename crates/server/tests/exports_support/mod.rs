//! Shared by the tests of exports whose account is written to meanwhile: a listener with a
//! repo in its store, and an app that is signed in to the account and calls it over HTTP.

// Each test file is a program of its own, and none uses all of this.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::{Repo, TempDir, record_bytes};
use serde_json::{Value, json};
use solarpds_drisl::Cid;
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::{ImportOptions, Store};
use solarpds_syntax::Tid;
use solarpds_testkit::run::patience;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;

pub const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
pub const HOST: &str = "pds.test";
pub const POST: &str = "app.bsky.feed.post";
pub const NOW: u64 = 1_800_000_000_000_000;

/// A listener on this machine, for as long as the program runs.
pub struct Server {
    pub address: SocketAddr,
    pub path: PathBuf,
    /// The head that a signed-in app sends, but for its first line.
    pub signed_in: String,
    _dir: TempDir,
}

/// A server with this repo in its store, and an app signed in to its account.
pub fn start(name: &str, repo: &Repo, limits: Limits) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let mut store = Store::open(&path).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    store.set_signing_key(DID, &repo.key).unwrap();
    let doc = json!({
        "id": DID,
        "alsoKnownAs": ["at://me.test"],
        "verificationMethod": [{
            "id": format!("{DID}#atproto"),
            "type": "Multikey",
            "controller": DID,
            "publicKeyMultibase": repo.key.public().to_multikey(),
        }],
    });
    let mut bytes = Vec::new();
    let doc = solarpds_drisl::from_json(doc.to_string().as_bytes()).unwrap();
    assert!(doc.encode(&mut bytes));
    store
        .set_identity(DID, Some("me.test"), &bytes, NOW)
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let password = store
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    let config = Config {
        hostname: HOST.into(),
    };
    let app = App::new(store, config).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    let mut server = Server {
        address,
        path,
        signed_in: "Content-Type: application/json\r\n".into(),
        _dir: dir,
    };
    let session = server.post(
        "com.atproto.server.createSession",
        &json!({"identifier": "me.test", "password": password}),
    );
    let access = session["accessJwt"].as_str().unwrap();
    server.signed_in += &format!("Authorization: Bearer {access}\r\n");
    server
}

impl Server {
    /// Makes a call that has to go well, and returns what it was answered.
    pub fn post(&self, method: &str, body: &Value) -> Value {
        let mut stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(patience())).unwrap();
        let (signed_in, body) = (&self.signed_in, body.to_string());
        write!(
            stream,
            "POST /xrpc/{method} HTTP/1.1\r\nHost: {HOST}\r\n{signed_in}Content-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut got = Vec::new();
        stream.read_to_end(&mut got).unwrap();
        let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let said = String::from_utf8_lossy(&got[end + 4..]).into_owned();
        assert!(got.starts_with(b"HTTP/1.1 200"), "{method}: {said}");
        serde_json::from_str(&said).unwrap()
    }

    /// Has the app delete all of these in one request.
    pub fn deletes_at_once<'a>(&self, paths: impl Iterator<Item = &'a String>) {
        let gone = |path: &'a String| {
            let (collection, rkey) = place(path);
            json!({
                "$type": "com.atproto.repo.applyWrites#delete",
                "collection": collection,
                "rkey": rkey,
            })
        };
        let writes: Vec<Value> = paths.map(gone).collect();
        self.post(
            "com.atproto.repo.applyWrites",
            &json!({"repo": DID, "writes": writes}),
        );
    }
}

/// The place of a record in a repo, as its collection and its record key.
pub fn place(path: &str) -> (&str, &str) {
    path.split_once('/').unwrap()
}

/// A repo of this many posts, each with a text of about `size` bytes.
pub fn large_posts(count: u64, size: usize) -> Repo {
    let mut records = BTreeMap::new();
    for n in 0..count {
        let post = record_bytes(&format!("{n:05}{}", "x".repeat(size)));
        let rkey = Tid::from_parts(1_700_000_000_000_000 + n, 0).unwrap();
        records.insert(format!("{POST}/{rkey}"), (Cid::of_drisl(&post), post));
    }
    let rev = Tid::from_parts(1_700_000_001_000_000, 0).unwrap();
    Repo::from_records(DID, records, rev)
}
