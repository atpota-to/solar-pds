//! Keys that are not in use yet, the store's own keys from the newest to the first, and
//! accounts that come in with both of theirs.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[path = "common/did.rs"]
mod did;

use did::{HANDLE, HERE, NOW, PLC, World, a_key, did_key, name_key, way_in};
use solarpds_repo::SigningKey;
use solarpds_repo::plc::{self, State};
use solarpds_store::{
    Begun, By, Error, Here, ImportOptions, Keys, Maker, PowerState, Store, WriteError,
};

/// The first operation of a new DID with these rotation keys, begun here.
fn begun(rotation: Vec<String>, handle: &str) -> Begun {
    let signing = a_key(5);
    let state = State::new(rotation, &signing.public(), handle, HERE);
    let op = plc::sign(&state.operation(None), &a_key(1)).unwrap();
    let mut operation = Vec::new();
    assert!(op.encode(&mut operation));
    Begun {
        did: plc::did_for_genesis(&op).unwrap(),
        handle: handle.into(),
        hostname: "pds.example.com".into(),
        directory: PLC.into(),
        operation,
        signing,
        kem: [9; 32],
    }
}

fn names(keys: &[SigningKey]) -> Vec<String> {
    keys.iter().map(did_key).collect()
}

/// Whoever asks gets the same keys until they are in use, also after a run that was cut
/// short.
#[test]
fn keys_that_wait_are_given_again_and_never_drawn_twice() {
    let mut world = World::new("keys-same");
    assert!(world.store.next_keys(&world.did).unwrap().is_none());
    let first = world.store.next_keys_or_new(&world.did).unwrap();
    world.reopen();
    for again in [
        world.store.next_keys(&world.did).unwrap().unwrap(),
        world.store.next_keys_or_new(&world.did).unwrap(),
    ] {
        assert_eq!(did_key(&again.signing), did_key(&first.signing));
        assert_eq!(again.kem, first.kem);
    }
    let other = world.store.next_keys_or_new("did:web:a.example").unwrap();
    assert_ne!(did_key(&other.signing), did_key(&first.signing));
    assert_eq!(format!("{first:?}"), "Keys");
    // A move to a store that sleeps draws none.
    world
        .store
        .set_power(PowerState::Asleep, None, NOW)
        .unwrap();
    let asleep = world.store.next_keys_or_new("did:web:b.example");
    assert!(matches!(asleep, Err(Error::WritesClosed)));
}

/// Two programs ask at once.
#[test]
fn two_connections_are_given_the_same_keys() {
    let world = World::new("keys-two");
    let stores = [world.another(), world.another()];
    let given: Vec<Keys> = std::thread::scope(|scope| {
        let running: Vec<_> = stores
            .into_iter()
            .map(|store| {
                let did = &world.did;
                scope.spawn(move || store.next_keys_or_new(did).unwrap())
            })
            .collect();
        running.into_iter().map(|one| one.join().unwrap()).collect()
    });
    assert_eq!(did_key(&given[0].signing), did_key(&given[1].signing));
    assert_eq!(given[0].kem, given[1].kem);
}

/// Of a store that somebody has a copy of. What an operation on its way names has to stay, and
/// so has what one may name that does not read.
#[test]
fn keys_that_wait_can_be_let_go_of_for_all_accounts_but_not_what_is_on_its_way() {
    let world = World::new("keys-let-go");
    let (named, odd) = (world.did.as_str(), "did:web:b.example");
    let free = ["did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", "did:web:a.example"];
    for did in [named, odd].iter().chain(&free) {
        world.store.next_keys_or_new(did).unwrap();
    }
    let next = world.store.next_keys(named).unwrap().unwrap();
    let change = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    world.keep(&change, By::PlcChange).unwrap();
    let beside = rusqlite::Connection::open(world.path()).unwrap();
    let row = "INSERT INTO secret (name, value) VALUES ('operation:' || ?1, x'01')";
    beside.execute(row, [odd]).unwrap();
    let waits = |did: &str| world.store.next_keys(did).unwrap().is_some();
    for _ in 0..2 {
        world.store.forget_next_keys().unwrap();
        assert_eq!((waits(named), waits(odd)), (true, true));
        assert_eq!(free.map(waits), [false, false]);
    }
    // One of another kind names none.
    let mut world = World::new("keys-let-go-handle");
    world.store.next_keys_or_new(&world.did).unwrap();
    let change = world.signed(&world.ours, |state| {
        state.also_known_as = vec!["at://b.example".to_owned()];
    });
    world.keep(&change, By::PlcChange).unwrap();
    world.store.forget_next_keys().unwrap();
    assert!(world.store.next_keys(&world.did).unwrap().is_none());
    world.reopen();
    world.store.next_keys_or_new(&world.did).unwrap();
}

/// The newest is first, and none is ever lost.
#[test]
fn the_stores_own_keys_are_kept_from_the_newest_to_the_first() {
    let mut world = World::new("keys-own");
    let mut all = vec![world.store.plc_rotation_key().unwrap()];
    assert_eq!(
        names(&world.store.plc_rotation_keys().unwrap()),
        names(&all)
    );
    for _ in 0..12 {
        let new = world
            .store
            .new_plc_rotation_key(&all[0].public(), NOW)
            .unwrap();
        assert!(!names(&all).contains(&did_key(&new)));
        all.insert(0, new);
        world.reopen();
        assert_eq!(
            did_key(&world.store.plc_rotation_key().unwrap()),
            did_key(&all[0])
        );
        assert_eq!(
            names(&world.store.plc_rotation_keys().unwrap()),
            names(&all)
        );
    }
    // Asked for in the place of one that is no longer the newest, none is made.
    let given = world
        .store
        .new_plc_rotation_key(&all[1].public(), NOW)
        .unwrap();
    assert_eq!(did_key(&given), did_key(&all[0]));
    assert_eq!(world.store.plc_rotation_keys().unwrap().len(), all.len());
}

/// While somebody may be about to give the old one to a DID, no new one is made.
#[test]
fn no_new_key_is_made_while_the_old_one_is_being_given_out() {
    let world = World::elsewhere("keys-own-refused");
    let old = world.store.plc_rotation_key().unwrap();
    let new = |world: &World| world.store.new_plc_rotation_key(&old.public(), NOW);
    let one = begun(vec![did_key(&a_key(1)), did_key(&old)], "one.example.com");
    assert!(world.store.begin_account(&one).unwrap().is_none());
    assert!(matches!(new(&world), Err(Error::Begun(did)) if did == one.did));
    world.store.forget_begun_account(&one.did, false).unwrap();
    world.open(&way_in());
    assert!(matches!(new(&world), Err(Error::DoorOpen)));
    world.store.close_door(&world.before(), false).unwrap();
    world
        .store
        .set_power(PowerState::Asleep, None, NOW)
        .unwrap();
    assert!(matches!(new(&world), Err(Error::WritesClosed)));
    world.store.set_power(PowerState::Awake, None, NOW).unwrap();
    let new = new(&world).unwrap();

    // What was made with the old one in mind is made again.
    let refused = world.store.begin_account(&one);
    assert!(matches!(refused, Err(Error::OldStoreKey)));
    assert!(world.store.begun_accounts().unwrap().is_empty());
    let two = begun(vec![did_key(&a_key(1)), did_key(&new)], "one.example.com");
    assert!(world.store.begin_account(&two).unwrap().is_none());
    // One that names none of the store's at all is not one to begin here either.
    let none = begun(vec![did_key(&a_key(1))], "two.example.com");
    let refused = world.store.begin_account(&none);
    assert!(matches!(refused, Err(Error::OldStoreKey)));
}

/// One makes a new key while another begins an account with the old one: never both.
#[test]
fn a_new_key_and_an_account_with_the_old_one_do_not_both_come() {
    for n in 0..8 {
        let world = World::elsewhere(&format!("keys-own-two-{n}"));
        let old = world.store.plc_rotation_key().unwrap();
        let one = begun(vec![did_key(&old)], "one.example.com");
        let (first, second) = (world.another(), world.another());
        let (made, begun) = std::thread::scope(|scope| {
            let old = &old;
            let made = move || first.new_plc_rotation_key(&old.public(), NOW).is_ok();
            let made = scope.spawn(made);
            let one = &one;
            let begun = scope.spawn(move || second.begin_account(one).is_ok());
            (made.join().unwrap(), begun.join().unwrap())
        });
        assert!(made != begun, "one of the two: {made} {begun}");
    }
}

/// An account comes in inactive, with both keys, and relays are told nothing.
#[test]
fn an_account_arrives_in_silence_with_both_its_keys() {
    let mut world = World::elsewhere("arrives-new");
    let waiting = world.store.next_keys_or_new(&world.did).unwrap();
    let arrive = |world: &World| {
        let before = world.before();
        world.store.account_arrives(&before, &world.seen(), NOW)
    };
    let account = arrive(&world).unwrap();
    assert_eq!(account.did, world.did);
    assert_eq!(world.events(), 0);
    let now = world.before();
    assert_eq!(now.account, Here::Inactive("deactivated".into()));
    // The keys that waited for it, which wait no longer.
    assert_eq!(now.signing_key(), Some(did_key(&waiting.signing)));
    assert_eq!(world.store.kem_key(&account).unwrap(), Some(waiting.kem));
    assert!(world.store.next_keys(&world.did).unwrap().is_none());
    // The app asks again, since it did not hear the answer.
    world.reopen();
    let again = arrive(&world).unwrap();
    assert_eq!(again, account);
    assert_eq!(world.before(), now);
    assert_eq!(world.store.kem_key(&again).unwrap(), Some(waiting.kem));
    assert_eq!(world.events(), 0);
}

#[test]
fn without_keys_that_wait_an_account_arrives_with_new_ones() {
    let world = World::elsewhere("arrives-drawn");
    let before = world.before();
    let account = world
        .store
        .account_arrives(&before, &world.seen(), NOW)
        .unwrap();
    assert!(world.before().signing.is_some());
    assert!(world.store.kem_key(&account).unwrap().is_some());
    assert!(world.store.next_keys(&world.did).unwrap().is_none());
}

/// Whoever could write as it when it was here before cannot do so now that it is back.
#[test]
fn an_account_that_comes_back_has_none_of_its_old_sign_ins() {
    let mut world = World::new("arrives-back");
    let account = world.account();
    let key = world.before().signing_key();
    world
        .store
        .create_app_password(&account, "old", true, NOW)
        .unwrap();
    let refused = {
        let before = world.before();
        world.store.account_arrives(&before, &world.seen(), NOW)
    };
    assert!(matches!(refused, Err(WriteError::AccountExists)));
    assert_eq!(world.store.app_passwords(&account).unwrap().len(), 1);
    world.store.deactivate(&world.did, NOW).unwrap();
    let gone = world.next(&world.ours, did::away);
    world.take(&gone);
    let before = world.before();
    let back = world
        .store
        .account_arrives(&before, &world.seen(), NOW)
        .unwrap();
    assert_eq!(back.commit, account.commit, "what it had is here still");
    assert!(world.store.app_passwords(&back).unwrap().is_empty());
    // It comes back with the key that it had.
    assert_eq!(world.before().signing_key(), key);
}

/// An account that was imported from a file has a repo and no key yet.
#[test]
fn an_account_without_keys_gets_them_when_it_arrives() {
    let mut world = World::elsewhere("arrives-keyless");
    let repo = common::Repo::build(&world.did, 3, 1);
    let options = ImportOptions {
        deactivated: true,
        ..Default::default()
    };
    world
        .store
        .import_repo(&mut repo.car().as_slice(), &options)
        .unwrap();
    assert_eq!(world.before().signing, None);
    let before = world.before();
    let account = world
        .store
        .account_arrives(&before, &world.seen(), NOW)
        .unwrap();
    assert_eq!(account.commit, repo.commit_cid);
    assert!(world.before().signing.is_some());
    assert!(world.store.kem_key(&account).unwrap().is_some());
}

#[test]
fn what_an_arrival_is_refused_for() {
    let world = World::elsewhere("arrives-refused");
    let arrive = |world: &World| {
        let before = world.before();
        let done = world.store.account_arrives(&before, &world.seen(), NOW);
        match done {
            Err(WriteError::Store(why)) => why,
            other => panic!("{other:?}"),
        }
    };
    let ours = world.store.plc_rotation_key().unwrap();
    let begun = Begun {
        did: world.did.clone(),
        ..begun(vec![did_key(&ours)], "one.example.com")
    };
    world.store.begin_account(&begun).unwrap();
    assert!(matches!(arrive(&world), Error::Begun(_)));
    world.store.forget_begun_account(&world.did, false).unwrap();
    world
        .store
        .set_power(PowerState::Asleep, None, NOW)
        .unwrap();
    assert!(matches!(arrive(&world), Error::WritesClosed));
    assert_eq!(world.before().account, Here::No);

    // One that has left and whose leave nobody has settled is not coming back yet.
    let world = World::new("arrives-refused-leaving");
    world.open(&did::way_out());
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    let out = world.signed(&world.ours, did::away);
    world.keep(&out, By::LetOut(&code)).unwrap();
    assert!(matches!(arrive(&world), Error::OnItsWay(Maker::LetOut)));
}

/// All sign-ins of an account end with one call, and another's stay.
#[test]
fn all_sign_ins_of_an_account_end_at_once() {
    let world = World::new("keys-sign-ins");
    let account = world.account();
    let keys = Keys::draw().unwrap();
    let other = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    world
        .store
        .create_account(other, &keys.signing, NOW)
        .unwrap();
    let other = world.store.account(other).unwrap().unwrap();
    for account in [&account, &other] {
        world
            .store
            .create_app_password(account, "one", false, NOW)
            .unwrap();
        world
            .store
            .set_account_password(account, false, NOW)
            .unwrap();
    }
    world.store.end_sign_ins(&account).unwrap();
    assert!(world.store.app_passwords(&account).unwrap().is_empty());
    assert!(!has_password(&world.store, &account));
    assert_eq!(world.store.app_passwords(&other).unwrap().len(), 1);
    assert!(has_password(&world.store, &other));
    assert_eq!(world.account().handle.as_deref(), Some(HANDLE));
}

fn has_password(store: &Store, account: &solarpds_store::Account) -> bool {
    store.account_password_hash(account).unwrap().is_some()
}
