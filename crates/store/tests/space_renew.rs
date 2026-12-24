//! After a store is put back from an older copy, what others saw of its spaces
//! may be later than what is in it. Renewed, everything has a later revision
//! than any that it can have had, and nobody goes on from a log that is no
//! longer true.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use rusqlite::Connection;
use solarpds_store::space::{Fault, Outcome, Renewed, SpaceError, Standing};
use solarpds_store::{Account, Error, PowerState, Store};
use space_support::{
    ALICE, BOB, FAR, PERSONAL, START, account, archive, check_whole, everything, host, make_tables,
    number, on_disk, record, show, space, uri,
};
use std::collections::BTreeMap;
use std::path::PathBuf;

const DAY: u64 = 24 * 60 * 60 * 1_000_000;
const OPEN: &str = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;

struct World {
    _dir: TempDir,
    db: PathBuf,
    store: Store,
    alice: Account,
    bob: Account,
    conn: Connection,
}

fn world(name: &str) -> World {
    let dir = TempDir::new(name);
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let bob = account(&store, BOB, true);
    let conn = Connection::open(&db).unwrap();
    World {
        _dir: dir,
        db,
        store,
        alice,
        bob,
        conn,
    }
}

impl World {
    fn faults(&self) -> Vec<Fault> {
        let mut found = Vec::new();
        self.store
            .space_check(&mut |_, fault| found.push(fault))
            .unwrap();
        found
    }

    fn space_rev(&self, uri: &str) -> i64 {
        let hosted = self.store.hosted_space(space(uri)).unwrap().unwrap();
        assert!(matches!(hosted.standing, Standing::Live(_)));
        number(hosted.rev.unwrap())
    }

    /// A writer of a space here: its repo's revision and digest, and whether it
    /// has been taken out.
    fn writer(&self, uri: &str, did: &str) -> Option<(i64, Vec<u8>, bool)> {
        use rusqlite::OptionalExtension;
        self.conn
            .query_row(
                "SELECT w.repo_rev, w.data, w.removed IS NOT NULL
                 FROM space_writer w JOIN space s ON s.id = w.space
                 WHERE s.uri = ?1 AND w.did = ?2",
                (uri, did),
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .unwrap()
    }
}

#[test]
fn everything_gets_a_later_revision_and_nothing_else_about_it_changes() {
    let mut w = world("renew-all");
    assert_eq!(w.store.space_renew(START).unwrap(), Renewed::default());
    make_tables(&w.store, &w.alice);
    let own = uri(ALICE, "own");
    let shared = uri(ALICE, "shared");
    host(&w.db, &w.alice, &own, PERSONAL);
    host(&w.db, &w.alice, &shared, OPEN);
    let at = "com.example.note/a";
    let far: Vec<String> = (0..20).map(|i| uri(FAR, &format!("r{i}"))).collect();
    for uri in far.iter().chain([&own, &shared]) {
        show(&w.store, &w.alice, uri, at, &[b"picture"]);
        show(&w.store, &w.alice, uri, "com.example.note/b", &[]);
    }
    show(&w.store, &w.bob, &shared, at, &[]);
    // One that came from elsewhere and is as it came: it still is.
    let moved = uri(FAR, "moved");
    let records = BTreeMap::from([(at.to_owned(), record("com.example.note", "x", &[]))]);
    let came = archive(ALICE, &moved, START, &records);
    let alice = w.alice.clone();
    w.store.deactivate(ALICE, START).unwrap();
    w.store
        .space_import_repo(&alice, space(&moved), &mut &came[..], START)
        .unwrap();
    w.store.activate(ALICE, START).unwrap();
    // The hosts of some have heard of them, and that of one is given up on.
    let owed = w.store.space_owed(5).unwrap();
    for (i, owed) in owed.iter().enumerate() {
        let outcome = [Outcome::Told, Outcome::GivenUp][usize::from(i == 4)];
        w.store.space_outcome(owed, outcome, START).unwrap();
    }

    let repos: Vec<(&str, &String)> = far
        .iter()
        .chain([&own, &shared, &moved])
        .map(|uri| (ALICE, uri))
        .chain([(BOB, &shared)])
        .collect();
    let before: Vec<_> = repos
        .iter()
        .map(|(did, uri)| on_disk(&w.conn, did, uri).unwrap())
        .collect();
    let spaces = [w.space_rev(&own), w.space_rev(&shared)];
    let source = |w: &World| w.store.space_same(&w.alice, space(&moved)).unwrap();
    let came_from = source(&w);
    assert!(came_from.is_some());

    // Only what came whole has nothing written in it since.
    let untouched = |uri: &str| {
        let head = w.store.space_head(&w.alice, space(uri)).unwrap();
        head.unwrap().is_untouched()
    };
    assert_eq!(
        [&own, &shared, &moved].map(|uri| untouched(uri)),
        [false, false, true]
    );

    // The copy is a day old.
    let done = w.store.space_renew(START + DAY).unwrap();
    // One more for the space that the tables were made for.
    let want = Renewed {
        repos: repos.len() as u64 + 1,
        kept: 0,
        spaces: 2,
    };
    assert_eq!(done, want);
    let floor = i64::try_from((START + DAY) << 10).unwrap();
    for ((did, uri), before) in repos.iter().zip(before) {
        let after = on_disk(&w.conn, did, uri).unwrap();
        assert!(after.rev >= floor && after.rev > before.rev);
        assert_eq!((after.floor, after.ops.len()), (Some(after.rev), 0));
        assert_eq!((after.data, after.links), (before.data, before.links));
        assert_eq!(after.records, before.records);
        assert_eq!(after.rows, before.rows);
        // Somebody else's host has all of them to hear of again.
        assert_eq!(
            after.told,
            (!uri.starts_with(&far[0][..30])).then_some(after.rev)
        );
    }
    assert!(w.space_rev(&own) >= floor && w.space_rev(&own) > spaces[0]);
    assert!(w.space_rev(&shared) >= floor && w.space_rev(&shared) > spaces[1]);
    for (did, uri) in [(ALICE, &own), (ALICE, &shared), (BOB, &shared)] {
        let head = on_disk(&w.conn, did, uri).unwrap();
        assert_eq!(w.writer(uri, did), Some((head.rev, head.data, false)));
    }
    assert_eq!(w.store.space_owed(99).unwrap().len(), far.len() + 2);
    assert_eq!(source(&w), came_from);
    assert_eq!(w.faults(), []);
    check_whole(&w.conn);

    // Again, as when it was cut short: later still.
    let first = on_disk(&w.conn, ALICE, &own).unwrap().rev;
    w.store.space_renew(START + DAY).unwrap();
    assert!(on_disk(&w.conn, ALICE, &own).unwrap().rev > first);
    // And it goes on from there.
    assert!(untouched(&own));
    show(&w.store, &w.alice, &own, at, &[]);
    assert_eq!(on_disk(&w.conn, ALICE, &own).unwrap().ops.len(), 1);
    assert!(!untouched(&own));
}

/// A writer that the authority took out does not come back by this, and one
/// whose account is not active is not spoken for.
#[test]
fn nobody_becomes_a_writer_by_being_renewed() {
    let w = world("renew-out");
    make_tables(&w.store, &w.alice);
    let (shared, closed) = (uri(ALICE, "shared"), uri(ALICE, "closed"));
    for uri in [&shared, &closed] {
        host(&w.db, &w.alice, uri, OPEN);
        show(&w.store, &w.bob, uri, "com.example.note/a", &[]);
        assert!(w.writer(uri, BOB).is_some());
    }
    let taken_out = "UPDATE space_writer SET removed = 1 WHERE did = ?1
                       AND space = (SELECT id FROM space WHERE uri = ?2)";
    assert_eq!(w.conn.execute(taken_out, (BOB, &shared)).unwrap(), 1);
    // Since then only the authority writes in it.
    host(&w.db, &w.alice, &closed, PERSONAL);
    let was = [w.writer(&shared, BOB), w.writer(&closed, BOB)];
    w.store.space_renew(START + DAY).unwrap();
    let now = w.writer(&shared, BOB).unwrap();
    assert!(now.2 && now.0 > was[0].as_ref().unwrap().0);
    // The space's next host goes by what is known here: this repo, as it is.
    let bob = w.store.account(BOB).unwrap().unwrap();
    let head = w.store.space_head(&bob, space(&shared)).unwrap().unwrap();
    assert_eq!((now.0, now.1), (number(head.rev), head.data.to_vec()));
    assert_eq!(w.writer(&closed, BOB), was[1]);

    let w = world("renew-off");
    make_tables(&w.store, &w.alice);
    host(&w.db, &w.alice, &shared, OPEN);
    show(&w.store, &w.bob, &shared, "com.example.note/a", &[]);
    show(&w.store, &w.alice, &shared, "com.example.note/a", &[]);
    let was = w.writer(&shared, BOB);
    let repos = [ALICE, BOB].map(|did| on_disk(&w.conn, did, &shared).unwrap());
    w.store.deactivate(BOB, START).unwrap();
    w.store.deactivate(ALICE, START).unwrap();
    let done = w.store.space_renew(START + DAY).unwrap();
    // One more for the space that the tables were made for.
    assert_eq!((done.repos, done.kept), (0, 3));
    let after = [ALICE, BOB].map(|did| on_disk(&w.conn, did, &shared).unwrap());
    assert_eq!(after, repos);
    assert_eq!(w.writer(&shared, BOB), was);
    // The authority is always one of its own writers.
    let head = on_disk(&w.conn, ALICE, &shared).unwrap();
    assert_eq!(w.writer(&shared, ALICE).unwrap().0, head.rev);
}

#[test]
fn nothing_is_renewed_while_writes_are_closed() {
    let w = world("renew-power");
    make_tables(&w.store, &w.alice);
    w.store
        .set_power(PowerState::WindingDown, None, START)
        .unwrap();
    let before = everything(&w.conn, true);
    let refused = w.store.space_renew(START + DAY);
    assert!(
        matches!(refused, Err(SpaceError::Store(Error::WritesClosed))),
        "{refused:?}"
    );
    assert_eq!(everything(&w.conn, true), before);
}
