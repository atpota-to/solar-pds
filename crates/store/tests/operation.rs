//! Keeping an operation before it is sent: what is kept, what it does to the account, and
//! everything that it is refused for.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[path = "common/did.rs"]
mod did;

use did::{
    HERE, HOUR, NOW, PLC, THERE, World, a_key, away, come_here, did_key, follow, name_key, way_in,
    way_out,
};
use solarpds_drisl::Value;
use solarpds_repo::plc;
use solarpds_store::{
    Before, By, Copied, Error, Here, Maker, NoWrites, PowerState, RUN_MICROS, Settled, Signed,
    Store, Then, Why, WriteError, preferences_digest,
};

/// A change of the handle.
fn renamed(world: &World, handle: &str) -> Signed {
    world.signed(&world.ours, |state| {
        state.also_known_as = vec![format!("at://{handle}")];
    })
}

/// What a run of `move-out` has copied, with writes held back for it.
fn copied(world: &World, run: u8) -> Copied {
    let run = [run; 16];
    world
        .store
        .hold_writes(&world.did, &run, false, NOW)
        .unwrap();
    Copied {
        run,
        commit: world.account().commit,
        preferences: None,
    }
}

/// An account that has come here and waits for its DID to name it.
fn arriving(name: &str) -> World {
    let world = World::elsewhere(name);
    let before = world.before();
    world
        .store
        .account_arrives(&before, &world.seen(), NOW)
        .unwrap();
    world
}

/// The operation that brings it here, as its old server signs it.
fn arrival(world: &World, handle: &str) -> Signed {
    let (signing, ours) = (world.before().signing.unwrap(), world.ours.clone());
    world.signed(&a_key(40), |state| {
        come_here(state, &signing, &ours);
        state.also_known_as = vec![format!("at://{handle}")];
    })
}

#[test]
fn every_maker_has_its_name_and_what_follows() {
    let all = [
        (By::LetIn, "let-in", Then::Arrive),
        (By::LetOut(""), "let-out", Then::Leave),
        (By::MoveIn, "move-in", Then::Arrive),
        (By::PlcChange, "plc change", Then::Change),
        (By::SpacesOn, "spaces on", Then::Change),
        (By::Recover, "recover", Then::Arrive),
    ];
    for (by, name, then) in all {
        assert_eq!((by.maker().name(), by.maker().then()), (name, then));
    }
    assert_eq!(Maker::MoveOut.name(), "move-out");
    assert_eq!(Maker::MoveOut.then(), Then::Leave);
}

/// What is kept is there for the next process, whole, and the account goes on.
#[test]
fn a_change_is_kept_before_it_is_sent() {
    let mut world = World::new("keep-change");
    let events = world.events();
    let new = renamed(&world, "b.example");
    let kept = world.keep(&new, By::PlcChange).unwrap();
    world.reopen();
    let there = world.before().operation.unwrap();
    assert_eq!(there, kept);
    assert_eq!(there.signed, new);
    assert_eq!(
        (there.maker, there.directory.as_str()),
        (Maker::PlcChange, PLC)
    );
    assert_eq!((there.door, there.new_key.as_deref()), (None, None));
    assert_eq!(there.followed, world.seen().chain);
    assert!(there.was_active && !there.is_handed_out());
    assert_eq!(
        world.store.operations().unwrap(),
        [(world.did.clone(), Some(kept))]
    );
    // It says nothing to anybody yet.
    assert_eq!(world.events(), events);
    assert!(world.is_active());
    world.post().unwrap();
    // Newest known is what it followed, and not what is kept: nobody has shown that yet.
    let known = world.store.known(&world.did).unwrap().chain;
    assert_eq!(known, Some(world.seen().chain));
}

#[test]
fn a_leave_and_an_arrival_make_the_account_inactive_and_say_so() {
    let world = World::new("keep-leave");
    let events = world.events();
    let run = copied(&world, 1);
    let new = world.signed(&world.ours, away);
    let kept = world.keep(&new, By::MoveOut(&run)).unwrap();
    assert!(kept.was_active);
    assert!(!world.is_active());
    assert_eq!(world.events(), events + 1);
    assert!(matches!(world.post(), Err(WriteError::Deactivated)));
    // The run holds nothing back any more: the operation does.
    let no = world.store.no_writes(&world.did, NOW).unwrap();
    let leaving = NoWrites {
        why: Why::Leaving,
        until: None,
    };
    assert_eq!(no, Some(leaving));

    // Somebody took the DID while the account is active here, and the owner takes it back.
    let mut world = World::new("keep-recover");
    let theirs = world.next(&world.ours, away);
    world.take(&theirs);
    let kept = recover(&world).unwrap();
    assert!(kept.was_active);
    assert!(!world.is_active());
}

/// Undoes with the owner's key whatever came after the first operation.
fn recover(world: &World) -> Result<Box<solarpds_store::Operation>, Error> {
    let keys = world.store.next_keys_or_new(&world.did).unwrap();
    let log = world.ledger.log(&world.did);
    let mut state = world.state();
    come_here(&mut state, &keys.signing.public(), &world.ours);
    let op = follow(&log[..1], &world.owner, &state);
    world.keep(&world.check(&op), By::Recover)
}

/// Whatever is acted on, all has to be as it was when the directory was asked.
#[test]
fn nothing_is_kept_if_anything_changed_since_the_directory_was_asked() {
    type Change = fn(&World);
    let changes: [(&str, Change); 6] = [
        ("a row came", |world| {
            world
                .keep(&renamed(world, "c.example"), By::PlcChange)
                .unwrap();
        }),
        ("a door was opened", |world| {
            world.open(&way_out());
        }),
        ("another key", |world| {
            world.store.set_signing_key(&world.did, &a_key(77)).unwrap();
        }),
        ("another status", |world| {
            world.store.deactivate(&world.did, NOW).unwrap();
        }),
        ("the row went", |_| {}),
        ("the door was closed and another opened", |_| {}),
    ];
    for (n, (what, change)) in changes.into_iter().enumerate() {
        let world = World::new(&format!("keep-moved-{n}"));
        let new = renamed(&world, "b.example");
        if n == 4 {
            world.keep(&new, By::PlcChange).unwrap();
        }
        if n == 5 {
            world.open(&way_out());
        }
        let before = world.before();
        if n >= 4 {
            world.store.close_door(&before, true).unwrap();
        }
        if n == 5 {
            world.open(&way_out());
        }
        change(&world);
        let there = world.before();
        let seen = world.seen();
        let store = &world.store;
        let is_moved = |done: Result<(), Error>| {
            assert!(matches!(done, Err(Error::Moved)), "{what}: {done:?}");
        };
        let kept = store.keep(&before, &seen, &new, By::PlcChange, PLC, NOW);
        is_moved(kept.map(|_| ()));
        is_moved(store.settle(&before, &seen, false, NOW).map(|_| ()));
        is_moved(store.not_taken(&before, &seen, NOW).map(|_| ()));
        is_moved(store.take_up(&before, &seen, NOW).map(|_| ()));
        is_moved(store.left(&before, &seen, NOW).map(|_| ()));
        is_moved(store.looked(&before, &seen, None, NOW));
        is_moved(store.close_door(&before, false));
        let opened = store.open_door(&before, &seen, &way_in(), None, false, NOW);
        is_moved(opened.map(|_| ()));
        match store.account_arrives(&before, &seen, NOW) {
            Err(WriteError::Store(why)) => is_moved(Err(why)),
            other => panic!("{what}: {other:?}"),
        }
        assert_eq!(world.before(), there, "{what}: nothing was done");
        assert_eq!(store.known(&world.did).unwrap().looked, None);
    }
}

#[test]
fn nothing_is_kept_while_writes_are_closed() {
    let world = World::new("keep-closed");
    for state in [
        PowerState::WindingDown,
        PowerState::Asleep,
        PowerState::Waking,
    ] {
        world.store.set_power(state, None, NOW).unwrap();
        let kept = world.keep(&renamed(&world, "b.example"), By::PlcChange);
        assert!(matches!(kept, Err(Error::WritesClosed)), "{state:?}");
        let settled = world.settle_by(&world.seen(), false);
        assert!(matches!(settled, Err(Error::WritesClosed)), "{state:?}");
    }
    assert_eq!(world.before().operation, None);
}

/// Nothing of a key goes into a store that others can read, and no operation either.
#[cfg(unix)]
#[test]
fn nothing_is_kept_in_a_store_that_others_can_read() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("keep-open");
    let new = renamed(&world, "b.example");
    let before = world.before();
    std::fs::set_permissions(world.path(), PermissionsExt::from_mode(0o644)).unwrap();
    let kept = world.keep(&new, By::PlcChange);
    assert!(matches!(kept, Err(Error::NotPrivate(_))));
    let next = world.store.next_keys_or_new(&world.did);
    assert!(matches!(next, Err(Error::NotPrivate(_))));
    let arrived = world
        .store
        .account_arrives(&before, &world.seen(), NOW)
        .map(|_| ());
    assert!(matches!(
        arrived,
        Err(WriteError::Store(Error::NotPrivate(_)))
    ));
}

#[test]
fn only_a_did_with_an_account_here_has_an_operation() {
    let world = World::elsewhere("keep-nobody");
    let new = world.signed(&world.owner, away);
    let kept = world.keep(&new, By::MoveIn);
    assert!(matches!(kept, Err(Error::NoSuchAccount)));
}

/// Only `recover` and `plc change` follow an operation that others follow already.
#[test]
fn an_operation_follows_the_last_one_of_the_chain() {
    let mut world = World::new("keep-follows");
    let first = world.ledger.log(&world.did);
    let change = world.next(&world.ours, |state| {
        state.also_known_as.push("at://b.example".into());
    });
    world.take(&change);
    let undoing = world.check(&follow(&first, &world.owner, &world.state()));
    for by in [By::LetIn, By::MoveIn, By::SpacesOn] {
        let kept = world.keep(&undoing, by);
        assert!(matches!(kept, Err(Error::BadOperation)), "{by:?}");
    }
    // One that follows what is not in the chain that is given.
    let late = did::see(&world.did, &first);
    let ahead = world.signed(&world.owner, |_| {});
    let before = world.before();
    let kept = world
        .store
        .keep(&before, &late, &ahead, By::Recover, PLC, NOW);
    assert!(matches!(kept, Err(Error::BadOperation)));
    world.keep(&undoing, By::PlcChange).unwrap();
    let kept = world.before().operation.unwrap();
    assert!(kept.is_to_undo(&plc::cid(&change).unwrap()));
    assert!(!kept.is_to_undo(kept.signed.prev()) && !kept.is_to_undo(kept.signed.cid()));
}

#[test]
fn recover_follows_whichever_operation_it_is_told() {
    let mut world = World::new("keep-recover-follows");
    let first = world.ledger.log(&world.did);
    world.take(&world.next(&world.ours, |state| {
        state.also_known_as.push("at://b.example".into());
    }));
    let undoing = world.check(&follow(&first, &world.owner, &world.state()));
    world.keep(&undoing, By::Recover).unwrap();
}

/// A DID that names a key that nobody has is lost.
#[test]
fn an_operation_names_only_keys_that_are_here() {
    let world = World::new("keep-key");
    let to = |key: &solarpds_repo::PublicKey| {
        let key = key.clone();
        world.signed(&world.ours, move |state| name_key(state, &key))
    };
    let strange = to(&a_key(9).public());
    for by in [By::PlcChange, By::SpacesOn, By::MoveIn, By::Recover] {
        let kept = world.keep(&strange, by);
        assert!(matches!(kept, Err(Error::OtherKey)), "{by:?}");
    }
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let kept = world.keep(&strange, By::PlcChange);
    assert!(matches!(kept, Err(Error::OtherKey)));
    let kept = world
        .keep(&to(&next.signing.public()), By::PlcChange)
        .unwrap();
    assert_eq!(kept.new_key, Some(did_key(&next.signing)));
    // The keys are still those that wait: nothing has landed.
    let waiting = world.store.next_keys(&world.did).unwrap().unwrap();
    assert_eq!(waiting.kem, next.kem);
    assert_ne!(world.before().signing_key(), kept.new_key);
}

/// While an operation is on its way nothing else is begun for that DID.
#[test]
fn a_second_operation_waits_for_the_first() {
    let world = World::new("keep-second");
    let first = renamed(&world, "b.example");
    world.keep(&first, By::PlcChange).unwrap();
    let is_refused = |done: Result<(), Error>| {
        let refused = matches!(done, Err(Error::OnItsWay(Maker::PlcChange)));
        assert!(refused, "{done:?}");
    };
    let out = world.signed(&world.ours, away);
    let run = Copied {
        run: [1; 16],
        commit: world.account().commit,
        preferences: None,
    };
    is_refused(world.keep(&out, By::MoveOut(&run)).map(|_| ()));
    let other = renamed(&world, "c.example");
    is_refused(world.keep(&other, By::SpacesOn).map(|_| ()));
    is_refused(world.keep(&other, By::MoveIn).map(|_| ()));
    let store = &world.store;
    is_refused(store.hold_writes(&world.did, &[1; 16], false, NOW));
    is_refused(store.set_signing_key(&world.did, &a_key(9)));
    is_refused(store.set_kem_key(&world.account(), &[9; 32]));
    let (before, seen) = (world.before(), world.seen());
    let opened = store.open_door(&before, &seen, &way_out(), None, false, NOW);
    is_refused(opened.map(|_| ()));
    is_refused(store.take_up(&before, &seen, NOW).map(|_| ()));
    is_refused(store.left(&before, &seen, NOW).map(|_| ()));
    is_refused(store.close_door(&before, false));
    // Kept again, the very same one is given as it is.
    let again = world.keep(&first, By::PlcChange).unwrap();
    assert_eq!(Some(again), world.before().operation);

    // Nor is an account activated or its repo replaced.
    let mut world = arriving("keep-second-in");
    world
        .keep(&arrival(&world, "b.example"), By::MoveIn)
        .unwrap();
    let is_on_its_way = |done: Error| matches!(done, Error::OnItsWay(Maker::MoveIn));
    let active = world.store.activate(&world.did, NOW);
    assert!(is_on_its_way(active.unwrap_err()));
    let active = world.store.activate_as(&world.did, None, b"\xa0", NOW);
    assert!(is_on_its_way(active.unwrap_err()));
    let (before, seen) = (world.before(), world.seen());
    match world.store.account_arrives(&before, &seen, NOW) {
        Err(WriteError::Store(why)) => assert!(is_on_its_way(why)),
        other => panic!("{other:?}"),
    }
    let repo = common::Repo::build(&world.did, 3, 1);
    let taken = world
        .store
        .replace_repo(&mut repo.car().as_slice(), &Default::default());
    match taken {
        Err(solarpds_store::ImportError::Store(why)) => assert!(is_on_its_way(why)),
        other => panic!("{other:?}"),
    }
}

/// Whichever of two arrivals lands, the account arrives, as long as both name its keys.
#[test]
fn an_arrival_takes_the_place_of_another() {
    let world = arriving("keep-arrivals");
    world
        .keep(&arrival(&world, "b.example"), By::MoveIn)
        .unwrap();
    let second = arrival(&world, "c.example");
    let kept = world.keep(&second, By::MoveIn).unwrap();
    assert_eq!(kept.signed, second);
    assert_eq!(world.store.operations().unwrap().len(), 1);
    // Another key for spaces: whoever wanted the first one would be left with that.
    let signing = world.before().signing.unwrap();
    let other = world.signed(&a_key(40), |state| {
        come_here(state, &signing, &world.ours);
        *state = state.clone().with_method("atproto_kem", &a_key(3).public());
    });
    let kept = world.keep(&other, By::MoveIn);
    assert!(matches!(kept, Err(Error::OnItsWay(Maker::MoveIn))));
}

/// Another wish of the same command, naming the new key again if there was one.
#[test]
fn a_change_takes_the_place_of_its_own() {
    let world = World::new("keep-wish");
    world
        .keep(&renamed(&world, "b.example"), By::PlcChange)
        .unwrap();
    let second = renamed(&world, "c.example");
    let kept = world.keep(&second, By::PlcChange).unwrap();
    assert_eq!(kept.signed, second);
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let with_key = |handle: &str| {
        world.signed(&world.ours, |state| {
            name_key(state, &next.signing.public());
            state.also_known_as = vec![format!("at://{handle}")];
        })
    };
    world.keep(&with_key("d.example"), By::PlcChange).unwrap();
    let kept = world.keep(&second, By::PlcChange);
    assert!(matches!(kept, Err(Error::OnItsWay(Maker::PlcChange))));
    let kept = world.keep(&with_key("e.example"), By::PlcChange).unwrap();
    assert_eq!(kept.new_key, Some(did_key(&next.signing)));
}

/// The one that was kept first may have been sent, and arrive after the second. If a higher
/// key signed it, it would undo the second then, whose new keys are the only ones left here.
#[test]
fn a_change_does_not_take_the_place_of_one_that_could_undo_it() {
    let mut world = World::new("keep-wish-late");
    let by_owner = |world: &World, handle: &str| {
        world.signed(&world.owner, |state| {
            state.also_known_as = vec![format!("at://{handle}")];
        })
    };
    let first = by_owner(&world, "b.example");
    world.keep(&first, By::PlcChange).unwrap();
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let new_keys = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    let is_refused = |done: Result<Box<solarpds_store::Operation>, Error>| {
        assert!(matches!(done, Err(Error::OnItsWay(Maker::PlcChange))));
    };
    is_refused(world.keep(&new_keys, By::PlcChange));
    // So it would be with the two of them at the directory.
    let mut ledger = world.ledger.clone();
    let decoded = |signed: &Signed| solarpds_drisl::Value::decode(signed.bytes()).unwrap();
    ledger.take_good(&world.did, &decoded(&new_keys));
    ledger.take_good(&world.did, &decoded(&first));
    let state = ledger.state(&world.did).unwrap();
    assert_eq!(state.signing_key(), world.before().signing_key().as_deref());
    // One by the same key cannot be undone by it, and one by a lower key gives way.
    let second = by_owner(&world, "c.example");
    world.keep(&second, By::PlcChange).unwrap();

    // Nor does one that follows something that the first would undo.
    world.take(&world.next(&world.ours, |_| {}));
    is_refused(world.keep(&by_owner(&world, "d.example"), By::PlcChange));
}

/// The owner's key undoes whatever was signed below it, and so nothing below it is in the
/// way. What was signed with it is, unless it follows later.
#[test]
fn recover_takes_the_place_of_what_a_lower_key_signed() {
    let world = World::new("keep-undoes");
    let run = copied(&world, 1);
    let out = world.signed(&world.ours, away);
    world.keep(&out, By::MoveOut(&run)).unwrap();
    // The same key does not undo its own.
    let ours = world.signed(&world.ours, |_| {});
    let kept = world.keep(&ours, By::Recover);
    assert!(matches!(kept, Err(Error::OnItsWay(Maker::MoveOut))));
    let theirs = world.signed(&world.owner, |_| {});
    let kept = world.keep(&theirs, By::Recover).unwrap();
    assert_eq!((kept.maker, kept.was_active), (Maker::Recover, true));

    // One that follows an earlier operation undoes what follows that, whatever is kept.
    let mut world = World::new("keep-undoes-before");
    let first = world.ledger.log(&world.did);
    let change = world.next(&world.ours, |state| {
        state.also_known_as.push("at://b.example".into());
    });
    world.take(&change);
    let kept = world.signed(&world.owner, |state| {
        state.also_known_as.push("at://c.example".into());
    });
    world.keep(&kept, By::PlcChange).unwrap();
    let undoing = world.check(&follow(&first, &world.owner, &world.state()));
    let kept = world.keep(&undoing, By::Recover).unwrap();
    assert_eq!(kept.signed, undoing);
}

/// The door that was open is closed, and nobody is signed in any more: whoever took the DID
/// may have had a password here as well.
#[test]
fn recover_closes_the_door_and_ends_the_sign_ins() {
    let mut world = World::new("keep-recover-door");
    world.open(&way_out());
    let account = world.account();
    world
        .store
        .create_app_password(&account, "one", false, NOW)
        .unwrap();
    let theirs = world.next(&world.ours, away);
    world.take(&theirs);
    recover(&world).unwrap();
    assert_eq!(world.before().door, None);
    assert!(world.store.app_passwords(&account).unwrap().is_empty());
}

#[test]
fn a_tool_brings_an_operation_only_to_an_open_door() {
    let world = arriving("keep-door-in");
    let new = arrival(&world, did::HANDLE);
    let kept = world.keep(&new, By::LetIn);
    assert!(matches!(kept, Err(Error::NoDoor)));
    world.open(&way_in());
    let (before, seen) = (world.before(), world.seen());
    // It is over by itself after a day.
    let late = NOW + 24 * HOUR;
    let kept = world.store.keep(&before, &seen, &new, By::LetIn, PLC, late);
    assert!(matches!(kept, Err(Error::NoDoor)));
    let kept = world.keep(&new, By::LetIn).unwrap();
    assert_eq!(kept.door, before.door.map(|door| door.id));
    assert!(!kept.is_handed_out());

    // A door out is no way in.
    let world = World::new("keep-door-other");
    world.open(&way_out());
    let kept = world.keep(&renamed(&world, "b.example"), By::LetIn);
    assert!(matches!(kept, Err(Error::NoDoor)));
}

/// The code that the owner sent by another way opens one operation, and that one as often as
/// it is asked for.
#[test]
fn an_operation_is_signed_for_a_code_once() {
    let mut world = World::new("keep-code");
    let out = world.signed(&world.ours, away);
    let refused = |world: &World, new: &Signed, code: &str| match world.keep(new, By::LetOut(code))
    {
        Err(Error::WrongCode) => {}
        other => panic!("{code}: {other:?}"),
    };
    let kept = world.keep(&out, By::LetOut("x"));
    assert!(matches!(kept, Err(Error::NoDoor)));
    let pass = world.open(&way_out());
    // No code was made yet, and the pass is none.
    refused(&world, &out, &pass);
    let old = world.store.new_door_code(&world.did, NOW).unwrap();
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    assert_ne!(old, code);
    refused(&world, &out, &old);
    refused(&world, &out, "");
    assert!(world.is_active(), "nothing was done for a wrong code");
    let typed = format!(" {} ", code.to_uppercase());
    let kept = world.keep(&out, By::LetOut(&typed)).unwrap();
    assert!(kept.is_handed_out());
    assert!(!world.is_active());
    assert!(world.before().door.unwrap().code_used);
    world.reopen();
    assert_eq!(world.keep(&out, By::LetOut(&code)).unwrap(), kept);
    let other = world.signed(&world.ours, |state| {
        away(state);
        state.also_known_as.push("at://b.example".into());
    });
    refused(&world, &other, &code);
    // Nor does a new code sign another while this one is out.
    let new = world.store.new_door_code(&world.did, NOW).unwrap();
    refused(&world, &out, &code);
    let second = world.keep(&other, By::LetOut(&new));
    assert!(matches!(second, Err(Error::OnItsWay(Maker::LetOut))));
    assert!(!world.before().door.unwrap().code_used);
    assert_eq!(world.keep(&out, By::LetOut(&new)).unwrap(), kept);
    // It is over with the door.
    let (before, seen) = (world.before(), world.seen());
    let late = NOW + 24 * HOUR;
    let kept = world
        .store
        .keep(&before, &seen, &out, By::LetOut(&new), PLC, late);
    assert!(matches!(kept, Err(Error::NoDoor)));
}

/// What was copied has to be what there is, up to the moment in which nothing more is
/// written.
#[test]
fn move_out_keeps_nothing_if_something_was_written_since_it_copied() {
    let world = World::new("keep-copied");
    let out = world.signed(&world.ours, away);
    let keep = |copied: &Copied, now: u64| {
        let (before, seen) = (world.before(), world.seen());
        let by = By::MoveOut(copied);
        world.store.keep(&before, &seen, &out, by, PLC, now)
    };
    let changed = |copied: &Copied, now: u64| {
        let kept = keep(copied, now);
        assert!(matches!(kept, Err(Error::Changed)), "{kept:?}");
        assert!(world.is_active());
    };
    let never = Copied {
        run: [1; 16],
        commit: world.account().commit,
        preferences: None,
    };
    changed(&never, NOW);
    let first = copied(&world, 1);
    // Another run began since.
    let second = copied(&world, 2);
    changed(&first, NOW);
    let did = &world.did;
    let again = world.store.hold_writes(did, &first.run, true, NOW);
    assert!(matches!(again, Err(Error::Changed)));
    // Its hour is over, and it has not said that it still copies.
    let late = NOW + RUN_MICROS;
    changed(&second, late);
    world
        .store
        .hold_writes(did, &second.run, true, NOW + 10)
        .unwrap();
    // The repo was written to between two holds.
    world.store.let_writes(did, &second.run).unwrap();
    world.post().unwrap();
    let third = copied(&world, 3);
    changed(
        &Copied {
            commit: second.commit,
            ..third
        },
        NOW,
    );
    // So were the preferences.
    world.store.let_writes(did, &third.run).unwrap();
    let list = [Value::Text("a setting".into())];
    let mut bytes = Vec::new();
    assert!(Value::Array(list.to_vec()).encode(&mut bytes));
    let account = world.account();
    world.store.set_preferences(&account, &bytes).unwrap();
    let fourth = copied(&world, 4);
    changed(&fourth, NOW);
    let right = Copied {
        preferences: preferences_digest(&list),
        ..fourth
    };
    keep(&right, NOW + RUN_MICROS - 1).unwrap();
}

/// What a tool reads at an open door must not change under it.
#[test]
fn some_things_are_not_begun_while_a_door_is_open() {
    let world = World::new("keep-door-open");
    let run = copied(&world, 1);
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    world.open(&way_out());
    let out = world.signed(&world.ours, away);
    let kept = world.keep(&out, By::MoveOut(&run));
    assert!(matches!(kept, Err(Error::DoorOpen)));
    let held = world.store.hold_writes(&world.did, &[2; 16], false, NOW);
    assert!(matches!(held, Err(Error::DoorOpen)));
    let new = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    let kept = world.keep(&new, By::PlcChange);
    assert!(matches!(kept, Err(Error::DoorOpen)));
    // One that is over is not in the way.
    let (before, seen) = (world.before(), world.seen());
    let late = NOW + 24 * HOUR;
    world
        .store
        .keep(&before, &seen, &new, By::PlcChange, PLC, late)
        .unwrap();
}

/// Who sends one again says so first, and hears if there is nothing to send.
#[test]
fn an_operation_is_noted_each_time_that_it_is_sent() {
    let world = World::new("keep-again");
    let nothing = world.before();
    assert!(!world.store.send_again(&nothing).unwrap());
    world
        .keep(&renamed(&world, "b.example"), By::PlcChange)
        .unwrap();
    let before = world.before();
    // The number of times is not of what anybody decides by.
    assert!(world.store.send_again(&before).unwrap());
    assert!(world.store.send_again(&before).unwrap());
    let kept = world
        .keep(&renamed(&world, "c.example"), By::PlcChange)
        .unwrap();
    assert!(!world.store.send_again(&before).unwrap());
    assert_eq!(world.before().operation, Some(kept));

    let world = World::new("keep-again-out");
    world.open(&way_out());
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    let out = world.signed(&world.ours, away);
    world.keep(&out, By::LetOut(&code)).unwrap();
    assert!(!world.store.send_again(&world.before()).unwrap());
}

/// Two programs at once: the second has to look again.
#[test]
fn of_two_connections_only_one_keeps_an_operation() {
    let world = World::new("keep-two");
    let others: Vec<Store> = (0..2).map(|_| world.another()).collect();
    let (did, seen) = (world.did.clone(), world.seen());
    let new: Vec<Signed> = (0..2)
        .map(|n| renamed(&world, &format!("n{n}.example")))
        .collect();
    let befores: Vec<Box<Before>> = others
        .iter()
        .map(|store| store.before(&did).unwrap())
        .collect();
    let done: Vec<Result<_, Error>> = std::thread::scope(|scope| {
        let running: Vec<_> = others
            .into_iter()
            .zip(&new)
            .zip(&befores)
            .map(|((store, new), before)| {
                let seen = &seen;
                scope.spawn(move || store.keep(before, seen, new, By::PlcChange, PLC, NOW))
            })
            .collect();
        running.into_iter().map(|one| one.join().unwrap()).collect()
    });
    let kept: Vec<_> = done.iter().filter_map(|done| done.as_ref().ok()).collect();
    assert_eq!(kept.len(), 1);
    let refused = done.iter().filter(|done| matches!(done, Err(Error::Moved)));
    assert_eq!(refused.count(), 1);
    assert_eq!(world.before().operation.as_ref(), Some(kept[0]));
}

/// The state that is given says what there is of an account.
#[test]
fn what_there_is_of_a_did_is_read_at_one_moment() {
    let world = World::elsewhere("keep-before");
    let nobody = world.before();
    assert_eq!((nobody.account, nobody.signing), (Here::No, None));
    let world = World::new("keep-before-here");
    let here = world.before();
    assert_eq!(here.account, Here::Active);
    assert!(here.is_named_by(&world.seen()));
    world.store.deactivate(&world.did, NOW).unwrap();
    let account = world.before().account;
    assert_eq!(account, Here::Inactive("deactivated".into()));
    assert_eq!(world.settle(), Settled::Nothing);
    assert_eq!(world.seen().chain.server(), Some(HERE));
    assert_ne!(HERE, THERE);
}
