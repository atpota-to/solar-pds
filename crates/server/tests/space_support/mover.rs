//! What the tests of moving share: archives of repos and of spaces, made with
//! the same functions the server makes them with and held to the reference's
//! bytes elsewhere, and an app that brings them.

use super::oauth::{Reply, now, read_reply};
use super::{Person, Server, Session, patience};
use serde_json::{Value, json};
use solarpds_drisl::Cid;
use solarpds_space::meta::{self, Writer};
use solarpds_space::{Commit, Member, Policy, SetHash, star};
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::collections::BTreeMap;
use std::io::Write;
use std::net::TcpStream;
use std::time::Duration;

/// Leave for everything in every space of the rooms here.
pub const ALL: &str = "atproto space:com.example.room?authority=*&collection=*\
                   &action=read&action=create&action=update&action=delete\
                   &manage=create&manage=update&manage=delete";

pub const REPO: &str = "com.atproto.space.importRepo";
pub const META: &str = "com.atproto.space.importSpaceMeta";
pub const NOTE: &str = "com.example.note";

/// The records of a repo, by path.
pub type Records = BTreeMap<String, Vec<u8>>;

/// A record in the bytes it is stored in.
pub fn bytes(record: &Value) -> Vec<u8> {
    let record = solarpds_drisl::from_json(record.to_string().as_bytes()).unwrap();
    let mut bytes = Vec::new();
    assert!(record.encode(&mut bytes));
    bytes
}

/// So many notes of this many letters.
pub fn notes(count: usize, letters: usize) -> Records {
    let one = |i: usize| {
        let text = format!("{i} {}", "x".repeat(letters));
        let record = json!({"$type": NOTE, "text": text});
        (format!("{NOTE}/{i:06}"), bytes(&record))
    };
    (0..count).map(one).collect()
}

/// The revision a repo is said to have been at an hour ago.
pub fn earlier() -> Tid {
    Tid::from_parts((now() - 3600) * 1_000_000, 7).unwrap()
}

/// An archive of a repo with these records.
pub fn archive(did: &str, space: &str, rev: Tid, records: &Records) -> Vec<u8> {
    let mut hash = SetHash::empty();
    for (path, bytes) in records {
        hash.add(path, &Cid::of_drisl(bytes)).unwrap();
    }
    let commit = Commit {
        repo: Did::new(did).unwrap(),
        space: SpaceRef::new(space).unwrap(),
        rev,
        data: hash.data(),
    };
    let mut out = Vec::new();
    star::head(&commit.star_meta(), &mut out);
    for (path, bytes) in records {
        star::pair(path.as_bytes(), bytes, &mut out);
    }
    star::end(&mut out);
    out
}

/// An archive of what is kept of a space, with these members and writers, who
/// are given in order.
pub fn kept(space: &str, policy: &Value, members: &[&str], writers: &[(&str, Tid)]) -> Vec<u8> {
    let policy = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
    let policy = Policy::read(&policy).unwrap();
    let mut out = Vec::new();
    let nobody = meta::AllTakenOut::new();
    meta::head_with(SpaceRef::new(space).unwrap(), &policy, &nobody, &mut out);
    let both = Member {
        read: true,
        write: true,
    };
    for did in members {
        meta::member(Did::new(did).unwrap(), both, &mut out);
    }
    for (did, rev) in writers {
        let writer = Writer {
            did: Did::new(did).unwrap(),
            repo_rev: *rev,
            data: [3; 32],
            space_rev: *rev,
        };
        meta::writer(&writer, &mut out);
    }
    meta::end(&mut out);
    out
}

/// Opens a connection and sends the head of a request with a body of `length`
/// bytes, or in chunks, but none of the body.
pub fn begin(session: &Session<'_>, method: &str, length: Option<u64>) -> TcpStream {
    let server = session.server;
    let url = format!("https://{}/xrpc/{method}", server.host);
    let proof = session
        .app
        .proof("POST", &url, Some(&session.access), json!({}));
    let framing = match length {
        Some(length) => format!("Content-Length: {length}"),
        None => "Transfer-Encoding: chunked".into(),
    };
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    write!(
        stream,
        "POST /xrpc/{method} HTTP/1.1\r\nHost: {}\r\nDPoP: {proof}\r\n\
         Authorization: DPoP {}\r\nContent-Type: application/vnd.dasl.star\r\n{framing}\r\n\r\n",
        server.host, session.access,
    )
    .unwrap();
    stream
}

/// Brings an archive.
pub fn bring(session: &Session<'_>, method: &str, body: &[u8]) -> Reply {
    let once = || {
        let mut stream = begin(session, method, Some(body.len() as u64));
        // All of it is there before any of it is taken in, and a large one takes
        // ten seconds of that, where nothing else runs.
        stream
            .set_read_timeout(Some(Duration::from_secs(180)))
            .unwrap();
        // A refusal can come before all of it has gone.
        let _ = stream.write_all(body);
        session.app.heed(read_reply(&mut stream, false))
    };
    let reply = once();
    if reply.error().1 == "use_dpop_nonce" {
        return once();
    }
    reply
}

/// Asks for something small, so that the app has the nonce for what is next.
pub fn hello(session: &Session<'_>) {
    session.get("com.atproto.space.exportSpaceMeta");
}

/// What is kept of a space, as it is given out.
pub fn give(session: &Session<'_>, space: &str) -> Reply {
    session.get(&format!("com.atproto.space.exportSpaceMeta?space={space}"))
}

/// The status and the name of an answer that has a name.
pub fn named(reply: &Reply) -> (u16, String) {
    reply.error()
}

/// That nothing was refused, and nothing said.
#[track_caller]
pub fn assert_taken(reply: &Reply, what: &str) {
    assert_eq!((reply.status, reply.text()), (200, String::new()), "{what}");
    assert_eq!(reply.header("content-type"), None, "{what}");
    assert_eq!(reply.header("cache-control"), Some("private, no-store"));
}

/// The names in a server's folder, without those of the files the store has of
/// its own while it is served.
pub fn beside(server: &Server) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(server.path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !["s.db-wal", "s.db-shm", "s.db.poke"].contains(&name.as_str()))
        .collect();
    names.sort();
    names
}

/// The records of someone's repo in a space, as the store has them.
pub fn records(server: &Server, person: &Person, space: &str) -> Option<Records> {
    let store = server.store();
    let head = store
        .space_head(&server.account(person), SpaceRef::new(space).unwrap())
        .unwrap()?;
    let mut out = Vec::new();
    store
        .space_archive(&head, b"\xa1\x65$type\x60", &mut out)
        .unwrap();
    let mut reader = star::Reader::new(star::LIMITS);
    reader.feed(&out);
    let mut records = Records::new();
    while let Some(item) = reader.next().unwrap() {
        if let star::Item::Pair { key, value } = item {
            records.insert(String::from_utf8(key.to_vec()).unwrap(), value.to_vec());
        }
    }
    Some(records)
}

/// How many rows a server has that belong to no repo, as an archive has that is
/// on its way in.
pub fn staged(server: &Server) -> i64 {
    let db = rusqlite::Connection::open(&server.path).unwrap();
    db.query_row(
        "SELECT count(*) FROM space_record WHERE repo NOT IN (SELECT rows FROM space_repo)",
        [],
        |row| row.get(0),
    )
    .unwrap()
}
