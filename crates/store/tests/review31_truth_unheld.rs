//! Rules about what is on disk that no other test holds: each of these
//! passes, and fails if the one line it is about is taken out.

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
use solarpds_store::space::SpaceWrite;
use solarpds_store::{Account, KEEP_UNUSED_MICROS, Store};
use space_support::{ALICE, FAR, START, account, archive, check_whole, put, record, space, uri};
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::PathBuf;

/// A server's store with one account on it.
struct World {
    /// The folder it is in.
    _dir: TempDir,
    /// Its database.
    db: PathBuf,
    /// The store.
    store: Store,
    /// The account.
    alice: Account,
    /// A look at what is on disk.
    conn: Connection,
}

/// Makes one.
fn world(name: &str) -> World {
    let dir = TempDir::new(name);
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let conn = Connection::open(&db).unwrap();
    World {
        _dir: dir,
        db,
        store,
        alice,
        conn,
    }
}

/// Something to read that does something else in its midst.
struct Meanwhile<'a, F: FnMut()> {
    /// What is left to read.
    bytes: &'a [u8],
    /// How many bytes come before it is done.
    after: usize,
    /// What is done.
    then: Option<F>,
}

impl<F: FnMut()> Read for Meanwhile<'_, F> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.bytes.read(out)?;
        self.after = self.after.saturating_sub(n);
        if self.after == 0
            && let Some(mut then) = self.then.take()
        {
            then();
        }
        Ok(n)
    }
}

/// A picture that a repo on its way in names is kept, also when the last record
/// that named it until then goes before all of the repo is here. Else the next
/// clearing would delete the picture, with a record left that shows it.
#[test]
fn a_picture_named_by_a_repo_on_its_way_in_outlives_the_record_that_brought_it() {
    let mut w = world("truth-blob-on-its-way");
    let (near, far) = (uri(FAR, "near"), uri(FAR, "far"));
    let picture = b"a picture";
    let cid = Cid::of_raw(picture);
    space_support::show(&w.store, &w.alice, &near, "com.example.note/a", &[picture]);
    let shown = record(
        "com.example.note",
        "a",
        &[(cid, "image/png", picture.len())],
    );
    let mut records = BTreeMap::from([("com.example.note/a".to_owned(), shown)]);
    for i in 0..4_000 {
        let text = format!("{i} {}", "x".repeat(300));
        let path = format!("com.example.note/n{i:04}");
        records.insert(path, record("com.example.note", &text, &[]));
    }
    let bytes = archive(ALICE, &far, START, &records);
    // It is open before anything is on its way: an opening clears by the real
    // clock, for which what is begun at `START` is long left behind.
    let (other, alice) = (Store::open_existing(&w.db).unwrap(), w.alice.clone());
    let mut input = Meanwhile {
        bytes: &bytes,
        after: bytes.len() * 3 / 4,
        then: Some(|| {
            let path = space_support::path("com.example.note/a");
            let gone = [SpaceWrite::Delete {
                path,
                or_nothing: false,
            }];
            other
                .space_write(&alice, space(&near), &gone, START)
                .unwrap()
                .unwrap();
        }),
    };
    w.store
        .space_import_repo(&w.alice, space(&far), &mut input, START)
        .unwrap();
    assert!(input.then.is_none());
    check_whole(&w.conn);
    w.store
        .clear_unused_blobs(START + 2 * KEEP_UNUSED_MICROS)
        .unwrap();
    let head = w.store.space_head(&w.alice, space(&far)).unwrap().unwrap();
    assert!(w.store.space_blob(&head, &cid).unwrap().is_some());
}

/// What is nobody's any more goes a few MiB at a time, however few records that
/// is: all of a transaction goes through the log and stands in others' way.
#[test]
fn large_records_are_cleared_a_few_at_a_time() {
    let w = world("truth-large-cleared");
    let far = uri(FAR, "one");
    let bytes = record("com.example.note", &"x".repeat(900_000), &[]);
    for n in 0..44 {
        let path = format!("com.example.note/{n}");
        w.store
            .space_write(&w.alice, space(&far), &[put(&path, &bytes)], START)
            .unwrap();
    }
    w.store
        .space_clear(&w.alice, space(&far), &|_| true, START)
        .unwrap()
        .unwrap();
    let left: i64 = w
        .conn
        .query_row("SELECT count(*) FROM space_record", [], |row| row.get(0))
        .unwrap();
    // Eight rounds of five, which is the first number to be over 4 MiB.
    assert_eq!(left, 4);
}

/// Whether a repo is small is asked before each reading of one, and does not
/// read a large one to its end.
#[test]
fn how_large_a_repo_is_is_counted_no_further_than_it_is_asked() {
    let w = world("truth-size");
    let far = uri(FAR, "one");
    let bytes = record("com.example.note", &"x".repeat(1_000), &[]);
    let paths: Vec<String> = (0..100).map(|n| format!("com.example.note/{n}")).collect();
    let writes: Vec<SpaceWrite<'_>> = paths.iter().map(|path| put(path, &bytes)).collect();
    w.store
        .space_write(&w.alice, space(&far), &writes, START)
        .unwrap();
    let head = w.store.space_head(&w.alice, space(&far)).unwrap().unwrap();
    assert_eq!(w.store.space_size(&head, u64::MAX).unwrap().records, 100);
    let size = w.store.space_size(&head, 5_000).unwrap();
    assert!(size.bytes > 5_000 && size.records == 5, "{size:?}");
}

/// The file an archive goes through on its way in or out has a name for a
/// moment. In that moment nobody else on the machine may open it.
#[cfg(unix)]
#[test]
fn what_an_archive_goes_through_is_for_the_server_alone() {
    use std::os::unix::fs::PermissionsExt;
    let w = world("truth-scratch");
    let scratch = w.store.scratch().unwrap();
    let mode = scratch.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// Whoever brings word for a space is to come again later if its authority
/// has moved away, or is on its way in. An authority that is here and active
/// has no such space, and to say otherwise would have others' servers ask for
/// a space that never was for as long as they go on asking.
#[test]
fn an_authority_that_is_here_and_active_is_not_away() {
    let w = world("truth-away");
    space_support::make_tables(&w.store, &w.alice);
    let never = uri(ALICE, "never");
    let away = || w.store.space_authority_away(space(&never)).unwrap();
    assert!(!away());
    w.store.deactivate(ALICE, START).unwrap();
    assert!(away());
}
