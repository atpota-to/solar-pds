//! The server in each power state, set from another connection to the
//! store as `solarpds wind-down`, `wake` and `power` set it: writes refused
//! with 503 and when to come back while winding down or waking, before
//! anything of them is read; signing in, revoking an app password and reading
//! as ever; and the state and how full the battery is told at /xrpc/_status. An
//! account of which a copy is being taken somewhere else is told the same while the
//! rest goes on.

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
use solarpds_store::readings::Reading;
use solarpds_store::{PowerState, Store};
use solarpds_testkit::run::patience;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:ooooooooooooooooooooooooo";
const HOST: &str = "pds.test";
const NOW: u64 = 1_800_000_000_000_000;

struct Reply {
    status: u16,
    head: String,
    json: Value,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

fn call(address: SocketAddr, head: &str, body: &[u8]) -> Reply {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    write!(
        stream,
        "{head}Host: {HOST}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    // A refused write is answered before its body is read, and the body
    // may then not be wanted: a failure to send it is not this test's.
    let _ = stream.write_all(body);
    let mut got = Vec::new();
    let _ = stream.read_to_end(&mut got);
    let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    Reply {
        status: String::from_utf8_lossy(&got[9..12]).parse().unwrap(),
        head: String::from_utf8_lossy(&got[..end]).into_owned(),
        json: serde_json::from_slice(&got[end + 4..]).unwrap_or(Value::Null),
    }
}

struct Server {
    address: SocketAddr,
    access: String,
    password: String,
    owner: Store,
    _dir: TempDir,
}

fn start(name: &str) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x6f; 32]).unwrap();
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
    let mut server = Server {
        address,
        access: String::new(),
        password,
        owner: Store::open(&path).unwrap(),
        _dir: dir,
    };
    let signed_in = server.sign_in();
    assert_eq!(signed_in.status, 200, "{}", signed_in.json);
    server.access = signed_in.json["accessJwt"].as_str().unwrap().to_owned();
    server
}

impl Server {
    fn sign_in(&self) -> Reply {
        call(
            self.address,
            "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nContent-Type: application/json\r\n",
            json!({"identifier": DID, "password": self.password})
                .to_string()
                .as_bytes(),
        )
    }

    fn post(&self, nsid: &str, kind: &str, body: &[u8]) -> Reply {
        call(
            self.address,
            &format!(
                "POST /xrpc/{nsid} HTTP/1.1\r\nAuthorization: Bearer {}\r\nContent-Type: {kind}\r\n",
                self.access
            ),
            body,
        )
    }

    fn create(&self, text: &str) -> Reply {
        let record = json!({"repo": DID, "collection": "app.bsky.feed.post", "record": {
            "$type": "app.bsky.feed.post", "text": text, "createdAt": "2026-12-01T00:00:00.000Z"}});
        self.post(
            "com.atproto.repo.createRecord",
            "application/json",
            record.to_string().as_bytes(),
        )
    }

    fn get(&self, target: &str) -> Reply {
        call(
            self.address,
            &format!("GET /xrpc/{target} HTTP/1.1\r\n"),
            b"",
        )
    }
}

/// What comes in from the sun says where the box stands, and stays the owner's. The time of
/// a reading is by the clock of this machine, as the server's is.
#[test]
fn everybody_is_told_how_full_the_battery_is_and_nothing_else_of_it() {
    let server = start("power-battery");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(now.as_millis()).unwrap() * 1_000;
    let reading = Reading {
        battery: Some(88),
        sun: Some(27_000),
        draw: Some(5_000),
        capacity: Some(288_000),
        zone: Some(3_600),
        measured_secs: None,
    };
    server.owner.keep_reading(&reading, now).unwrap();
    let read_at = solarpds_repo::datetime(now);
    assert_eq!(
        server.get("_status").json,
        json!({"state": "awake", "writes": true, "battery": 88, "batteryReadAt": read_at})
    );
    for state in [
        PowerState::Thrifty,
        PowerState::WindingDown,
        PowerState::Asleep,
        PowerState::Waking,
        PowerState::Awake,
    ] {
        server.owner.set_power(state, Some(600), NOW).unwrap();
        let last = server.owner.last_reading().unwrap().unwrap();
        assert_eq!(last.reading.battery, Some(88));
        assert_eq!(
            server.get("_status").json,
            json!({"state": state.name(), "writes": state.writes_open(),
                   "since": "2027-01-15T08:00:00.000Z",
                   "battery": 88, "batteryReadAt": read_at})
        );
    }
    // Nothing of one from the day before yesterday, nor of one without a battery.
    let status = |reading: &Reading, at| {
        server.owner.keep_reading(reading, at).unwrap();
        server.get("_status").json
    };
    let none = json!({"state": "awake", "writes": true, "since": "2027-01-15T08:00:00.000Z"});
    assert_eq!(status(&reading, now - 2 * 86_400_000_000), none);
    let plug = Reading {
        battery: None,
        ..reading
    };
    assert_eq!(status(&plug, now), none);
}

#[test]
fn writes_close_while_winding_down_and_waking() {
    let server = start("power");
    assert_eq!(server.create("awake").status, 200);
    assert_eq!(
        server.get("_status").json,
        json!({"state": "awake", "writes": true})
    );

    // Winding down, as `solarpds wind-down --retry-after 7200` sets it.
    server
        .owner
        .set_power(PowerState::WindingDown, Some(7200), NOW)
        .unwrap();
    let refused = server.create("winding down");
    assert_eq!(
        (refused.status, refused.json["error"].as_str()),
        (503, Some("ServiceUnavailable"))
    );
    assert_eq!(refused.header("retry-after"), Some("7200"));
    // Uploads and preferences are writes too.
    let image = vec![7u8; 4096];
    let upload = server.post("com.atproto.repo.uploadBlob", "image/png", &image);
    assert_eq!(upload.status, 503);
    let preferences = server.post(
        "app.bsky.actor.putPreferences",
        "application/json",
        br#"{"preferences":[]}"#,
    );
    assert_eq!(preferences.status, 503);
    // Taking an app password away is not, as on the account's page: it may be a thief's.
    let account = server.owner.account(DID).unwrap().unwrap();
    server
        .owner
        .create_app_password(&account, "lost", false, NOW)
        .unwrap();
    let revoked = server.post(
        "com.atproto.server.revokeAppPassword",
        "application/json",
        br#"{"name":"lost"}"#,
    );
    assert_eq!(revoked.status, 200, "{}", revoked.json);
    assert_eq!(server.owner.app_passwords(&account).unwrap().len(), 1);
    // Signing in is not, and nor is reading.
    assert_eq!(server.sign_in().status, 200);
    let listed = server.get(&format!(
        "com.atproto.repo.listRecords?repo={DID}&collection=app.bsky.feed.post"
    ));
    assert_eq!(listed.status, 200);
    assert_eq!(listed.json["records"].as_array().unwrap().len(), 1);
    assert_eq!(
        server.get("_status").json,
        json!({"state": "winding-down", "writes": false, "since": "2027-01-15T08:00:00.000Z"})
    );

    // Waking: still closed, with a shorter wait when none was given.
    server
        .owner
        .set_power(PowerState::Waking, None, NOW + 1)
        .unwrap();
    let refused = server.create("waking");
    assert_eq!(refused.status, 503);
    assert_eq!(refused.header("retry-after"), Some("60"));

    // Asleep, as a finished wind-down leaves it: closed, an hour when no
    // wait was given.
    server
        .owner
        .set_power(PowerState::Asleep, None, NOW + 1)
        .unwrap();
    let refused = server.create("asleep");
    assert_eq!(
        (refused.status, refused.json["message"].as_str()),
        (503, Some("Writes are closed while the server sleeps"))
    );
    assert_eq!(refused.header("retry-after"), Some("3600"));
    assert_eq!(server.get("_status").json["state"], json!("asleep"));
    assert_eq!(server.get("_status").json["writes"], json!(false));

    // Awake, and thrifty: open.
    server
        .owner
        .set_power(PowerState::Awake, None, NOW + 2)
        .unwrap();
    assert_eq!(server.create("awake again").status, 200);
    server
        .owner
        .set_power(PowerState::Thrifty, None, NOW + 3)
        .unwrap();
    assert_eq!(server.create("thrifty").status, 200);
    assert_eq!(server.get("_status").json["writes"], json!(true));
}

#[test]
fn an_account_that_is_being_copied_elsewhere_says_when_to_write_again() {
    let server = start("power-copied");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(now.as_micros()).unwrap();
    assert_eq!(server.create("before").status, 200);
    // As `solarpds move-out` does while it copies, for an hour at most.
    server.owner.hold_writes(DID, &[7; 16], false, now).unwrap();
    let refused = server.create("meanwhile");
    assert_eq!(
        (refused.status, refused.json["error"].as_str()),
        (503, Some("ServiceUnavailable")),
        "{}",
        refused.json
    );
    let wait: u64 = refused.header("retry-after").unwrap().parse().unwrap();
    assert!((3000..=3600).contains(&wait), "{wait}");
    // Reading goes on, and it takes writes again once nothing holds them back.
    let listed = server.get(&format!(
        "com.atproto.repo.listRecords?repo={DID}&collection=app.bsky.feed.post"
    ));
    assert_eq!(listed.json["records"].as_array().unwrap().len(), 1);
    server.owner.let_writes(DID, &[7; 16]).unwrap();
    assert_eq!(server.create("after").status, 200);
}
