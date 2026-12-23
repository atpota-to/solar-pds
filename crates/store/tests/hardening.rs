//! What an independent review of the store found, each as a test.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod old_versions;

use common::{Repo, TempDir, car_of, record_bytes};
use solarpds_drisl::{Cid, Encoder};
use solarpds_repo::{Commit, CommitError, RecordError};
use solarpds_store::{Error, ImportError, ImportOptions, Store};
use solarpds_syntax::Tid;
use std::collections::BTreeMap;
use std::io::{Read, Seek, Write};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

fn import(store: &mut Store, car: &[u8]) -> Result<solarpds_store::ImportReport, ImportError> {
    store.import_repo(&mut &car[..], &ImportOptions::default())
}

fn rev() -> Tid {
    Tid::from_parts(1_700_000_000_000_000, 0).unwrap()
}

fn one(path: &str, bytes: Vec<u8>) -> BTreeMap<String, (Cid, Vec<u8>)> {
    [(path.to_owned(), (Cid::of_drisl(&bytes), bytes))]
        .into_iter()
        .collect()
}

/// Files in `dir` whose names start with `prefix`.
fn files_starting(dir: &TempDir, prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(prefix))
        .collect();
    names.sort();
    names
}

#[test]
fn reading_never_creates_a_store() {
    let dir = TempDir::new("existing");
    assert!(matches!(
        Store::open_existing(&dir.file("typo.db")),
        Err(Error::NoSuchStore)
    ));
    assert!(
        files_starting(&dir, "typo").is_empty(),
        "a store was created by a read"
    );

    // An empty file is not a store either, and stays empty.
    std::fs::write(dir.file("empty.db"), b"").unwrap();
    assert!(matches!(
        Store::open_existing(&dir.file("empty.db")),
        Err(Error::NoSuchStore)
    ));
    assert_eq!(std::fs::read(dir.file("empty.db")).unwrap(), b"");

    // A real one opens either way.
    drop(Store::open(&dir.file("real.db")).unwrap());
    drop(Store::open_existing(&dir.file("real.db")).unwrap());
}

#[test]
fn files_that_are_not_stores_are_left_exactly_as_they_were() {
    let dir = TempDir::new("foreign");
    // Somebody else's database, in the default journal mode.
    let path = dir.file("theirs.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE t (x); INSERT INTO t VALUES (1);")
            .unwrap();
    }
    // And a file next to it that happens to have the name of a scratch file.
    std::fs::write(dir.file("theirs.db.import"), b"not ours to delete").unwrap();
    let before = std::fs::read(&path).unwrap();

    assert!(matches!(Store::open(&path), Err(Error::NotAStore)));
    assert!(matches!(Store::open_existing(&path), Err(Error::NotAStore)));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "the file was changed"
    );
    assert_eq!(
        files_starting(&dir, "theirs"),
        ["theirs.db", "theirs.db.import"]
    );

    // Text that is not a database at all, with a neighbour of the same kind.
    std::fs::write(
        dir.file("notes.txt"),
        b"some notes that are longer than a database header would be, to be sure",
    )
    .unwrap();
    std::fs::write(dir.file("notes.txt.import"), b"keep me").unwrap();
    assert!(Store::open(&dir.file("notes.txt")).is_err());
    assert_eq!(
        files_starting(&dir, "notes"),
        ["notes.txt", "notes.txt.import"]
    );
}

#[test]
fn scratch_files_of_a_real_store_are_cleared_and_none_is_left_by_an_import() {
    let dir = TempDir::new("scratch");
    let path = dir.file("a.db");
    drop(Store::open(&path).unwrap());
    // Left by imports that were cut short, under the old name and the new.
    std::fs::write(dir.file("a.db.import"), b"stale").unwrap();
    std::fs::write(dir.file("a.db.import-999-0"), b"stale").unwrap();
    // A file that only looks similar is not touched.
    std::fs::write(dir.file("a.db.backup"), b"keep").unwrap();

    let mut store = Store::open(&path).unwrap();
    assert_eq!(files_starting(&dir, "a.db.import"), Vec::<String>::new());
    assert!(dir.file("a.db.backup").exists());

    import(&mut store, &Repo::build(DID, 50, 1).car()).unwrap();
    assert!(import(&mut store, b"not a car file").is_err());
    assert_eq!(files_starting(&dir, "a.db.import"), Vec::<String>::new());
}

#[test]
fn a_scratch_file_has_no_name_and_is_nobody_elses() {
    let dir = TempDir::new("scratch-file");
    let path = dir.file("a.db");
    let store = Store::open(&path).unwrap();
    let there = files_starting(&dir, "");
    let (mut one, mut two) = (store.scratch_file().unwrap(), store.scratch_file().unwrap());
    assert_eq!(files_starting(&dir, ""), there);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let about = one.metadata().unwrap();
        assert_eq!(about.permissions().mode() & 0o777, 0o600);
        // On the store's own disk, which is what it is asked to have room on.
        assert_eq!(about.dev(), std::fs::metadata(&path).unwrap().dev());
    }
    one.write_all(b"the first").unwrap();
    two.write_all(b"the other").unwrap();
    for (file, wrote) in [(&mut one, "the first"), (&mut two, "the other")] {
        file.rewind().unwrap();
        let mut read = String::new();
        file.read_to_string(&mut read).unwrap();
        assert_eq!(read, wrote);
    }
}

#[test]
fn a_scratch_file_is_made_while_others_open_the_store() {
    // Whoever opens the store clears away what an import may have left, by
    // its name, and this has such a name for a moment.
    let dir = TempDir::new("scratch-race");
    let path = dir.file("a.db");
    let store = Store::open(&path).unwrap();
    let there = files_starting(&dir, "");
    let over = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                while !over.load(std::sync::atomic::Ordering::Relaxed) {
                    drop(Store::open(&path).unwrap());
                }
            });
        }
        let made: Vec<_> = (0..5000).map(|_| store.scratch_file().map(drop)).collect();
        over.store(true, std::sync::atomic::Ordering::Relaxed);
        for one in made {
            one.unwrap();
        }
    });
    assert_eq!(files_starting(&dir, ""), there);
}

#[test]
fn a_path_that_looks_like_a_url_is_just_a_path() {
    let dir = TempDir::new("uri");
    // SQLite would read a relative name starting "file:" as a URI.
    let path = dir.file("file:odd name.db");
    let mut store = Store::open(&path).unwrap();
    import(&mut store, &Repo::build(DID, 20, 2).car()).unwrap();
    drop(store);
    assert!(path.exists(), "the store was created somewhere else");
    assert_eq!(
        files_starting(&dir, "file:odd name.db.import"),
        Vec::<String>::new()
    );
    assert_eq!(
        Store::open_existing(&path).unwrap().account_dids().unwrap(),
        [DID]
    );
}

#[test]
fn many_openers_of_a_new_store_all_succeed() {
    let dir = TempDir::new("race");
    for round in 0..40 {
        let path = dir.file(&format!("new-{round}.db"));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || {
                    Store::open(&path).map(|s| s.account_dids().unwrap().len())
                })
            })
            .collect();
        for handle in handles {
            let opened = handle.join().unwrap();
            assert!(
                matches!(opened, Ok(0)),
                "round {round}: {:?}",
                opened.err().map(|e| e.to_string())
            );
        }
    }
}

#[test]
fn two_imports_at_once_both_go_in() {
    let dir = TempDir::new("two");
    let path = dir.file("a.db");
    drop(Store::open(&path).unwrap());
    for round in 0..6 {
        let dids = [
            format!("did:plc:first{round:019}"),
            format!("did:plc:second{round:018}"),
        ];
        let handles: Vec<_> = dids
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, did)| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let car = Repo::build(&did, 2500, round * 2 + i as u64).car();
                    let mut store = Store::open(&path).unwrap();
                    import(&mut store, &car).map(|r| r.records)
                })
            })
            .collect();
        for handle in handles {
            let result = handle.join().unwrap();
            assert!(
                matches!(result, Ok(2501)),
                "round {round}: {:?}",
                result.err().map(|e| e.to_string())
            );
        }
        let store = Store::open(&path).unwrap();
        for did in &dids {
            assert!(
                store.account(did).unwrap().is_some(),
                "round {round}: {did} is missing"
            );
        }
    }
    assert_eq!(files_starting(&dir, "a.db.import"), Vec::<String>::new());
}

/// A reader that is interrupted between every piece it hands over, as a
/// socket read can be.
struct Stuttering<'a>(&'a [u8], bool);

impl Read for Stuttering<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.1 = !self.1;
        if self.1 {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let n = buf.len().min(self.0.len()).min(1000);
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

#[test]
fn an_interrupted_read_is_tried_again() {
    let dir = TempDir::new("stutter");
    let repo = Repo::build(DID, 300, 3);
    let car = repo.car();
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    let report = store
        .import_repo(&mut Stuttering(&car, false), &ImportOptions::default())
        .unwrap();
    assert_eq!(report.records as usize, repo.records.len());
}

#[test]
fn what_a_record_must_be() {
    let dir = TempDir::new("records");
    let mut store = Store::open(&dir.file("a.db")).unwrap();

    // Not a map: a number, an empty string, null, an array.
    for bad in [&b"\x01"[..], b"\x60", b"\xf6", b"\x80"] {
        let repo = Repo::from_records(DID, one("app.bsky.feed.post/a", bad.to_vec()), rev());
        assert!(
            matches!(
                import(&mut store, &repo.car()),
                Err(ImportError::Record {
                    error: RecordError::NotAMap,
                    ..
                })
            ),
            "{bad:02x?}"
        );
    }
    // A $type that is there but is not non-empty text.
    for write in [
        (|e: &mut Encoder<'_>| {
            e.map(1).text("$type").text("");
        }) as fn(&mut Encoder<'_>),
        |e| {
            e.map(1).text("$type").null();
        },
        |e| {
            e.map(1).text("$type").int(3);
        },
    ] {
        let mut bytes = Vec::new();
        write(&mut Encoder::new(&mut bytes));
        let repo = Repo::from_records(DID, one("app.bsky.feed.post/a", bytes), rev());
        assert!(matches!(
            import(&mut store, &repo.car()),
            Err(ImportError::Record {
                error: RecordError::BadType,
                ..
            })
        ));
    }
    assert_eq!(store.account_dids().unwrap(), Vec::<String>::new());

    // No $type at all is stored, and counted. Real repos hold such records.
    let mut untyped = Vec::new();
    Encoder::new(&mut untyped).map(1).text("text").text("hello");
    let mut records = one("app.bsky.feed.post/a", untyped);
    records.extend(one("app.bsky.feed.post/b", record_bytes("typed")));
    let report = import(&mut store, &Repo::from_records(DID, records, rev()).car()).unwrap();
    assert_eq!((report.records, report.records_without_type), (2, 1));
}

#[test]
fn commits_an_import_refuses() {
    let dir = TempDir::new("commits");
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    let repo = Repo::build(DID, 30, 4);

    // The header names the commit by a link that says "raw bytes".
    let mut blocks = repo.blocks();
    let raw_root = Cid::of_raw(&repo.commit_bytes);
    blocks.push((raw_root, repo.commit_bytes.clone()));
    assert!(matches!(
        import(&mut store, &car_of(&raw_root, &blocks)),
        Err(ImportError::Commit(CommitError::LinkCodec))
    ));

    // A signature of the wrong length can never verify, key or no key.
    for len in [0usize, 63, 65, 1 << 20] {
        let mut commit = repo.commit.clone();
        commit.sig = vec![7; len];
        let mut bytes = Vec::new();
        commit.encode(&mut bytes);
        let cid = Cid::of_drisl(&bytes);
        let mut blocks = repo.blocks();
        blocks.push((cid, bytes));
        assert!(
            matches!(
                import(&mut store, &car_of(&cid, &blocks)),
                Err(ImportError::Commit(CommitError::SignatureLength))
            ),
            "signature of {len} bytes"
        );
    }

    // The last revision there can ever be: nothing could be written after it.
    for last in ["bzzzzzzzzzzzz", "jzzzzzzzzzzzz"] {
        let commit = Commit::sign(
            DID,
            Tid::parse(last).unwrap(),
            repo.commit.data,
            None,
            &repo.key,
        );
        let mut bytes = Vec::new();
        commit.encode(&mut bytes);
        let cid = Cid::of_drisl(&bytes);
        let mut blocks = repo.blocks();
        blocks.push((cid, bytes));
        assert!(
            matches!(
                import(&mut store, &car_of(&cid, &blocks)),
                Err(ImportError::RevOutOfRange)
            ),
            "{last}"
        );
    }
    // The microsecond before the last is fine: one more can follow it.
    let commit = Commit::sign(
        DID,
        Tid::parse("bzzzzzzzzzyzz").unwrap(),
        repo.commit.data,
        None,
        &repo.key,
    );
    let mut bytes = Vec::new();
    commit.encode(&mut bytes);
    let cid = Cid::of_drisl(&bytes);
    let mut blocks = repo.blocks();
    blocks.push((cid, bytes));
    import(&mut store, &car_of(&cid, &blocks)).unwrap();
    assert_eq!(
        store.account(DID).unwrap().unwrap().rev.to_string(),
        "bzzzzzzzzzyzz"
    );
}

/// A small file that names one large record at many paths must not turn
/// into a large store.
#[test]
fn a_record_repeated_at_many_paths_cannot_fill_the_disk() {
    let dir = TempDir::new("repeat");
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    let mut big = Vec::new();
    Encoder::new(&mut big)
        .map(2)
        .text("blob")
        .bytes(&vec![9u8; 200_000])
        .text("$type")
        .text("com.example.big");
    let cid = Cid::of_drisl(&big);

    // 200 paths to one 200 KB record: a 220 KB file that would store 40 MB.
    let many: BTreeMap<String, (Cid, Vec<u8>)> = (0..200)
        .map(|i| (format!("com.example.big/r{i:04}"), (cid, big.clone())))
        .collect();
    let repo = Repo::from_records(DID, many, rev());
    let car = {
        // Send the record once, as a real file would.
        let mut blocks = vec![(repo.commit_cid, repo.commit_bytes.clone())];
        blocks.extend(repo.nodes.iter().cloned());
        blocks.push((cid, big.clone()));
        car_of(&repo.commit_cid, &blocks)
    };
    assert!(car.len() < 300_000);
    assert!(matches!(
        import(&mut store, &car),
        Err(ImportError::TooMuchRepetition)
    ));
    assert_eq!(store.counts().unwrap(), (0, 0));
    let on_disk: u64 = files_starting(&dir, "a.db")
        .iter()
        .map(|n| std::fs::metadata(dir.file(n)).unwrap().len())
        .sum();
    assert!(
        on_disk < 4_000_000,
        "a refused import left {on_disk} bytes behind"
    );

    // A few paths to the same record is ordinary, and goes in.
    let few: BTreeMap<String, (Cid, Vec<u8>)> = (0..5)
        .map(|i| (format!("com.example.big/r{i:04}"), (cid, big.clone())))
        .collect();
    let repo = Repo::from_records(DID, few, rev());
    let mut blocks = vec![(repo.commit_cid, repo.commit_bytes.clone())];
    blocks.extend(repo.nodes.iter().cloned());
    blocks.push((cid, big.clone()));
    let report = import(&mut store, &car_of(&repo.commit_cid, &blocks)).unwrap();
    assert_eq!(report.records, 5);
    // Small records repeated many times are fine too: there is slack for that.
    let small = record_bytes("same");
    let small_cid = Cid::of_drisl(&small);
    let lots: BTreeMap<String, (Cid, Vec<u8>)> = (0..3000)
        .map(|i| {
            (
                format!("com.example.flag/r{i:05}"),
                (small_cid, small.clone()),
            )
        })
        .collect();
    let repo = Repo::from_records("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb", lots, rev());
    let mut blocks = vec![(repo.commit_cid, repo.commit_bytes.clone())];
    blocks.extend(repo.nodes.iter().cloned());
    blocks.push((small_cid, small));
    assert_eq!(
        import(&mut store, &car_of(&repo.commit_cid, &blocks))
            .unwrap()
            .records,
        3000
    );
}

#[test]
fn listing_far_into_a_collection_does_not_reread_it() {
    // The query plan is checked in the crate's own tests. Here, the paging
    // contract: every page is right however deep it starts.
    let dir = TempDir::new("paging");
    let repo = Repo::build(DID, 4000, 5);
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    import(&mut store, &repo.car()).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let likes: Vec<&str> = repo
        .records
        .keys()
        .filter_map(|p| p.strip_prefix("app.bsky.feed.like/"))
        .collect();
    for reverse in [false, true] {
        let mut want = likes.clone();
        if reverse {
            want.reverse();
        }
        for start in [0, 1, want.len() / 2, want.len() - 2, want.len() - 1] {
            let mut page = Vec::new();
            store
                .list_records(
                    &account,
                    "app.bsky.feed.like",
                    Some(want[start]),
                    reverse,
                    3,
                    |rkey, _, _| {
                        page.push(rkey.to_owned());
                        true
                    },
                )
                .unwrap();
            let expect: Vec<&str> = want[start + 1..].iter().take(3).copied().collect();
            assert_eq!(page, expect, "reverse {reverse}, from {start}");
        }
    }
}

/// A store made before the indexes on revision existed is brought up to
/// date when it is next opened, by however many openers at once, and keeps
/// everything it held.
#[test]
fn a_store_from_the_first_version_is_upgraded_in_place() {
    let dir = TempDir::new("upgrade");
    let repo = Repo::build(DID, 200, 40);
    for round in 0..10 {
        let path = dir.file(&format!("old-{round}.db"));
        let mut store = Store::open(&path).unwrap();
        import(&mut store, &repo.car()).unwrap();
        let mut before = Vec::new();
        store.export_repo(DID, &mut before).unwrap();
        drop(store);
        // Take it back to how the first version left a store.
        let conn = rusqlite::Connection::open(&path).unwrap();
        old_versions::back_to(&conn, 1);
        drop(conn);

        let handles: Vec<_> = (0..3)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let store = if i == 0 {
                        Store::open_existing(&path)
                    } else {
                        Store::open(&path)
                    };
                    let store = store.map_err(|e| e.to_string())?;
                    let mut out = Vec::new();
                    store
                        .export_repo(DID, &mut out)
                        .map_err(|e| e.to_string())?;
                    Ok::<_, String>(out)
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(
                handle.join().unwrap().as_ref(),
                Ok(&before),
                "round {round}"
            );
        }
        let conn = rusqlite::Connection::open(&path).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 12);
        let indexes: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'index' AND name LIKE '%_by_rev' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(indexes, ["node_by_rev", "record_by_rev"]);
    }
}
