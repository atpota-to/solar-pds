//! Exports over the network while their account posts, deletes and is deactivated, by real
//! requests to a real listener. Each reader is a slow one: the server has stopped in the
//! middle of its export, waiting for it, when the account is written to.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod exports_support;
#[path = "../../store/tests/goes_on_support/mod.rs"]
mod goes_on_support;

use common::Repo;
use exports_support::{DID, HOST, NOW, POST, Server, large_posts, place, start};
use goes_on_support::Held;
use rusqlite::Connection;
use serde_json::json;
use solarpds_server::Limits;
use solarpds_store::Store;
use solarpds_testkit::run::patience;
use std::io::{Read, Write};
use std::net::TcpStream;

/// How much of an answer waits at the most in the kernel for a reader that has stopped,
/// here and at the server, together with the piece that the server has in hand.
const ON_ITS_WAY: usize = 400_000;

impl Server {
    /// Has the app post this, and returns the record key.
    fn makes_a_post(&self, text: &str) -> String {
        let record = json!({
            "$type": POST, "text": text, "createdAt": "2026-12-27T00:00:00.000Z",
        });
        let made = self.post(
            "com.atproto.repo.createRecord",
            &json!({"repo": DID, "collection": POST, "record": record}),
        );
        let uri = made["uri"].as_str().unwrap();
        uri.rsplit('/').next().unwrap().to_owned()
    }

    fn deletes(&self, collection: &str, rkey: &str) {
        self.post(
            "com.atproto.repo.deleteRecord",
            &json!({"repo": DID, "collection": collection, "rkey": rkey}),
        );
    }

    /// What an export that begins now has to hold.
    fn due(&self) -> Held {
        Held::due(&Connection::open(&self.path).unwrap(), DID, None)
    }

    /// Asks for the whole repo on a connection that takes in very little unless it is read
    /// from, and reads this much of the answer.
    fn export(&self, first: usize) -> Reader {
        use socket2::{Domain, Socket, Type};
        let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
        socket.set_recv_buffer_size(16 * 1024).unwrap();
        socket.connect(&self.address.into()).unwrap();
        let mut stream: TcpStream = socket.into();
        stream.set_read_timeout(Some(patience())).unwrap();
        write!(
            stream,
            "GET /xrpc/com.atproto.sync.getRepo?did={DID} HTTP/1.1\r\nHost: {HOST}\r\n\
             Connection: close\r\n\r\n"
        )
        .unwrap();
        let mut reader = Reader {
            stream,
            got: Vec::new(),
        };
        reader.read(first.max(1));
        assert!(reader.got.starts_with(b"HTTP/1.1 200"));
        reader
    }
}

/// Somebody who reads an export, as far as they have got.
struct Reader {
    stream: TcpStream,
    got: Vec<u8>,
}

impl Reader {
    /// Reads until there is this much, or no more to come.
    fn read(&mut self, much: usize) {
        let mut piece = [0u8; 8192];
        while self.got.len() < much {
            match self.stream.read(&mut piece) {
                Ok(0) | Err(_) => return,
                Ok(n) => self.got.extend_from_slice(&piece[..n]),
            }
        }
    }

    /// Reads the rest. Returns the body, and whether it ended with its last chunk.
    fn finish(mut self) -> (Vec<u8>, bool) {
        self.read(usize::MAX);
        let end = self.got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let mut rest = &self.got[end + 4..];
        let mut body = Vec::new();
        while let Some(at) = rest.windows(2).position(|w| w == b"\r\n") {
            let size = std::str::from_utf8(&rest[..at]).unwrap();
            let size = usize::from_str_radix(size, 16).unwrap();
            if size == 0 {
                return (body, &rest[at..] == b"\r\n\r\n");
            }
            let Some(chunk) = rest.get(at + 2..at + 2 + size) else {
                break;
            };
            body.extend_from_slice(chunk);
            rest = rest.get(at + 2 + size + 2..).unwrap_or_default();
        }
        (body, false)
    }
}

/// The app posts and deletes while somebody is reading the export: it arrives whole, ends as
/// a body has to, and is the repo of before. The record deleted is the last of all, which the
/// server cannot have sent yet, so it comes from what was set aside.
#[test]
fn a_post_in_the_middle_of_an_export() {
    let repo = Repo::build(DID, 8000, 31);
    let server = start("post-in-the-middle", &repo, Limits::default());
    let due = server.due();
    let whole = repo.car().len();
    let reader = server.export(100_000);
    assert!(reader.got.len() + ON_ITS_WAY < whole, "{whole}");

    let rkey = server.makes_a_post("in the middle");
    let (collection, last) = place(repo.records.keys().next_back().unwrap());
    server.deletes(collection, last);
    let after = server.due();
    assert_ne!(after.commit, due.commit);

    let (body, is_complete) = reader.finish();
    assert!(is_complete);
    assert_eq!(body.len(), whole);
    let held = Held::of(&body);
    held.assert_is(&due, "begun before the post");
    let deleted = &repo.records[repo.records.keys().next_back().unwrap()].0;
    assert_eq!(held.blocks[deleted.as_bytes()], 1);

    // Whoever asks now gets the repo of now.
    let (body, is_complete) = server.export(0).finish();
    assert!(is_complete);
    Held::of(&body).assert_is(&after, "begun after the post");
    server.deletes(POST, &rkey);
}

/// As many as may go at once, each begun at another commit and stopped at another place:
/// among the nodes, where they end and among the records.
#[test]
fn four_at_once_at_different_places() {
    let repo = Repo::build(DID, 12_000, 32);
    let server = start("four-at-once", &repo, Limits::default());
    let whole = repo.car().len();
    let nodes: usize = repo.nodes.iter().map(|node| node.1.len() + 39).sum();
    // The farthest is still not at its end, and the first two are not past the nodes.
    assert!(ON_ITS_WAY + 100_000 < nodes, "{nodes}");
    assert!(nodes + 200_000 + ON_ITS_WAY < whole, "{nodes} of {whole}");
    let last: Vec<&str> = repo.records.keys().rev().take(12).map(|x| &**x).collect();
    let mut last = last.into_iter().map(place);
    let mut readers = Vec::new();
    for first in [0, 100_000, nodes, nodes + 200_000] {
        readers.push((server.due(), server.export(first)));
        server.makes_a_post(&format!("after the one that has read {first}"));
        for (collection, rkey) in last.by_ref().take(2) {
            server.deletes(collection, rkey);
        }
    }
    // They read on in turns, and the account goes on writing.
    for round in 0..2 {
        for (_, reader) in &mut readers {
            reader.read(reader.got.len() + 30_000);
        }
        server.makes_a_post(&format!("round {round}"));
        for (collection, rkey) in last.by_ref().take(2) {
            server.deletes(collection, rkey);
        }
    }
    for (n, (due, reader)) in readers.into_iter().enumerate() {
        let (body, is_complete) = reader.finish();
        assert!(is_complete, "the one numbered {n}");
        Held::of(&body).assert_is(&due, &format!("the one numbered {n}"));
    }
}

/// Two hundred posts of 100 KB, which go in one request, are more than is kept for anybody.
/// The request goes well, and the exports end without their last chunk. So whoever reads one
/// can tell, and asks again.
#[test]
fn a_batch_too_large_to_be_set_aside_ends_them() {
    let repo = large_posts(200, 100_000);
    let server = start("large-batch", &repo, Limits::default());
    let mut whole = Vec::new();
    let store = Store::open(&server.path).unwrap();
    store.export_repo(DID, &mut whole).unwrap();
    let readers = [server.export(0), server.export(1_000_000)];
    server.deletes_at_once(repo.records.keys());
    for reader in readers {
        let (body, is_complete) = reader.finish();
        assert!(!is_complete);
        assert!(whole.starts_with(&body) && body.len() < whole.len());
    }
    // What is there now is the commit and the empty tree.
    let (body, is_complete) = server.export(0).finish();
    assert!(is_complete);
    assert_eq!(Held::of(&body).blocks.len(), 1);
}

/// The account is deactivated by another process, as the command line does it. An export
/// under which nobody has written goes on, as it did before; the other cannot.
#[test]
fn deactivated_in_the_middle() {
    let repo = Repo::build(DID, 8000, 33);
    for posts in [false, true] {
        let server = start(&format!("deactivated-{posts}"), &repo, Limits::default());
        let due = server.due();
        let reader = server.export(100_000);
        if posts {
            server.makes_a_post("the last here");
        }
        let owner = Store::open(&server.path).unwrap();
        owner.deactivate(DID, NOW + 1).unwrap();
        let (body, is_complete) = reader.finish();
        assert_eq!(is_complete, !posts);
        if is_complete {
            Held::of(&body).assert_is(&due, "nobody wrote");
        } else {
            assert!(body.len() < repo.car().len());
        }
    }
}
