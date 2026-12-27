//! A repo that somebody brings over the network: it takes the place of the one here only if
//! nothing is lost by it. And what is still missing of it after that.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir, record_bytes};
use solarpds_drisl::Cid;
use solarpds_repo::{Curve, PublicKey, SigningKey};
use solarpds_store::{
    Account, DoorId, Error, ImportError, ImportOptions, RecordWrite, Seen, Store, Terms,
};
use solarpds_syntax::Tid;
use std::io::Read;
use std::path::PathBuf;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const NOW: u64 = 1_800_000_000_000_000;
const OPTIONS: ImportOptions<'_> = ImportOptions {
    expect_did: Some(DID),
    key: None,
    keys_before: &[],
    latest_rev_micros: None,
    deactivated: true,
};

/// What the DID says: the server that it names, and the key as a `did:key`, if it names any.
fn seen(server: Option<&str>, key: Option<&str>) -> Seen {
    let method = key.map(|key| {
        let key = key.trim_start_matches("did:key:");
        format!(
            r##"{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}",
                "publicKeyMultibase":"{key}"}}"##
        )
    });
    let methods = method.unwrap_or_default();
    let document = format!(r#"{{"id":"{DID}","verificationMethod":[{methods}]}}"#);
    let document = solarpds_drisl::from_json(document.as_bytes()).unwrap();
    Seen::of_document(&document, server, None).unwrap()
}

/// Opens the door in, or has the one that is open go on, with or without leave to replace
/// what is only here.
fn door(store: &Store, replace_posts: bool) -> DoorId {
    let terms = &Terms {
        to: None,
        handle: None,
        directory: "https://plc.example.com".into(),
        recovery_keys: Vec::new(),
        drop_keys: Vec::new(),
        leave_missing_blobs: false,
        replace_posts,
        most: solarpds_store::DOOR_BYTES,
    };
    let known = store.known(DID).unwrap().chain;
    let known = known.as_ref();
    let seen = seen(
        known.and_then(|chain| chain.server()),
        known.and_then(|chain| chain.signing_key()),
    );
    let before = store.before(DID).unwrap();
    let opened = store.open_door(&before, &seen, terms, None, false, NOW);
    opened.unwrap().0.id
}

fn bring(store: &mut Store, repo: &Repo) -> Result<u64, ImportError> {
    let door = door(store, false);
    let done = store.bring_repo(&mut repo.car().as_slice(), &OPTIONS, &door, NOW);
    done.map(|done| done.records)
}

/// A repo whose last byte is read as somebody closes the door.
struct ClosesAtTheEnd<'a> {
    car: &'a mut dyn Iterator<Item = u8>,
    path: PathBuf,
}

impl Read for ClosesAtTheEnd<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0;
        for (to, from) in out.iter_mut().zip(&mut *self.car) {
            *to = from;
            n += 1;
        }
        if n == 0 {
            let store = Store::open_existing(&self.path).unwrap();
            let before = store.before(DID).unwrap();
            store.close_door(&before, false).unwrap();
        }
        Ok(n)
    }
}

fn account(store: &Store) -> Account {
    store.account(DID).unwrap().unwrap()
}

/// The records of a repo, without some and with some others, signed at this time.
fn changed(repo: &Repo, without: &[&str], with: &[(&str, &str)], micros: u64) -> Repo {
    let mut records = repo.records.clone();
    for path in without {
        records.remove(*path).unwrap();
    }
    for (path, text) in with {
        let bytes = record_bytes(text);
        records.insert((*path).to_owned(), (Cid::of_drisl(&bytes), bytes));
    }
    Repo::from_records(DID, records, Tid::from_parts(micros, 0).unwrap())
}

/// An account that was made at the door, with nothing in it.
fn made(store: &Store) {
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    store.deactivate(DID, NOW).unwrap();
}

/// An account that was here and wrote something, and is not active any more.
fn was_here(store: &mut Store) -> Repo {
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let mut records = std::collections::BTreeMap::new();
    for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
        let record = record_bytes(text);
        let write = RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey: text,
            record: &record,
        };
        store.write(DID, &[write], NOW + n as u64 + 1).unwrap();
        let path = format!("app.bsky.feed.post/{text}");
        records.insert(path, (Cid::of_drisl(&record), record));
    }
    store.deactivate(DID, NOW + 10).unwrap();
    Repo::from_records(DID, records, Tid::from_parts(NOW + 20, 0).unwrap())
}

#[test]
fn a_repo_with_all_that_is_here_and_more_takes_its_place() {
    let dir = TempDir::new("bringing-more");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let here = was_here(&mut store);
    let more = changed(&here, &[], &[("app.bsky.feed.post/four", "four")], NOW + 30);
    assert_eq!(bring(&mut store, &more).unwrap(), 4);
    let now = account(&store);
    assert_eq!(now.commit, more.commit_cid);
    let mut out = Vec::new();
    store.export_repo(DID, &mut out).unwrap();
    let mut parts = solarpds_repo::CarReader::new(&out).unwrap();
    let (cid, bytes) = parts.next().unwrap().unwrap();
    assert_eq!((cid, bytes), (more.commit_cid, &more.commit_bytes[..]));
    assert_eq!(parts.count(), more.nodes.len() + more.records.len());
}

#[test]
fn a_repo_that_would_lose_something_is_refused_and_says_what() {
    let dir = TempDir::new("bringing-less");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let here = was_here(&mut store);
    let before = account(&store);
    let one = "app.bsky.feed.post/one";
    let two = "app.bsky.feed.post/two";
    let less = changed(&here, &[one, two], &[(two, "otherwise")], NOW + 30);
    match bring(&mut store, &less) {
        Err(ImportError::OnlyHere { path, records }) => assert_eq!((&*path, records), (one, 2)),
        other => panic!("{other:?}"),
    }
    assert_eq!(account(&store), before);
    assert_eq!(store.counts_of(&before).unwrap().1, 3);
    // Nothing is left of the try, and it goes once the owner has said so.
    let door = door(&store, true);
    let done = store.bring_repo(&mut less.car().as_slice(), &OPTIONS, &door, NOW);
    assert_eq!(done.unwrap().records, 2);
}

/// Has the store know that the DID names this server.
fn names(store: &Store, server: &str) {
    let before = store.before(DID).unwrap();
    store
        .looked(&before, &seen(Some(server), None), None, NOW)
        .unwrap();
}

/// Whoever comes home has deleted something meanwhile, and wrote nothing here. That is known if
/// all that is here did arrive at the server that the account comes from.
#[test]
fn an_account_that_comes_home_is_not_asked_about_what_was_deleted_where_it_was() {
    let dir = TempDir::new("bringing-home");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let here = was_here(&mut store);
    let less = changed(&here, &["app.bsky.feed.post/one"], &[], NOW + 30);
    let who = account(&store);
    let refused = |store: &mut Store, server: &str| {
        names(store, server);
        let done = bring(store, &less);
        assert!(matches!(
            done,
            Err(ImportError::OnlyHere { records: 1, .. })
        ));
    };
    let there = "https://there.test";
    store.sending_elsewhere(&who, there).unwrap();
    // Whether it arrived is not known yet.
    refused(&mut store, there);
    store.arrived_elsewhere(&who, there).unwrap();
    // Nor is what another server gives what became of it there: that one may be gone, and
    // then what is here is all that there is.
    refused(&mut store, "https://third.test");
    names(&store, "https://There.test/");
    // One that is older than what is here is not either.
    let older = changed(&here, &["app.bsky.feed.post/one"], &[], NOW - 1);
    assert!(bring(&mut store, &older).is_err());

    // What was written here after that is only here.
    let mut other = Store::open(&dir.file("other.db")).unwrap();
    was_here(&mut other);
    let who = account(&other);
    other.sending_elsewhere(&who, there).unwrap();
    other.arrived_elsewhere(&who, there).unwrap();
    other.activate(DID, NOW + 12).unwrap();
    let record = record_bytes("five");
    let write = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "five",
        record: &record,
    };
    other.write(DID, &[write], NOW + 13).unwrap();
    other.deactivate(DID, NOW + 14).unwrap();
    names(&other, there);
    assert!(matches!(
        bring(&mut other, &less),
        Err(ImportError::OnlyHere { records: 2, .. })
    ));

    // It goes, and that is said: it may have been lost there as well.
    let open = door(&store, false);
    let done = store.bring_repo(&mut less.car().as_slice(), &OPTIONS, &open, NOW);
    let done = done.unwrap();
    assert_eq!((done.records, done.gone), (2, 1));
}

/// A copy from while the account was away is put back after it has come home. The DID names this
/// server by then, and not the one that had all that is here.
#[test]
fn a_copy_that_was_put_back_is_not_asked_about_what_was_deleted_where_it_was() {
    let dir = TempDir::new("bringing-copy");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let here = was_here(&mut store);
    let less = changed(&here, &["app.bsky.feed.post/one"], &[], NOW + 30);
    let who = account(&store);
    let ours = store.signing_key_public(&who).unwrap().unwrap();
    let other = SigningKey::from_bytes(Curve::K256, &[8; 32]).unwrap();
    let names = |store: &Store, key: &PublicKey| {
        let seen = seen(Some("https://here.test"), Some(&key.to_did_key()));
        let before = store.before(DID).unwrap();
        store.looked(&before, &seen, None, NOW).unwrap();
    };
    let is_refused = |done| matches!(done, Err(ImportError::OnlyHere { records: 1, .. }));
    names(&store, &ours);
    // It is not known to have been anywhere.
    assert!(is_refused(bring(&mut store, &less)));
    let there = "https://there.test";
    store.sending_elsewhere(&who, there).unwrap();
    store.arrived_elsewhere(&who, there).unwrap();
    // With another key it is another server, wherever that is.
    names(&store, &other.public());
    assert!(is_refused(bring(&mut store, &less)));
    names(&store, &ours);
    assert_eq!(bring(&mut store, &less).unwrap(), 2);
}

/// The door is looked at as the repo is put in its place, and not only before it was read.
#[test]
fn nothing_comes_through_a_door_that_was_closed_meanwhile() {
    let dir = TempDir::new("bringing-closed");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let here = was_here(&mut store);
    let before = account(&store);
    let more = changed(&here, &[], &[("app.bsky.feed.post/four", "four")], NOW + 30);
    let id = door(&store, false);
    let mut car = more.car().into_iter();
    let path = dir.file("s.db");
    let mut closes = ClosesAtTheEnd {
        car: &mut car,
        path,
    };
    let done = store.bring_repo(&mut closes, &OPTIONS, &id, NOW);
    assert!(matches!(done, Err(ImportError::Store(Error::NoDoor))));
    // Nor through another one that was opened since.
    let other = door(&store, false);
    assert_ne!(other, id);
    let done = store.bring_repo(&mut more.car().as_slice(), &OPTIONS, &id, NOW);
    assert!(matches!(done, Err(ImportError::Store(Error::NoDoor))));
    let late = NOW + 8 * 24 * 3_600_000_000;
    let done = store.bring_repo(&mut more.car().as_slice(), &OPTIONS, &other, late);
    assert!(matches!(done, Err(ImportError::Store(Error::NoDoor))));
    assert_eq!(account(&store), before);
    assert_eq!(bring(&mut store, &more).unwrap(), 4);
}

/// What came in through the same door is replaced by what the old server has a day later, with
/// whatever was deleted there. One that is older than what came is not a later one.
#[test]
fn what_an_import_kept_gives_way_to_a_later_one_and_to_no_older_one() {
    let dir = TempDir::new("bringing-again");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let first = Repo::build(DID, 20, 1);
    let micros = first.commit.rev.timestamp_micros();
    // Not without an account to put it in.
    assert!(matches!(
        bring(&mut store, &first),
        Err(ImportError::Store(Error::NoSuchAccount))
    ));
    made(&store);
    assert_eq!(bring(&mut store, &first).unwrap(), 21);
    let gone = "app.bsky.actor.profile/self";
    let second = changed(
        &first,
        &[gone],
        &[("app.bsky.feed.post/new", "new")],
        micros + 1,
    );
    assert_eq!(bring(&mut store, &second).unwrap(), 21);
    assert!(matches!(
        bring(&mut store, &first),
        Err(ImportError::OnlyHere { records: 1, .. })
    ));
    assert_eq!(account(&store).commit, second.commit_cid);
}

/// The account came with a repo that its key here has signed, as from a server that signs nothing
/// anew, was active here and wrote nothing before it went on. What is here is no waiting copy any
/// more: it may be the last one.
#[test]
fn what_an_import_kept_is_not_given_away_once_the_account_was_active() {
    let dir = TempDir::new("bringing-was-active");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &common::key(), NOW).unwrap();
    store.deactivate(DID, NOW).unwrap();
    let first = Repo::build(DID, 20, 1);
    let micros = first.commit.rev.timestamp_micros();
    assert_eq!(bring(&mut store, &first).unwrap(), 21);
    let ours = common::key().public().to_did_key();
    let here = seen(Some("https://here.test"), Some(&ours));
    let before = store.before(DID).unwrap();
    store.looked(&before, &here, None, NOW).unwrap();
    store.activate(DID, micros + 1).unwrap();
    let who = account(&store);
    assert_eq!(who.commit, first.commit_cid);
    store.deactivate(DID, micros + 2).unwrap();
    names(&store, "https://third.test");
    let gone = "app.bsky.actor.profile/self";
    let less = changed(&first, &[gone], &[], micros + 3);
    let done = bring(&mut store, &less);
    assert!(matches!(
        done,
        Err(ImportError::OnlyHere { records: 1, .. })
    ));
    // That a repo was brought is known all the same.
    assert!(store.known(DID).unwrap().import.is_some());
}

#[test]
fn blobs_that_are_missing_are_told_page_by_page_each_with_a_record() {
    let dir = TempDir::new("bringing-blobs");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let blobs: Vec<(Vec<u8>, &str)> = (0..7u8).map(|n| (vec![n; 9], "image/png")).collect();
    // The last one is named by two records.
    let twice = [blobs.clone(), vec![blobs[6].clone()]].concat();
    let repo = Repo::build_with_blobs(DID, 3, 4, &twice);
    made(&store);
    bring(&mut store, &repo).unwrap();
    let account = account(&store);
    store
        .upload_blob(&account, &mut &blobs[2].0[..], "image/png", NOW)
        .unwrap();
    let (mut after, mut all) = (None, Vec::new());
    loop {
        let page = store
            .missing_blobs_after(&account, after.as_ref(), 4)
            .unwrap();
        let Some((last, _)) = page.last() else {
            break;
        };
        assert!(page.len() <= 4);
        after = Some(*last);
        all.extend(page);
    }
    let cids: Vec<Cid> = all.iter().map(|(cid, _)| *cid).collect();
    assert_eq!(cids, store.missing_blobs(&account).unwrap());
    assert_eq!(cids.len(), 6);
    assert_eq!(store.missing_blob_count(&account).unwrap(), 6);
    for (cid, path) in &all {
        let n = blobs
            .iter()
            .position(|(bytes, _)| Cid::of_raw(bytes) == *cid);
        assert_eq!(*path, format!("app.bsky.feed.post/blob{}", n.unwrap()));
    }
}
