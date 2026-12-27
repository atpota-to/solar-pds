//! Repos go in and come out again unchanged, and a refused import leaves
//! nothing behind.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir, car_of, record_bytes};
use solarpds_drisl::Cid;
use solarpds_mst::{MemoryStore, Tree, Visit, WalkOptions, get, walk};
use solarpds_repo::{CarReader, Commit, Curve, SigningKey};
use solarpds_store::{Error, ImportError, ImportOptions, Store};
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;
use std::collections::{BTreeMap, BTreeSet};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

type Blocks = Vec<(Cid, Vec<u8>)>;

fn import(store: &mut Store, car: &[u8]) -> Result<solarpds_store::ImportReport, ImportError> {
    store.import_repo(&mut &car[..], &ImportOptions::default())
}

fn export(store: &Store, did: &str) -> Vec<u8> {
    let mut out = Vec::new();
    store.export_repo(did, &mut out).unwrap();
    out
}

/// Reads an export back and checks it is a complete, valid repo: every block
/// matches its hash, the tree walks, and every record it names is present.
fn check_export(car: &[u8]) -> (Commit, BTreeMap<String, Cid>, usize) {
    let reader = CarReader::new(car).unwrap();
    let root = reader.roots()[0];
    let mut blocks = MemoryStore::new();
    let mut count = 0;
    for block in reader {
        let (cid, bytes) = block.unwrap();
        assert!(
            cid.matches(bytes),
            "exported block {cid} does not match its hash"
        );
        blocks.put(cid, bytes.to_vec());
        count += 1;
    }
    let commit = Commit::decode(blocks.bytes(&root).unwrap()).unwrap();
    let mut leaves = BTreeMap::new();
    walk(&mut blocks, &commit.data, WalkOptions::default(), |v| {
        if let Visit::Leaf { key, value } = v {
            leaves.insert(String::from_utf8(key.to_vec()).unwrap(), *value);
        }
        true
    })
    .unwrap();
    for (path, cid) in &leaves {
        assert!(blocks.contains(cid), "export lacks the record at {path}");
    }
    (commit, leaves, count)
}

#[test]
fn a_repo_goes_in_and_comes_out_unchanged() {
    let dir = TempDir::new("roundtrip");
    let repo = Repo::build(DID, 3000, 1);
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    let report = import(&mut store, &repo.car()).unwrap();
    assert_eq!(report.account.did, DID);
    assert_eq!(report.account.commit, repo.commit_cid);
    assert_eq!(report.account.rev, repo.commit.rev);
    assert_eq!(report.account.data, repo.commit.data);
    assert_eq!(report.nodes as usize, repo.nodes.len());
    assert_eq!(report.records as usize, repo.records.len());
    assert_eq!(report.unused_blocks, 0);
    assert_eq!(
        store.counts().unwrap(),
        (repo.nodes.len() as u64, repo.records.len() as u64)
    );

    // What comes out is the same repo: same commit bytes, same set of blocks.
    let out = export(&store, DID);
    let (commit, leaves, count) = check_export(&out);
    assert_eq!(commit, repo.commit);
    commit.verify(&repo.key.public()).unwrap();
    assert_eq!(leaves.len(), repo.records.len());
    for (path, (cid, _)) in &repo.records {
        assert_eq!(leaves.get(path), Some(cid));
    }
    let exported: BTreeSet<Cid> = CarReader::new(&out)
        .unwrap()
        .map(|b| b.unwrap().0)
        .collect();
    let original: BTreeSet<Cid> = repo.blocks().into_iter().map(|(cid, _)| cid).collect();
    assert_eq!(exported, original);
    assert_eq!(count, original.len());

    // And going round again changes nothing.
    let mut second = Store::open(&dir.file("b.db")).unwrap();
    import(&mut second, &out).unwrap();
    assert_eq!(
        second.account(DID).unwrap(),
        store
            .account(DID)
            .unwrap()
            .map(|a| solarpds_store::Account { id: 1, ..a })
    );
    let again: BTreeSet<Cid> = CarReader::new(&export(&second, DID))
        .unwrap()
        .map(|b| b.unwrap().0)
        .collect();
    assert_eq!(again, original);

    // The store survives being closed and opened.
    drop(store);
    let store = Store::open(&dir.file("a.db")).unwrap();
    assert_eq!(store.account_dids().unwrap(), vec![DID.to_owned()]);
    assert_eq!(export(&store, DID), out);
    assert!(
        !dir.file("a.db.import").exists(),
        "the scratch file was left behind"
    );
}

#[test]
fn block_order_duplicates_and_extras_do_not_matter() {
    let dir = TempDir::new("order");
    let repo = Repo::build(DID, 500, 2);
    let mut rng = Rng::new(9);
    let mut blocks = repo.blocks();
    // Shuffle everything, so records come before the nodes that name them
    // and the commit is somewhere in the middle.
    for i in (1..blocks.len()).rev() {
        blocks.swap(i, rng.index(i + 1));
    }
    // Repeat some blocks, and add some that belong to nothing.
    for _ in 0..40 {
        blocks.push(blocks[rng.index(blocks.len())].clone());
    }
    let stray: Vec<(Cid, Vec<u8>)> = (0..25)
        .map(|i| {
            let bytes = record_bytes(&format!("stray {i}"));
            (Cid::of_drisl(&bytes), bytes)
        })
        .collect();
    blocks.extend(stray.iter().cloned());
    // A raw block, which a repo never holds, is still a legal thing to find.
    blocks.push((Cid::of_raw(b"blob"), b"blob".to_vec()));

    let mut store = Store::open(&dir.file("a.db")).unwrap();
    let report = import(&mut store, &car_of(&repo.commit_cid, &blocks)).unwrap();
    assert_eq!(report.unused_blocks, 26);
    assert_eq!(report.records as usize, repo.records.len());

    // The strays are not kept, and do not come back out.
    let exported: BTreeSet<Cid> = CarReader::new(&export(&store, DID))
        .unwrap()
        .map(|b| b.unwrap().0)
        .collect();
    let original: BTreeSet<Cid> = repo.blocks().into_iter().map(|(cid, _)| cid).collect();
    assert_eq!(exported, original);
}

#[test]
fn reads() {
    let dir = TempDir::new("reads");
    let repo = Repo::build(DID, 400, 3);
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    import(&mut store, &repo.car()).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(store.commit_bytes(&account).unwrap(), repo.commit_bytes);
    assert!(store.account("did:plc:nobody").unwrap().is_none());

    // Every record is found by its path, with the bytes that went in.
    for (path, (cid, bytes)) in &repo.records {
        let (collection, rkey) = path.split_once('/').unwrap();
        let record = store.record(&account, collection, rkey).unwrap().unwrap();
        assert_eq!((&record.cid, &record.bytes), (cid, bytes));
    }
    assert!(
        store
            .record(&account, "app.bsky.feed.post", "missing")
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .record(&account, "no.such.collection", "self")
            .unwrap()
            .is_none()
    );

    // Collections, in order, without duplicates.
    let want: Vec<String> = repo
        .records
        .keys()
        .map(|p| p.split_once('/').unwrap().0.to_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    assert_eq!(store.collections(&account).unwrap(), want);
    assert_eq!(want.len(), 4);

    // Listing a collection, forwards and backwards, in pages.
    let likes: Vec<&str> = repo
        .records
        .keys()
        .filter_map(|p| p.strip_prefix("app.bsky.feed.like/"))
        .collect();
    assert!(likes.len() > 50);
    for reverse in [false, true] {
        let mut want: Vec<&str> = likes.clone();
        if reverse {
            want.reverse();
        }
        let mut got: Vec<String> = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let mut page = Vec::new();
            let n = store
                .list_records(
                    &account,
                    "app.bsky.feed.like",
                    after.as_deref(),
                    reverse,
                    17,
                    |rkey, cid, bytes| {
                        assert_eq!(
                            repo.records[&format!("app.bsky.feed.like/{rkey}")],
                            (*cid, bytes.to_vec())
                        );
                        page.push(rkey.to_owned());
                        true
                    },
                )
                .unwrap();
            assert_eq!(n, page.len());
            assert!(n <= 17);
            if n == 0 {
                break;
            }
            after = page.last().cloned();
            got.extend(page);
        }
        assert_eq!(got, want, "reverse {reverse}");
    }
    assert_eq!(
        store
            .list_records(
                &account,
                "no.such.collection",
                None,
                false,
                10,
                |_, _, _| true
            )
            .unwrap(),
        0
    );
    // A listing can be stopped part way; the record it stopped on counts.
    let mut visited = 0;
    let n = store
        .list_records(
            &account,
            "app.bsky.feed.like",
            None,
            false,
            17,
            |_, _, _| {
                visited += 1;
                visited < 5
            },
        )
        .unwrap();
    assert_eq!((n, visited), (5, 5));

    // The tree is readable in place, through the store.
    let mut nodes = store.nodes(&account);
    for (path, (cid, _)) in repo.records.iter().take(50) {
        assert_eq!(
            get(&mut nodes, &account.data, path.as_bytes()).unwrap(),
            Some(*cid)
        );
    }
    assert_eq!(
        get(&mut nodes, &account.data, b"app.bsky.feed.post/missing").unwrap(),
        None
    );
}

#[test]
fn two_accounts_can_hold_the_same_records() {
    let dir = TempDir::new("shared");
    let first = Repo::build(DID, 300, 4);
    // The same records under another account: every tree node and record is
    // identical, and only the commit differs.
    let other_did = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
    let second = Repo::from_records(other_did, first.records.clone(), first.commit.rev);
    assert_eq!(first.commit.data, second.commit.data);

    let mut store = Store::open(&dir.file("a.db")).unwrap();
    import(&mut store, &first.car()).unwrap();
    import(&mut store, &second.car()).unwrap();
    assert_eq!(
        store.account_dids().unwrap(),
        vec![DID.to_owned(), other_did.to_owned()]
    );
    assert_eq!(
        store.counts().unwrap(),
        (2 * first.nodes.len() as u64, 2 * first.records.len() as u64)
    );
    for (repo, did) in [(&first, DID), (&second, other_did)] {
        let (commit, leaves, _) = check_export(&export(&store, did));
        assert_eq!(commit, repo.commit);
        assert_eq!(leaves.len(), repo.records.len());
    }
    // The same account twice is refused.
    assert!(
        matches!(import(&mut store, &first.car()), Err(ImportError::AccountExists(did)) if did == DID)
    );
}

#[test]
fn a_record_at_two_paths() {
    let dir = TempDir::new("twice");
    let bytes = record_bytes("same");
    let cid = Cid::of_drisl(&bytes);
    let records: BTreeMap<String, (Cid, Vec<u8>)> = [
        "app.bsky.feed.post/a",
        "app.bsky.feed.post/b",
        "app.bsky.feed.like/a",
    ]
    .into_iter()
    .map(|p| (p.to_owned(), (cid, bytes.clone())))
    .collect();
    let repo = Repo::from_records(
        DID,
        records,
        Tid::from_parts(1_700_000_000_000_000, 0).unwrap(),
    );
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    let report = import(&mut store, &repo.car()).unwrap();
    assert_eq!((report.records, report.unused_blocks), (3, 0));
    let (_, leaves, _) = check_export(&export(&store, DID));
    assert_eq!(leaves.len(), 3);
}

/// Everything a refused import could leave behind.
fn assert_untouched(store: &Store, dir: &TempDir) {
    assert_eq!(store.account_dids().unwrap(), Vec::<String>::new());
    assert_eq!(store.counts().unwrap(), (0, 0));
    assert!(
        !dir.file("a.db.import").exists(),
        "the scratch file was left behind"
    );
}

#[test]
fn a_refused_import_leaves_nothing_behind() {
    let dir = TempDir::new("refused");
    let repo = Repo::build(DID, 200, 5);
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    let good = repo.blocks();
    let with = |change: &dyn Fn(&mut Blocks)| {
        let mut blocks = good.clone();
        change(&mut blocks);
        car_of(&repo.commit_cid, &blocks)
    };
    let record_at = good.len() - 1;
    let node_at = 1;

    // A block whose bytes were changed.
    let car = with(&|b| b[record_at].1.push(0));
    assert!(
        matches!(import(&mut store, &car), Err(ImportError::HashMismatch(cid)) if cid == good[record_at].0)
    );
    assert_untouched(&store, &dir);

    // A record the tree names is not there.
    let car = with(&|b| {
        b.remove(record_at);
    });
    assert!(
        matches!(import(&mut store, &car), Err(ImportError::MissingRecord { cid, .. }) if cid == good[record_at].0)
    );
    assert_untouched(&store, &dir);

    // A tree node is not there.
    let car = with(&|b| {
        b.remove(node_at);
    });
    assert!(matches!(
        import(&mut store, &car),
        Err(ImportError::Tree(_))
    ));
    assert_untouched(&store, &dir);

    // The commit is not there, and the header names nothing.
    let car = with(&|b| {
        b.remove(0);
    });
    assert!(
        matches!(import(&mut store, &car), Err(ImportError::MissingCommit(cid)) if cid == repo.commit_cid)
    );
    assert_untouched(&store, &dir);

    // The file stops part way through.
    let whole = repo.car();
    for cut in [0, 1, 30, whole.len() / 2, whole.len() - 1] {
        assert!(
            matches!(import(&mut store, &whole[..cut]), Err(ImportError::Car(_))),
            "cut at {cut}"
        );
        assert_untouched(&store, &dir);
    }

    // The root is not a commit.
    let car = car_of(&good[record_at].0, &good);
    assert!(matches!(
        import(&mut store, &car),
        Err(ImportError::Commit(_))
    ));
    assert_untouched(&store, &dir);

    // The caller expected another account, or another key.
    let options = ImportOptions {
        expect_did: Some("did:plc:someoneelse"),
        ..Default::default()
    };
    assert!(
        matches!(store.import_repo(&mut &whole[..], &options), Err(ImportError::WrongDid { found }) if found == DID)
    );
    assert_untouched(&store, &dir);
    let other_key = SigningKey::from_bytes(Curve::P256, &[9; 32])
        .unwrap()
        .public();
    let third_key = SigningKey::from_bytes(Curve::K256, &[8; 32])
        .unwrap()
        .public();
    for before in [vec![], vec![third_key.clone()]] {
        let options = ImportOptions {
            key: Some(&other_key),
            keys_before: &before,
            ..Default::default()
        };
        assert!(matches!(
            store.import_repo(&mut &whole[..], &options),
            Err(ImportError::BadSignature)
        ));
        assert_untouched(&store, &dir);
    }
    // One that the account had before is as good.
    let options = ImportOptions {
        key: Some(&other_key),
        keys_before: &[third_key, repo.key.public()],
        ..Default::default()
    };
    let second = TempDir::new("signed-before");
    Store::open(&second.file("a.db"))
        .unwrap()
        .import_repo(&mut &whole[..], &options)
        .unwrap();

    // The revision is later than the caller's clock allows.
    let options = ImportOptions {
        latest_rev_micros: Some(1_000),
        ..Default::default()
    };
    assert!(matches!(
        store.import_repo(&mut &whole[..], &options),
        Err(ImportError::RevOutOfRange)
    ));
    assert_untouched(&store, &dir);

    // After all of that, the real thing still goes in, with every check on.
    let key = repo.key.public();
    let options = ImportOptions {
        expect_did: Some(DID),
        key: Some(&key),
        latest_rev_micros: Some(repo.commit.rev.timestamp_micros()),
        ..Default::default()
    };
    store.import_repo(&mut &whole[..], &options).unwrap();
    assert_eq!(store.account_dids().unwrap(), vec![DID.to_owned()]);
}

#[test]
fn repos_whose_contents_are_wrong_are_refused() {
    let dir = TempDir::new("contents");
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    let rev = Tid::from_parts(1_700_000_000_000_000, 0).unwrap();
    let one = |path: &str, bytes: Vec<u8>| -> BTreeMap<String, (Cid, Vec<u8>)> {
        [(path.to_owned(), (Cid::of_drisl(&bytes), bytes))]
            .into_iter()
            .collect()
    };

    // A key that is not a repo path.
    for path in [
        "nocollection",
        "app.bsky.feed.post/a/b",
        "not-an-nsid/self",
        "app.bsky.feed.post/..",
    ] {
        let repo = Repo::from_records(DID, one(path, record_bytes("x")), rev);
        assert!(
            matches!(import(&mut store, &repo.car()), Err(ImportError::InvalidPath(p)) if p == path),
            "{path}"
        );
        assert_untouched(&store, &dir);
    }

    // Records that are not canonical DRISL: a float, keys out of order,
    // trailing bytes, and not CBOR at all.
    for bad in [
        &b"\xa1aa\xfb\x3f\xf0\x00\x00\x00\x00\x00\x00"[..],
        b"\xa2ab\x01aa\x02",
        b"\xa0\x00",
        b"\xff",
    ] {
        let repo = Repo::from_records(DID, one("app.bsky.feed.post/a", bad.to_vec()), rev);
        assert!(
            matches!(import(&mut store, &repo.car()), Err(ImportError::Record { path, .. }) if path == "app.bsky.feed.post/a")
        );
        assert_untouched(&store, &dir);
    }

    // A revision no later revision could follow.
    let far = Tid::parse("jzzzzzzzzzzzz").unwrap();
    let repo = Repo::from_records(DID, one("app.bsky.feed.post/a", record_bytes("x")), far);
    assert!(matches!(
        import(&mut store, &repo.car()),
        Err(ImportError::RevOutOfRange)
    ));
    assert_untouched(&store, &dir);

    // A commit that points at a tree whose record is not in the file.
    let good = Repo::build(DID, 300, 6);
    let mut blocks = good.blocks();
    let mut scratch = MemoryStore::new();
    let mut tree = Tree::empty();
    tree.insert(
        &mut scratch,
        b"app.bsky.feed.post/only",
        Cid::of_drisl(b"x"),
    )
    .unwrap();
    let lone = tree.flush().unwrap();
    let (commit_cid, commit_bytes) = signed(&good, lone.root, rev);
    blocks.push((commit_cid, commit_bytes));
    blocks.extend(lone.added);
    assert!(matches!(
        import(&mut store, &car_of(&commit_cid, &blocks)),
        Err(ImportError::MissingRecord { .. })
    ));
    assert_untouched(&store, &dir);

    // A tree that breaks a structural rule: a node on the bottom layer with
    // a subtree hanging below it. The record is there, so only the walk can
    // refuse this.
    let record = record_bytes("x");
    let value = Cid::of_drisl(&record);
    let mut counter = 0u64;
    let mut bottom_key = |prefix: &str| loop {
        counter += 1;
        let key = format!("app.bsky.feed.post/{prefix}{counter}");
        if solarpds_mst::key_layer(key.as_bytes()) == 0 {
            return key.into_bytes();
        }
    };
    let entry = |key: Vec<u8>, right| solarpds_mst::Entry { key, value, right };
    let mut buf = Vec::new();
    let below = solarpds_mst::Node {
        left: None,
        entries: vec![entry(bottom_key("z"), None)],
    };
    let below_cid = below.encode_with_cid(&mut buf);
    let mut blocks = vec![(below_cid, buf.clone()), (value, record)];
    let top = solarpds_mst::Node {
        left: None,
        entries: vec![entry(bottom_key("a"), Some(below_cid))],
    };
    let top_cid = top.encode_with_cid(&mut buf);
    blocks.push((top_cid, buf.clone()));
    let (commit_cid, commit_bytes) = signed(&good, top_cid, rev);
    blocks.push((commit_cid, commit_bytes));
    assert!(matches!(
        import(&mut store, &car_of(&commit_cid, &blocks)),
        Err(ImportError::Tree(message)) if message.contains("wrong layer")
    ));
    assert_untouched(&store, &dir);
}

/// A commit over `data`, signed with the repo's key.
fn signed(repo: &Repo, data: Cid, rev: Tid) -> (Cid, Vec<u8>) {
    let commit = Commit::sign(DID, rev, data, None, &repo.key);
    let mut bytes = Vec::new();
    commit.encode(&mut bytes);
    (Cid::of_drisl(&bytes), bytes)
}

#[test]
fn files_that_are_not_ours() {
    let dir = TempDir::new("files");
    // Not a database at all.
    std::fs::write(
        dir.file("junk.db"),
        b"this is not a database, it is a sentence",
    )
    .unwrap();
    assert!(matches!(
        Store::open(&dir.file("junk.db")),
        Err(Error::Sqlite(_))
    ));

    // Somebody else's database.
    let other = unmarked_database(&dir, "other.db");
    assert!(matches!(Store::open(&other), Err(Error::NotAStore)));

    // Ours, but from the future.
    let path = dir.file("future.db");
    drop(Store::open(&path).unwrap());
    set_user_version(&path, 99);
    assert!(matches!(
        Store::open(&path),
        Err(Error::NewerSchema { found: 99, .. })
    ));

    // A scratch file left by an import that was cut short is cleared away.
    let path = dir.file("stale.db");
    std::fs::write(dir.file("stale.db.import"), b"left over").unwrap();
    drop(Store::open(&path).unwrap());
    assert!(!dir.file("stale.db.import").exists());
}

/// Makes a database that has tables but is not marked as ours, by wiping
/// the marker from a real store.
fn unmarked_database(dir: &TempDir, name: &str) -> std::path::PathBuf {
    let path = dir.file(name);
    drop(Store::open(&path).unwrap());
    let mut bytes = std::fs::read(&path).unwrap();
    // The application id is four bytes at offset 68 of the header.
    bytes[68..72].copy_from_slice(&[0, 0, 0, 0]);
    std::fs::write(&path, bytes).unwrap();
    let _ = std::fs::remove_file(dir.file(&format!("{name}-wal")));
    let _ = std::fs::remove_file(dir.file(&format!("{name}-shm")));
    path
}

/// The schema version is four bytes at offset 60 of the header.
fn set_user_version(path: &std::path::Path, version: u32) {
    let mut bytes = std::fs::read(path).unwrap();
    bytes[60..64].copy_from_slice(&version.to_be_bytes());
    std::fs::write(path, bytes).unwrap();
}

/// The cache is only a cache: with next to none, the same repo goes in and
/// the same bytes come out.
#[test]
fn a_small_cache_changes_nothing_but_the_memory() {
    let dir = TempDir::new("small-cache");
    let repo = Repo::build(DID, 3000, 7);
    let mut usual = Store::open(&dir.file("usual.db")).unwrap();
    import(&mut usual, &repo.car()).unwrap();
    for kib in [0, 16, 64] {
        let mut small = Store::open(&dir.file(&format!("small-{kib}.db"))).unwrap();
        small.set_cache_kib(kib).unwrap();
        let report = import(&mut small, &repo.car()).unwrap();
        assert_eq!(report.records as usize, repo.records.len());
        assert_eq!(export(&small, DID), export(&usual, DID), "{kib} KiB");
        let account = small.account(DID).unwrap().unwrap();
        let (path, (cid, bytes)) = repo.records.iter().next().unwrap();
        let (collection, rkey) = path.split_once('/').unwrap();
        let found = small.record(&account, collection, rkey).unwrap().unwrap();
        assert_eq!((&found.cid, &found.bytes), (cid, bytes));
    }
}

/// Takes an export in pieces of about `target` bytes.
fn in_pieces(store: &Store, did: &str, since: Option<Tid>, target: usize) -> (Vec<u8>, usize) {
    let account = store.account(did).unwrap().unwrap();
    let mut export = store.export_start(&account, since);
    let (mut out, mut pieces) = (Vec::new(), 0);
    loop {
        let before = out.len();
        let more = store.export_next(&mut export, &mut out, target).unwrap();
        pieces += 1;
        assert_eq!(export.is_done(), !more);
        assert_eq!(export.report().bytes as usize, out.len());
        if !more {
            return (out, pieces);
        }
        // Every piece but the last moves forward, and by no more than the
        // target and one block: without its last block, a piece had not
        // reached the target.
        assert!(out.len() > before, "a piece of nothing at {before}");
        let mut frames = frames(&out[before..]);
        if before == 0 {
            // The header always goes with the commit.
            frames.remove(0);
        }
        let short_of_last: usize = frames[..frames.len() - 1].iter().sum();
        assert!(
            short_of_last < target.max(1),
            "a piece of {} frames went on past {target} bytes",
            frames.len()
        );
        assert!(pieces < 1_000_000);
    }
}

/// The lengths of the frames in a stretch of a CAR file, each counted with
/// the length that leads it. A piece of an export is a whole number of
/// frames: the header, or a block.
fn frames(mut bytes: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let (mut len, mut shift, mut used) = (0usize, 0, 0);
        loop {
            let byte = bytes[used];
            used += 1;
            len |= usize::from(byte & 0x7f) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                break;
            }
        }
        out.push(used + len);
        bytes = &bytes[used + len..];
    }
    out
}

/// Gives every tree node and record of the account a revision of its own,
/// drawn from `revs`, as writes over time would have left them. The commit
/// keeps its own, which is later than all of them. Returns the revision of
/// each block.
fn stamp_revisions(path: &std::path::Path, revs: &[Tid], seed: u64) -> BTreeMap<Cid, i64> {
    let mut rng = Rng::new(seed);
    let conn = rusqlite::Connection::open(path).unwrap();
    let mut stamped = BTreeMap::new();
    let tx = conn.unchecked_transaction().unwrap();
    for table in ["node", "record"] {
        let cids: Vec<Vec<u8>> = tx
            .prepare(&format!("SELECT cid FROM {table}"))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for cid in cids {
            let rev = revs[rng.below(revs.len() as u64) as usize].as_u64() as i64;
            tx.execute(
                &format!("UPDATE {table} SET rev = ?1 WHERE cid = ?2"),
                (rev, &cid),
            )
            .unwrap();
            stamped.insert(Cid::from_bytes(&cid).unwrap(), rev);
        }
    }
    tx.commit().unwrap();
    stamped
}

/// A diff holds the commit and exactly the blocks written after the
/// revision asked about, whatever revisions the rest were written in, and
/// comes out the same in pieces of any size.
#[test]
fn an_export_since_a_revision_holds_what_was_written_after_it() {
    let dir = TempDir::new("since-mixed");
    let path = dir.file("a.db");
    let repo = Repo::build(DID, 800, 11);
    let mut store = Store::open(&path).unwrap();
    import(&mut store, &repo.car()).unwrap();
    let head = repo.commit.rev.timestamp_micros();
    // Six earlier revisions, some sharing a microsecond.
    let revs: Vec<Tid> = [(6000, 0), (5000, 0), (5000, 7), (900, 0), (20, 3), (1, 0)]
        .iter()
        .map(|&(back, clock)| Tid::from_parts(head - back, clock).unwrap())
        .collect();
    let stamped = stamp_revisions(&path, &revs, 12);
    let mut asked: Vec<Tid> = revs.clone();
    asked.push(Tid::from_parts(head - 7000, 0).unwrap());
    asked.push(Tid::from_parts(head - 3000, 0).unwrap());
    for since in asked {
        let expected: BTreeSet<Cid> = stamped
            .iter()
            .filter(|&(_, &rev)| rev > since.as_u64() as i64)
            .map(|(cid, _)| *cid)
            .collect();
        let (whole, _) = in_pieces(&store, DID, Some(since), usize::MAX);
        for target in [0, 1, 300, 4096] {
            assert_eq!(
                in_pieces(&store, DID, Some(since), target).0,
                whole,
                "since {since}, pieces of {target}"
            );
        }
        let reader = CarReader::new(&whole).unwrap();
        assert_eq!(reader.roots(), &[repo.commit_cid]);
        let mut blocks = reader.map(|b| b.unwrap());
        assert_eq!(blocks.next().unwrap().0, repo.commit_cid);
        let mut got = BTreeSet::new();
        for (cid, bytes) in blocks {
            assert!(cid.matches(bytes));
            // A record at two paths would come twice; this repo has none.
            assert!(got.insert(cid), "{cid} came twice");
        }
        assert_eq!(got, expected, "since {since}");
    }
}

/// What one piece of a diff costs follows what the diff holds, not the size
/// of the repo. A diff of a few blocks in a repo twenty times larger must
/// not take many times as long.
#[test]
fn a_small_diff_of_a_large_repo_costs_what_it_holds() {
    fn time_of_a_small_diff(name: &str, count: usize) -> (std::time::Duration, usize) {
        let dir = TempDir::new(name);
        let path = dir.file("a.db");
        let repo = Repo::build(DID, count, 13);
        let mut store = Store::open(&path).unwrap();
        import(&mut store, &repo.car()).unwrap();
        // Everything but the last few records was written long ago.
        let head = repo.commit.rev.as_u64() as i64;
        let old = Tid::from_parts(repo.commit.rev.timestamp_micros() - 10_000_000, 0).unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute("UPDATE node SET rev = ?1", [old.as_u64() as i64])
            .unwrap();
        conn.execute(
            "UPDATE record SET rev = ?1 WHERE rkey NOT IN \
             (SELECT rkey FROM record ORDER BY rkey DESC LIMIT 5)",
            [old.as_u64() as i64],
        )
        .unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM record WHERE rev = ?1",
                [head],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            5
        );
        drop(conn);
        let account = store.account(DID).unwrap().unwrap();
        let mut best = std::time::Duration::MAX;
        let mut size = 0;
        for _ in 0..7 {
            let mut export = store.export_start(&account, Some(old));
            let mut out = Vec::new();
            let began = std::time::Instant::now();
            let more = store.export_next(&mut export, &mut out, 64 * 1024).unwrap();
            best = best.min(began.elapsed());
            assert!(!more);
            assert_eq!(export.report().records, 5);
            size = out.len();
        }
        (best, size)
    }
    let (small, _) = time_of_a_small_diff("diff-small", 2_000);
    let (large, size) = time_of_a_small_diff("diff-large", 40_000);
    let ratio = large.as_secs_f64() / small.as_secs_f64();
    assert!(
        ratio < 5.0,
        "a diff of {size} bytes took {large:?} in a repo of 40,000 records and {small:?} in one \
         of 2,000: {ratio:.1} times as long"
    );
}

/// A piece that fails leaves the export where it was, so that it could go
/// on from there if the reason went away.
#[test]
fn a_piece_that_fails_moves_nothing() {
    let dir = TempDir::new("failed-piece");
    let path = dir.file("a.db");
    let repo = Repo::build(DID, 300, 14);
    let mut store = Store::open(&path).unwrap();
    import(&mut store, &repo.car()).unwrap();
    let whole = export(&store, DID);
    let account = store.account(DID).unwrap().unwrap();
    let mut export = store.export_start(&account, None);
    let mut out = Vec::new();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let mut failed = 0;
    let mut turn = 0u32;
    loop {
        // Every third piece, the head is somewhere else for a moment.
        turn += 1;
        let moved = turn.is_multiple_of(3);
        if moved {
            conn.execute("UPDATE account SET commit_cid = x'01'", [])
                .unwrap();
        }
        let before = (out.len(), export.report());
        let result = store.export_next(&mut export, &mut out, 700);
        if moved {
            assert!(matches!(result, Err(Error::Changed)), "{result:?}");
            assert_eq!((out.len(), export.report()), before);
            failed += 1;
            conn.execute(
                "UPDATE account SET commit_cid = ?1",
                [repo.commit_cid.as_bytes().as_slice()],
            )
            .unwrap();
            continue;
        }
        if !result.unwrap() {
            break;
        }
    }
    assert!(failed > 3);
    assert_eq!(out, whole);
}

/// An export taken a piece at a time is the same file, whatever the size of
/// the pieces.
#[test]
fn an_export_in_pieces_is_the_same_export() {
    let dir = TempDir::new("pieces");
    let repo = Repo::build(DID, 1500, 3);
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    import(&mut store, &repo.car()).unwrap();
    let whole = export(&store, DID);
    check_export(&whole);
    let blocks = repo.blocks().len();
    for target in [0, 1, 37, 500, 4096, 65_536, usize::MAX] {
        let (out, pieces) = in_pieces(&store, DID, None, target);
        assert_eq!(out, whole, "pieces of {target}");
        match target {
            // One block at a time, the header going with the commit, and a
            // last call to find there is no more.
            0 | 1 => assert!(
                pieces >= blocks && pieces <= blocks + 3,
                "{pieces} for {blocks}"
            ),
            usize::MAX => assert_eq!(pieces, 1),
            _ => {}
        }
    }
}

#[test]
fn an_export_since_a_revision_holds_only_what_is_newer() {
    let dir = TempDir::new("since");
    let repo = Repo::build(DID, 300, 4);
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    import(&mut store, &repo.car()).unwrap();
    let whole = export(&store, DID);
    let rev = repo.commit.rev;
    let before = Tid::from_parts(rev.timestamp_micros() - 1, 0).unwrap();
    let after = Tid::next(Some(rev), 0, 0).unwrap();
    let last = Tid::parse("bzzzzzzzzzzzz").unwrap_or(after);

    assert_eq!(in_pieces(&store, DID, Some(before), 4096).0, whole);
    // From its own revision on there is nothing new: the commit alone.
    for since in [rev, after, last] {
        let (out, _) = in_pieces(&store, DID, Some(since), 4096);
        let reader = CarReader::new(&out).unwrap();
        assert_eq!(reader.roots(), &[repo.commit_cid]);
        let blocks: Vec<_> = reader.map(|b| b.unwrap()).collect();
        assert_eq!(blocks.len(), 1, "since {since}");
        assert_eq!(blocks[0].0, repo.commit_cid);
    }
}

/// Pieces taken either side of a change that the store did not make itself
/// would not fit together, so the export stops. Past the store's own writes
/// it goes on: see `goes_on.rs`.
#[test]
fn an_export_stops_if_the_repo_changes_from_outside() {
    let dir = TempDir::new("changed");
    let repo = Repo::build(DID, 300, 5);
    let path = dir.file("a.db");
    let mut store = Store::open(&path).unwrap();
    import(&mut store, &repo.car()).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let mut export = store.export_start(&account, None);
    let mut out = Vec::new();
    assert!(store.export_next(&mut export, &mut out, 2000).unwrap());
    let so_far = out.clone();

    // Stand in for another process: another commit becomes the account's head.
    let other = Repo::build(DID, 5, 6);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE account SET commit_cid = ?1",
        [other.commit_cid.as_bytes().as_slice()],
    )
    .unwrap();
    drop(conn);

    let result = store.export_next(&mut export, &mut out, 2000);
    assert!(matches!(result, Err(Error::Changed)), "{result:?}");
    // Nothing was added by the call that failed.
    assert_eq!(out, so_far);
    assert!(!export.is_done());

    // And an account that is gone altogether.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute("DELETE FROM account", []).unwrap();
    drop(conn);
    let result = store.export_next(&mut export, &mut out, 2000);
    assert!(matches!(result, Err(Error::Changed)), "{result:?}");
}

#[test]
fn accounts_come_a_page_at_a_time() {
    let dir = TempDir::new("pages");
    let mut store = Store::open(&dir.file("a.db")).unwrap();
    // Seven DIDs, not in order.
    let dids: Vec<String> = [3, 0, 6, 1, 5, 2, 4]
        .iter()
        .map(|i| format!("did:plc:{}", "abcdefg".repeat(5)[*i..*i + 24].to_owned()))
        .collect();
    let mut sorted = dids.clone();
    sorted.sort();
    for (i, did) in dids.iter().enumerate() {
        import(&mut store, &Repo::build(did, 3, i as u64).car()).unwrap();
    }
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = store.accounts_page(after.as_deref(), 3).unwrap();
        if page.is_empty() {
            break;
        }
        assert!(page.len() <= 3);
        for account in &page {
            assert_eq!(store.account(&account.did).unwrap().as_ref(), Some(account));
        }
        after = page.last().map(|a| a.did.clone());
        seen.extend(page.into_iter().map(|a| a.did));
    }
    assert_eq!(seen, sorted);
    assert_eq!(store.accounts_page(None, 0).unwrap(), vec![]);
    assert_eq!(store.accounts_page(None, usize::MAX).unwrap().len(), 7);
}
