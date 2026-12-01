//! Review: blobs over 64 KiB now share `max_streams` (4 by default) with
//! repo exports. Four clients that ask for the repo's export and read it
//! slowly (or not at all, for the 30 seconds a stalled write is allowed)
//! hold every place, and in that time an ordinary 200 KB image, which goes
//! out in one write to anyone who asks, is refused with 503.
//!
//! See probes/slow_readers.transcript.txt for readers that keep this up
//! indefinitely at about 52 KB/s each.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::{Repo, TempDir, post_with_image};
use solarpds_drisl::{Cid, Encoder};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::{ImportOptions, Store};
use solarpds_syntax::Tid;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

/// About thirty megabytes of records, as in serve.rs's `large_repo`, and a
/// post showing a 200 KB image.
fn repo_with_image(image: &[u8]) -> Repo {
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
    let post = post_with_image("an image", &Cid::of_raw(image), "image/jpeg", image.len());
    records.insert(
        "app.bsky.feed.post/image".into(),
        (Cid::of_drisl(&post), post),
    );
    Repo::from_records(
        DID,
        records,
        Tid::from_parts(1_800_000_000_000_000, 0).unwrap(),
    )
}

fn start(dir: &TempDir, image: &[u8]) -> SocketAddr {
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    store
        .import_repo(
            &mut &repo_with_image(image).car()[..],
            &ImportOptions::default(),
        )
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store.add_blob(&account, &mut &image[..]).unwrap();
    let app = App::new(
        store,
        Config {
            hostname: "pds.test".into(),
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
    address
}

fn connect_reluctantly(address: SocketAddr) -> TcpStream {
    use socket2::{Domain, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(16 * 1024).unwrap();
    socket.connect(&address.into()).unwrap();
    socket.into()
}

fn status_of(address: SocketAddr, target: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: pds.test\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut head = [0u8; 64];
    let n = stream.read(&mut head).unwrap();
    String::from_utf8_lossy(&head[..n])
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn slow_exports_do_not_starve_images() {
    let dir = TempDir::new("review-image-starved");
    let image: Vec<u8> = (0..200_000u32).map(|i| (i % 253) as u8).collect();
    let address = start(&dir, &image);
    let image_target = format!(
        "/xrpc/com.atproto.sync.getBlob?did={DID}&cid={}",
        Cid::of_raw(&image)
    );
    assert_eq!(status_of(address, &image_target), "HTTP/1.1 200 OK");

    // Four default places, four exports nobody reads.
    let stalled: Vec<TcpStream> = (0..Limits::default().max_streams)
        .map(|_| {
            let mut s = connect_reluctantly(address);
            write!(
                s,
                "GET /xrpc/com.atproto.sync.getRepo?did={DID} HTTP/1.1\r\nHost: a\r\n\r\n"
            )
            .unwrap();
            s
        })
        .collect();
    std::thread::sleep(Duration::from_millis(500));

    assert_eq!(
        status_of(address, &image_target),
        "HTTP/1.1 200 OK",
        "a 200 KB image was refused because {} exports were being read slowly",
        stalled.len()
    );
}
