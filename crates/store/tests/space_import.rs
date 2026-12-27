//! Taking in an archive of a repo in a space: all of it or nothing, whatever
//! the archive is and wherever it ends, and without holding up anybody else.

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
use solarpds_space::star::{self, StarError};
use solarpds_space::{Commit, Policy, SetHash};
use solarpds_store::space::{
    ArchiveError, Bound, MAX_UNHEARD, Outcome, SpaceCommitted, SpaceError, SpaceWrite,
    archive_head, archive_whole,
};
use solarpds_store::{Account, Error, KEEP_UNUSED_MICROS, PowerState, Store};
use solarpds_syntax::{Did, Tid};
use solarpds_testkit::{Rng, run};
use space_support::{
    ALICE, BOB, FAR, PERSONAL, START, account, archive, check_whole, everything, host, make_tables,
    number, on_disk, put, record, show, space, uri,
};
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const HOUR: u64 = 60 * 60 * 1_000_000;

/// The records of a repo, by path.
type Records = BTreeMap<String, Vec<u8>>;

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
    fn import(&mut self, uri: &str, archive: &[u8]) -> Result<SpaceCommitted, SpaceError> {
        self.import_from(uri, &mut &archive[..], START)
    }

    fn import_from(
        &mut self,
        uri: &str,
        input: &mut dyn Read,
        now: u64,
    ) -> Result<SpaceCommitted, SpaceError> {
        let alice = self.alice.clone();
        self.store.space_import_repo(&alice, space(uri), input, now)
    }

    /// Whether an archive would be taken in.
    fn fits(&self, uri: &str, archive: &[u8], now: u64) -> Result<(), SpaceError> {
        self.store
            .space_repo_fits(&self.alice, space(uri), &mut &archive[..], now)
    }

    /// Writes records as a client does, with their pictures brought first.
    fn write(&self, uri: &str, records: &Records) {
        for picture in 0..5u8 {
            self.store
                .upload_blob(&self.alice, &mut &[picture][..], "image/png", START)
                .unwrap();
        }
        let all: Vec<_> = records.iter().collect();
        for some in all.chunks(200) {
            let writes: Vec<SpaceWrite<'_>> = some.iter().map(|(at, r)| put(at, r)).collect();
            self.store
                .space_write(&self.alice, space(uri), &writes, START)
                .unwrap();
        }
    }

    /// The repo as it is on disk, its records alone.
    fn records(&self, uri: &str) -> Records {
        on_disk(&self.conn, ALICE, uri)
            .unwrap()
            .records
            .into_iter()
            .map(|(at, (_, bytes))| (at, bytes))
            .collect()
    }

    fn count(&self, sql: &str) -> i64 {
        self.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

/// Some records, each showing one of a few pictures or none.
fn made(rng: &mut Rng, count: usize, len: usize) -> Records {
    (0..count)
        .map(|i| {
            let collection = ["com.example.note", "com.example.note.more"][rng.index(2)];
            let picture = Cid::of_raw(&[rng.below(5) as u8]);
            let shown = &[(picture, "image/png", 1)][..rng.index(2)];
            let text = format!("{i} {}", "x".repeat(rng.index(len)));
            (
                format!("{collection}/{:x}", rng.next_u64()),
                record(collection, &text, shown),
            )
        })
        .collect()
}

#[test]
fn a_repo_taken_in_has_the_archives_records_and_digest_and_a_later_revision() {
    let mut w = world("import-same");
    let uri = uri(FAR, "room");
    let mut rng = Rng::new(31);
    let mut last = 0;
    // Of one record, of as many as one transaction takes, and of many more; and
    // each in the place of the one before.
    for (count, len) in [
        (1, 10),
        (0, 0),
        (499, 10),
        (500, 10),
        (501, 10),
        (1_700, 900),
        (3, 9),
    ] {
        let records = made(&mut rng, count, len);
        let bytes = archive(ALICE, &uri, START + 7, &records);
        let head = archive_head(&mut &bytes[..]).unwrap();
        let done = w.import(&uri, &bytes).unwrap();
        assert_eq!((done.data, done.first), (head.data, count == 1));
        assert!(done.rev > head.rev && done.rev.timestamp_micros() >= START);
        assert!(number(done.rev) > last);
        last = number(done.rev);
        let kept = on_disk(&w.conn, ALICE, &uri).unwrap();
        assert_eq!((kept.rev, kept.floor), (last, Some(last)));
        assert_eq!((kept.told, kept.ops.len()), (None, 0));
        assert_eq!(w.records(&uri), records);
        assert_eq!(w.count("SELECT count(*) FROM space_spare"), 0);
        check_whole(&w.conn);
        // Whoever followed it reads it as a whole; and its host is owed word.
        let of = w.store.space_head(&w.alice, space(&uri)).unwrap().unwrap();
        let had = Some((head.rev, u32::MAX));
        assert!(!w.store.space_ops(&of, had, &mut |_| true).unwrap());
        let had = Some((done.rev, u32::MAX));
        assert!(w.store.space_ops(&of, had, &mut |_| panic!()).unwrap());
        assert_eq!(w.store.space_owed(9).unwrap().len(), 1);
    }
}

/// A move: out of one store, its account shut off there, and into another.
#[test]
fn a_repo_moved_from_one_store_to_another_is_the_same_there() {
    let from = world("import-from");
    let mut to = world("import-to");
    let uri = uri(FAR, "room");
    let mut rng = Rng::new(46);
    for _ in 0..3 {
        from.write(&uri, &made(&mut rng, 400, 600));
    }
    from.store.deactivate(ALICE, START).unwrap();
    to.store.deactivate(ALICE, START).unwrap();
    let head = from
        .store
        .space_head(&from.alice, space(&uri))
        .unwrap()
        .unwrap();
    let meta = Commit {
        repo: Did::new(ALICE).unwrap(),
        space: space(&uri),
        rev: head.rev,
        data: head.data,
    }
    .star_meta();
    let mut bytes = Vec::new();
    from.store.space_archive(&head, &meta, &mut bytes).unwrap();

    let done = to.import(&uri, &bytes).unwrap();
    assert_eq!(done.data, head.data);
    assert!(done.rev > head.rev);
    assert_eq!(to.records(&uri), from.records(&uri));
    let (here, there) = (
        on_disk(&to.conn, ALICE, &uri).unwrap(),
        on_disk(&from.conn, ALICE, &uri).unwrap(),
    );
    assert_eq!(here.links, there.links);
    // The pictures are what is still to be copied.
    let mut missing = Vec::new();
    to.store
        .space_missing_blobs(&to.alice, &mut |cid, _| missing.push(*cid))
        .unwrap();
    let mut listed = Vec::new();
    from.store
        .space_blobs(&head, None, &mut |cid| {
            listed.push(*cid);
            true
        })
        .unwrap();
    assert_eq!((missing.len(), &missing), (5, &listed));
    // Whoever runs the move again sees that nothing has been written since.
    let of = to
        .store
        .space_head(&to.alice, space(&uri))
        .unwrap()
        .unwrap();
    let same = to
        .store
        .space_same(&to.alice, space(&uri))
        .unwrap()
        .unwrap();
    assert_eq!(same.there, Some((head.rev, head.data)));
    assert_eq!(same.here, to.store.space_written_data(&of).unwrap());
}

/// The revision goes on from whichever is the latest of the three: a move from
/// a server whose clock is ahead, one into a repo that is ahead, and neither.
#[test]
fn the_revision_is_later_than_the_archives_than_the_repos_and_than_the_clock() {
    let mut w = world("import-rev");
    let uri = uri(FAR, "room");
    let records = made(&mut Rng::new(32), 2, 9);
    let ahead = START + 4 * 60 * 1_000_000;
    let done = w
        .import(&uri, &archive(ALICE, &uri, ahead, &records))
        .unwrap();
    assert_eq!(done.rev.timestamp_micros(), ahead + 1);
    let done = w
        .import(&uri, &archive(ALICE, &uri, START - 5, &records))
        .unwrap();
    assert_eq!(done.rev.timestamp_micros(), ahead + 2);
    let later = START + HOUR;
    let bytes = archive(ALICE, &uri, START, &records);
    let done = w.import_from(&uri, &mut &bytes[..], later).unwrap();
    let rev = done.rev.timestamp_micros();
    assert!((later..later + 60_000_000).contains(&rev), "{rev}");

    // Further ahead than that, everything written after it would be refused.
    let before = everything(&w.conn, true);
    let bytes = archive(ALICE, &uri, later + 6 * 60 * 1_000_000, &records);
    let refused = w.import_from(&uri, &mut &bytes[..], later);
    assert!(matches!(refused, Err(SpaceError::FutureRev)), "{refused:?}");
    let asked = w.fits(&uri, &bytes, later);
    assert!(matches!(asked, Err(SpaceError::FutureRev)), "{asked:?}");
    assert_eq!(everything(&w.conn, true), before);
}

/// A small archive is written in one transaction once all of it is known to be
/// good, so one that is cut has not so much as used a number up.
#[test]
fn an_archive_cut_at_any_byte_changes_nothing() {
    let mut w = world("import-cut");
    let uri = uri(FAR, "room");
    let mut rng = Rng::new(33);
    let small = archive(ALICE, &uri, START, &made(&mut rng, 6, 20));
    // Into a store that has no tables for spaces, and into a repo.
    for into in 0..2 {
        if into == 1 {
            w.write(&uri, &made(&mut rng, 3, 20));
        }
        let before = everything(&w.conn, true);
        for len in (0..small.len()).step_by(run::one_in(11)) {
            let refused = w.import(&uri, &small[..len]);
            assert!(
                matches!(
                    refused,
                    Err(SpaceError::Archive(ArchiveError::Star(StarError::CutShort)))
                ),
                "{len}: {refused:?}"
            );
            assert!(everything(&w.conn, true) == before, "{len}");
            let read = archive_whole(&mut &small[..len]);
            assert!(
                matches!(
                    read,
                    Err(SpaceError::Archive(ArchiveError::Star(StarError::CutShort)))
                ),
                "{len}: {read:?}"
            );
            let asked = w.fits(&uri, &small[..len], START);
            assert!(
                matches!(
                    asked,
                    Err(SpaceError::Archive(ArchiveError::Star(StarError::CutShort)))
                ),
                "{len}: {asked:?}"
            );
        }
    }
    archive_whole(&mut &small[..]).unwrap();
    w.fits(&uri, &small, START).unwrap();
    w.import(&uri, &small).unwrap();
}

/// A large one has been staged in part by then. All of that is gone again when
/// the import says that it failed.
#[test]
fn a_large_archive_that_fails_at_any_place_leaves_no_trace() {
    let mut w = world("import-cut-large");
    let uri = uri(FAR, "room");
    let mut rng = Rng::new(34);
    show(
        &w.store,
        &w.alice,
        &uri,
        "com.example.note/mine",
        &[&[0], &[7]],
    );
    let large = archive(ALICE, &uri, START, &made(&mut rng, 1_900, 700));
    let before = everything(&w.conn, false);
    let mut staged = 0;
    for round in 0..24 {
        // The very last byte, and one in the record before it, among them.
        let at = match round {
            0 => large.len() - 1,
            1 => large.len() - 9,
            _ => rng.index(large.len()),
        };
        let mut bytes = large.clone();
        let refused = match round % 3 {
            0 => w.import(&uri, &bytes[..at]),
            1 => {
                bytes[at] ^= 1 << rng.below(8);
                w.import(&uri, &bytes)
            }
            _ => {
                let mut input = Failing {
                    bytes: &large[..at],
                    kind: Some(io::ErrorKind::ConnectionReset),
                };
                w.import_from(&uri, &mut input, START)
            }
        };
        let refused = refused.expect_err("a damaged archive");
        match round % 3 {
            2 => assert!(
                matches!(refused, SpaceError::Store(Error::Io(_))),
                "{refused:?}"
            ),
            _ => assert!(matches!(refused, SpaceError::Archive(_)), "{refused:?}"),
        }
        assert!(everything(&w.conn, false) == before, "{round}");
        let used = w.count("SELECT seq FROM sqlite_sequence WHERE name = 'space_spare'");
        staged = staged.max(used);
    }
    assert!(staged > 5, "nothing was ever staged: {staged}");
    check_whole(&w.conn);
    w.import(&uri, &large).unwrap();
    assert_eq!(w.count("SELECT count(*) FROM space_record"), 1_900);
}

/// Something to read that ends in an error, or in a panic.
struct Failing<'a> {
    bytes: &'a [u8],
    kind: Option<io::ErrorKind>,
}

impl Read for Failing<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.bytes.is_empty() {
            match self.kind {
                Some(kind) => return Err(kind.into()),
                None => panic!("stopped here on purpose"),
            }
        }
        self.bytes.read(out)
    }
}

/// An archive made by hand: its first part as it is given, and these pairs in
/// this order.
fn by_hand(meta: &[u8], pairs: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    star::head(meta, &mut out);
    for (key, value) in pairs {
        star::pair(key.as_bytes(), value, &mut out);
    }
    star::end(&mut out);
    out
}

#[test]
fn an_archive_that_is_not_what_it_says_is_refused_and_the_reason_is_said() {
    let mut w = world("import-hostile");
    let uri = uri(FAR, "room");
    let other = space_support::uri(FAR, "other");
    w.write(&uri, &made(&mut Rng::new(35), 3, 30));
    let before = everything(&w.conn, true);

    let note = |text: &str| record("com.example.note", text, &[]);
    let (one, two) = (note("one"), note("two"));
    let (a, b) = ("com.example.note/a", "com.example.note/b");
    let long = format!("com.example.note/{}", "k".repeat(513));
    let huge = note(&"x".repeat(1_048_577));
    // What the digest is of is as the pairs would have it, so that each is
    // refused for what is wrong with it and for nothing else.
    let meta = |did: &str, uri: &str, pairs: &[(&str, &[u8])]| {
        let mut hash = SetHash::empty();
        for (key, value) in pairs {
            let _ = hash.add(key, &Cid::of_drisl(value));
        }
        Commit {
            repo: Did::new(did).unwrap(),
            space: space(uri),
            rev: Tid::from_parts(START, 0).unwrap(),
            data: hash.data(),
        }
        .star_meta()
    };
    let good = |pairs: &[(&str, &[u8])]| by_hand(&meta(ALICE, &uri, pairs), pairs);
    let both: [(&str, &[u8]); 2] = [(a, &one), (b, &two)];

    let no_type = b"\xa1\x61a\x01";
    let empty_type = b"\xa1\x65$type\x60";
    let number_type = b"\xa1\x65$type\x01";
    let not_a_map = b"\x81\x01";
    let unordered = b"\xa2\x61b\x01\x61a\x01";
    let twice = b"\xa2\x61a\x01\x61a\x01";
    let float = b"\xa1\x61a\xfb\x3f\xf8\x00\x00\x00\x00\x00\x00";
    let not_shortest = b"\xa1\x61a\x18\x01";
    let too_deep = [b"\xa1\x61a", &[0x81; 40][..], b"\x80"].concat();
    let mut two_items = one.clone();
    two_items.push(0xa0);
    let mut other_magic = good(&both);
    other_magic[3] ^= 1;
    let mut more = good(&both);
    more.push(0);

    let not = |at: &str| ArchiveError::NotARecord(at.to_owned());
    let mistyped = ArchiveError::WrongType(a.to_owned());
    let cases: Vec<(&str, Vec<u8>, ArchiveError)> = vec![
        (
            "not in order",
            good(&[(b, &two), (a, &one)]),
            StarError::OutOfOrder.into_archive(),
        ),
        (
            "one twice",
            good(&[(a, &one), (a, &one)]),
            StarError::OutOfOrder.into_archive(),
        ),
        (
            "another magic",
            other_magic,
            StarError::Malformed.into_archive(),
        ),
        (
            "more after the end",
            more,
            StarError::Malformed.into_archive(),
        ),
        (
            "a record too large",
            good(&[(a, &huge)]),
            StarError::TooLarge.into_archive(),
        ),
        ("a key too long", good(&[(&long, &one)]), not(&long[..200])),
        (
            "a key that is no path",
            good(&[("com.example.note", &one)]),
            not("com.example.note"),
        ),
        (
            "a key of two slashes",
            good(&[("com.example.note/a/b", &one)]),
            not("com.example.note/a/b"),
        ),
        ("nothing for a record", good(&[(a, b"")]), not(a)),
        (
            "a record nested too deeply",
            good(&[(a, &too_deep)]),
            ArchiveError::TooDeep(a.to_owned()),
        ),
        ("a record that is no map", good(&[(a, not_a_map)]), not(a)),
        ("fields not in order", good(&[(a, unordered)]), not(a)),
        ("a field twice", good(&[(a, twice)]), not(a)),
        ("a float", good(&[(a, float)]), not(a)),
        ("a number written long", good(&[(a, not_shortest)]), not(a)),
        ("two records in one", good(&[(a, &two_items)]), not(a)),
        (
            "a type that is empty",
            good(&[(a, empty_type)]),
            mistyped.clone(),
        ),
        (
            "a type that is no text",
            good(&[(a, number_type)]),
            mistyped.clone(),
        ),
        (
            "another collection's type",
            good(&[(a, &record("com.example.other", "x", &[]))]),
            mistyped,
        ),
        (
            "another account's",
            by_hand(&meta(BOB, &uri, &both), &both),
            ArchiveError::WrongRepo {
                found: BOB.to_owned(),
            },
        ),
        (
            "of another space",
            by_hand(&meta(ALICE, &other, &both), &both),
            ArchiveError::WrongSpace {
                found: other.clone(),
            },
        ),
        // The digest of a repo whose record has other bytes than came, of one
        // that had one more, and of one that had one fewer.
        (
            "a record changed",
            by_hand(&meta(ALICE, &uri, &both), &[(a, &one), (b, &one)]),
            ArchiveError::WrongDigest,
        ),
        (
            "a record left out",
            by_hand(&meta(ALICE, &uri, &both), &both[..1]),
            ArchiveError::WrongDigest,
        ),
        (
            "a record put in",
            by_hand(&meta(ALICE, &uri, &both[..1]), &both),
            ArchiveError::WrongDigest,
        ),
        (
            "a record under another name",
            by_hand(&meta(ALICE, &uri, &both), &[(a, &two), (b, &one)]),
            ArchiveError::WrongDigest,
        ),
    ];
    for (name, bytes, want) in cases {
        // Read for its own sake it is as bad, unless what is wrong is that it was
        // sent here, or what only taking it in would be hindered by.
        match (&want, archive_whole(&mut &bytes[..])) {
            (
                ArchiveError::WrongRepo { .. }
                | ArchiveError::WrongSpace { .. }
                | ArchiveError::WrongType(_),
                Ok(_),
            ) => {}
            (want, Err(SpaceError::Archive(why))) => assert_eq!(why, *want, "{name}"),
            other => panic!("{name}: {other:?}"),
        }
        // Whoever asks first whether it would be taken in is told the same.
        match w.fits(&uri, &bytes, START) {
            Err(SpaceError::Archive(why)) => assert_eq!(why, want, "{name}"),
            other => panic!("{name}: {other:?}"),
        }
        match w.import(&uri, &bytes) {
            Err(SpaceError::Archive(why)) => {
                assert_eq!(why, want, "{name}");
                let said = why.to_string();
                assert!(said.ends_with('.') && said.len() < 400, "{said}");
            }
            other => panic!("{name}: {other:?}"),
        }
        assert!(everything(&w.conn, true) == before, "{name}");
    }
    // Of a version of the format that there is not yet.
    let mut second = meta(ALICE, &uri, &both);
    let at = second.windows(4).position(|w| w == b"\x63ver").unwrap();
    second[at + 4] = 2;
    let refused = w.import(&uri, &by_hand(&second, &both));
    assert!(
        matches!(refused, Err(SpaceError::Archive(ArchiveError::Commit(_)))),
        "{refused:?}"
    );
    assert_eq!(everything(&w.conn, true), before);

    // Servers have let records in without a type.
    let pairs: [(&str, &[u8]); 2] = [(a, &one), (b, no_type)];
    w.fits(&uri, &good(&pairs), START).unwrap();
    assert_eq!(everything(&w.conn, true), before);
    w.import(&uri, &good(&pairs)).unwrap();
    assert_eq!(w.records(&uri)[b], no_type);
}

/// So that the table above reads well.
trait IntoArchive {
    fn into_archive(self) -> ArchiveError;
}

impl IntoArchive for StarError {
    fn into_archive(self) -> ArchiveError {
        ArchiveError::Star(self)
    }
}

/// Reads an archive, and does something once so much of it has been read.
struct Meanwhile<'a, F: FnMut()> {
    bytes: &'a [u8],
    after: usize,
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

/// What was written here while the archive came in is not in it, and would be
/// lost without a word.
#[test]
fn a_repo_that_is_written_to_meanwhile_is_not_replaced() {
    let mut w = world("import-overtaken");
    let (uri, other) = (uri(FAR, "room"), uri(FAR, "other"));
    let mut rng = Rng::new(36);
    for (count, exists) in [(5, false), (1_500, false), (5, true), (1_500, true)] {
        let uri = if exists {
            &uri
        } else {
            &space_support::uri(FAR, &format!("n{count}"))
        };
        if exists {
            w.write(uri, &made(&mut rng, 3, 9));
        }
        let theirs = made(&mut rng, count, 300);
        let bytes = archive(ALICE, uri, START, &theirs);
        let writer = w.store.another().unwrap();
        let note = record("com.example.note", "meanwhile", &[]);
        let write = |uri: &str| {
            writer
                .space_write(
                    &w.alice,
                    space(uri),
                    &[put("com.example.note/new", &note)],
                    START,
                )
                .unwrap();
        };
        let mut input = Meanwhile {
            bytes: &bytes,
            after: bytes.len() / 2,
            then: Some(|| write(uri)),
        };
        let alice = w.alice.clone();
        let refused = w
            .store
            .space_import_repo(&alice, space(uri), &mut input, START);
        assert!(matches!(refused, Err(SpaceError::Overtaken)), "{refused:?}");
        assert_eq!(w.records(uri)["com.example.note/new"], note);
        assert_eq!(w.count("SELECT count(*) FROM space_spare"), 0);
        check_whole(&w.conn);
        // A write to another repo is nothing to it, and it can be tried again.
        let mut input = Meanwhile {
            bytes: &bytes,
            after: bytes.len() / 2,
            then: Some(|| write(&other)),
        };
        w.store
            .space_import_repo(&alice, space(uri), &mut input, START)
            .unwrap();
        assert_eq!(w.records(uri), theirs);
    }
}

/// Says that something is done, even if it ended in a panic: somebody waits to
/// hear it.
struct Done<'a>(&'a AtomicBool);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// While a large repo comes in over a connection of its own, whoever writes to
/// or reads the store meanwhile waits for no more than one batch: a small part
/// of the whole, however slow the machine is.
#[test]
fn others_write_and_read_while_a_large_archive_is_taken_in() {
    let w = world("import-beside");
    let (uri, other) = (uri(FAR, "room"), uri(FAR, "other"));
    let mut rng = Rng::new(37);
    let large = made(&mut rng, 20_000, 1_000);
    let bytes = archive(ALICE, &uri, START, &large);
    let old = made(&mut rng, 400, 100);
    w.write(&uri, &old);
    let done = AtomicBool::new(false);
    let beside = w.store.another().unwrap();
    let mut importer = w.store.another().unwrap();
    let mut writes: Vec<Duration> = Vec::new();
    let mut reads: Vec<Duration> = Vec::new();
    let took = std::thread::scope(|scope| {
        let (done, bytes, uri) = (&done, &bytes, &uri);
        let import = scope.spawn(move || {
            let _done = Done(done);
            let alice = importer.account(ALICE).unwrap().unwrap();
            let began = Instant::now();
            importer
                .space_import_repo(&alice, space(uri), &mut &bytes[..], START)
                .unwrap();
            began.elapsed()
        });
        let bob = beside.account(BOB).unwrap().unwrap();
        let alice = beside.account(ALICE).unwrap().unwrap();
        while !done.load(Ordering::Acquire) {
            let note = record("com.example.note", &format!("{}", writes.len()), &[]);
            let began = Instant::now();
            beside
                .space_write(
                    &bob,
                    space(&other),
                    &[put("com.example.note/a", &note)],
                    START,
                )
                .unwrap()
                .unwrap();
            writes.push(began.elapsed());
            // The repo is the old one or the new one, and never between.
            let began = Instant::now();
            let head = beside.space_head(&alice, space(uri)).unwrap().unwrap();
            let size = beside.space_size(&head, 1_000).unwrap();
            assert!(size.records > 0);
            reads.push(began.elapsed());
            std::thread::sleep(Duration::from_millis(1));
        }
        import.join().unwrap()
    });
    let longest = |all: &[Duration]| all.iter().max().copied().unwrap();
    println!(
        "{} MiB in {took:?}; {} writes, the longest {:?}; reads at most {:?}",
        bytes.len() >> 20,
        writes.len(),
        longest(&writes),
        longest(&reads)
    );
    assert!(writes.len() > 20, "{}", writes.len());
    for all in [&writes, &reads] {
        assert!(longest(all) < took / 4, "{:?} of {took:?}", longest(all));
    }
    assert_eq!(w.records(&uri), large);
    assert_eq!(w.count("SELECT count(*) FROM space_spare"), 0);
    check_whole(&w.conn);
}

/// Blobs that only the old records named are let go; those that the new ones
/// name are held before they are here, and can be brought.
#[test]
fn the_blobs_of_the_new_records_are_held_and_those_of_the_old_no_longer() {
    let mut w = world("import-blobs");
    let uri = uri(FAR, "room");
    show(
        &w.store,
        &w.alice,
        &uri,
        "com.example.note/a",
        &[b"old", b"both"],
    );
    let shown = |picture: &'static [u8]| (Cid::of_raw(picture), "image/png", picture.len());
    let mut records = Records::new();
    // One that names a blob twice, of which the first counts, and enough others
    // for several transactions.
    let twice = [
        shown(b"new"),
        shown(b"both"),
        (Cid::of_raw(b"new"), "image/gif", 3),
    ];
    records.insert(
        "com.example.note/a".into(),
        record("com.example.note", "a", &twice),
    );
    for i in 0..700 {
        let at = format!("com.example.note/n{i}");
        records.insert(at, record("com.example.note", "n", &[shown(b"new")]));
    }
    w.import(&uri, &archive(ALICE, &uri, START, &records))
        .unwrap();
    check_whole(&w.conn);
    assert_eq!(
        w.count("SELECT count(*) FROM space_record_blob WHERE mime = 'image/gif'"),
        0
    );
    let mut missing = Vec::new();
    w.store
        .space_missing_blobs(&w.alice, &mut |cid, at| missing.push((*cid, at.to_owned())))
        .unwrap();
    assert_eq!(missing, [(shown(b"new").0, uri.clone())]);
    w.store.add_blob(&w.alice, &mut &b"new"[..]).unwrap();
    // The clearing of unused blobs takes the old one and none of the others.
    w.store
        .clear_unused_blobs(START + 2 * KEEP_UNUSED_MICROS)
        .unwrap();
    let head = w.store.space_head(&w.alice, space(&uri)).unwrap().unwrap();
    for picture in [&b"new"[..], b"both"] {
        let found = w.store.space_blob(&head, &Cid::of_raw(picture)).unwrap();
        assert_eq!(std::fs::read(found.unwrap().path).unwrap(), picture);
    }
    assert_eq!(w.count("SELECT count(*) FROM blob"), 2);
}

/// The authority's own published records say what the space's settings are, and
/// those are the ones here, not whatever an archive says.
#[test]
fn what_a_space_publishes_is_written_anew_from_its_settings_here() {
    let mut w = world("import-authority");
    make_tables(&w.store, &w.alice);
    let own = uri(ALICE, "own");
    let policy = r#"{"$type":"com.atproto.memberspace.policy","publicRead":true,"publishPolicy":true,"publishMembers":true}"#;
    let settings = "com.atproto.space.policy/self".to_owned();
    let member = |did: &str| format!("com.atproto.memberspace.member/{did}");
    let mut records = made(&mut Rng::new(38), 4, 20);
    let mut theirs = records.clone();
    theirs.insert(
        settings.clone(),
        record("com.atproto.space.policy", "forged", &[]),
    );
    theirs.insert(
        member(FAR),
        record("com.atproto.memberspace.member", "forged", &[]),
    );
    let bytes = archive(ALICE, &own, START, &theirs);

    // There is no such space yet.
    let refused = w.import(&own, &bytes);
    assert!(matches!(refused, Err(SpaceError::NoSpace)), "{refused:?}");
    host(&w.db, &w.alice, &own, policy);
    for (did, read, write) in [(BOB, true, false), ("did:web:localhost%3A2583", true, true)] {
        w.conn
            .execute(
                "INSERT INTO space_member (space, did, read, write)
                 SELECT id, ?2, ?3, ?4 FROM space WHERE uri = ?1",
                (&own, did, read, write),
            )
            .unwrap();
    }
    let done = w.import(&own, &bytes).unwrap();
    let value = solarpds_drisl::from_json(policy.as_bytes()).unwrap();
    let policy = Policy::read(&value).unwrap().record().unwrap();
    let encoded = |json: &str| {
        let mut out = Vec::new();
        assert!(
            solarpds_drisl::from_json(json.as_bytes())
                .unwrap()
                .encode(&mut out)
        );
        out
    };
    let mut bytes_of_policy = Vec::new();
    assert!(policy.encode(&mut bytes_of_policy));
    records.insert(settings.clone(), bytes_of_policy);
    let on_the_list = |read: bool, write: bool| {
        encoded(&format!(
            r#"{{"$type":"com.atproto.memberspace.member","read":{read},"write":{write}}}"#
        ))
    };
    records.insert(member(BOB), on_the_list(true, false));
    records.insert(member("did:web:localhost:2583"), on_the_list(true, true));
    assert_eq!(w.records(&own), records);
    // It is one of its own writers, at the new revision, and is owed nothing.
    assert!(done.told && done.step.is_some());
    let (rev, data): (i64, Vec<u8>) = w
        .conn
        .query_row(
            "SELECT w.repo_rev, w.data FROM space_writer w JOIN space s ON s.id = w.space
             WHERE s.uri = ?1 AND w.did = ?2",
            (&own, ALICE),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((rev, data), (number(done.rev), done.data.to_vec()));
    check_whole(&w.conn);

    // In a space that publishes nothing, and in somebody else's, they are left
    // out all the same: nobody but a server may write them.
    let personal = uri(ALICE, "personal");
    host(&w.db, &w.alice, &personal, PERSONAL);
    let far = uri(FAR, "room");
    records.retain(|at, _| at.starts_with("com.example."));
    for uri in [&personal, &far] {
        let head = w.import(uri, &archive(ALICE, uri, START, &theirs)).unwrap();
        assert_eq!(w.records(uri), records);
        // What came is known by its own digest, not by that of what was kept.
        let came = archive_head(&mut &archive(ALICE, uri, START, &theirs)[..]).unwrap();
        assert_ne!(head.data, came.data);
        w.store.deactivate(ALICE, START).unwrap();
        w.import(uri, &archive(ALICE, uri, START, &theirs)).unwrap();
        let same = w.store.space_same(&w.alice, space(uri)).unwrap().unwrap();
        assert_eq!(same.there, Some((came.rev, came.data)));
        assert_eq!(same.here, head.data);
        w.store.activate(ALICE, START).unwrap();
    }
}

/// As many as a space can have. They are written in the one transaction that
/// ends an import, which takes 0.1 s on a desktop.
#[test]
fn a_space_with_ten_thousand_published_members_has_a_record_of_each() {
    let mut w = world("import-members");
    make_tables(&w.store, &w.alice);
    let own = uri(ALICE, "own");
    host(
        &w.db,
        &w.alice,
        &own,
        r#"{"$type":"com.atproto.memberspace.policy","publishMembers":true}"#,
    );
    w.conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10000)
             INSERT INTO space_member (space, did, read, write)
             SELECT s.id, 'did:plc:' || printf('%024d', i), 1, 1 FROM n, space s WHERE s.uri = ?1",
            [&own],
        )
        .unwrap();
    let began = Instant::now();
    w.import(&own, &archive(ALICE, &own, START, &Records::new()))
        .unwrap();
    println!("ten thousand members in {:?}", began.elapsed());
    assert_eq!(w.records(&own).len(), 10_000);
}

/// An account is moved in before it is active. Nobody is told of it yet, and
/// all that is owed goes out when it is.
#[test]
fn a_deactivated_accounts_repos_are_taken_in_and_told_of_later() {
    let mut w = world("import-off");
    make_tables(&w.store, &w.alice);
    let (own, beside, far) = (uri(ALICE, "own"), uri(BOB, "room"), uri(FAR, "room"));
    host(&w.db, &w.alice, &own, PERSONAL);
    host(
        &w.db,
        &w.bob,
        &beside,
        r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#,
    );
    w.store.deactivate(ALICE, START).unwrap();
    let writers = "SELECT count(*) FROM space_writer";
    for (uri, told) in [(&own, true), (&beside, false), (&far, false)] {
        let records = made(&mut Rng::new(39), 700, 20);
        let done = w
            .import(uri, &archive(ALICE, uri, START, &records))
            .unwrap();
        assert_eq!(done.told, told, "{uri}");
        assert_eq!(w.records(uri), records);
        assert_eq!(w.count(writers), 1);
    }
    assert_eq!(w.store.space_owed(9).unwrap(), []);
    w.store.activate(ALICE, START).unwrap();
    // These two, and the space that the tables were made for.
    assert_eq!(w.store.space_owed(9).unwrap().len(), 3);
}

/// Two servers have taken the same from an account if the digests of what it
/// wrote are the same, though each of them writes the policy and the members in
/// the repo itself.
#[test]
fn the_digest_of_what_the_account_wrote_leaves_out_what_a_server_writes() {
    let uri = uri(ALICE, "own");
    let written = made(&mut Rng::new(41), 40, 20);
    let hash = |records: &Records| {
        let mut hash = SetHash::empty();
        for (at, bytes) in records {
            hash.add(at, &Cid::of_drisl(bytes)).unwrap();
        }
        hash.data()
    };
    let whole =
        |records: &Records| archive_whole(&mut &archive(ALICE, &uri, START, records)[..]).unwrap();
    assert_eq!(whole(&written), hash(&written));
    let mut both = written.clone();
    for (collection, key) in [
        ("com.atproto.space.policy", "self"),
        ("com.atproto.memberspace.member", BOB),
    ] {
        both.insert(
            format!("{collection}/{key}"),
            record(collection, "as this server says it", &[]),
        );
    }
    assert_ne!(hash(&both), hash(&written));
    assert_eq!(whole(&both), hash(&written));
    // What is the account's own is not left out for looking like them.
    both.insert(
        "com.atproto.memberspace.members/x".into(),
        record("com.atproto.memberspace.members", "mine", &[]),
    );
    assert_ne!(whole(&both), hash(&written));
}

/// As a write is: an active account cannot have this server knock at any number
/// of doors. One that is being moved in may have been in more spaces.
#[test]
fn an_active_account_has_no_more_repos_that_no_host_has_heard_of_than_by_writing() {
    let mut w = world("import-unheard");
    let records = made(&mut Rng::new(40), 1, 9);
    let far = |i: i64| uri(FAR, &format!("r{i}"));
    for i in 0..MAX_UNHEARD {
        let uri = far(i);
        w.import(&uri, &archive(ALICE, &uri, START, &records))
            .unwrap();
    }
    let next = far(MAX_UNHEARD);
    let bytes = archive(ALICE, &next, START, &records);
    let before = everything(&w.conn, true);
    let refused = w.import(&next, &bytes);
    assert!(
        matches!(refused, Err(SpaceError::TooMany(Bound::Unheard))),
        "{refused:?}"
    );
    assert_eq!(everything(&w.conn, true), before);
    // One that is there already is taken in again.
    let again = far(3);
    w.import(&again, &archive(ALICE, &again, START, &records))
        .unwrap();
    w.store.deactivate(ALICE, START).unwrap();
    w.import(&next, &bytes).unwrap();
}

/// A few bytes that name a blob become a row, two entries of indexes and the
/// path once more in each.
#[test]
fn an_archive_that_grows_too_much_on_the_disk_is_refused() {
    let mut w = world("import-repetition");
    let uri = uri(FAR, "room");
    let long = "k".repeat(512);
    let grown: Records = (0..90)
        .map(|i: u32| {
            let named: Vec<(Cid, &str, usize)> = (0..600u32)
                .map(|n| {
                    (
                        Cid::of_raw(&[i.to_be_bytes(), n.to_be_bytes()].concat()),
                        "a/b",
                        1,
                    )
                })
                .collect();
            let at = format!("com.example.note/{}{i:03}", &long[..509]);
            (at, record("com.example.note", "", &named))
        })
        .collect();
    let bytes = archive(ALICE, &uri, START, &grown);
    let before = everything(&w.conn, false);
    let refused = w.import(&uri, &bytes);
    assert!(
        matches!(
            refused,
            Err(SpaceError::Archive(ArchiveError::TooMuchRepetition))
        ),
        "{refused:?}"
    );
    assert_eq!(everything(&w.conn, false), before);

    // Honest records with a picture each are far from it.
    let fine: Records = (0..5_000)
        .map(|i: u32| {
            let picture = (Cid::of_raw(&i.to_be_bytes()), "image/jpeg", 100_000);
            (
                format!("com.example.note/3mwcj3b6{i:05}"),
                record("com.example.note", "", &[picture]),
            )
        })
        .collect();
    w.import(&uri, &archive(ALICE, &uri, START, &fine)).unwrap();
}

/// A program that is killed says nothing. What it had staged is cleared once it
/// has been silent for an hour, and by the next opening of the store.
#[test]
fn what_an_import_that_was_killed_had_staged_is_cleared_when_it_is_an_hour_old() {
    let mut w = world("import-killed");
    let uri = uri(FAR, "room");
    let bytes = archive(ALICE, &uri, START, &made(&mut Rng::new(41), 1_800, 500));
    let mut input = Failing {
        bytes: &bytes[..bytes.len() - 5],
        kind: None,
    };
    let killed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        w.import_from(&uri, &mut input, START)
    }));
    assert!(killed.is_err());
    assert!(w.count("SELECT count(*) FROM space_record") >= 1_000);
    let before = w.count("SELECT count(*) FROM space_record");
    check_whole(&w.conn);

    // Another write clears nothing that may still be at work.
    let note = made(&mut Rng::new(42), 1, 5);
    w.write(&space_support::uri(FAR, "other"), &note);
    assert_eq!(w.count("SELECT count(*) FROM space_record"), before + 1);
    // The store's own clock says that it is long ago, and opening it clears it.
    drop(Store::open(&w.db).unwrap());
    assert_eq!(w.count("SELECT count(*) FROM space_record"), 1);
    assert_eq!(w.count("SELECT count(*) FROM space_spare"), 0);
    check_whole(&w.conn);
}

/// If the rows are cleared under a very slow import, it does not go on with a
/// part of the repo.
#[test]
fn an_import_whose_staged_rows_were_cleared_gives_up() {
    let mut w = world("import-slow");
    let (uri, other) = (uri(FAR, "room"), uri(FAR, "other"));
    let bytes = archive(ALICE, &uri, START, &made(&mut Rng::new(43), 1_800, 500));
    let writer = w.store.another().unwrap();
    let alice = w.alice.clone();
    let note = record("com.example.note", "later", &[]);
    let mut input = Meanwhile {
        bytes: &bytes,
        after: bytes.len() / 2,
        then: Some(|| {
            for n in 0..9 {
                writer
                    .space_write(
                        &alice,
                        space(&other),
                        &[put(&format!("com.example.note/{n}"), &note)],
                        START + 2 * HOUR,
                    )
                    .unwrap();
            }
        }),
    };
    let refused = w
        .store
        .space_import_repo(&alice, space(&uri), &mut input, START);
    assert!(matches!(refused, Err(SpaceError::Overtaken)), "{refused:?}");
    assert_eq!(w.store.space_head(&w.alice, space(&uri)).unwrap(), None);
    assert_eq!(w.count("SELECT count(*) FROM space_record"), 9);
    check_whole(&w.conn);
}

/// While the box winds down nothing new is written.
#[test]
fn nothing_is_taken_in_while_writes_are_closed() {
    let mut w = world("import-power");
    let uri = uri(FAR, "room");
    let bytes = archive(ALICE, &uri, START, &made(&mut Rng::new(44), 1_800, 500));
    w.store
        .set_power(PowerState::WindingDown, None, START)
        .unwrap();
    let before = everything(&w.conn, true);
    let refused = w.import(&uri, &bytes);
    assert!(
        matches!(refused, Err(SpaceError::Store(Error::WritesClosed))),
        "{refused:?}"
    );
    assert_eq!(everything(&w.conn, true), before);
    w.store.set_power(PowerState::Awake, None, START).unwrap();

    // Closed half way, it stops there. What it had staged waits.
    let closer = w.store.another().unwrap();
    let mut input = Meanwhile {
        bytes: &bytes,
        after: bytes.len() / 2,
        then: Some(|| {
            closer
                .set_power(PowerState::WindingDown, None, START)
                .unwrap();
        }),
    };
    let alice = w.alice.clone();
    let refused = w
        .store
        .space_import_repo(&alice, space(&uri), &mut input, START);
    assert!(
        matches!(refused, Err(SpaceError::Store(Error::WritesClosed))),
        "{refused:?}"
    );
    assert!(w.count("SELECT count(*) FROM space_record") > 0);
    check_whole(&w.conn);
    w.store.set_power(PowerState::Awake, None, START).unwrap();
    drop(Store::open(&w.db).unwrap());
    assert_eq!(w.count("SELECT count(*) FROM space_record"), 0);
}

/// Told of the repo as it was, a host has still to hear of what it has become.
#[test]
fn a_host_that_knew_the_repo_is_owed_word_of_it_again() {
    let mut w = world("import-told");
    let uri = uri(FAR, "room");
    let mut rng = Rng::new(45);
    for told in [true, false] {
        w.write(&uri, &made(&mut rng, 2, 9));
        let owed = w.store.space_owed(9).unwrap();
        assert_eq!(owed.len(), 1);
        let outcome = if told {
            Outcome::Told
        } else {
            Outcome::GivenUp
        };
        w.store.space_outcome(&owed[0], outcome, START).unwrap();
        assert_eq!(w.store.space_owed(9).unwrap(), []);
        w.import(&uri, &archive(ALICE, &uri, START, &made(&mut rng, 2, 9)))
            .unwrap();
        let owed = w.store.space_owed(9).unwrap();
        assert_eq!(owed.len(), 1, "{told}");
        w.store
            .space_outcome(&owed[0], Outcome::Told, START)
            .unwrap();
    }
}
