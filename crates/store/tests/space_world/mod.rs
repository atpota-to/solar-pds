//! Shared by the tests of the authority's half of a space: a store with two
//! accounts whose spaces are on, and a look at the tables that asks nothing of
//! the code under test.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::TempDir;
use crate::space_support::{ALICE, BOB, START, account, check_whole, on_disk, put, record, space};
use rusqlite::Connection;
use solarpds_space::{Member, Policy};
use solarpds_store::space::{Fault, Hosted, Listener, Owed, SpaceCommitted, SpaceStep};
use solarpds_store::{Account, PowerState, Store};
use solarpds_syntax::{Did, Tid};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const SECOND: u64 = 1_000_000;
pub const MINUTE: u64 = 60 * SECOND;
pub const HOUR: u64 = 60 * MINUTE;
pub const DAY: u64 = 24 * HOUR;

/// A writer that is no account here.
pub const CAROL: &str = "did:plc:carolcarolcarolcarolcaro";
/// Another.
pub const DAVE: &str = "did:plc:davedavedavedavedavedave";

pub const PERSONAL: &str = r#"{"$type":"com.atproto.personalspace.policy"}"#;
pub const MEMBERS: &str = r#"{"$type":"com.atproto.memberspace.policy"}"#;
pub const ANYONE: &str = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;
pub const OPEN: &str = r#"{"$type":"com.atproto.memberspace.policy","publicRead":true}"#;
pub const LISTED: &str =
    r#"{"$type":"com.atproto.memberspace.policy","publishPolicy":true,"publishMembers":true}"#;
pub const MANAGED: &str =
    r#"{"$type":"com.atproto.managedspace.policy","managingApp":"did:web:app.test#space"}"#;
pub const MANAGED_ELSEWHERE: &str =
    r#"{"$type":"com.atproto.managedspace.policy","managingApp":"did:web:other.test#space"}"#;

pub const READS: Member = Member {
    read: true,
    write: false,
};
pub const WRITES: Member = Member {
    read: true,
    write: true,
};

pub fn policy(json: &str) -> Policy {
    Policy::read(&solarpds_drisl::from_json(json.as_bytes()).unwrap()).unwrap()
}

pub fn did(text: &str) -> Did<'_> {
    Did::new(text).unwrap()
}

/// A revision at a time.
pub fn rev(micros: u64) -> Tid {
    Tid::from_parts(micros, 0).unwrap()
}

/// A row of the set of writers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub repo_rev: Tid,
    pub data: Vec<u8>,
    pub space_rev: Tid,
    pub removed: Option<i64>,
}

pub struct World {
    pub db: PathBuf,
    pub store: Store,
    pub alice: Account,
    pub bob: Account,
    pub conn: Connection,
    agrees: Agrees,
    dir: TempDir,
}

/// Holds, when a test is over, that what it did has left no set of writers that
/// does not agree with the repos here: the check of a store must not take
/// anything that can come about by itself for damage.
struct Agrees(PathBuf);

impl Drop for Agrees {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let store = Store::open_existing(&self.0).unwrap();
        let mut found = Vec::new();
        store
            .space_check(&mut |at, fault| {
                if matches!(fault, Fault::Writer | Fault::SpaceRev) {
                    found.push(format!("{at:?} {fault}"));
                }
            })
            .unwrap();
        assert!(found.is_empty(), "{found:?}");
    }
}

pub fn world(name: &str) -> World {
    let dir = TempDir::new(name);
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let bob = account(&store, BOB, true);
    let conn = Connection::open(&db).unwrap();
    World {
        agrees: Agrees(db.clone()),
        db,
        store,
        alice,
        bob,
        conn,
        dir,
    }
}

impl World {
    /// The same store after the server has been stopped and started: nothing of
    /// what was in memory is left.
    pub fn restart(self) -> World {
        let World {
            db,
            store,
            alice,
            bob,
            conn,
            agrees,
            dir,
        } = self;
        drop(store);
        World {
            store: Store::open_existing(&db).unwrap(),
            db,
            alice,
            bob,
            conn,
            agrees,
            dir,
        }
    }

    pub fn power(&self, state: PowerState) {
        self.store.set_power(state, None, START).unwrap();
    }

    pub fn create(&self, uri: &str, json: &str, now: u64) -> Hosted {
        self.store
            .space_create(&self.alice, space(uri), &policy(json), now)
            .unwrap();
        self.hosted(uri)
    }

    pub fn hosted(&self, uri: &str) -> Hosted {
        self.store.hosted_space(space(uri)).unwrap().unwrap()
    }

    pub fn write(&self, who: &Account, uri: &str, now: u64) -> SpaceCommitted {
        let bytes = record("com.example.note", &format!("at {now}"), &[]);
        self.store
            .space_write(who, space(uri), &[put("com.example.note/a", &bytes)], now)
            .unwrap()
            .unwrap()
    }

    /// Word from elsewhere of what somebody wrote at a time, which comes then.
    pub fn wrote(&self, uri: &str, who: &str, at: u64) -> Option<SpaceStep> {
        self.store
            .space_wrote(&self.hosted(uri), None, did(who), rev(at), &[7; 32], at)
            .unwrap()
    }

    pub fn put_members(&self, uri: &str, members: &[(&str, Member)], now: u64) {
        let members: Vec<_> = members.iter().map(|(who, may)| (did(who), *may)).collect();
        self.store
            .space_members_put(&self.hosted(uri), &members, now)
            .unwrap();
    }

    pub fn id(&self, uri: &str) -> i64 {
        self.conn
            .query_row("SELECT id FROM space WHERE uri = ?1", [uri], |r| r.get(0))
            .unwrap()
    }

    pub fn count(&self, table: &str) -> i64 {
        self.conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    /// The set of writers off the disk.
    pub fn writers(&self, uri: &str) -> BTreeMap<String, Row> {
        let tid = |n: i64| Tid::from_parts((n >> 10) as u64, (n & 1023) as u16).unwrap();
        self.conn
            .prepare(
                "SELECT did, repo_rev, data, space_rev, removed FROM space_writer
                 WHERE space = ?1",
            )
            .unwrap()
            .query_map([self.id(uri)], |r| {
                Ok((
                    r.get(0)?,
                    Row {
                        repo_rev: tid(r.get(1)?),
                        data: r.get(2)?,
                        space_rev: tid(r.get(3)?),
                        removed: r.get(4)?,
                    },
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// The writers that are in it, without those that were taken out.
    pub fn live(&self, uri: &str) -> Vec<String> {
        let writers = self.writers(uri).into_iter();
        writers
            .filter(|(_, row)| row.removed.is_none())
            .map(|(did, _)| did)
            .collect()
    }

    /// The list of members off the disk.
    pub fn members(&self, uri: &str) -> BTreeMap<String, Member> {
        self.conn
            .prepare("SELECT did, read, write FROM space_member WHERE space = ?1")
            .unwrap()
            .query_map([self.id(uri)], |r| {
                Ok((
                    r.get(0)?,
                    Member {
                        read: r.get(1)?,
                        write: r.get(2)?,
                    },
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// The paths of the records in an account's repo in a space, off the disk,
    /// once all that must hold of the repo and of the tables has been checked.
    pub fn paths(&self, who: &str, uri: &str) -> Vec<String> {
        check_whole(&self.conn);
        on_disk(&self.conn, who, uri)
            .map(|disk| disk.records.into_keys().collect())
            .unwrap_or_default()
    }

    /// Everything that is owed.
    pub fn owed(&self) -> Vec<Owed> {
        self.store.space_owed(usize::MAX).unwrap()
    }

    /// Fills a space's set of writers with strangers.
    pub fn strangers(&self, uri: &str, from: i64, to: i64) {
        self.conn
            .execute(
                "WITH RECURSIVE n(i) AS (SELECT ?2 UNION ALL SELECT i + 1 FROM n WHERE i < ?3)
                 INSERT INTO space_writer (space, did, repo_rev, data, space_rev)
                 SELECT ?1, 'did:web:n' || i || '.test', 1, zeroblob(32), i FROM n",
                (self.id(uri), from, to),
            )
            .unwrap();
        // Which it has heard of, one after another.
        self.conn
            .execute(
                "UPDATE space SET rev = max(ifnull(rev, 0), ?2) WHERE id = ?1",
                (self.id(uri), to),
            )
            .unwrap();
    }

    /// Registers a service until a time.
    pub fn listen(
        &self,
        uri: &str,
        (endpoint, who): (&str, &str),
        until: u64,
        now: u64,
    ) -> Result<Option<Tid>, solarpds_store::space::SpaceError> {
        let listener = Listener {
            endpoint,
            token: "secret",
            who,
            expires_micros: until,
        };
        self.store.space_listen(&self.hosted(uri), listener, now)
    }

    /// The endpoints of those who are told of what happens.
    pub fn told(&self, uri: &str, now: u64) -> Vec<String> {
        let mut listeners = self.store.space_listeners(uri, now).unwrap();
        listeners.sort();
        listeners
            .into_iter()
            .map(|(endpoint, _)| endpoint)
            .collect()
    }
}
