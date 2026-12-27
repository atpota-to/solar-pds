//! A repo that was written to while the clock was ahead: no relay takes what is written
//! from then on, until it is brought back to the present, and then nobody misses anything.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_drisl::{Decoder, Encoder, Value};
use solarpds_repo::{Commit, Curve, SigningKey};
use solarpds_store::{ImportOptions, PowerState, RecordWrite, Store, WriteError};
use solarpds_syntax::Tid;

const DID: &str = "did:plc:nnnnnnnnnnnnnnnnnnnnnnnn";
const NOW: u64 = 1_800_000_000_000_000;
const MINUTE: u64 = 60 * 1_000_000;
const YEARS: u64 = 5 * 365 * 24 * 60 * MINUTE;

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x4e; 32]).unwrap()
}

fn made(dir: &TempDir) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), NOW).unwrap();
    store
}

/// Creates a record of this name, or deletes it.
fn write(store: &Store, rkey: &str, is_there: bool, now: u64) -> Tid {
    let mut record = Vec::new();
    Encoder::new(&mut record).map(1).text("$type").text("a.b.c");
    let collection = "a.b.c";
    let write = if is_there {
        RecordWrite::Create {
            collection,
            rkey,
            record: &record,
        }
    } else {
        RecordWrite::Delete { collection, rkey }
    };
    store.write(DID, &[write], now).unwrap().rev
}

/// Every block there is of the repo since this revision, or of the whole.
fn exported(store: &Store, since: Option<Tid>) -> Vec<u8> {
    let account = store.account(DID).unwrap().unwrap();
    let mut export = store.export_start(&account, since);
    let mut out = Vec::new();
    while !export.is_done() {
        store.export_next(&mut export, &mut out, 1 << 20).unwrap();
    }
    out
}

/// What the events after this one are, with the revisions they have.
fn events(store: &Store, after: i64) -> Vec<(String, Option<String>)> {
    let events = store.events_after(after, 100).unwrap();
    let told = events.iter().map(|(_, frame)| {
        let mut head = Decoder::new(frame);
        head.skip().unwrap();
        let (head, body) = frame.split_at(head.position());
        let text = |bytes: &[u8], name: &str| match Value::decode(bytes).unwrap().get(name) {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        };
        (text(head, "t").unwrap(), text(body, "rev"))
    });
    told.collect()
}

#[test]
fn it_is_brought_back_and_goes_on_from_there() {
    let dir = TempDir::new("ahead");
    let store = made(&dir);
    let honest = write(&store, "one", true, NOW + MINUTE);
    // Relays bear five minutes.
    let near = write(&store, "near", true, NOW + 7 * MINUTE);
    for (rkey, is_there) in [("two", true), ("three", true), ("one", false)] {
        write(&store, rkey, is_there, NOW + YEARS);
    }
    let now = NOW + 3 * MINUTE;
    // This is what is wrong: right again, the clock does not help.
    let far = write(&store, "four", true, now);
    assert!(far.timestamp_micros() >= NOW + YEARS, "{far}");
    assert_eq!(
        store.repos_ahead(now).unwrap(),
        [(DID.to_owned(), far.timestamp_micros())]
    );
    let before = store.newest_event().unwrap();
    let whole = exported(&store, None);

    let (had, rev) = store.bring_back(DID, now).unwrap().unwrap();
    assert_eq!(had, far);
    // After all that a relay has taken, and no more ahead than it bears.
    assert!(honest < near && near < rev, "{near} {rev}");
    assert!(rev.timestamp_micros() < now + 5 * MINUTE, "{rev}");
    assert_eq!(store.repos_ahead(now).unwrap(), []);
    // The events of before are as they were, and one more says what there is.
    let told = events(&store, before);
    assert_eq!(told, [("#sync".to_owned(), Some(rev.to_string()))]);

    // The commit is signed, and the repo whole and with the same records.
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(account.rev, rev);
    let (_, frame) = store.events_after(before, 1).unwrap().remove(0);
    let commit = store.commit_bytes(&account).unwrap();
    let is_in = frame.windows(commit.len()).any(|part| part == commit);
    assert!(is_in, "the event does not have the commit");
    let commit = Commit::decode(&commit).unwrap();
    assert!(commit.verify(&key().public()).is_ok());
    assert_eq!(commit.data, account.data);
    let elsewhere = TempDir::new("ahead-elsewhere");
    let mut there = Store::open(&elsewhere.file("s.db")).unwrap();
    let options = ImportOptions {
        latest_rev_micros: Some(now + 5 * MINUTE),
        ..ImportOptions::default()
    };
    assert!(there.import_repo(&mut whole.as_slice(), &options).is_err());
    let now_whole = exported(&store, None);
    let report = there
        .import_repo(&mut now_whole.as_slice(), &options)
        .unwrap();
    assert_eq!(report.records, 4);

    // Whoever stands at what was last taken is given all that came since.
    let since = exported(&store, Some(near));
    for rkey in ["two", "three", "four"] {
        let record = store.record(&account, "a.b.c", rkey).unwrap().unwrap();
        let cid = record.cid.as_bytes();
        assert!(since.windows(cid.len()).any(|part| part == cid), "{rkey}");
    }
    // And whoever stands at the new one is given nothing but the commit.
    assert!(exported(&store, Some(rev)).len() < 400);

    // What is written next is after that, by the clock.
    let next = write(&store, "five", true, now + 5 * MINUTE);
    assert_eq!(next.timestamp_micros(), now + 5 * MINUTE);
    assert_eq!(store.bring_back(DID, now + 5 * MINUTE).unwrap(), None);
}

#[test]
fn nothing_is_changed_that_need_not_or_may_not_be() {
    let dir = TempDir::new("ahead-not");
    let store = made(&dir);
    assert!(matches!(
        store.bring_back("did:plc:mmmmmmmmmmmmmmmmmmmmmmmm", NOW),
        Err(WriteError::NoSuchAccount)
    ));
    // Not one that is as it should be, nor one that is ahead by what relays bear.
    write(&store, "one", true, NOW + 4 * MINUTE);
    let stands = store.account(DID).unwrap().unwrap().rev;
    assert_eq!(store.bring_back(DID, NOW).unwrap(), None);
    assert_eq!(store.account(DID).unwrap().unwrap().rev, stands);

    let far = write(&store, "two", true, NOW + YEARS);
    // Writes are closed.
    store.set_power(PowerState::WindingDown, None, NOW).unwrap();
    assert!(matches!(
        store.bring_back(DID, NOW),
        Err(WriteError::Store(solarpds_store::Error::WritesClosed))
    ));
    store.set_power(PowerState::Awake, None, NOW).unwrap();
    assert_eq!(store.account(DID).unwrap().unwrap().rev, far);

    // One that is not active is told of when it is again.
    store.deactivate(DID, NOW).unwrap();
    let before = store.newest_event().unwrap();
    let (_, rev) = store.bring_back(DID, NOW).unwrap().unwrap();
    assert_eq!(events(&store, before), []);
    store.activate(DID, NOW).unwrap();
    let told = events(&store, before);
    assert_eq!(
        told.last(),
        Some(&("#sync".to_owned(), Some(rev.to_string())))
    );
}
