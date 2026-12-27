//! Accounts that take no writes for a while: for what, until when, and that every way to
//! write is shut.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[path = "common/did.rs"]
mod did;
mod old_versions;
mod space_support;

use did::{HOUR, NOW, World, away, name_key, way_in, way_out};
use solarpds_space::Policy;
use solarpds_store::space::SpaceError;
use solarpds_store::{
    By, Error, ImportError, Keys, NoWrites, PowerState, RUN_MICROS, RecordWrite, Why, WriteError,
};
use space_support::{PERSONAL, put, record, space};

/// A policy for a space of one's own.
fn personal() -> Policy {
    Policy::read(&solarpds_drisl::from_json(PERSONAL.as_bytes()).unwrap()).unwrap()
}

/// Why no writes are taken.
fn why(world: &World, now: u64) -> Option<NoWrites> {
    world.store.no_writes(&world.did, now).unwrap()
}

/// Tries every way to change what an account has, and gives how many were refused for being
/// still. The ways that go through are written.
fn refused(world: &World) -> usize {
    let account = world.account();
    let own = format!("at:space/{}/com.example.room/own", world.did);
    let far = space_support::uri(space_support::FAR, "far");
    let note = record("com.example.note", "a note", &[]);
    let policy = personal();
    let is_still = |why: &Error| matches!(why, Error::NoWrites(_));
    let in_space = |done: Result<(), SpaceError>| match done {
        Ok(()) => false,
        Err(SpaceError::Write(WriteError::Store(why)) | SpaceError::Store(why)) => is_still(&why),
        Err(other) => panic!("{other:?}"),
    };
    let plain = |done: Result<(), Error>| match done {
        Ok(()) => false,
        Err(why) if is_still(&why) => true,
        Err(other) => panic!("{other:?}"),
    };
    let store = &world.store;
    let post = match world.post() {
        Ok(()) => false,
        Err(WriteError::Store(why)) if is_still(&why) => true,
        Err(other) => panic!("{other:?}"),
    };
    let changed = store.change_preferences(&account, |_| Ok::<_, Error>(vec![0x80]));
    let writes = [put("com.example.note/one", &note)];
    let written = store.space_write(&account, space(&far), &writes, NOW);
    let cleared = store.space_clear(&account, space(&far), &|_| true, NOW);
    let made = store.space_create(&account, space(&own), &policy, NOW);
    let mut done = vec![
        post,
        plain(store.set_preferences(&account, b"\x80")),
        plain(changed),
        in_space(written.map(|_| ())),
        in_space(cleared.map(|_| ())),
        in_space(made.map(|_| ())),
    ];
    if let Some(hosted) = store.hosted_space(space(&own)).unwrap() {
        let updated = store.space_update(&hosted, &policy, NOW);
        done.push(in_space(updated.map(|_| ())));
        done.push(in_space(store.space_delete(&hosted, NOW)));
    }
    done.into_iter().filter(|refused| *refused).count()
}

/// A program from before these rows takes writes for an account that is still. It knows
/// the schema up to version 15, and opens no store that a newer program had open: the
/// version goes up although no table changed.
#[test]
fn a_program_from_before_still_accounts_does_not_open_the_store() {
    let mut world = World::new("still-old");
    let version = |world: &World| -> i64 {
        rusqlite::Connection::open(world.path())
            .unwrap()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap()
    };
    old_versions::back_to(&rusqlite::Connection::open(world.path()).unwrap(), 15);
    assert_eq!(version(&world), 15);
    world.reopen();
    assert!(version(&world) > 15);
    world.post().unwrap();
}

/// Every reason, and every way to write, with nothing told to relays and all still read.
#[test]
fn a_still_account_takes_no_change_of_any_kind() {
    type Hold = fn(&World);
    let reasons: [(Why, Hold); 4] = [
        (Why::Door, |world| {
            let pass = world.open(&way_out());
            assert_eq!(refused(world), 0, "nobody has signed in yet");
            world.store.enter_door(&world.did, &pass, NOW).unwrap();
        }),
        (Why::MoveOut, |world| {
            world
                .store
                .hold_writes(&world.did, &[1; 16], false, NOW)
                .unwrap();
        }),
        (Why::NewKeys, |world| {
            let next = world.store.next_keys_or_new(&world.did).unwrap();
            let new = world.signed(&world.ours, |state| {
                name_key(state, &next.signing.public());
            });
            world.keep(&new, By::PlcChange).unwrap();
        }),
        (Why::Elsewhere, |world| {
            let mut ledger = world.ledger.clone();
            ledger.take_good(&world.did, &world.next(&world.owner, away));
            let seen = did::see(&world.did, &ledger.log(&world.did));
            let before = world.before();
            world
                .store
                .looked(&before, &seen, Some("gone"), NOW)
                .unwrap();
        }),
    ];
    for (n, (reason, hold)) in reasons.into_iter().enumerate() {
        let mut world = World::new(&format!("still-{n}"));
        assert_eq!(refused(&world), 0);
        hold(&world);
        world.reopen();
        assert_eq!(why(&world, NOW).unwrap().why, reason);
        let (events, head) = (world.events(), world.account());
        assert_eq!(refused(&world), 8, "{reason:?}");
        assert_eq!(world.events(), events);
        assert_eq!(world.account(), head);
        assert!(world.is_active());
        // Another account here goes on.
        let other = Keys::draw().unwrap();
        let did = space_support::BOB;
        world
            .store
            .create_account(did, &other.signing, NOW)
            .unwrap();
        let bob = world.store.account(did).unwrap().unwrap();
        world.store.set_preferences(&bob, b"\x80").unwrap();
    }
}

/// The two that change or delete a space that is there.
#[test]
fn a_still_account_leaves_its_spaces_as_they_are() {
    let world = World::new("still-hosted");
    let own = format!("at:space/{}/com.example.room/own", world.did);
    let policy = personal();
    let account = world.account();
    world
        .store
        .space_create(&account, space(&own), &policy, NOW)
        .unwrap();
    let hosted = world.store.hosted_space(space(&own)).unwrap().unwrap();
    let run = [1; 16];
    world
        .store
        .hold_writes(&world.did, &run, false, NOW)
        .unwrap();
    let is_still = |done: Result<(), SpaceError>| {
        let said = format!("{done:?}");
        assert!(said.contains("NoWrites"), "{said}");
    };
    let updated = world.store.space_update(&hosted, &policy, NOW);
    is_still(updated.map(|_| ()));
    is_still(world.store.space_delete(&hosted, NOW));
    world.store.let_writes(&world.did, &run).unwrap();
    world.store.space_update(&hosted, &policy, NOW).unwrap();
    world.store.space_delete(&hosted, NOW).unwrap();
}

/// Each reason goes with what it was for, and leaves the others.
#[test]
fn reasons_come_and_go_one_by_one() {
    let mut world = World::new("still-places");
    let run = [1; 16];
    let hold = |world: &World, again, now| world.store.hold_writes(&world.did, &run, again, now);
    hold(&world, false, NOW).unwrap();
    let pass = world.open(&way_out());
    world
        .store
        .enter_door(&world.did, &pass, NOW)
        .unwrap()
        .unwrap();
    let look = |world: &World| {
        let before = world.before();
        world
            .store
            .looked(&before, &world.seen(), None, NOW)
            .unwrap();
    };
    let theirs = world.next(&world.ours, away);
    world.take(&theirs);
    look(&world);
    let elsewhere = NoWrites {
        why: Why::Elsewhere,
        until: None,
    };
    assert_eq!(why(&world, NOW), Some(elsewhere));
    // Another look, after the owner has it back, takes that one away and no other.
    let back = {
        let log = world.ledger.log(&world.did);
        let was = solarpds_repo::plc::check_log(&world.did, &log[..1]);
        did::follow(&log[..1], &world.owner, &was.unwrap().unwrap())
    };
    world.take(&back);
    look(&world);
    let door = NoWrites {
        why: Why::Door,
        until: Some(NOW + 24 * HOUR),
    };
    assert_eq!(why(&world, NOW), Some(door));
    // The run's hour is shorter than the door's day.
    assert!(matches!(hold(&world, true, NOW), Err(Error::DoorOpen)));
    assert_eq!(why(&world, NOW + 24 * HOUR), None);
    world.store.clear_doors(NOW + 24 * HOUR).unwrap();
    // By a clock that was set back, the run still holds.
    let run = NoWrites {
        why: Why::MoveOut,
        until: Some(NOW + RUN_MICROS),
    };
    assert_eq!(why(&world, NOW), Some(run));
    world.store.close_door(&world.before(), false).unwrap();
    assert_eq!(why(&world, NOW), None);
    let left: i64 = rusqlite::Connection::open(world.path())
        .unwrap()
        .query_row(
            "SELECT count(*) FROM secret WHERE name LIKE 'still:%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 0, "nothing is left of a row without a reason");
}

/// A program that was stopped shuts nobody out for longer than its hour.
#[test]
fn a_run_holds_writes_back_for_an_hour_at_a_time() {
    let world = World::new("still-run");
    let hold = |run: u8, again, now| world.store.hold_writes(&world.did, &[run; 16], again, now);
    hold(1, false, NOW).unwrap();
    assert!(why(&world, NOW + RUN_MICROS - 1).is_some());
    assert_eq!(why(&world, NOW + RUN_MICROS), None);
    hold(1, true, NOW + 5).unwrap();
    assert_eq!(why(&world, NOW).unwrap().until, Some(NOW + 5 + RUN_MICROS));
    // Another begins: the first is over.
    hold(2, false, NOW).unwrap();
    assert!(matches!(hold(1, true, NOW), Err(Error::Changed)));
    world.store.let_writes(&world.did, &[1; 16]).unwrap();
    assert!(why(&world, NOW).is_some(), "it was not the first one's");
    world.store.let_writes(&world.did, &[2; 16]).unwrap();
    assert_eq!(why(&world, NOW), None);
    assert!(matches!(hold(2, true, NOW), Err(Error::Changed)));
    let nobody = world
        .store
        .hold_writes("did:web:a.example", &[1; 16], false, NOW);
    assert!(matches!(nobody, Err(Error::NoSuchAccount)));
    world
        .store
        .set_power(PowerState::Asleep, None, NOW)
        .unwrap();
    assert!(matches!(hold(3, false, NOW), Err(Error::WritesClosed)));
}

/// Nor for a year, if the clock was a year ahead when it began, and has been put right.
#[test]
fn what_was_held_back_while_the_clock_was_ahead_is_not_held_back_for_as_long() {
    let ahead = NOW + 365 * 24 * HOUR;
    let world = World::new("still-ahead-run");
    world
        .store
        .hold_writes(&world.did, &[1; 16], false, ahead)
        .unwrap();
    assert!(why(&world, ahead).is_some());
    assert_eq!(why(&world, NOW), None);
    world.post().unwrap();

    let world = World::new("still-ahead-door");
    let (before, seen) = (world.before(), world.seen());
    let (_, pass) = world
        .store
        .open_door(&before, &seen, &way_out(), None, false, ahead)
        .unwrap();
    let entered = world.store.enter_door(&world.did, &pass.unwrap(), ahead);
    assert!(entered.unwrap().is_some());
    assert!(why(&world, ahead).is_some());
    assert_eq!(why(&world, NOW), None);
    world.post().unwrap();
}

/// To bring a repo back to the present signs a commit and takes a revision back, which is
/// as much a change as a write.
#[test]
fn a_still_account_is_not_brought_back_from_the_future() {
    let ahead = NOW + 365 * 24 * HOUR;
    let record = common::record_bytes("from next year");
    let write = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "a",
        record: &record,
    };
    let is_refused = |world: &World, why: Why| match world.store.bring_back(&world.did, NOW) {
        Err(WriteError::Store(Error::NoWrites(no))) => assert_eq!(no.why, why),
        other => panic!("{other:?}"),
    };
    // One that is being copied.
    let world = World::new("still-back-run");
    world
        .store
        .write(&world.did, std::slice::from_ref(&write), ahead)
        .unwrap();
    let run = [1; 16];
    world
        .store
        .hold_writes(&world.did, &run, false, ahead)
        .unwrap();
    let head = world.account();
    is_refused(&world, Why::MoveOut);
    assert_eq!(world.account(), head);
    world.store.let_writes(&world.did, &run).unwrap();
    assert!(world.store.bring_back(&world.did, NOW).unwrap().is_some());

    // One whose DID may name another key by now.
    let world = World::new("still-back-keys");
    world.store.write(&world.did, &[write], ahead).unwrap();
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let new = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    world.keep(&new, By::PlcChange).unwrap();
    is_refused(&world, Why::NewKeys);
}

/// An account whose identity is elsewhere takes writes again once it is activated here, or
/// is told to be inactive and has nothing to refuse.
#[test]
fn where_the_identity_is_matters_only_while_the_account_is_active() {
    let mut world = World::new("still-status");
    let theirs = world.next(&world.ours, away);
    world.take(&theirs);
    let look = |world: &World| {
        let before = world.before();
        world
            .store
            .looked(&before, &world.seen(), None, NOW)
            .unwrap();
    };
    look(&world);
    assert!(why(&world, NOW).is_some());
    world.store.deactivate(&world.did, NOW).unwrap();
    assert_eq!(why(&world, NOW), None);
    look(&world);
    assert_eq!(why(&world, NOW), None);
    // Nor is it activated here as long as this store knows better.
    let active = world.store.activate(&world.did, NOW);
    assert!(matches!(active, Err(Error::OtherKey)));
    assert!(!world.is_active());
}

/// The owner of a `did:web` wrote another document by mistake, and then the right one. Of
/// two documents nobody can say which is older, so the one that was read last counts,
/// whoever read it.
#[test]
fn an_active_account_takes_writes_again_when_its_document_names_it() {
    let away_and = |name: &str| {
        let world = World::new(name);
        let document = solarpds_drisl::Value::decode(&world.seen().document).unwrap();
        let right = solarpds_store::Seen::of_document(&document, None, None).unwrap();
        let mut state = world.state();
        name_key(&mut state, &did::a_key(9).public());
        let document = solarpds_repo::plc::document(&world.did, &state);
        let wrong = solarpds_store::Seen::of_document(&document, None, None).unwrap();
        let before = world.before();
        world.store.looked(&before, &wrong, None, NOW).unwrap();
        assert_eq!(why(&world, NOW).unwrap().why, Why::Elsewhere);
        (world, right, wrong)
    };
    let (world, right, wrong) = away_and("still-activate");
    let before = world.before();
    let taken = world.store.take_up(&before, &wrong, NOW);
    assert!(matches!(taken, Err(Error::OtherKey)));
    let events = world.events();
    world.store.take_up(&before, &right, NOW).unwrap();
    assert_eq!(why(&world, NOW), None);
    assert_eq!(world.events(), events);
    // Without asking, this store knows no better than what it read last.
    let (world, right, _) = away_and("still-activate-unasked");
    let active = world.store.activate(&world.did, NOW);
    assert!(matches!(active, Err(Error::OtherKey)));
    assert_eq!(why(&world, NOW).unwrap().why, Why::Elsewhere);
    // Whoever gives the document has read it.
    world
        .store
        .activate_as(&world.did, None, &right.document, NOW)
        .unwrap();
    assert_eq!(why(&world, NOW), None);

    // The same of one that has a chain.
    let mut world = World::new("still-activate-known");
    let theirs = world.next(&world.ours, away);
    world.take(&theirs);
    let before = world.before();
    world
        .store
        .looked(&before, &world.seen(), None, NOW)
        .unwrap();
    let active = world.store.activate(&world.did, NOW);
    assert!(matches!(active, Err(Error::OtherKey)));
    assert_eq!(why(&world, NOW).unwrap().why, Why::Elsewhere);
}

/// The owner of a `did:web` changes its key by hand: a key here, another document at its host,
/// and `solarpds identity` with that document. Whoever gives it has just read it.
#[test]
fn an_account_takes_writes_once_its_document_is_given_that_names_its_new_key() {
    let world = World::new("still-by-hand");
    let document = solarpds_drisl::Value::decode(&world.seen().document).unwrap();
    let right = solarpds_store::Seen::of_document(&document, None, None).unwrap();
    let before = world.before();
    world.store.looked(&before, &right, None, NOW).unwrap();
    world.post().unwrap();
    let new = did::a_key(77);
    world.store.set_signing_key(&world.did, &new).unwrap();
    assert_eq!(why(&world, NOW).unwrap().why, Why::Elsewhere);
    let mut state = world.state();
    name_key(&mut state, &new.public());
    let mut bytes = Vec::new();
    assert!(solarpds_repo::plc::document(&world.did, &state).encode(&mut bytes));
    world
        .store
        .set_identity(&world.did, None, &bytes, NOW)
        .unwrap();
    assert_eq!(why(&world, NOW), None);
    world.post().unwrap();
}

/// A look was slow, and has the document of a `did:web` from before the last change. Somebody
/// else has read the new one meanwhile, so it is asked anew.
#[test]
fn a_document_that_was_read_late_does_not_take_the_place_of_a_newer_one() {
    let world = World::new("still-late-document");
    let document = |state: &solarpds_repo::plc::State| {
        let document = solarpds_repo::plc::document(&world.did, state);
        solarpds_store::Seen::of_document(&document, None, None).unwrap()
    };
    let here = document(&world.state());
    let mut state = world.state();
    name_key(&mut state, &did::a_key(9).public());
    let gone = document(&state);
    for (newer, older) in [(&here, &gone), (&gone, &here)] {
        let slow = world.before();
        let before = world.before();
        world.store.looked(&before, newer, None, NOW).unwrap();
        let late = world.store.looked(&slow, older, None, NOW);
        assert!(matches!(late, Err(Error::Moved)), "{late:?}");
        // Nor is it noted by the way.
        world.store.heard(&world.did, older).unwrap();
        assert_eq!(why(&world, NOW).is_some(), std::ptr::eq(newer, &gone));
    }
}

/// That the identity is elsewhere is asked of what is known, and not only written down by a
/// look: whatever reads the DID shuts the account, or opens it.
#[test]
fn whoever_hears_that_the_identity_is_elsewhere_shuts_the_account() {
    let mut world = World::new("still-heard");
    let was = world.seen();
    let theirs = world.next(&world.ours, away);
    world.take(&theirs);
    let (before, seen) = (world.before(), world.seen());
    let settled = world.store.settle(&before, &seen, false, NOW).unwrap();
    assert_eq!(settled, solarpds_store::Settled::Nothing);
    assert_eq!(why(&world, NOW).unwrap().why, Why::Elsewhere);
    // An answer from before opens nothing.
    let late = world.store.looked(&before, &was, None, NOW);
    assert!(matches!(late, Err(Error::Behind)));
    assert!(why(&world, NOW).is_some());
}

/// A copy that was imported to be read has no key here, and there is nothing to refuse.
#[test]
fn a_copy_without_a_key_is_not_shut_by_a_look() {
    let mut world = World::elsewhere("still-copy");
    let repo = common::Repo::build(&world.did, 3, 1);
    world
        .store
        .import_repo(&mut repo.car().as_slice(), &Default::default())
        .unwrap();
    let before = world.before();
    world
        .store
        .looked(&before, &world.seen(), None, NOW)
        .unwrap();
    assert_eq!(why(&world, NOW), None);
}

/// A copy of an account that was imported before is not replaced while somebody copies it
/// from here, or signs for it.
#[test]
fn no_repo_takes_the_place_of_one_that_is_being_copied() {
    let mut world = World::new("still-import");
    world.store.deactivate(&world.did, NOW).unwrap();
    let pass = world.open(&way_out());
    world
        .store
        .enter_door(&world.did, &pass, NOW)
        .unwrap()
        .unwrap();
    let repo = common::Repo::build(&world.did, 3, 1);
    let head = world.account().commit;
    let options = solarpds_store::ImportOptions {
        deactivated: true,
        ..Default::default()
    };
    let taken = world
        .store
        .replace_repo(&mut repo.car().as_slice(), &options);
    assert!(matches!(taken, Err(ImportError::Store(Error::NoWrites(_)))));
    assert_eq!(world.account().commit, head);
    world.store.close_door(&world.before(), false).unwrap();
    world.open(&way_in());
    world
        .store
        .replace_repo(&mut repo.car().as_slice(), &options)
        .unwrap();
    assert_eq!(world.account().commit, repo.commit_cid);
}

/// What is told to an app says nothing of the other server, or of how.
#[test]
fn what_is_said_of_it_is_for_anybody() {
    for why in [
        Why::Door,
        Why::MoveOut,
        Why::NewKeys,
        Why::Leaving,
        Why::Elsewhere,
    ] {
        let said = Error::NoWrites(NoWrites { why, until: None }).to_string();
        assert!(said.starts_with("this account"), "{said}");
        assert!(!said.contains("solarpds"), "{said}");
    }
}

/// One writes while another takes hold: whoever is first is done before the other begins.
#[test]
fn a_write_comes_before_the_hold_or_not_at_all() {
    let world = World::new("still-two");
    let writer = world.another();
    let did = &world.did;
    let written = std::thread::scope(|scope| {
        let writing = scope.spawn(move || {
            let mut written = 0;
            for n in 0..200 {
                let bytes = common::record_bytes(&format!("post {n}"));
                let write = solarpds_store::RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: &format!("k{n}"),
                    record: &bytes,
                };
                let began = std::time::Instant::now();
                match writer.write(did, &[write], NOW) {
                    Ok(_) => written += 1,
                    Err(WriteError::Store(Error::NoWrites(_))) => {}
                    Err(other) => panic!("{other:?}"),
                }
                // SQLite does not queue those who wait for its lock, so one who takes it
                // again at once keeps the other out, for longer than it waits where a write
                // is slow.
                std::thread::sleep(began.elapsed());
            }
            written
        });
        std::thread::sleep(std::time::Duration::from_millis(20));
        world.store.hold_writes(did, &[1; 16], false, NOW).unwrap();
        let head = world.account();
        let written = writing.join().unwrap();
        assert_eq!(world.account(), head, "nothing came after the hold");
        written
    });
    let found = world
        .store
        .list_records(
            &world.account(),
            "app.bsky.feed.post",
            None,
            false,
            500,
            |_, _, _| true,
        )
        .unwrap();
    assert_eq!(found, written);
}
