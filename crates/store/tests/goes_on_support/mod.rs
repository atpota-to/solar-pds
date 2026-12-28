//! Shared by the tests of exports that go on while their account is written to: what an
//! export begun at a moment has to hold, and a repo to take one of.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use rusqlite::Connection;
use solarpds_drisl::Encoder;
use solarpds_repo::{CarReader, Curve, SigningKey};
use solarpds_store::{Error, Export, RecordWrite, Store};
use solarpds_syntax::Tid;
use std::collections::BTreeMap;

pub const DID: &str = "did:plc:wwwwwwwwwwwwwwwwwwwwwwww";
/// The time at which the first write is made, in microseconds since 1970.
pub const START: u64 = 1_800_000_000_000_000;
pub const POST: &str = "app.bsky.feed.post";

pub fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::P256, &[0x21; 32]).unwrap()
}

pub fn record(collection: &str, text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    Encoder::new(&mut out)
        .map(2)
        .text("text")
        .text(text)
        .text("$type")
        .text(collection);
    out
}

/// Makes a post for each number, with that as its record key, `at_once` in each write.
pub fn make_posts(
    store: &Store,
    numbers: std::ops::Range<usize>,
    at_once: usize,
    now: u64,
    text: &dyn Fn(usize) -> String,
) {
    let made: Vec<(String, Vec<u8>)> = numbers
        .map(|n| (format!("{n:05}"), record(POST, &text(n))))
        .collect();
    for some in made.chunks(at_once) {
        let writes: Vec<_> = some
            .iter()
            .map(|(rkey, record)| RecordWrite::Create {
                collection: POST,
                rkey,
                record,
            })
            .collect();
        store.write(DID, &writes, now).unwrap();
    }
}

/// The write that deletes such a post.
pub fn gone(rkey: &str) -> RecordWrite<'_> {
    RecordWrite::Delete {
        collection: POST,
        rkey,
    }
}

/// The commit of an export and the blocks after it, each with how often it is there.
#[derive(Debug, PartialEq, Eq)]
pub struct Held {
    pub commit: [u8; 36],
    pub blocks: BTreeMap<[u8; 36], u64>,
}

impl Held {
    /// What an export that begins now has to hold, read from the tables by another
    /// connection.
    pub fn due(conn: &Connection, did: &str, since: Option<Tid>) -> Held {
        let (id, commit): (i64, Vec<u8>) = conn
            .query_row(
                "SELECT id, commit_cid FROM account WHERE did = ?1",
                [did],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let since = since.map_or(-1, |rev| rev.as_u64() as i64);
        let mut blocks = BTreeMap::new();
        for table in ["node", "record"] {
            let sql = format!("SELECT cid FROM {table} WHERE account = ?1 AND rev > ?2");
            let mut stmt = conn.prepare(&sql).unwrap();
            let mut rows = stmt.query((id, since)).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let cid: Vec<u8> = row.get(0).unwrap();
                *blocks.entry(cid.try_into().unwrap()).or_default() += 1;
            }
        }
        Held {
            commit: commit.try_into().unwrap(),
            blocks,
        }
    }

    /// What a file holds, having looked that it is a well-formed one whose blocks have the
    /// hashes that they say and that begins with its commit.
    pub fn of(car: &[u8]) -> Held {
        let reader = CarReader::new(car).unwrap();
        let commit = *reader.roots()[0].as_bytes();
        let mut blocks = BTreeMap::new();
        for (i, block) in reader.enumerate() {
            let (cid, bytes) = block.unwrap();
            assert!(cid.matches(bytes));
            if i == 0 {
                assert_eq!(*cid.as_bytes(), commit);
            } else {
                *blocks.entry(*cid.as_bytes()).or_default() += 1;
            }
        }
        Held { commit, blocks }
    }

    /// Says how two differ, in fewer words than all their blocks would take.
    pub fn assert_is(&self, due: &Held, what: &str) {
        assert_eq!(self.commit, due.commit, "{what}: the commit");
        let not_in = |one: &Held, other: &Held| {
            let differs = |(cid, n): &(&[u8; 36], &u64)| other.blocks.get(*cid) != Some(n);
            one.blocks.iter().filter(differs).count()
        };
        let (missing, extra) = (not_in(due, self), not_in(self, due));
        assert!(
            missing + extra == 0,
            "{what}: {missing} blocks missing or not as often, {extra} too many, of {}",
            due.blocks.len()
        );
    }
}

/// Takes the rest of an export, in pieces of about `target` bytes.
pub fn finish(
    store: &Store,
    export: &mut Export,
    out: &mut Vec<u8>,
    target: usize,
) -> Result<(), Error> {
    while store.export_next(export, out, target)? {}
    Ok(())
}
