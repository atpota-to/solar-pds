//! Review of asking relays (round 40): a relay that has read nothing here yet is
//! asked because something was written, says yes, comes, and is not given it.
//!
//! A relay remembers the last event it read from a server. Bluesky's sends a cursor
//! only once there is one (indigo, `cmd/relay/relay/slurper.go`: `if cursor > 0`).
//! Without a cursor the stream begins with what is written from then on. So the first
//! post was lost to a relay that came because of it. That took no more than setting
//! the server up: it starts with `--crawl` before the proxy in front of it or its name
//! is right, so the first ask is refused. Then all is well, somebody posts, and the
//! server asks because of the post. The relay says yes, comes, and hears nothing until
//! something else is written. The same goes for a relay that gave the server up before
//! it had read a single event.
//!
//! Seen with Bluesky's relay code in a closed network, both ways: `seq` stayed at -1,
//! the first post never came, and the second did. Nothing in the log says so.
//!
//! The relay below asks for the stream as soon as it has said yes, and was sent
//! nothing. It is given the post since a reader without a cursor is told of what was
//! written before as well, if it comes while a relay is asked or within a minute.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Crawl, Limits, serve};
use solarpds_store::{RecordWrite, Store};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:cccccccccccccccccccccccc";

#[test]
fn a_relay_that_comes_for_the_first_post_is_given_it() {
    let dir = std::env::temp_dir().join(format!("review40-no-cursor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let store = Store::open(&dir.join("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x31; 32]).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(now.as_micros()).unwrap();
    store.create_account(DID, &key, now).unwrap();
    // The first post, for which the relay is asked.
    let post = RecordWrite::Create {
        collection: "com.example.note",
        rkey: "first-of-all",
        record: b"\xa1e$typepcom.example.note",
    };
    store.write(DID, &[post], now).unwrap();
    let hostname = "pds.test".to_owned();
    let mut app = App::new(store, Config { hostname }).unwrap();
    let (tell, asked) = channel();
    let request = move |_: &str| {
        tell.send(()).unwrap();
        Ok(())
    };
    let relays = vec!["relay.test".to_owned()];
    app.set_crawl(Crawl::new("pds.test", relays, Box::new(request)));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(listener, app, Limits::default()));

    // The relay was asked, and comes at once. It has read nothing from here.
    asked.recv_timeout(Duration::from_secs(30)).unwrap();
    let mut relay = TcpStream::connect(address).unwrap();
    let handshake = "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nhost: a\r\n\
                     connection: upgrade\r\nupgrade: websocket\r\nsec-websocket-version: 13\r\n\
                     sec-websocket-key: AAAAAAAAAAAAAAAAAAAAAA==\r\n\r\n";
    relay.write_all(handshake.as_bytes()).unwrap();
    relay
        .set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    let (began, mut got, mut piece) = (Instant::now(), Vec::new(), [0u8; 4096]);
    let has = |got: &[u8]| got.windows(12).any(|part| part == b"first-of-all");
    while !has(&got) && began.elapsed() < Duration::from_secs(5) {
        match relay.read(&mut piece) {
            Ok(n) => got.extend_from_slice(&piece[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => panic!("{e}"),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(got.starts_with(b"HTTP/1.1 101"));
    assert!(
        has(&got),
        "the relay was asked to read this server because of a post, came, and was not given it"
    );
}
