//! The check of what is kept for repos in spaces finds nothing in a store that
//! is whole, and each kind of damage where it is.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use common::TempDir;
use rusqlite::Connection;
use solarpds_drisl::Cid;
use solarpds_store::space::{Checked, Fault, SpaceWrite};
use solarpds_store::{Account, Store};
use solarpds_testkit::Rng;
use space_support::{
    ALICE, BOB, FAR, PERSONAL, START, account, archive, everything, host, lose, make_tables,
    on_disk, path, record, show, space, uri,
};
use std::collections::BTreeMap;
use std::path::PathBuf;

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

/// A fault with where it is said to be.
type Found = (Option<String>, Option<String>, Fault);

/// What the check looked at in a store, and what it found.
fn look(store: &Store) -> (Checked, Vec<Found>) {
    let mut found = Vec::new();
    let checked = store
        .space_check(&mut |at, fault| {
            assert!(fault.to_string().ends_with('.'), "{fault}");
            found.push((
                at.did.map(str::to_owned),
                at.space.map(str::to_owned),
                fault,
            ));
        })
        .unwrap();
    (checked, found)
}

fn faults(store: &Store) -> Vec<Found> {
    look(store).1
}

impl World {
    fn check(&self) -> (Checked, Vec<Found>) {
        look(&self.store)
    }

    fn rows(&self, did: &str, uri: &str) -> i64 {
        on_disk(&self.conn, did, uri).unwrap().rows
    }
}

#[test]
fn a_store_without_spaces_has_nothing_to_check() {
    let w = world("check-none");
    assert_eq!(w.check(), (Checked::default(), Vec::new()));
}

/// Whatever has been done to them by the store itself.
#[test]
fn a_store_that_is_whole_has_no_faults() {
    let mut w = world("check-whole");
    let mut rng = Rng::new(51);
    let spaces = [uri(FAR, "one"), uri(FAR, "two"), uri(ALICE, "own")];
    make_tables(&w.store, &w.alice);
    host(&w.db, &w.alice, &spaces[2], PERSONAL);
    let pictures: [&[u8]; 3] = [b"one", b"two", b"three"];
    let mut now = START;
    for round in 0..120 {
        now += 1_000_000;
        let uri = &spaces[rng.index(3)];
        let who = if rng.chance(1, 4) && uri != &spaces[2] {
            &w.bob
        } else {
            &w.alice
        };
        let at = format!("com.example.note/{}", rng.below(9));
        match rng.index(12) {
            0 => {
                w.store
                    .space_clear(who, space(uri), &|_| true, now)
                    .unwrap();
            }
            1 => {
                let records: BTreeMap<String, Vec<u8>> = (0..rng.index(700))
                    .map(|i| {
                        let picture = pictures[rng.index(3)];
                        let shown = (Cid::of_raw(picture), "image/png", picture.len());
                        let shown = &[shown][..rng.index(2)];
                        let text = format!("{i}");
                        (
                            format!("com.example.note/n{i}"),
                            record("com.example.note", &text, shown),
                        )
                    })
                    .collect();
                let bytes = archive(&who.did, uri, now, &records);
                let who = who.clone();
                w.store
                    .space_import_repo(&who, space(uri), &mut &bytes[..], now)
                    .unwrap();
            }
            2..=4 => {
                let gone = SpaceWrite::Delete {
                    path: path(&at),
                    or_nothing: true,
                };
                w.store.space_write(who, space(uri), &[gone], now).unwrap();
            }
            _ => show(&w.store, who, uri, &at, &pictures[..rng.index(4)]),
        }
        if round % 10 == 0 {
            // The two pictures an import named may not have been brought.
            let faults = w.check().1;
            assert!(
                faults
                    .iter()
                    .all(|(_, _, f)| matches!(f, Fault::BlobMissing(_))),
                "{faults:?}"
            );
        }
    }
    for who in [&w.alice, &w.bob] {
        let mut missing = Vec::new();
        w.store
            .space_missing_blobs(who, &mut |cid, _| missing.push(*cid))
            .unwrap();
        for picture in pictures {
            if missing.contains(&Cid::of_raw(picture)) {
                w.store.add_blob(who, &mut &picture[..]).unwrap();
            }
        }
    }
    let before = everything(&w.conn, true);
    let (checked, faults) = w.check();
    assert_eq!(faults, []);
    let count = |sql: &str| w.conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap() as u64;
    assert_eq!(checked.repos, count("SELECT count(*) FROM space_repo"));
    assert!(checked.repos >= 5);
    assert_eq!(checked.records, count("SELECT count(*) FROM space_record"));
    assert_eq!(checked.blobs, count("SELECT count(*) FROM blob_hold"));
    assert_eq!(everything(&w.conn, true), before);
}

/// Each kind of damage is found, and nothing besides: in the repo that has it,
/// with another account's repo in the same space and another space beside it.
#[test]
fn each_kind_of_damage_is_found_where_it_is() {
    let w = world("check-faults");
    let (one, two) = (uri(FAR, "one"), uri(FAR, "two"));
    let (a, b) = ("com.example.note/a", "com.example.note/b");
    for (who, uri) in [(&w.alice, &one), (&w.alice, &two), (&w.bob, &one)] {
        show(&w.store, who, uri, a, &[b"picture"]);
        show(&w.store, who, uri, b, &[b"another"]);
        show(&w.store, who, uri, a, &[b"picture", b"another"]);
    }
    show(
        &w.store,
        &w.alice,
        &one,
        "com.example.note/c",
        &[b"only here"],
    );
    let only = Cid::of_raw(b"only here");
    assert_eq!(w.check().1, []);
    let rows = w.rows(ALICE, &one);
    let other = record("com.example.note", "another", &[]);
    let of_other = Cid::of_drisl(&other);
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let (record_hex, cid_hex) = (hex(&other), hex(of_other.as_bytes().as_slice()));
    let only_hex = hex(only.as_bytes().as_slice());
    let bobs = hex(Cid::of_raw(b"nobody's").as_bytes().as_slice());

    let here = |fault: Fault| (Some(ALICE.to_owned()), Some(one.clone()), fault);
    let accounts = |fault: Fault| (Some(ALICE.to_owned()), None, fault);
    let step = |at: &str| here(Fault::LogStep(at.to_owned()));
    let names = |at: &str| here(Fault::Names(at.to_owned()));
    let cases: Vec<(&str, String, Vec<Found>)> = vec![
        (
            "other bytes under a record's CID",
            format!(
                "UPDATE space_record SET bytes = x'{record_hex}' WHERE repo = {rows} AND path = '{b}'"
            ),
            vec![here(Fault::Record(b.to_owned())), names(b)],
        ),
        (
            "bytes that are no record",
            format!("UPDATE space_record SET bytes = x'ff00' WHERE repo = {rows} AND path = '{b}'"),
            vec![here(Fault::Record(b.to_owned())), names(b)],
        ),
        (
            "a CID that is not one",
            format!(
                "UPDATE space_record SET bytes = x'{record_hex}', cid = x'{cid_hex}'
                     WHERE repo = {rows} AND path = '{b}'"
            ),
            vec![names(b), here(Fault::SetHash), here(Fault::Digest), step(b)],
        ),
        (
            "a record lost",
            format!("DELETE FROM space_record WHERE repo = {rows} AND path = '{b}'"),
            vec![
                here(Fault::SetHash),
                here(Fault::Digest),
                here(Fault::StrayNames(1)),
                step(b),
            ],
        ),
        (
            "the set hash lost",
            format!("DELETE FROM space_state WHERE repo = {rows}"),
            vec![here(Fault::SetHash)],
        ),
        (
            "another set hash",
            format!("UPDATE space_state SET state = zeroblob(2048) WHERE repo = {rows}"),
            vec![here(Fault::SetHash)],
        ),
        (
            "another digest in the head",
            format!("UPDATE space_repo SET data = zeroblob(32) WHERE rows = {rows}"),
            vec![here(Fault::Digest)],
        ),
        (
            "the last operation lost",
            format!("DELETE FROM space_op WHERE repo = {rows} AND path = 'com.example.note/c'"),
            vec![here(Fault::LogCount), here(Fault::LogEnd)],
        ),
        (
            "a revision that the log does not end at",
            format!("UPDATE space_repo SET rev = rev + 1024 WHERE rows = {rows}"),
            vec![here(Fault::LogEnd)],
        ),
        (
            "an operation in the middle lost",
            format!("DELETE FROM space_op WHERE repo = {rows} AND path = '{a}' AND prev IS NULL"),
            vec![step(a), here(Fault::LogCount)],
        ),
        (
            "an operation that leads somewhere else",
            format!("UPDATE space_op SET cid = x'{cid_hex}' WHERE repo = {rows} AND path = '{b}'"),
            vec![step(b)],
        ),
        (
            "an operation that comes from somewhere else",
            format!(
                "UPDATE space_op SET prev = x'{cid_hex}'
                     WHERE repo = {rows} AND path = '{a}' AND prev IS NOT NULL"
            ),
            vec![step(a)],
        ),
        (
            "a name of a blob lost",
            format!("DELETE FROM space_record_blob WHERE repo = {rows} AND path = '{b}'"),
            vec![names(b)],
        ),
        (
            "a name of a blob for a record that is not there",
            format!(
                "INSERT INTO space_record_blob (repo, cid, path, mime, size)
                     SELECT repo, cid, 'com.example.note/z', mime, size FROM space_record_blob
                     WHERE repo = {rows} AND path = '{b}'"
            ),
            vec![here(Fault::StrayNames(1))],
        ),
        (
            "a hold lost",
            format!(
                "DELETE FROM blob_hold WHERE account = {} AND cid = x'{only_hex}'",
                w.alice.id
            ),
            vec![here(Fault::NotHeld(only))],
        ),
        (
            "a hold for nothing",
            format!(
                "INSERT INTO blob_hold (account, cid, module, mime, size)
                     VALUES ({}, x'{bobs}', 'space', 'image/png', 1)",
                w.alice.id
            ),
            vec![accounts(Fault::HeldForNothing(Cid::of_raw(b"nobody's")))],
        ),
        (
            "a head that cannot be read",
            format!("UPDATE space_repo SET rev = -5, data = x'00' WHERE rows = {rows}"),
            vec![here(Fault::Digest), here(Fault::LogEnd)],
        ),
        (
            "a repo in a space that is not there",
            format!("UPDATE space_repo SET space = 900 WHERE rows = {rows}"),
            vec![(Some(ALICE.to_owned()), None, Fault::StrayRows("space_repo"))],
        ),
        (
            "a record whose CID cannot be read",
            format!("UPDATE space_record SET cid = x'01' WHERE repo = {rows} AND path = '{b}'"),
            vec![
                here(Fault::Record(b.to_owned())),
                here(Fault::SetHash),
                here(Fault::Digest),
                step(b),
            ],
        ),
        (
            "an operation whose CID cannot be read",
            format!("UPDATE space_op SET cid = x'01' WHERE repo = {rows} AND path = '{b}'"),
            vec![step(b)],
        ),
        (
            "a name of a blob that cannot be read",
            format!(
                "UPDATE space_record_blob SET cid = x'01' WHERE repo = {rows} AND path = '{b}'"
            ),
            vec![names(b)],
        ),
        (
            "a hold on something that cannot be read",
            format!(
                "INSERT INTO blob_hold (account, cid, module, mime, size)
                 VALUES ({}, x'01', 'space', 'image/png', 1)",
                w.alice.id
            ),
            vec![accounts(Fault::StrayRows("blob_hold"))],
        ),
        (
            "rows that are nobody's",
            format!(
                "INSERT INTO space_record (repo, path, cid, bytes)
                     VALUES (900, '{a}', x'{cid_hex}', x'{record_hex}')"
            ),
            vec![(None, None, Fault::StrayRows("space_record"))],
        ),
        (
            "a log that is nobody's",
            format!("INSERT INTO space_op (repo, rev, idx, path) VALUES (900, 1, 0, '{a}')"),
            vec![(None, None, Fault::StrayRows("space_op"))],
        ),
        (
            "a set hash that is nobody's",
            "INSERT INTO space_state (repo, state) VALUES (0, zeroblob(2048))".to_owned(),
            vec![(None, None, Fault::StrayRows("space_state"))],
        ),
    ];
    for (name, sql, want) in cases {
        // The damage is undone by hand from a copy, since the check looks over
        // another connection and sees only what is on disk.
        let copy = copy_of(&w.conn);
        assert_eq!(w.conn.execute(&sql, []).unwrap(), 1, "{name}");
        assert_eq!(w.check().1, want, "{name}");
        restore(&w.conn, &copy);
        assert_eq!(w.check().1, [], "{name}");
    }

    // A blob whose row is gone, and one whose file is.
    lose(&w.conn, &w.alice, &only);
    assert_eq!(w.check().1, [here(Fault::BlobMissing(only))]);
    w.store.add_blob(&w.alice, &mut &b"only here"[..]).unwrap();
    assert_eq!(w.check().1, []);
    let head = w.store.space_head(&w.alice, space(&one)).unwrap().unwrap();
    let picture = Cid::of_raw(b"picture");
    let file = w.store.space_blob(&head, &picture).unwrap().unwrap().path;
    // Nor does one that a bad disk or a full one has cut short go unseen.
    for other in [&b"pict"[..], b"pictures", b""] {
        std::fs::write(&file, other).unwrap();
        assert_eq!(w.check().1, [here(Fault::BlobLength(picture))]);
    }
    std::fs::remove_file(file).unwrap();
    // Named in both of her spaces, it is told of once.
    assert_eq!(w.check().1, [here(Fault::BlobMissing(picture))]);
}

const TABLES: [&str; 6] = [
    "space_repo",
    "space_record",
    "space_op",
    "space_state",
    "space_record_blob",
    "blob_hold",
];

/// Copies the tables that are damaged into others of this connection's own.
fn copy_of(conn: &Connection) -> Vec<String> {
    TABLES
        .iter()
        .map(|table| {
            conn.execute_batch(&format!(
                "DROP TABLE IF EXISTS temp.copy_{table};
                 CREATE TEMP TABLE copy_{table} AS SELECT * FROM main.{table};"
            ))
            .unwrap();
            format!("DELETE FROM {table}; INSERT INTO {table} SELECT * FROM temp.copy_{table};")
        })
        .collect()
}

fn restore(conn: &Connection, copy: &[String]) {
    conn.execute_batch(&format!("BEGIN; {} COMMIT;", copy.concat()))
        .unwrap();
}

/// Without its policy nobody is let in to a space, and what is asked about it is
/// an error, so that it is no store of which everything can be said to be whole.
#[test]
fn a_policy_that_cannot_be_read_is_found() {
    let w = space_world::world("check-policy");
    let (own, other) = (uri(ALICE, "own"), uri(ALICE, "other"));
    w.create(&own, space_world::ANYONE, START);
    let deleted = w.create(&other, space_world::ANYONE, START);
    let good = "SELECT policy FROM space WHERE uri = ?1";
    let good: String = w.conn.query_row(good, [&own], |row| row.get(0)).unwrap();
    for policy in [
        "'{'",
        "''",
        "'{}'",
        "'[]'",
        r#"'{"$type":"com.example.nobody.policy"}'"#,
        // Not text at all, which only a damaged file can have.
        "CAST(x'ff' AS TEXT)",
    ] {
        let set = format!("UPDATE space SET policy = {policy} WHERE uri = ?1");
        assert_eq!(w.conn.execute(&set, [&own]).unwrap(), 1);
        let want = [(Some(ALICE.to_owned()), Some(own.clone()), Fault::Policy)];
        assert_eq!(faults(&w.store), want, "{policy}");
    }
    let set = "UPDATE space SET policy = ?2 WHERE uri = ?1";
    w.conn.execute(set, [&own, &good]).unwrap();
    assert_eq!(faults(&w.store), []);
    // One that has been deleted has none to be read.
    w.store.space_delete(&deleted, START + 1_000_000).unwrap();
    assert_eq!(faults(&w.store), []);
}

#[test]
fn rows_of_a_space_that_is_not_there_are_found_and_those_of_a_deleted_one_are_none() {
    let w = space_world::world("check-numbers");
    let own = uri(ALICE, "own");
    let hosted = w.create(&own, space_world::ANYONE, START);
    w.write(&w.alice, &own, START + 1_000_000);
    let listener = |space: &str| {
        format!(
            "INSERT INTO space_listener (space, endpoint, token, who, expires)
             SELECT {space}, 'https://far.test', 'token', '{FAR}', 4000000000000000"
        )
    };
    w.conn
        .execute(&listener("(SELECT id FROM space)"), [])
        .unwrap();
    assert_eq!(faults(&w.store), []);
    let member = format!("INSERT INTO space_member VALUES (900, '{FAR}', 1, 1)");
    let writer =
        format!("INSERT INTO space_writer VALUES (900, '{FAR}', 1, zeroblob(32), 1, NULL)");
    for (table, add) in [
        ("space_member", member),
        ("space_writer", writer),
        ("space_listener", listener("900")),
    ] {
        // More rows of the same number say no more than one.
        assert_eq!(w.conn.execute(&add, []).unwrap(), 1);
        let more = add.replace(FAR, BOB).replace("'token'", "'another'");
        assert_eq!(w.conn.execute(&more, []).unwrap(), 1);
        let want = [(None, None, Fault::StrayRows(table))];
        assert_eq!(faults(&w.store), want);
        let take = format!("DELETE FROM {table} WHERE space = 900");
        assert_eq!(w.conn.execute(&take, []).unwrap(), 2);
        assert_eq!(faults(&w.store), []);
    }
    // Whoever listened stays until it has been told that the space is gone.
    w.store.space_delete(&hosted, START + 9_000_000).unwrap();
    let left = "SELECT count(*) FROM space_listener";
    let left: i64 = w.conn.query_row(left, [], |row| row.get(0)).unwrap();
    assert_eq!(left, 1);
    assert_eq!(faults(&w.store), []);
}

/// Rows that wait to be cleared, or that an import is still writing, are not
/// damage, and nor is the hold on what they name.
#[test]
fn what_waits_to_be_cleared_is_no_fault() {
    let w = world("check-waits");
    let one = uri(FAR, "one");
    show(
        &w.store,
        &w.alice,
        &one,
        "com.example.note/a",
        &[b"picture"],
    );
    let rows = w.rows(ALICE, &one);
    for since in ["NULL", "1790000000000000"] {
        w.conn
            .execute_batch(&format!(
                "INSERT INTO space_spare (rows, account, since) VALUES (700, {0}, {since});
                 INSERT INTO space_record (repo, path, cid, bytes)
                 SELECT 700, path, cid, bytes FROM space_record WHERE repo = {rows};
                 INSERT INTO space_record_blob (repo, cid, path, mime, size)
                 VALUES (700, zeroblob(36), 'com.example.note/a', 'image/png', 1);
                 INSERT INTO blob_hold (account, cid, module, mime, size)
                 VALUES ({0}, zeroblob(36), 'space', 'image/png', 1);",
                w.alice.id
            ))
            .unwrap();
        let (checked, faults) = w.check();
        assert_eq!(faults, []);
        assert_eq!((checked.repos, checked.records, checked.blobs), (1, 1, 1));
        w.conn
            .execute_batch(
                "DELETE FROM space_spare WHERE rows = 700;
                 DELETE FROM space_record WHERE repo = 700;
                 DELETE FROM space_record_blob WHERE repo = 700;
                 DELETE FROM blob_hold WHERE cid = zeroblob(36);",
            )
            .unwrap();
    }
}

/// Where a space's own half is here too, what it has of the repos here has to
/// be what they are. What may come about by itself is no fault: a writer that
/// was refused since, one that was taken out, one that has moved away, and one
/// that was brought here from a server whose clock was ahead.
#[test]
fn a_spaces_writers_are_held_against_the_repos_that_are_here() {
    let w = space_world::world("check-writers");
    let own = uri(ALICE, "own");
    let hosted = w.create(&own, space_world::ANYONE, START);
    w.write(&w.alice, &own, START + 1_000_000);
    w.write(&w.bob, &own, START + 2_000_000);
    w.wrote(&own, FAR, START + 3_000_000).unwrap();
    let faults = || faults(&w.store);
    assert_eq!(faults(), []);
    let of = |who: &str| vec![(Some(who.to_owned()), Some(own.clone()), Fault::Writer)];
    let minute = 60_000_000i64 << 10;
    let writer =
        |who: &str, change: &str| format!("UPDATE space_writer SET {change} WHERE did = '{who}'");
    let cases = [
        (
            "another digest",
            writer(BOB, "data = zeroblob(32)"),
            of(BOB),
        ),
        (
            "a later one",
            writer(BOB, &format!("repo_rev = repo_rev + {}", 6 * minute)),
            of(BOB),
        ),
        (
            "a little later",
            writer(BOB, &format!("repo_rev = repo_rev + {}", 4 * minute)),
            vec![],
        ),
        (
            "refused since",
            writer(BOB, "repo_rev = repo_rev - 1024"),
            vec![],
        ),
        (
            "none",
            format!("DELETE FROM space_writer WHERE did = '{BOB}'"),
            vec![],
        ),
        (
            "the authority's is older",
            writer(ALICE, "repo_rev = repo_rev - 1024"),
            of(ALICE),
        ),
        (
            "the authority's is later",
            writer(ALICE, "repo_rev = repo_rev + 1024"),
            of(ALICE),
        ),
        (
            "the authority taken out",
            writer(ALICE, "removed = 1, repo_rev = repo_rev - 1024"),
            vec![],
        ),
        ("a stranger's", writer(FAR, "data = zeroblob(32)"), vec![]),
        (
            "the space's own revision is behind",
            "UPDATE space SET rev = rev - 1024".to_owned(),
            vec![(Some(ALICE.to_owned()), Some(own.clone()), Fault::SpaceRev)],
        ),
        (
            "the space has none",
            "UPDATE space SET rev = NULL".to_owned(),
            vec![(Some(ALICE.to_owned()), Some(own.clone()), Fault::SpaceRev)],
        ),
    ];
    for (name, sql, want) in cases {
        w.conn
            .execute_batch(
                "DROP TABLE IF EXISTS temp.was; DROP TABLE IF EXISTS temp.at;
                 CREATE TEMP TABLE was AS SELECT * FROM main.space_writer;
                 CREATE TEMP TABLE at AS SELECT rev FROM main.space;",
            )
            .unwrap();
        assert_eq!(w.conn.execute(&sql, []).unwrap(), 1, "{name}");
        assert_eq!(faults(), want, "{name}");
        w.conn
            .execute_batch(
                "DELETE FROM space_writer; INSERT INTO space_writer SELECT * FROM temp.was;
                 UPDATE space SET rev = (SELECT rev FROM temp.at);",
            )
            .unwrap();
        assert_eq!(faults(), [], "{name}");
    }
    // One who has moved away goes on where they are now, and this server hears
    // of it as the space's host.
    w.store.deactivate(BOB, START).unwrap();
    w.conn
        .execute(
            &writer(BOB, &format!("repo_rev = repo_rev + {}", 900 * minute)),
            [],
        )
        .unwrap();
    assert_eq!(faults(), []);
    // And a space that has been deleted has no writers to hold against anyone.
    w.store.space_delete(&hosted, START + 9_000_000).unwrap();
    assert_eq!(faults(), []);
}
