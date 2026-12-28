//! What a signed-in account can ask, over a real connection: signing in
//! with an app password, writes, uploads, preferences, refreshing and
//! signing out, which app passwords there are, and what is refused.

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
use solarpds_repo::{Curve, SigningKey, token};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use solarpds_testkit::run::patience;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

const DID: &str = "did:plc:wwwwwwwwwwwwwwwwwwwwwwww";
const HOST: &str = "pds.test";

struct Server {
    address: SocketAddr,
    path: PathBuf,
    password: String,
    _dir: TempDir,
}

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap()
}

fn start(name: &str, limits: Limits) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let now = 1_800_000_000_000_000;
    store.create_account(DID, &key(), now).unwrap();
    let doc = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://writer.test"],"verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}],"service":[{{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://{HOST}"}}]}}"##,
        key().public().to_multikey()
    );
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(doc.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    store
        .set_identity(DID, Some("writer.test"), &bytes, now)
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let password = store
        .create_app_password(&account, "phone", false, now)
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
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    Server {
        address,
        path,
        password,
        _dir: dir,
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        if self.body.is_empty() {
            return Value::Null;
        }
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Reads one response with a length, from `pending` and then `stream`.
fn read_reply(stream: &mut TcpStream, pending: &mut Vec<u8>) -> Reply {
    let mut piece = [0u8; 65536];
    let end = loop {
        if let Some(at) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut piece).unwrap();
        assert!(
            n > 0,
            "the connection ended: {}",
            String::from_utf8_lossy(pending)
        );
        pending.extend_from_slice(&piece[..n]);
    };
    let head = String::from_utf8(pending[..end].to_vec()).unwrap();
    pending.drain(..end + 4);
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap()[9..12].parse().unwrap();
    let headers: Vec<(String, String)> = lines
        .map(|l| {
            let (n, v) = l.split_once(": ").unwrap();
            (n.to_ascii_lowercase(), v.to_owned())
        })
        .collect();
    let length: usize = headers
        .iter()
        .find(|(n, _)| n == "content-length")
        .map_or(0, |(_, v)| v.parse().unwrap());
    while pending.len() < length {
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "the body was cut short");
        pending.extend_from_slice(&piece[..n]);
    }
    let body = pending.drain(..length).collect();
    Reply {
        status,
        headers,
        body,
    }
}

fn connect(server: &Server) -> TcpStream {
    let stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    stream
}

/// One request on its own connection.
fn call(
    server: &Server,
    method: &str,
    nsid: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> Reply {
    let mut stream = connect(server);
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    write!(
        stream,
        "{method} /xrpc/{nsid} HTTP/1.1\r\nHost: {HOST}\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    read_reply(&mut stream, &mut Vec::new())
}

fn post(server: &Server, nsid: &str, token: Option<&str>, body: &Value) -> Reply {
    call(server, "POST", nsid, token, Some(body))
}

fn get(server: &Server, nsid_and_query: &str, token: Option<&str>) -> Reply {
    call(server, "GET", nsid_and_query, token, None)
}

fn sign_in(server: &Server) -> (String, String) {
    sign_in_with(server, &server.password)
}

fn sign_in_with(server: &Server, password: &str) -> (String, String) {
    let reply = post(
        server,
        "com.atproto.server.createSession",
        None,
        &json!({"identifier": "writer.test", "password": password}),
    );
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    let body = reply.json();
    (
        body["accessJwt"].as_str().unwrap().to_owned(),
        body["refreshJwt"].as_str().unwrap().to_owned(),
    )
}

fn error_of(reply: &Reply) -> (u16, String) {
    (
        reply.status,
        reply.json()["error"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    )
}

#[test]
fn signing_in_and_out() {
    let server = start("signed-in-session", Limits::default());
    // A wrong password, an unknown account, and nothing at all.
    for (identifier, password) in [
        ("writer.test", "aaaa-bbbb-cccc-dddd"),
        ("nobody.test", server.password.as_str()),
        ("did:plc:nnnnnnnnnnnnnnnnnnnnnnnn", server.password.as_str()),
    ] {
        let reply = post(
            &server,
            "com.atproto.server.createSession",
            None,
            &json!({"identifier": identifier, "password": password}),
        );
        assert_eq!(
            error_of(&reply),
            (401, "AuthenticationRequired".into()),
            "{identifier}"
        );
    }
    let reply = post(
        &server,
        "com.atproto.server.createSession",
        None,
        &json!({}),
    );
    assert_eq!(reply.status, 400);

    // By handle or by DID, and the password typed in capitals.
    let reply = post(
        &server,
        "com.atproto.server.createSession",
        None,
        &json!({"identifier": DID, "password": server.password.to_uppercase()}),
    );
    assert_eq!(reply.status, 200);
    let (access, refresh) = sign_in(&server);
    let session = get(&server, "com.atproto.server.getSession", Some(&access));
    assert_eq!(session.status, 200);
    let session = session.json();
    assert_eq!(
        (session["did"].as_str(), session["handle"].as_str()),
        (Some(DID), Some("writer.test"))
    );
    assert_eq!(session["didDoc"]["id"], DID);
    assert_eq!(session["active"], true);

    // What is refused, and how: as the reference refuses it.
    assert_eq!(
        error_of(&get(&server, "com.atproto.server.getSession", None)),
        (401, "AuthMissing".into())
    );
    for bad in ["nonsense", &refresh, &format!("{access}x")] {
        assert_eq!(
            error_of(&get(&server, "com.atproto.server.getSession", Some(bad))),
            (400, "InvalidToken".into())
        );
    }
    let mut stream = connect(&server);
    write!(stream, "GET /xrpc/com.atproto.server.getSession HTTP/1.1\r\nHost: a\r\nAuthorization: Basic eDp5\r\n\r\n").unwrap();
    assert_eq!(
        error_of(&read_reply(&mut stream, &mut Vec::new())),
        (400, "InvalidToken".into())
    );

    // A token past its time, signed as the server signs: told so, so that a
    // client knows to refresh.
    let secret = Store::open_existing(&server.path)
        .unwrap()
        .secret("session")
        .unwrap();
    let claims = format!(
        r#"{{"scope":"com.atproto.appPass","sub":"{DID}","aud":"did:web:{HOST}","app":"phone","iat":1,"exp":2}}"#
    );
    let expired = token::sign("at+jwt", claims.as_bytes(), &secret).unwrap();
    assert_eq!(
        error_of(&get(
            &server,
            "com.atproto.server.getSession",
            Some(&expired)
        )),
        (400, "ExpiredToken".into())
    );
    // For another server: refused.
    let elsewhere = token::sign(
        "at+jwt",
        claims
            .replace(HOST, "other.test")
            .replace("\"exp\":2", "\"exp\":9999999999")
            .as_bytes(),
        &secret,
    )
    .unwrap();
    assert_eq!(
        error_of(&get(
            &server,
            "com.atproto.server.getSession",
            Some(&elsewhere)
        )),
        (400, "InvalidToken".into())
    );

    // Refreshing: new tokens, and the refresh token is replaced.
    let reply = post(
        &server,
        "com.atproto.server.refreshSession",
        Some(&refresh),
        &json!({}),
    );
    assert_eq!(reply.status, 200);
    let fresh = reply.json();
    let (access2, refresh2) = (
        fresh["accessJwt"].as_str().unwrap().to_owned(),
        fresh["refreshJwt"].as_str().unwrap().to_owned(),
    );
    assert_ne!(refresh2, refresh);
    assert_eq!(
        get(&server, "com.atproto.server.getSession", Some(&access2)).status,
        200
    );
    // An access token is not a refresh token.
    assert_eq!(
        error_of(&post(
            &server,
            "com.atproto.server.refreshSession",
            Some(&access2),
            &json!({})
        )),
        (400, "InvalidToken".into())
    );
    // Signing out ends the refresh token.
    let out = post(
        &server,
        "com.atproto.server.deleteSession",
        Some(&refresh2),
        &json!({}),
    );
    assert_eq!(out.status, 200);
    assert_eq!(
        error_of(&post(
            &server,
            "com.atproto.server.refreshSession",
            Some(&refresh2),
            &json!({})
        )),
        (400, "ExpiredToken".into())
    );

    // Revoking the app password ends every session opened with it, its
    // access tokens' too.
    let store = Store::open_existing(&server.path).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store.revoke_app_password(&account, "phone").unwrap();
    assert_eq!(
        error_of(&get(
            &server,
            "com.atproto.server.getSession",
            Some(&access)
        )),
        (400, "InvalidToken".into())
    );
}

/// Subscribes to the firehose from now on.
fn subscribe(server: &Server) -> TcpStream {
    let mut stream = connect(server);
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\n\
         Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        assert_eq!(stream.read(&mut byte).unwrap(), 1);
        head.push(byte[0]);
    }
    assert!(head.starts_with(b"HTTP/1.1 101"));
    stream
}

/// The next frame's payload from a subscription.
fn frame(stream: &mut TcpStream) -> Vec<u8> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).unwrap();
    let len = match head[1] & 0x7f {
        126 => {
            let mut b = [0u8; 2];
            stream.read_exact(&mut b).unwrap();
            u16::from_be_bytes(b) as usize
        }
        127 => {
            let mut b = [0u8; 8];
            stream.read_exact(&mut b).unwrap();
            u64::from_be_bytes(b) as usize
        }
        n => n as usize,
    };
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).unwrap();
    payload
}

#[test]
fn writing_over_the_network() {
    let server = start("signed-in-writes", Limits::default());
    let (access, _) = sign_in(&server);
    let mut firehose = subscribe(&server);

    let post_record = json!({"$type": "app.bsky.feed.post", "text": "hello", "createdAt": "2026-12-01T00:00:00.000Z"});
    let made = post(
        &server,
        "com.atproto.repo.createRecord",
        Some(&access),
        &json!({"repo": DID, "collection": "app.bsky.feed.post", "record": post_record}),
    );
    assert_eq!(made.status, 200, "{}", String::from_utf8_lossy(&made.body));
    let made = made.json();
    let uri = made["uri"].as_str().unwrap();
    assert!(
        uri.starts_with(&format!("at://{DID}/app.bsky.feed.post/")),
        "{uri}"
    );
    // Checked against its lexicon, which this server has.
    assert_eq!(made["validationStatus"], "valid");
    // The firehose has it at once: a write in the server's own process.
    let event = frame(&mut firehose);
    assert!(event.windows(7).any(|w| w == b"#commit"));
    let rkey = uri.rsplit('/').next().unwrap().to_owned();
    let got = get(
        &server,
        &format!("com.atproto.repo.getRecord?repo={DID}&collection=app.bsky.feed.post&rkey={rkey}"),
        None,
    );
    assert_eq!(got.json()["value"]["text"], "hello");

    // Put: creates, then replaces; with the wrong record expected, refused.
    let profile = |text: &str| json!({"$type": "app.bsky.actor.profile", "displayName": text});
    let put = |body: Value| post(&server, "com.atproto.repo.putRecord", Some(&access), &body);
    let first = put(
        json!({"repo": "writer.test", "collection": "app.bsky.actor.profile", "rkey": "self", "record": profile("one")}),
    );
    assert_eq!(first.status, 200);
    let first_cid = first.json()["cid"].as_str().unwrap().to_owned();
    let refused = put(
        json!({"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self", "record": profile("x"), "swapRecord": made["cid"]}),
    );
    assert_eq!(error_of(&refused), (400, "InvalidSwap".into()));
    let second = put(
        json!({"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self", "record": profile("two"), "swapRecord": first_cid}),
    );
    assert_eq!(second.status, 200);
    // With the wrong commit expected, refused.
    let stale = put(
        json!({"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self", "record": profile("three"), "swapCommit": made["commit"]["cid"]}),
    );
    assert_eq!(error_of(&stale), (400, "InvalidSwap".into()));
    // The same record again: nothing changes, no commit is made, and the
    // answer names none, as the reference's does.
    let same = put(
        json!({"repo": DID, "collection": "app.bsky.actor.profile", "rkey": "self", "record": profile("two")}),
    );
    assert_eq!(same.status, 200);
    assert_eq!(same.json()["cid"], second.json()["cid"]);
    assert_eq!(same.json().get("commit"), None);
    assert!(second.json().get("commit").is_some());

    // A batch of three.
    let batch = post(
        &server,
        "com.atproto.repo.applyWrites",
        Some(&access),
        &json!({"repo": DID, "writes": [
            {"$type": "com.atproto.repo.applyWrites#create", "collection": "app.bsky.feed.like", "rkey": "3kaaaaaaaaaaa",
             "value": {"$type": "app.bsky.feed.like", "subject": {"uri": uri, "cid": made["cid"]}, "createdAt": "2026-12-01T00:00:00.000Z"}},
            {"$type": "com.atproto.repo.applyWrites#update", "collection": "app.bsky.actor.profile", "rkey": "self", "value": profile("four")},
            {"$type": "com.atproto.repo.applyWrites#delete", "collection": "app.bsky.feed.post", "rkey": rkey},
        ]}),
    );
    assert_eq!(
        batch.status,
        200,
        "{}",
        String::from_utf8_lossy(&batch.body)
    );
    let results = batch.json()["results"].as_array().unwrap().clone();
    assert_eq!(results.len(), 3);
    assert_eq!(
        results[0]["$type"],
        "com.atproto.repo.applyWrites#createResult"
    );
    assert_eq!(
        results[2]["$type"],
        "com.atproto.repo.applyWrites#deleteResult"
    );

    // Deleting what is not there changes nothing and is not an error.
    let gone = post(
        &server,
        "com.atproto.repo.deleteRecord",
        Some(&access),
        &json!({"repo": DID, "collection": "app.bsky.feed.post", "rkey": rkey}),
    );
    assert_eq!((gone.status, gone.json()), (200, json!({})));

    // Another account's repo, a record of the wrong type, and no record.
    let other = post(
        &server,
        "com.atproto.repo.createRecord",
        Some(&access),
        &json!({"repo": "did:plc:oooooooooooooooooooooooo", "collection": "app.bsky.feed.post", "record": post_record}),
    );
    assert_eq!(other.status, 403);
    let wrong = post(
        &server,
        "com.atproto.repo.createRecord",
        Some(&access),
        &json!({"repo": DID, "collection": "app.bsky.feed.like", "record": post_record}),
    );
    assert_eq!(wrong.status, 400);
    let missing = post(
        &server,
        "com.atproto.repo.createRecord",
        Some(&access),
        &json!({"repo": DID, "collection": "app.bsky.feed.post"}),
    );
    assert_eq!(missing.status, 400);
}

#[test]
fn an_image_is_uploaded_and_posted() {
    let server = start("signed-in-upload", Limits::default());
    let (access, _) = sign_in(&server);
    let image: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
    // Sent in chunks, after asking whether to send it at all.
    let mut stream = connect(&server);
    write!(
        stream,
        "POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer {access}\r\n\
         Content-Type: image/png\r\nTransfer-Encoding: chunked\r\nExpect: 100-continue\r\n\r\n"
    )
    .unwrap();
    let mut pending = Vec::new();
    let mut piece = [0u8; 256];
    while !pending.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut piece).unwrap();
        pending.extend_from_slice(&piece[..n]);
    }
    assert!(
        pending.starts_with(b"HTTP/1.1 100 Continue\r\n\r\n"),
        "{}",
        String::from_utf8_lossy(&pending)
    );
    pending.drain(..25);
    for chunk in image.chunks(30_000) {
        write!(stream, "{:x}\r\n", chunk.len()).unwrap();
        stream.write_all(chunk).unwrap();
        stream.write_all(b"\r\n").unwrap();
    }
    stream.write_all(b"0\r\n\r\n").unwrap();
    let uploaded = read_reply(&mut stream, &mut pending);
    assert_eq!(
        uploaded.status,
        200,
        "{}",
        String::from_utf8_lossy(&uploaded.body)
    );
    let blob = uploaded.json()["blob"].clone();
    assert_eq!(
        (blob["mimeType"].as_str(), blob["size"].as_u64()),
        (Some("image/png"), Some(200_000))
    );
    let cid = blob["ref"]["$link"].as_str().unwrap().to_owned();
    assert_eq!(cid, solarpds_drisl::Cid::of_raw(&image).to_string());
    // The connection carries on after a body read to its end.
    assert_eq!(uploaded.header("connection"), None);
    write!(stream, "GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    assert_eq!(read_reply(&mut stream, &mut pending).status, 200);
    // Not served until a record refers to it.
    let blob_url = format!("com.atproto.sync.getBlob?did={DID}&cid={cid}");
    assert_eq!(
        error_of(&get(&server, &blob_url, None)),
        (400, "BlobNotFound".into())
    );
    let made = post(
        &server,
        "com.atproto.repo.createRecord",
        Some(&access),
        &json!({"repo": DID, "collection": "app.bsky.feed.post", "record": {
            "$type": "app.bsky.feed.post", "text": "look", "createdAt": "2026-12-01T00:00:00.000Z",
            "embed": {"$type": "app.bsky.embed.images", "images": [{"alt": "", "image": blob}]}}}),
    );
    assert_eq!(made.status, 200, "{}", String::from_utf8_lossy(&made.body));
    let served = get(&server, &blob_url, None);
    assert_eq!((served.status, served.body.len()), (200, image.len()));
    assert_eq!(served.body, image);

    // Without a token, refused before a byte of it is read. So is one that is said to be
    // larger than any may be.
    let token = format!("Authorization: Bearer {access}\r\n");
    let too_large = solarpds_store::MAX_BLOB_LEN + 1;
    for (token, length, want) in [
        ("", 1_000_000, (401, "AuthMissing")),
        (&*token, too_large, (413, "PayloadTooLarge")),
    ] {
        let mut stream = connect(&server);
        write!(stream, "POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: a\r\n{token}Content-Length: {length}\r\n\r\n").unwrap();
        let (status, name) = error_of(&read_reply(&mut stream, &mut Vec::new()));
        assert_eq!((status, &*name), want);
    }
    // And one that turns out to be, having come in pieces.
    let mut stream = connect(&server);
    write!(stream, "POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: a\r\n{token}Transfer-Encoding: chunked\r\n\r\n").unwrap();
    let piece = [b"100000\r\n".as_slice(), &vec![0; 1 << 20], b"\r\n"].concat();
    for _ in 0..solarpds_store::MAX_BLOB_LEN >> 20 {
        stream.write_all(&piece).unwrap();
    }
    stream.write_all(b"1\r\n0\r\n0\r\n\r\n").unwrap();
    let refused = error_of(&read_reply(&mut stream, &mut Vec::new()));
    assert_eq!(refused, (413, "PayloadTooLarge".into()));
}

#[test]
fn preferences_are_kept() {
    let server = start("signed-in-preferences", Limits::default());
    let (access, _) = sign_in(&server);
    let empty = get(&server, "app.bsky.actor.getPreferences", Some(&access));
    assert_eq!(
        (empty.status, empty.json()),
        (200, json!({"preferences": []}))
    );
    let prefs = json!({"preferences": [
        {"$type": "app.bsky.actor.defs#adultContentPref", "enabled": false},
        {"$type": "app.bsky.actor.defs#savedFeedsPrefV2", "items": [{"id": "x", "type": "timeline", "value": "following", "pinned": true}]},
    ]});
    let put = post(
        &server,
        "app.bsky.actor.putPreferences",
        Some(&access),
        &prefs,
    );
    assert_eq!(put.status, 200);
    let back = get(&server, "app.bsky.actor.getPreferences", Some(&access));
    assert_eq!(back.json(), prefs);
    // Each must name its kind.
    let bad = post(
        &server,
        "app.bsky.actor.putPreferences",
        Some(&access),
        &json!({"preferences": [{"enabled": true}]}),
    );
    assert_eq!(bad.status, 400);
    assert_eq!(
        get(&server, "app.bsky.actor.getPreferences", None).status,
        401
    );
}

/// Any app password shows all of them and takes any of them away, as in the reference, one
/// that may read messages among them, and itself. It makes none.
#[test]
fn app_passwords_are_listed_and_revoked() {
    const LIST: &str = "com.atproto.server.listAppPasswords";
    const REVOKE: &str = "com.atproto.server.revokeAppPassword";
    const SESSION: &str = "com.atproto.server.getSession";
    let server = start("signed-in-app-passwords", Limits::default());
    let store = Store::open_existing(&server.path).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let later = 1_800_000_060_000_000;
    let chat = store
        .create_app_password(&account, "chat \"at\" home", true, later)
        .unwrap();
    // Somebody else here has one by the same name.
    let other = "did:plc:xxxxxxxxxxxxxxxxxxxxxxxx";
    store.create_account(other, &key(), later).unwrap();
    let other = store.account(other).unwrap().unwrap();
    store
        .create_app_password(&other, "phone", false, later)
        .unwrap();
    let (phone, phone_refresh) = sign_in(&server);
    let (messages, messages_refresh) = sign_in_with(&server, &chat);

    let names = |token: &str| {
        let reply = get(&server, LIST, Some(token));
        assert_eq!(reply.status, 200);
        reply.json()
    };
    let first = json!({"name": "phone", "createdAt": "2027-01-15T08:00:00.000Z",
                       "privileged": false});
    let both = json!({"passwords": [
        {"name": "chat \"at\" home", "createdAt": "2027-01-15T08:01:00.000Z", "privileged": true},
        first,
    ]});
    assert_eq!(names(&phone), both);
    assert_eq!(names(&messages), both);

    // Nobody else hears of them, and a refresh token is for something else.
    let name = json!({"name": "phone"});
    for (token, error) in [
        (None, (401, "AuthMissing".to_owned())),
        (Some(&*phone_refresh), (400, "InvalidToken".to_owned())),
    ] {
        assert_eq!(error_of(&get(&server, LIST, token)), error);
        assert_eq!(error_of(&post(&server, REVOKE, token, &name)), error);
    }
    let without = post(&server, REVOKE, Some(&phone), &json!({"names": ["phone"]}));
    assert_eq!(error_of(&without), (400, "InvalidRequest".into()));
    assert_eq!(names(&phone), both);

    // One that is not there is as good as revoked, and then one that is.
    for name in ["tablet", "chat \"at\" home", "chat \"at\" home"] {
        let gone = post(&server, REVOKE, Some(&phone), &json!({"name": name}));
        assert_eq!((gone.status, gone.body.len()), (200, 0));
        assert_eq!(gone.header("content-type"), None);
    }
    assert_eq!(names(&phone), json!({"passwords": [first]}));
    let ended = get(&server, SESSION, Some(&messages));
    assert_eq!(error_of(&ended), (400, "InvalidToken".into()));
    let refresh = "com.atproto.server.refreshSession";
    let ended = post(&server, refresh, Some(&messages_refresh), &json!({}));
    assert_eq!(error_of(&ended), (400, "ExpiredToken".into()));
    assert_eq!(get(&server, SESSION, Some(&phone)).status, 200);

    // It cannot make itself another, and ends with itself.
    let create = "com.atproto.server.createAppPassword";
    let made = post(&server, create, Some(&phone), &json!({"name": "next"}));
    assert_eq!(error_of(&made), (501, "MethodNotImplemented".into()));
    assert_eq!(post(&server, REVOKE, Some(&phone), &name).status, 200);
    let ended = get(&server, LIST, Some(&phone));
    assert_eq!(error_of(&ended), (400, "InvalidToken".into()));
    assert!(store.app_passwords(&account).unwrap().is_empty());
    assert_eq!(store.app_passwords(&other).unwrap().len(), 1);
}

#[test]
fn bodies_have_limits() {
    let limits = Limits {
        write: Duration::from_secs(1),
        ..Limits::default()
    };
    let server = start("signed-in-limits", limits);
    let (access, _) = sign_in(&server);
    // Larger than a write may be: refused, unread, and the connection ends.
    let mut stream = connect(&server);
    write!(
        stream,
        "POST /xrpc/com.atproto.repo.createRecord HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer {access}\r\nContent-Length: 3000000\r\n\r\n"
    )
    .unwrap();
    let reply = read_reply(&mut stream, &mut Vec::new());
    assert_eq!(
        (reply.status, reply.header("connection")),
        (400, Some("close"))
    );
    // A body that stops coming: the connection is given up on.
    let mut stream = connect(&server);
    write!(
        stream,
        "POST /xrpc/com.atproto.repo.createRecord HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer {access}\r\nContent-Length: 100\r\n\r\n{{\"repo\":"
    )
    .unwrap();
    let mut rest = Vec::new();
    let read = stream.read_to_end(&mut rest);
    assert!(
        read.is_err() || rest.is_empty(),
        "{}",
        String::from_utf8_lossy(&rest)
    );
    // Two requests sent at once, the first with a body: both answered.
    let mut stream = connect(&server);
    let body = json!({"identifier": "writer.test", "password": server.password}).to_string();
    write!(
        stream,
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: a\r\nContent-Length: {}\r\n\r\n{body}GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n",
        body.len()
    )
    .unwrap();
    let mut pending = Vec::new();
    assert_eq!(read_reply(&mut stream, &mut pending).status, 200);
    assert_eq!(read_reply(&mut stream, &mut pending).status, 200);
}

#[test]
fn service_tokens() {
    let server = start("signed-in-service-auth", Limits::default());
    let (access, _) = sign_in(&server);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let ask = |query: &str, token: &str| {
        get(
            &server,
            &format!("com.atproto.server.getServiceAuth?{query}"),
            Some(token),
        )
    };
    let made = ask(
        "aud=did:web:video.bsky.app&lxm=com.atproto.repo.uploadBlob",
        &access,
    );
    assert_eq!(made.status, 200, "{}", String::from_utf8_lossy(&made.body));
    let token = made.json()["token"].as_str().unwrap().to_owned();
    // Three parts, signed with the account's own key, ES256K for this one.
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3);
    let header: Value = serde_json::from_slice(&token::from_base64url(parts[0]).unwrap()).unwrap();
    assert_eq!(header, json!({"typ": "JWT", "alg": "ES256K"}));
    let claims: Value = serde_json::from_slice(&token::from_base64url(parts[1]).unwrap()).unwrap();
    assert_eq!(
        (&claims["iss"], &claims["aud"], &claims["lxm"]),
        (
            &json!(DID),
            &json!("did:web:video.bsky.app"),
            &json!("com.atproto.repo.uploadBlob")
        )
    );
    let signature = token::from_base64url(parts[2]).unwrap();
    key()
        .public()
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
        .unwrap();

    // What is refused, as the reference refuses it.
    for (query, error) in [
        ("aud=nonsense", "InvalidRequest"),
        (
            "aud=did:web:x.test&lxm=com.atproto.server.getSession",
            "InvalidRequest",
        ),
        // Direct messages need a privileged app password.
        (
            "aud=did:web:api.bsky.chat&lxm=chat.bsky.convo.listConvos",
            "InvalidRequest",
        ),
        // Unlike the reference: without a method it would do for all of them.
        ("aud=did:web:api.bsky.chat", "InvalidRequest"),
        ("aud=did:web:API.bsky.chat%23bsky_chat", "InvalidRequest"),
        (
            &format!("aud=did:web:x.test&lxm=a.b.c&exp={}", now - 10),
            "BadExpiration",
        ),
        (
            &format!("aud=did:web:x.test&lxm=a.b.c&exp={}", now + 7200),
            "BadExpiration",
        ),
        (
            &format!("aud=did:web:x.test&exp={}", now + 600),
            "BadExpiration",
        ),
    ] {
        assert_eq!(
            error_of(&ask(query, &access)),
            (400, error.into()),
            "{query}"
        );
    }
    assert_eq!(
        get(
            &server,
            "com.atproto.server.getServiceAuth?aud=did:web:x.test",
            None
        )
        .status,
        401
    );
    // A privileged app password may.
    let store = Store::open_existing(&server.path).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let chat = store
        .create_app_password(&account, "chat", true, 1_800_000_000_000_000)
        .unwrap();
    drop(store);
    let reply = post(
        &server,
        "com.atproto.server.createSession",
        None,
        &json!({"identifier": DID, "password": chat}),
    );
    let privileged = reply.json()["accessJwt"].as_str().unwrap().to_owned();
    let made = ask("aud=did:web:api.bsky.chat", &privileged);
    assert_eq!(made.status, 200);
    // For any other service a token without a method is given to both.
    let made = ask("aud=did:web:x.test", &access);
    assert_eq!(made.status, 200);
    let made = ask(
        "aud=did:web:api.bsky.chat%23bsky_chat&lxm=chat.bsky.convo.listConvos",
        &privileged,
    );
    assert_eq!(made.status, 200, "{}", String::from_utf8_lossy(&made.body));
}
