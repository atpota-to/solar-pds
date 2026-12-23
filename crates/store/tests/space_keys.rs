//! An account's key for spaces, as it is made for one that had none, and how
//! many have theirs off; and how far word of a repo has come to the host of its
//! space.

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
use solarpds_drisl::Cid;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::space::{Outcome, Owed, SpacesOff, Word};
use solarpds_store::{Error, PowerState, Store, WriteError};
use space_support::{ALICE, BOB, FAR, START, account, lose, show, space, uri};
use space_world::{DAY, SECOND, world};

/// The key an account has stays, whoever comes with another, even while writes
/// are closed. An account that has none gets the one that came first.
#[test]
fn the_first_key_that_is_made_for_an_account_is_the_one_it_keeps() {
    let dir = TempDir::new("space-keys-first");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, false);
    let bob = account(&store, BOB, false);
    // What `account` gives everyone, whether or not a document names it.
    let made = store.kem_key(&bob).unwrap().unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute("DELETE FROM account_key WHERE account = ?1", [alice.id])
        .unwrap();

    store.set_power(PowerState::Asleep, None, START).unwrap();
    assert!(matches!(
        store.kem_key_or(&alice, &[1; 32]),
        Err(Error::WritesClosed)
    ));
    assert_eq!(store.kem_key(&alice).unwrap(), None);
    // Nothing has to be written for one that has a key.
    assert_eq!(store.kem_key_or(&bob, &[1; 32]).unwrap(), made);
    store.set_power(PowerState::Awake, None, START).unwrap();

    for none in [[0; 32], [0xff; 32]] {
        assert!(matches!(
            store.kem_key_or(&alice, &none),
            Err(Error::BadKey)
        ));
        assert_eq!(store.kem_key(&alice).unwrap(), None);
    }

    // Eight programs at once, each with a key of its own, are told of one.
    let start = std::sync::Barrier::new(8);
    let got: Vec<[u8; 32]> = std::thread::scope(|scope| {
        let asking: Vec<_> = (1..=8u8)
            .map(|seed| {
                let (db, start) = (&db, &start);
                scope.spawn(move || {
                    let store = Store::open_existing(db).unwrap();
                    let alice = store.account(ALICE).unwrap().unwrap();
                    start.wait();
                    store.kem_key_or(&alice, &[seed; 32]).unwrap()
                })
            })
            .collect();
        asking.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let kept = store.kem_key(&alice).unwrap().unwrap();
    assert!(got.iter().all(|key| *key == kept), "{got:?}");
    assert_eq!(store.kem_key_or(&alice, &[9; 32]).unwrap(), kept);
    assert_eq!(store.kem_key(&bob).unwrap(), Some(made));
}

/// An account made with a key for spaces has it in the same step, or there is
/// no account.
#[test]
fn an_account_is_made_with_its_key_for_spaces_or_not_at_all() {
    let dir = TempDir::new("space-keys-made");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let signing = SigningKey::from_bytes(Curve::K256, &[3; 32]).unwrap();
    let made = store.create_account_with_kem(ALICE, &signing, &[0; 32], START);
    assert!(
        matches!(made, Err(WriteError::Store(Error::BadKey))),
        "{made:?}"
    );
    assert!(store.account(ALICE).unwrap().is_none());
    store.set_power(PowerState::Asleep, None, START).unwrap();
    assert!(
        store
            .create_account_with_kem(ALICE, &signing, &[5; 32], START)
            .is_err()
    );
    assert!(store.account(ALICE).unwrap().is_none());
    store.set_power(PowerState::Awake, None, START).unwrap();

    store
        .create_account_with_kem(ALICE, &signing, &[5; 32], START)
        .unwrap();
    let alice = store.account(ALICE).unwrap().unwrap();
    assert_eq!(store.kem_key(&alice).unwrap(), Some([5; 32]));
    // It has no document yet that names it.
    assert!(!store.spaces_on(&alice).unwrap());
    // An account that is there keeps what it has.
    assert!(
        store
            .create_account_with_kem(ALICE, &signing, &[6; 32], START)
            .is_err()
    );
    assert_eq!(store.kem_key(&alice).unwrap(), Some([5; 32]));
}

/// The number of accounts whose spaces are off counts each that is active, for
/// whichever reason it is off, and agrees with what each account says.
#[test]
fn the_accounts_whose_spaces_are_off_are_counted() {
    let dir = TempDir::new("space-keys-off");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    assert_eq!(store.spaces_off().unwrap(), SpacesOff::default());
    let count = |active: u64, off: u64, one: Option<&str>| {
        let one = one.map(str::to_owned);
        assert_eq!(store.spaces_off().unwrap(), SpacesOff { active, off, one });
    };
    let alice = account(&store, ALICE, true);
    count(1, 0, None);
    let bob = account(&store, BOB, false);
    count(2, 1, Some(BOB));

    // A key that is another than the document's.
    let held = store.kem_key(&alice).unwrap().unwrap();
    store.set_kem_key(&alice, &[9; 32]).unwrap();
    assert!(!store.spaces_on(&alice).unwrap());
    assert_eq!(store.spaces_off().unwrap().off, 2);
    // None at all, and what is no key.
    let conn = rusqlite::Connection::open(&db).unwrap();
    for sql in [
        "UPDATE account_key SET key = x'00' WHERE account = ?1",
        "DELETE FROM account_key WHERE account = ?1",
    ] {
        assert_eq!(conn.execute(sql, [alice.id]).unwrap(), 1);
        assert_eq!(store.spaces_off().unwrap().off, 2);
    }
    store.set_kem_key(&alice, &held).unwrap();
    count(2, 1, Some(BOB));
    // No document, and one that is none.
    for sql in [
        "UPDATE account SET did_doc = NULL WHERE id = ?1",
        "UPDATE account SET did_doc = x'ff' WHERE id = ?1",
    ] {
        conn.execute(sql, [alice.id]).unwrap();
        assert_eq!(store.spaces_off().unwrap().off, 2);
        assert!(!store.spaces_on(&alice).unwrap());
    }

    // One that is not active is not spoken of.
    store.deactivate(BOB, START).unwrap();
    count(1, 1, Some(ALICE));
    store.deactivate(ALICE, START).unwrap();
    count(0, 0, None);
    drop(bob);
}

/// What is written down of how far word has come, at each step on the way. What
/// a running server only remembers is not in it.
#[test]
fn how_far_word_of_a_repo_has_come_is_told_as_it_is_written_down() {
    let w = world("space-keys-word");
    let far = uri(FAR, "word");
    let word = |who| {
        let head = w.store.space_head(who, space(&far)).unwrap().unwrap();
        w.store.space_word(&head).unwrap()
    };
    let owed = |did: &str| {
        w.owed()
            .into_iter()
            .find(|owed| matches!(owed, Owed::Repo { did: who, .. } if who == did))
            .unwrap()
    };
    let first = w.write(&w.alice, &far, START).rev;
    assert_eq!(word(&w.alice), Word::New);

    let failed = START + SECOND;
    w.store
        .space_outcome(&owed(ALICE), Outcome::Again, failed)
        .unwrap();
    w.store
        .space_outcome(&owed(ALICE), Outcome::Again, failed + SECOND)
        .unwrap();
    assert_eq!(
        word(&w.alice),
        Word::Failing {
            since: failed,
            tries: 2
        }
    );
    w.store
        .space_outcome(&owed(ALICE), Outcome::GivenUp, failed + 8 * DAY)
        .unwrap();
    let Word::GivenUp { tries } = word(&w.alice) else {
        panic!("{:?}", word(&w.alice));
    };
    assert!(tries >= 3, "{tries}");
    // The next write has it tried again, and the first answer is written down.
    let second = w.write(&w.alice, &far, START + 9 * DAY).rev;
    assert_ne!(word(&w.alice), Word::GivenUp { tries });
    w.store
        .space_outcome(&owed(ALICE), Outcome::Told, START + 9 * DAY)
        .unwrap();
    assert_eq!(word(&w.alice), Word::Settled);
    // Later ones are written down with the next write.
    let third = w.write(&w.alice, &far, START + 10 * DAY).rev;
    assert_eq!(word(&w.alice), Word::Under { last: second });
    w.store
        .space_outcome(&owed(ALICE), Outcome::Told, START + 10 * DAY)
        .unwrap();
    assert_eq!(word(&w.alice), Word::Under { last: second });
    w.write(&w.alice, &far, START + 11 * DAY);
    assert_eq!(word(&w.alice), Word::Under { last: third });
    assert!(first < second && second < third);

    // A refusal leaves nothing to say.
    w.write(&w.bob, &far, START);
    w.store
        .space_outcome(&owed(BOB), Outcome::Refused, START)
        .unwrap();
    assert_eq!(word(&w.bob), Word::Settled);
}

/// A blob is needed as long as a record names it, in public or in a space, and
/// by nobody else's.
#[test]
fn a_blob_that_only_a_record_in_a_space_names_is_needed() {
    let w = world("space-keys-needed");
    let far = uri(FAR, "needed");
    let picture = Cid::of_raw(b"picture");
    let needed = |who| w.store.blob_needed(who, &picture).unwrap();
    show(
        &w.store,
        &w.alice,
        &far,
        "com.example.note/a",
        &[b"picture"],
    );
    assert!(needed(&w.alice) && !needed(&w.bob));
    // Whether or not it is here.
    lose(&w.conn, &w.alice, &picture);
    assert!(needed(&w.alice));
    w.store
        .space_clear(&w.alice, space(&far), &|_| true, START + SECOND)
        .unwrap();
    assert!(!needed(&w.alice));
}
