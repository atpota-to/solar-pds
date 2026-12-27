//! Chains of operations: which of two answers of the directory is the later one, and that a
//! store never goes back to the earlier.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[path = "common/did.rs"]
mod did;

use did::{HERE, NOW, World, a_key, away, did_key, follow, see};
use solarpds_drisl::{Key, Map, Value};
use solarpds_repo::SigningKey;
use solarpds_repo::plc::{self, PlcError, State};
use solarpds_store::{Error, Order, PowerState, Seen, Signed, Store};
use solarpds_testkit::Rng;
use solarpds_testkit::plc::Ledger;
use std::time::Duration;

/// Any two answers that the strict directory ever gave for a DID, over random histories in
/// which keys of any rank undo what came before.
#[test]
fn which_of_two_answers_is_the_later_is_told_without_a_clock() {
    let keys: Vec<SigningKey> = (1..=5).map(a_key).collect();
    let mut rng = Rng::new(5);
    let some = |rng: &mut Rng| -> Vec<usize> {
        let mut left: Vec<usize> = (0..keys.len()).collect();
        let many = 1 + rng.index(keys.len());
        (0..many)
            .map(|_| left.remove(rng.index(left.len())))
            .collect()
    };
    let (mut pairs, mut parted) = (0, 0);
    for _ in 0..60 {
        let mut ledger = Ledger::default();
        let ranks = some(&mut rng);
        let rotation = |ranks: &[usize]| ranks.iter().map(|n| did_key(&keys[*n])).collect();
        let state = State::new(rotation(&ranks), &a_key(9).public(), "a.example", HERE);
        let first = plc::sign(&state.operation(None), &keys[ranks[0]]).unwrap();
        let did = plc::did_for_genesis(&first).unwrap();
        ledger.take_good(&did, &first);
        let mut past = vec![see(&did, &ledger.log(&did)).chain];
        for n in 0..10 {
            let log = ledger.log(&did);
            // After one of the last three.
            let after = log.len() - 1 - rng.index(log.len().min(3));
            let was = plc::check_log(&did, &log[..=after]).unwrap().unwrap();
            let by = &was.rotation_keys[rng.index(was.rotation_keys.len())];
            let by = keys.iter().find(|key| did_key(key) == *by).unwrap();
            let mut state = was.clone();
            state.also_known_as = vec![format!("at://n{n}.example")];
            if rng.below(10) >= 6 {
                state.rotation_keys = rotation(&some(&mut rng));
            }
            if ledger
                .take(&did, &follow(&log[..=after], by, &state))
                .is_ok()
            {
                past.push(see(&did, &ledger.log(&did)).chain);
            }
            if rng.below(10) == 0 {
                ledger.go_on(Duration::from_secs(73 * 60 * 60));
            }
        }
        for (a, one) in past.iter().enumerate() {
            for (b, other) in past.iter().enumerate() {
                let wanted = match a.cmp(&b) {
                    std::cmp::Ordering::Less => Order::Older,
                    std::cmp::Ordering::Equal => Order::Same,
                    std::cmp::Ordering::Greater => Order::Newer,
                };
                assert_eq!(one.order(other), wanted, "{one:?}\n{other:?}");
                pairs += 1;
                let same = one.links().iter().zip(other.links());
                parted += usize::from(same.into_iter().any(|(a, b)| a.cid != b.cid));
            }
        }
    }
    assert!(
        pairs > 1000 && parted > 100,
        "{pairs} pairs, {parted} apart"
    );
}

/// The first form of a first operation names a recovery key and a signing key, which are
/// its rotation keys in that order.
#[test]
fn a_chain_that_begins_in_the_oldest_form_is_read() {
    let (recovery, signing) = (a_key(1), a_key(2));
    let text = |text: String| Value::Text(text);
    let fields = [
        ("type", text("create".into())),
        ("signingKey", text(did_key(&signing))),
        ("recoveryKey", text(did_key(&recovery))),
        ("handle", text("old.example".into())),
        ("service", text(HERE.into())),
        ("prev", Value::Null),
    ];
    let fields = fields.map(|(name, value)| (Key(name.into()), value));
    let first = Value::Map(Map::from_entries(fields.to_vec()).unwrap());
    let first = plc::sign(&first, &signing).unwrap();
    let did = plc::did_for_genesis(&first).unwrap();
    let mut ledger = Ledger::default();
    ledger.begin_as_in_the_first_days(&did, &first);
    let (seen, state) = Seen::checked(&did, &ledger.log(&did)).unwrap();
    let state = state.unwrap();
    assert_eq!(seen.chain.links()[0].place, 1);
    assert_eq!(seen.chain.rotation_keys(), state.rotation_keys);
    let next = follow(&ledger.log(&did), &recovery, &state);
    ledger.take_good(&did, &next);
    let after = see(&did, &ledger.log(&did));
    assert_eq!(after.chain.links()[1].place, 0);
    assert_eq!(after.chain.order(&seen.chain), Order::Newer);
    assert_eq!(after.handle.as_deref(), Some("old.example"));
}

#[test]
fn what_was_read_says_what_the_store_keeps_of_it() {
    let world = World::new("chain-seen");
    let (seen, state) = Seen::checked(&world.did, &world.ledger.log(&world.did)).unwrap();
    let state = state.unwrap();
    assert_eq!(seen.chain.server(), Some(HERE));
    assert_eq!(seen.chain.signing_key(), state.signing_key());
    assert_eq!(seen.handle.as_deref(), Some(did::HANDLE));
    let document = Value::decode(&seen.document).unwrap();
    assert_eq!(document, plc::document(&world.did, &state));
    // What no DID was read of says the same in its own way.
    let same = Seen::of_document(&document, Some(HERE), Some("Me.Example.ORG")).unwrap();
    assert_eq!(same.chain.signing_key(), state.signing_key());
    assert_eq!(same.chain.server(), Some(HERE));
    assert!(same.chain.links().is_empty());
    assert_eq!((same.handle, same.document), (seen.handle, seen.document));
    let odd = Seen::of_document(&document, None, Some("not a handle")).unwrap();
    assert_eq!(odd.handle, None);
}

/// One that was ended has no server and no keys, and what came before the end is still
/// older.
#[test]
fn an_ended_did_is_read_as_one() {
    let mut world = World::new("chain-ended");
    let before = world.seen();
    let end = plc::tombstone(&before.chain.links()[0].cid);
    world.take(&plc::sign(&end, &world.owner).unwrap());
    let seen = world.seen();
    assert_eq!(seen.chain.server(), None);
    assert_eq!(seen.chain.signing_key(), None);
    assert!(seen.chain.rotation_keys().is_empty());
    assert!(seen.document.is_empty());
    assert_eq!(seen.chain.order(&before.chain), Order::Newer);
}

#[test]
fn an_operation_is_held_against_the_one_that_it_follows() {
    let mut world = World::new("chain-signed");
    let (owner, ours) = (world.owner.clone(), world.ours.clone());
    let log = world.ledger.log(&world.did);
    let by_ours = world.signed(&ours, away);
    assert_eq!(
        (by_ours.place(), *by_ours.prev()),
        (1, world.seen().chain.links()[0].cid)
    );
    assert_eq!(world.signed(&owner, away).place(), 0);
    // A key that is not in the list, and one that follows nothing that is there.
    let strange = world.next(&a_key(7), away);
    assert_eq!(Signed::checked(&log, &strange), Err(PlcError::Signature));
    let op = world.next(&ours, away);
    assert_eq!(Signed::checked(&[], &op), Err(PlcError::Misordered));
    // An end is no operation that anybody here sends.
    let end = plc::tombstone(by_ours.prev());
    let end = plc::sign(&end, &ours).unwrap();
    assert!(Signed::checked(&log, &end).is_err());
    // It can follow one that others follow.
    world.take(&op);
    let undoing = follow(&log, &owner, &world.state());
    let undoing = Signed::checked(&world.ledger.log(&world.did), &undoing).unwrap();
    assert_eq!(undoing.prev(), by_ours.prev());
}

/// The directory would refuse it, or worse, take it and let nobody sign the next one.
#[test]
fn an_operation_that_nobody_should_send_is_none() {
    let world = World::new("chain-shape");
    let log = world.ledger.log(&world.did);
    let with = |change: &dyn Fn(&mut State)| {
        let op = world.next(&world.owner, |state| change(state));
        Signed::checked(&log, &op).map(|_| ())
    };
    let key = |n: u8| did_key(&a_key(n));
    let rotation = |keys: Vec<String>| with(&move |state| state.rotation_keys = keys.clone());
    rotation(vec![key(1)]).unwrap();
    rotation((1..=5).map(key).collect()).unwrap();
    let is_malformed = |done| assert!(matches!(done, Err(PlcError::Malformed(_))), "{done:?}");
    is_malformed(rotation(Vec::new()));
    is_malformed(rotation((1..=6).map(key).collect()));
    is_malformed(rotation(vec![key(1), key(2), key(1)]));
    is_malformed(rotation(vec![key(1), "did:key:zNobody".into()]));
    // An Ed25519 key, which the directory has never taken.
    let other = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
    is_malformed(rotation(vec![key(1), other.into()]));
    let long = |bytes: usize| {
        with(&move |state| state.also_known_as = vec![format!("at://{}", "a".repeat(bytes))])
    };
    long(3000).unwrap();
    is_malformed(long(4000));
    // One that says that it is something else, and has all the fields of an operation too:
    // a directory that looks at no more than it needs could end the DID by it.
    for kind in ["plc_tombstone", "create", "nonsense"] {
        let op = did::of_kind(kind, &log, &world.owner, &world.state());
        is_malformed(Signed::checked(&log, &op).map(|_| ()));
    }
}

/// An answer that is late is worth nothing, whatever it is for, and one that is newer is
/// known from then on, also after the store is opened again.
#[test]
fn a_store_never_goes_back_to_an_older_answer() {
    let mut world = World::new("chain-known");
    let late = world.seen();
    assert_eq!(world.store.known(&world.did).unwrap().chain, None);
    let by = world.ours.clone();
    let change = world.next(&by, |state| {
        state.also_known_as.push("at://b.example".into())
    });
    world.take(&change);
    let seen = world.seen();
    let look = |world: &World, seen: &Seen| {
        let before = world.before();
        world.store.looked(&before, seen, Some("a line"), NOW)
    };
    look(&world, &seen).unwrap();
    world.reopen();
    let known = world.store.known(&world.did).unwrap();
    assert_eq!(known.chain.as_ref(), Some(&seen.chain));
    assert_eq!(known.looked, Some(NOW));
    assert_eq!(known.found.as_deref(), Some("a line"));
    assert!(matches!(look(&world, &late), Err(Error::Behind)));
    assert!(matches!(world.settle_by(&late, false), Err(Error::Behind)));
    let before = world.before();
    let taken_up = world.store.take_up(&before, &late, NOW);
    assert!(matches!(taken_up, Err(Error::Behind)));
    assert_eq!(world.store.known(&world.did).unwrap(), known);
    // The owner undoes the change: that is newer, though it is no longer.
    let undoing = follow(&world.ledger.log(&world.did)[..1], &world.owner, &{
        let mut state = world.state();
        state.also_known_as.pop();
        state
    });
    world.take(&undoing);
    look(&world, &world.seen()).unwrap();
    assert!(matches!(look(&world, &seen), Err(Error::Behind)));
    // The same answer again is no older one.
    look(&world, &world.seen()).unwrap();
}

/// A look is kept while writes are closed: a store that wakes looks before it opens them.
#[test]
fn a_look_is_noted_while_writes_are_closed() {
    let world = World::new("chain-asleep");
    world
        .store
        .set_power(PowerState::Waking, None, NOW)
        .unwrap();
    let before = world.before();
    world
        .store
        .looked(&before, &world.seen(), None, NOW)
        .unwrap();
    assert!(world.store.known(&world.did).unwrap().chain.is_some());
}

/// What a look found was of the operations that it saw. Whoever reads the DID after it has
/// changed again finds out anew.
#[test]
fn what_a_look_found_goes_once_the_did_has_changed_again() {
    let mut world = World::new("chain-found");
    let look = |world: &World| {
        let (before, seen) = (world.before(), world.seen());
        world.store.looked(&before, &seen, Some("a line"), NOW)
    };
    look(&world).unwrap();
    let found = |world: &World| world.store.known(&world.did).unwrap().found;
    let read = |world: &World| {
        let taken = world.store.take_up(&world.before(), &world.seen(), NOW);
        taken.unwrap();
    };
    read(&world);
    assert_eq!(found(&world).as_deref(), Some("a line"));
    let next = world.next(&world.owner, |state| {
        state.also_known_as = vec!["at://b.example".into()];
    });
    world.take(&next);
    read(&world);
    assert_eq!(found(&world), None);
}

/// Another version of the program may keep more in a row than this one knows of.
#[test]
fn a_field_that_is_not_known_is_kept() {
    let world = World::new("chain-unknown");
    let beside = rusqlite::Connection::open(world.path()).unwrap();
    let name = format!("known:{}", world.did);
    let row = |beside: &rusqlite::Connection| -> Value {
        let bytes: Vec<u8> = beside
            .query_row("SELECT value FROM secret WHERE name = ?1", [&name], |row| {
                row.get(0)
            })
            .unwrap();
        Value::decode(&bytes).unwrap()
    };
    let before = world.before();
    world
        .store
        .looked(&before, &world.seen(), None, NOW)
        .unwrap();
    let Value::Map(mut map) = row(&beside) else {
        panic!("no map");
    };
    map.insert(Key("of-tomorrow".into()), Value::Int(7));
    let mut bytes = Vec::new();
    assert!(Value::Map(map).encode(&mut bytes));
    beside
        .execute(
            "UPDATE secret SET value = ?2 WHERE name = ?1",
            (&name, &bytes),
        )
        .unwrap();
    let known = world.store.known(&world.did).unwrap();
    assert_eq!(known.looked, Some(NOW));
    let before = world.before();
    world
        .store
        .looked(&before, &world.seen(), Some("more"), NOW + 1)
        .unwrap();
    assert_eq!(row(&beside).get("of-tomorrow"), Some(&Value::Int(7)));
    assert_eq!(world.store.known(&world.did).unwrap().looked, Some(NOW + 1));
}

/// The import writes down which commit it keeps, both the first time and when a repo takes
/// the place of another.
#[test]
fn an_import_leaves_word_of_the_commit_that_it_kept() {
    let dir = common::TempDir::new("chain-import");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    let options = solarpds_store::ImportOptions {
        deactivated: true,
        ..Default::default()
    };
    for seed in [1, 2] {
        let repo = common::Repo::build(DID, 5, seed);
        store
            .replace_repo(&mut repo.car().as_slice(), &options)
            .unwrap();
        let known = store.known(DID).unwrap();
        assert_eq!(known.import, Some(repo.commit_cid));
        assert_eq!(known.chain, None);
    }
    // One that is refused leaves none.
    let repo = common::Repo::build(DID, 5, 3);
    let cut = &repo.car()[..200];
    assert!(store.replace_repo(&mut &cut[..], &options).is_err());
    let kept = store.account(DID).unwrap().unwrap().commit;
    assert_eq!(store.known(DID).unwrap().import, Some(kept));
}
