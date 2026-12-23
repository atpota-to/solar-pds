//! Repos in spaces against a plain map: random writes by two accounts to
//! several spaces, each commit then read off the disk and compared, its digest
//! worked out from nothing, and its log of operations replayed.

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
use solarpds_drisl::Cid;
use solarpds_store::space::{SpaceError, SpaceWrite};
use solarpds_store::{Account, Store};
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;
use space_support::{
    ALICE, BOB, FAR, PERSONAL, START, account, check_whole, host, make_tables, number, on_disk,
    path, record, space, uri,
};
use std::collections::BTreeMap;

const COLLECTIONS: [&str; 3] = [
    "com.example.note",
    // Between the others by path and not by name: `-` comes before `/`.
    "com.example.note-taking.item",
    "com.example.notes",
];

/// What one repo should be.
#[derive(Default)]
struct Model {
    /// Whether there has been a commit.
    made: bool,
    rev: Option<Tid>,
    records: BTreeMap<String, Vec<u8>>,
    /// The records after each commit since the log was last emptied, and the
    /// records it began with.
    log: Vec<(Tid, BTreeMap<String, Vec<u8>>)>,
    began: BTreeMap<String, Vec<u8>>,
    floor: Option<Tid>,
}

/// One made-up write, in words of its own.
#[derive(Clone)]
struct Planned {
    kind: u64,
    path: String,
    record: Vec<u8>,
}

impl Planned {
    fn write(&self) -> SpaceWrite<'_> {
        let path = path(&self.path);
        let record = &self.record[..];
        match self.kind {
            0 => SpaceWrite::Create { path, record },
            1 => SpaceWrite::Update { path, record },
            2 | 3 => SpaceWrite::Put { path, record },
            4 => SpaceWrite::Delete {
                path,
                or_nothing: false,
            },
            _ => SpaceWrite::Delete {
                path,
                or_nothing: true,
            },
        }
    }
}

/// What the writes make of the map, how many operations that is, or the
/// position and kind of the first that cannot be.
fn expected(
    before: &BTreeMap<String, Vec<u8>>,
    writes: &[Planned],
) -> Result<(BTreeMap<String, Vec<u8>>, usize), (usize, bool)> {
    let mut now = before.clone();
    let mut ops = 0;
    for (i, write) in writes.iter().enumerate() {
        let there = now.contains_key(&write.path);
        match (write.kind, there) {
            (0, true) => return Err((i, true)),
            (1 | 4, false) => return Err((i, false)),
            (5, false) => continue,
            (0..=3, _) => {
                now.insert(write.path.clone(), write.record.clone());
            }
            _ => {
                now.remove(&write.path);
            }
        }
        ops += 1;
    }
    Ok((now, ops))
}

fn check(conn: &Connection, store: &Store, who: &Account, uri: &str, model: &Model) {
    let head = store.space_head(who, space(uri)).unwrap();
    if !model.made {
        assert_eq!(head, None);
        assert_eq!(on_disk(conn, &who.did, uri), None);
        return;
    }
    let head = head.unwrap();
    let disk = on_disk(conn, &who.did, uri).unwrap();
    assert_eq!(Some(head.rev), model.rev);
    assert_eq!(head.data.as_slice(), disk.data);
    let here: BTreeMap<String, Vec<u8>> = disk
        .records
        .iter()
        .map(|(path, (_, bytes))| (path.clone(), bytes.clone()))
        .collect();
    assert_eq!(here, model.records);
    for (at, bytes) in &model.records {
        let found = store.space_record(&head, path(at)).unwrap().unwrap();
        assert_eq!((&found.bytes, found.cid), (bytes, Cid::of_drisl(bytes)));
    }
    assert_eq!(
        store
            .space_record(&head, path("com.example.note/never"))
            .unwrap(),
        None
    );

    // The log, from where it begins to now, one commit at a time.
    assert_eq!(disk.floor, model.floor.map(number));
    let mut at: BTreeMap<String, Cid> = model
        .began
        .iter()
        .map(|(path, bytes)| (path.clone(), Cid::of_drisl(bytes)))
        .collect();
    let mut ops = disk.ops.iter().peekable();
    for (rev, after) in &model.log {
        let mut idx = 0;
        while let Some(op) = ops.next_if(|op| op.0 == number(*rev)) {
            assert_eq!(op.1, idx);
            idx += 1;
            assert_eq!(at.get(&op.2), op.4.as_ref(), "what {} was", op.2);
            match op.3 {
                Some(cid) => at.insert(op.2.clone(), cid),
                None => at.remove(&op.2),
            };
        }
        assert!(idx > 0, "a commit with no operation");
        let expected: BTreeMap<String, Cid> = after
            .iter()
            .map(|(path, bytes)| (path.clone(), Cid::of_drisl(bytes)))
            .collect();
        assert_eq!(at, expected, "the log at {rev}");
    }
    assert_eq!(ops.next(), None);
}

#[test]
fn random_writes_agree_with_a_map() {
    let dir = TempDir::new("space-model");
    let db = dir.file("s.db");
    let mut store = Store::open(&db).unwrap();
    let accounts = [account(&store, ALICE, true), account(&store, BOB, true)];
    make_tables(&store, &accounts[0]);
    let pictures: Vec<Vec<u8>> = (0..4u8).map(|n| vec![n; 20 + usize::from(n)]).collect();
    let take_in = |store: &Store| {
        for who in &accounts {
            for picture in &pictures {
                store
                    .upload_blob(who, &mut &picture[..], "image/png", START)
                    .unwrap();
            }
        }
    };
    take_in(&store);
    let spaces = [uri(ALICE, "own"), uri(FAR, "one"), uri(FAR, "two")];
    host(&db, &accounts[0], &spaces[0], PERSONAL);
    let conn = Connection::open(&db).unwrap();
    let events = |conn: &Connection| -> i64 {
        conn.query_row("SELECT count(*) FROM event", [], |r| r.get(0))
            .unwrap()
    };
    let events_before = events(&conn);

    let mut models: BTreeMap<(usize, usize), Model> = BTreeMap::new();
    let mut rng = Rng::new(0x5eed_0001);
    let mut now = START;
    let (mut commits, mut refused, mut nothing, mut cleared) = (0, 0, 0, 0);
    for round in 0..900 {
        // A clock that stands still, or goes back, as clocks do.
        now = match rng.below(10) {
            0 => now,
            1 => now - rng.below(5_000_000),
            _ => now + rng.below(10_000_000),
        };
        let (a, s) = (rng.index(2), rng.index(3));
        let (who, uri) = (&accounts[a], &spaces[s]);
        let model = models.entry((a, s)).or_default();
        if rng.chance(1, 25) {
            let done = store.space_clear(who, space(uri), &|_| true, now).unwrap();
            assert_eq!(done.is_some(), !model.records.is_empty());
            if let Some(done) = done {
                assert!(Some(done.rev) > model.rev);
                assert_eq!((done.first, &done.cids[..]), (false, &[][..]));
                *model = Model {
                    made: true,
                    rev: Some(done.rev),
                    floor: Some(done.rev),
                    ..Model::default()
                };
                cleared += 1;
            }
            check(&conn, &store, who, uri, model);
            continue;
        }
        let writes: Vec<Planned> = (0..1 + rng.index(6))
            .map(|_| {
                let collection = COLLECTIONS[rng.index(3)];
                let blobs: Vec<(Cid, &str, usize)> = (0..rng.index(3))
                    .map(|_| {
                        let picture = &pictures[rng.index(pictures.len())];
                        (Cid::of_raw(picture), "image/png", picture.len())
                    })
                    .collect();
                Planned {
                    // Few that must fail, or no commit would have six writes.
                    kind: [2, 2, 2, 5, 5, 0, 1, 4][rng.index(8)],
                    path: format!("{collection}/r{}", rng.below(5)),
                    record: record(collection, &format!("{}", rng.below(4)), &blobs),
                }
            })
            .collect();
        let asked: Vec<SpaceWrite<'_>> = writes.iter().map(Planned::write).collect();
        let done = store.space_write(who, space(uri), &asked, now);
        match expected(&model.records, &writes) {
            Err((at, exists)) => {
                match (exists, done) {
                    (true, Err(SpaceError::RecordExists(i)))
                    | (false, Err(SpaceError::NoRecord(i))) => assert_eq!(i, at),
                    (_, other) => panic!("{other:?}"),
                }
                refused += 1;
            }
            Ok((_, 0)) => {
                assert_eq!(done.unwrap(), None);
                nothing += 1;
            }
            Ok((after, _)) => {
                let done = done.unwrap().unwrap();
                assert!(Some(done.rev) > model.rev);
                assert_eq!(done.first, !model.made);
                // The authority's own is taken by its space at once.
                assert_eq!(done.told, s == 0);
                assert_eq!(done.step.is_some(), (a, s) == (0, 0));
                let cids: Vec<Option<Cid>> = writes
                    .iter()
                    .map(|w| (w.kind < 4).then(|| Cid::of_drisl(&w.record)))
                    .collect();
                assert_eq!(done.cids, cids);
                model.made = true;
                model.rev = Some(done.rev);
                model.records = after.clone();
                model.log.push((done.rev, after));
                commits += 1;
            }
        }
        check(&conn, &store, who, uri, model);
        if round % 100 == 99 {
            check_whole(&conn);
            drop(store);
            store = Store::open_existing(&db).unwrap();
            // Opening lets go those that no record has just then, by the real
            // clock.
            take_in(&store);
        }
    }
    for ((a, s), model) in &models {
        check(&conn, &store, &accounts[*a], &spaces[*s], model);
    }
    check_whole(&conn);
    assert!(
        commits > 200 && refused > 100 && nothing > 10 && cleared > 10,
        "{commits} commits, {refused} refused, {nothing} for nothing, {cleared} cleared"
    );
    // Nothing about any of it is on the firehose.
    assert_eq!(events(&conn), events_before);
    // And nothing of what was cleared is left behind.
    let spare: i64 = conn
        .query_row("SELECT count(*) FROM space_spare", [], |r| r.get(0))
        .unwrap();
    assert_eq!(spare, 0);
    let newest = models.values().filter_map(|m| m.rev).max().unwrap();
    let own: Option<i64> = conn
        .query_row("SELECT max(rev) FROM space", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        store.space_newest_micros().unwrap(),
        Some(
            newest
                .timestamp_micros()
                .max(u64::try_from(own.unwrap()).unwrap() >> 10)
        )
    );
}

#[test]
fn a_commit_refused_for_its_last_write_leaves_nothing_of_the_others() {
    let dir = TempDir::new("space-all");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let uri = uri(FAR, "one");
    let conn = Connection::open(&db).unwrap();
    let picture = b"a picture".to_vec();
    let cid = Cid::of_raw(&picture);
    store
        .upload_blob(&alice, &mut &picture[..], "image/png", START)
        .unwrap();
    let plain = record("com.example.note", "plain", &[]);
    let with = record("com.example.note", "with", &[(cid, "image/png", 9)]);
    let create = |at: &'static str| SpaceWrite::Create {
        path: path(at),
        record: &plain,
    };
    store
        .space_write(&alice, space(&uri), &[create("com.example.note/a")], START)
        .unwrap()
        .unwrap();
    let before = on_disk(&conn, ALICE, &uri).unwrap();
    let refused = store.space_write(
        &alice,
        space(&uri),
        &[
            space_support::put("com.example.note/a", &with),
            create("com.example.note/b"),
            SpaceWrite::Delete {
                path: path("com.example.note/b"),
                or_nothing: false,
            },
            SpaceWrite::Delete {
                path: path("com.example.note/b"),
                or_nothing: false,
            },
        ],
        START + 1,
    );
    assert!(matches!(refused, Err(SpaceError::NoRecord(3))));
    assert_eq!(on_disk(&conn, ALICE, &uri).unwrap(), before);
    check_whole(&conn);
}
