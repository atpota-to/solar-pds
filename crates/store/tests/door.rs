//! Doors that the owner opens for a move: their pass, their code, their end, and what they
//! take in.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[path = "common/did.rs"]
mod did;

use did::{HERE, HOUR, NOW, THERE, World, a_key, away, come_here, way_in, way_out};
use solarpds_repo::SigningKey;
use solarpds_store::{
    Begun, By, DOOR_HOURS, Destination, Door, Error, MAX_DOOR_HOURS, Maker, PowerState, Terms, Why,
};

/// Opens a door as things stand.
fn open(
    world: &World,
    terms: &Terms,
    hours: Option<u32>,
    now: u64,
) -> Result<(Box<Door>, Option<String>), Error> {
    let (before, seen) = (world.before(), world.seen());
    world
        .store
        .open_door(&before, &seen, terms, hours, false, now)
}

#[test]
fn a_door_is_there_for_the_next_process_with_all_that_was_said() {
    let mut world = World::new("door-kept");
    let terms = Terms {
        recovery_keys: vec![did::did_key(&a_key(1)), did::did_key(&a_key(2))],
        drop_keys: vec![did::did_key(&a_key(3))],
        leave_missing_blobs: true,
        replace_posts: true,
        most: 7,
        ..way_out()
    };
    let (door, pass) = open(&world, &terms, None, NOW).unwrap();
    let pass = pass.unwrap();
    assert!(door.is_out() && !door.has_code() && !door.code_used);
    assert_eq!(door.terms, terms);
    assert_eq!(door.end, NOW + u64::from(DOOR_HOURS) * HOUR);
    assert_eq!((door.signed_in, door.active, door.taken), (None, None, 0));
    world.reopen();
    assert_eq!(
        world.store.door(&world.did, NOW).unwrap(),
        Some(door.clone())
    );
    assert_eq!(world.before().door, Some(door.clone()));
    assert_eq!(
        world.store.doors().unwrap(),
        [(world.did.clone(), Some(door))]
    );
    // The pass itself is nowhere in the store.
    let file = std::fs::read(world.path()).unwrap();
    let log = std::fs::read(world.dir.file("s.db-wal")).unwrap_or_default();
    for bytes in [file, log] {
        let found = bytes.windows(pass.len()).any(|at| at == pass.as_bytes());
        assert!(!found);
    }
}

#[test]
fn a_door_opens_with_its_pass_alone() {
    let world = World::new("door-pass");
    let pass = world.open(&way_out());
    let enter = |pass: &str, now| world.store.enter_door(&world.did, pass, now).unwrap();
    // As long as five times five letters, in groups that no app password has.
    assert_eq!(pass.len(), 27, "{pass}");
    let mut other = pass.clone().into_bytes();
    other[0] = if other[0] == b'a' { b'b' } else { b'a' };
    let other = String::from_utf8(other).unwrap();
    for wrong in ["", "no", &other, &pass[1..]] {
        assert!(enter(wrong, NOW).is_none(), "{wrong}");
    }
    let elsewhere = world.store.enter_door("did:web:a.example", &pass, NOW);
    assert!(elsewhere.unwrap().is_none());
    assert_eq!(world.before().door.unwrap().signed_in, None);
    let (door, is_first) = enter(&format!(" {} ", pass.to_uppercase()), NOW).unwrap();
    assert_eq!((door.signed_in, is_first), (Some(NOW), true));
    let (door, is_first) = enter(&pass, NOW + 5).unwrap();
    assert_eq!((door.signed_in, is_first), (Some(NOW), false));
    assert!(enter(&pass, door.end - 1).is_some());
    assert!(enter(&pass, door.end).is_none());
}

/// A clock that was set back opens no door again.
#[test]
fn a_door_is_over_by_the_latest_time_that_the_store_knows() {
    let world = World::new("door-clock");
    let (door, pass) = open(&world, &way_in(), Some(1), NOW).unwrap();
    assert_eq!(door.end, NOW + HOUR);
    let late = NOW + 2 * HOUR;
    let record = common::record_bytes("later");
    let write = solarpds_store::RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "a",
        record: &record,
    };
    world.store.write(&world.did, &[write], late).unwrap();
    assert!(world.store.latest_time(NOW).unwrap() >= late);
    let entered = world.store.enter_door(&world.did, &pass.unwrap(), NOW);
    assert!(entered.unwrap().is_none());
    assert_eq!(world.store.door(&world.did, NOW).unwrap(), None);
}

/// The latest time that is known goes back once a revision from the future is brought back.
/// Without a look at how far away its end is, the door would then be open for a year.
#[test]
fn a_door_from_when_the_clock_was_ahead_is_over_once_that_is_put_right() {
    let world = World::new("door-ahead");
    let ahead = NOW + 365 * 24 * HOUR;
    let record = common::record_bytes("from next year");
    let write = solarpds_store::RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "a",
        record: &record,
    };
    world.store.write(&world.did, &[write], ahead).unwrap();
    let (door, pass) = open(&world, &way_in(), Some(MAX_DOOR_HOURS), ahead).unwrap();
    let pass = pass.unwrap();
    let enter = |now| world.store.enter_door(&world.did, &pass, now).unwrap();
    assert!(enter(ahead).is_some());
    // The store still knows that time, whatever the clock says.
    assert!(enter(NOW).is_some());
    world.store.bring_back(&world.did, NOW).unwrap().unwrap();
    assert!(world.store.latest_time(NOW).unwrap() < NOW + HOUR);
    assert!(!door.is_open(NOW));
    assert!(enter(NOW).is_none());
    assert_eq!(world.store.door(&world.did, NOW).unwrap(), None);
    // Another can be opened, and the one before is cleared.
    let over = world.store.clear_doors(NOW).unwrap();
    assert_eq!(over, std::slice::from_ref(&world.did));
    let (door, _) = open(&world, &way_out(), Some(MAX_DOOR_HOURS), NOW).unwrap();
    assert!(door.is_open(NOW) && door.is_open(door.end - 1) && !door.is_open(door.end));
}

/// The same command on an open door changes what it says and leaves the rest.
#[test]
fn a_door_that_is_open_goes_on_with_other_terms() {
    let world = World::new("door-again");
    let (first, pass) = open(&world, &way_out(), None, NOW).unwrap();
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    world
        .store
        .door_takes(&world.did, &first.id, 10, NOW)
        .unwrap();
    let terms = Terms {
        leave_missing_blobs: true,
        ..way_out()
    };
    let (door, none) = open(&world, &terms, None, NOW + HOUR).unwrap();
    assert_eq!(none, None);
    assert_eq!((door.id, door.end, door.taken), (first.id, first.end, 10));
    assert!(door.has_code() && door.terms.leave_missing_blobs);
    let entered = world.store.enter_door(&world.did, &pass.unwrap(), NOW);
    assert!(entered.unwrap().is_some());

    // Its end is changed if that is said, for writes as well.
    let (door, _) = open(&world, &terms, Some(500), NOW + HOUR).unwrap();
    let most = NOW + HOUR + u64::from(MAX_DOOR_HOURS) * HOUR;
    assert_eq!(door.end, most);
    let no = world.store.no_writes(&world.did, NOW).unwrap().unwrap();
    assert_eq!((no.why, no.until), (Why::Door, Some(most)));

    // A new pass ends the old one, and the code is as it was.
    let (before, seen) = (world.before(), world.seen());
    let (door, pass) = world
        .store
        .open_door(&before, &seen, &terms, None, true, NOW)
        .unwrap();
    assert_eq!(door.id, first.id);
    let out = world.signed(&world.ours, away);
    world.keep(&out, By::LetOut(&code)).unwrap();
    let entered = world.store.enter_door(&world.did, &pass.unwrap(), NOW);
    assert!(entered.unwrap().is_some());
}

#[test]
fn a_door_that_is_open_is_closed_before_one_that_leads_elsewhere() {
    let world = World::new("door-other");
    let first = open(&world, &way_out(), None, NOW).unwrap().0;
    let elsewhere = Terms {
        to: Some(Destination {
            address: "https://third.example.net".into(),
            ..way_out().to.unwrap()
        }),
        ..way_out()
    };
    for terms in [way_in(), elsewhere] {
        let opened = open(&world, &terms, None, NOW);
        assert!(matches!(opened, Err(Error::DoorOpen)));
    }
    // One that is over is not in the way, and nothing of it is left.
    let (door, pass) = open(&world, &way_in(), None, first.end).unwrap();
    assert!(door.id != first.id && pass.is_some() && !door.is_out());
    world.store.close_door(&world.before(), false).unwrap();
    assert_eq!(world.before().door, None);
    // Closing what is not open is no error.
    world.store.close_door(&world.before(), false).unwrap();
}

#[test]
fn what_a_door_is_refused_for() {
    // Nobody leaves who is not here, and anybody may come.
    let world = World::elsewhere("door-refused");
    let opened = open(&world, &way_out(), None, NOW);
    assert!(matches!(opened, Err(Error::NoSuchAccount)));
    world
        .store
        .set_power(PowerState::Asleep, None, NOW)
        .unwrap();
    let opened = open(&world, &way_in(), None, NOW);
    assert!(matches!(opened, Err(Error::WritesClosed)));
    world.store.set_power(PowerState::Awake, None, NOW).unwrap();

    // An account that is begun here is no one's to bring.
    let begun = Begun {
        did: world.did.clone(),
        handle: "me.example.com".into(),
        hostname: "pds.example.com".into(),
        directory: did::PLC.into(),
        operation: vec![0xa0],
        signing: a_key(5),
        kem: [9; 32],
    };
    world.store.begin_account(&begun).unwrap();
    let opened = open(&world, &way_in(), None, NOW);
    assert!(matches!(opened, Err(Error::Begun(_))));
    let forgotten = world.store.forget_begun_account(&world.did, false);
    assert!(forgotten.unwrap());
    open(&world, &way_in(), None, NOW).unwrap();

    let no_door = |done: Result<(), Error>| assert!(matches!(done, Err(Error::NoDoor)));
    // A way in has no code.
    no_door(world.store.new_door_code(&world.did, NOW).map(|_| ()));
}

/// An operation that is on its way is not the business of a new door, unless it was signed
/// at one before it that leads to the same server: then a tool goes on with it.
#[test]
fn a_new_door_is_for_the_operation_that_was_signed_at_the_last() {
    let world = World::new("door-goes-on");
    let first = open(&world, &way_out(), None, NOW).unwrap().0;
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    let out = world.signed(&world.ours, away);
    world.keep(&out, By::LetOut(&code)).unwrap();
    let late = first.end;
    let elsewhere = Terms {
        to: Some(Destination {
            in_did: "https://third.example.net".into(),
            ..way_out().to.unwrap()
        }),
        ..way_out()
    };
    for terms in [way_in(), elsewhere] {
        let opened = open(&world, &terms, None, late);
        assert!(matches!(opened, Err(Error::OnItsWay(Maker::LetOut))));
    }
    let second = open(&world, &way_out(), None, late).unwrap().0;
    assert_ne!(second.id, first.id);
    let kept = world.before().operation.unwrap();
    assert_eq!((kept.door, kept.signed), (Some(second.id), out.clone()));
    // The same operation for a new code.
    let code = world.store.new_door_code(&world.did, late).unwrap();
    let (before, seen) = (world.before(), world.seen());
    let by = By::LetOut(&code);
    let again = world
        .store
        .keep(&before, &seen, &out, by, did::PLC, late)
        .unwrap();
    assert_eq!(again.signed, out);
}

#[test]
fn nothing_is_signed_by_what_was_said_of_a_door_before() {
    let world = World::new("door-said-anew");
    open(&world, &way_out(), None, NOW).unwrap();
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    let (before, seen) = (world.before(), world.seen());
    let terms = Terms {
        handle: Some("other.example.org".into()),
        ..way_out()
    };
    open(&world, &terms, None, NOW).unwrap();
    let out = world.signed(&world.ours, away);
    let keep = |before| {
        let by = By::LetOut(&code);
        let store = &world.store;
        store.keep(before, &seen, &out, by, did::PLC, NOW)
    };
    assert!(matches!(keep(&before), Err(Error::Moved)));
    assert!(world.is_active());
    keep(&world.before()).unwrap();
}

/// `let-in` for an account that has arrived is for reading its spaces, for an hour from
/// then.
#[test]
fn a_door_in_of_an_active_account_says_since_when() {
    let world = World::new("door-active");
    let door = open(&world, &way_in(), None, NOW).unwrap().0;
    assert_eq!(door.active, Some(NOW));
    assert_eq!(world.store.no_writes(&world.did, NOW).unwrap(), None);
}

/// Whoever deactivates an account by hand wants nothing done with it: a door in that is
/// open still would let whoever has its pass bring a repo again and activate it. One out is
/// how the account goes, and stays.
#[test]
fn an_account_that_is_deactivated_has_no_door_in_any_more() {
    let world = World::new("door-deactivated");
    let pass = world.open(&way_in());
    world.store.deactivate(&world.did, NOW).unwrap();
    assert_eq!(world.before().door, None);
    let entered = world.store.enter_door(&world.did, &pass, NOW).unwrap();
    assert!(entered.is_none());
    // Of one that has not come yet nothing is closed: it is inactive already.
    world.open(&way_in());
    world.store.deactivate(&world.did, NOW).unwrap();
    assert!(world.before().door.is_some());

    let world = World::new("door-deactivated-out");
    world.open(&way_out());
    world.store.deactivate(&world.did, NOW).unwrap();
    assert!(world.before().door.is_some());
}

/// What comes in is counted before it is kept, by all that come at once.
#[test]
fn a_door_takes_in_so_much_and_no_more() {
    let world = World::elsewhere("door-most");
    let terms = Terms {
        most: 100,
        ..way_in()
    };
    let door = open(&world, &terms, None, NOW).unwrap().0;
    let takes = |bytes, now| world.store.door_takes(&world.did, &door.id, bytes, now);
    takes(60, NOW).unwrap();
    assert!(matches!(takes(41, NOW), Err(Error::DoorFull)));
    assert!(matches!(takes(u64::MAX, NOW), Err(Error::DoorFull)));
    takes(40, NOW).unwrap();
    assert!(matches!(takes(1, NOW), Err(Error::DoorFull)));
    assert_eq!(world.before().door.unwrap().taken, 100);
    assert!(matches!(takes(0, door.end), Err(Error::NoDoor)));
    let other = world.store.door_takes(&world.did, &[0; 16], 0, NOW);
    assert!(matches!(other, Err(Error::NoDoor)));

    let world = World::elsewhere("door-most-two");
    let door = open(&world, &terms, None, NOW).unwrap().0;
    let stores: Vec<_> = (0..3).map(|_| world.another()).collect();
    let taken = std::thread::scope(|scope| {
        let running: Vec<_> = stores
            .into_iter()
            .map(|store| {
                let (did, id) = (&world.did, &door.id);
                scope.spawn(move || {
                    let takes = |_: &u32| store.door_takes(did, id, 3, NOW).is_ok();
                    (0..20).filter(takes).count()
                })
            })
            .collect();
        running
            .into_iter()
            .map(|one| one.join().unwrap())
            .sum::<usize>()
    });
    assert_eq!(taken, 33);
    assert_eq!(world.before().door.unwrap().taken, 99);
}

/// Two tools sign in at once: one of them is the first, which is logged.
#[test]
fn of_two_that_sign_in_at_once_one_is_the_first() {
    let world = World::new("door-two");
    let pass = world.open(&way_out());
    let stores = [world.another(), world.another()];
    let firsts = std::thread::scope(|scope| {
        let running: Vec<_> = stores
            .into_iter()
            .map(|store| {
                let (did, pass) = (&world.did, &pass);
                scope.spawn(move || store.enter_door(did, pass, NOW).unwrap().unwrap().1)
            })
            .collect();
        let done = running.into_iter().map(|one| one.join().unwrap());
        done.filter(|is_first| *is_first).count()
    });
    assert_eq!(firsts, 1);
}

/// Doors that are over go when somebody looks after them, and what was signed at one does
/// not go with it.
#[test]
fn doors_that_are_over_are_taken_away() {
    let world = World::new("door-clear");
    let pass = world.open(&way_out());
    world
        .store
        .enter_door(&world.did, &pass, NOW)
        .unwrap()
        .unwrap();
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    let out = world.signed(&world.ours, away);
    world.keep(&out, By::LetOut(&code)).unwrap();
    assert!(world.store.clear_doors(NOW).unwrap().is_empty());
    let late = NOW + 24 * HOUR;
    let over = world.store.clear_doors(late).unwrap();
    assert_eq!(over, std::slice::from_ref(&world.did));
    let now = world.before();
    assert_eq!(now.door, None);
    assert_eq!(now.operation.unwrap().signed, out);
}

/// A door that a later version of the program wrote and that this one cannot read is no
/// open one, and is no reason to fail for another account.
#[test]
fn a_door_that_does_not_read_is_named_and_opens_to_nobody() {
    let world = World::new("door-odd");
    let beside = rusqlite::Connection::open(world.path()).unwrap();
    beside
        .execute(
            "INSERT INTO secret (name, value) VALUES ('door:did:web:odd.example', x'a0')",
            [],
        )
        .unwrap();
    world.open(&way_out());
    let doors = world.store.doors().unwrap();
    assert_eq!(doors.len(), 2);
    assert!(
        doors
            .iter()
            .any(|(did, door)| did == "did:web:odd.example" && door.is_none())
    );
    assert!(world.store.door("did:web:odd.example", NOW).is_err());
    // A way out of which a part is missing is no way in.
    beside
        .execute_batch("DELETE FROM secret WHERE name = 'door:did:web:odd.example'")
        .unwrap();
    let name = format!("door:{}", world.did);
    let row: Vec<u8> = beside
        .query_row("SELECT value FROM secret WHERE name = ?1", [&name], |row| {
            row.get(0)
        })
        .unwrap();
    let mut row = solarpds_drisl::Value::decode(&row).unwrap();
    if let solarpds_drisl::Value::Map(map) = &mut row {
        let server = solarpds_drisl::Key("server".into());
        map.insert(server, solarpds_drisl::Value::Null).unwrap();
    }
    let mut bytes = Vec::new();
    assert!(row.encode(&mut bytes));
    beside
        .execute(
            "UPDATE secret SET value = ?2 WHERE name = ?1",
            (&name, &bytes),
        )
        .unwrap();
    assert!(world.store.door(&world.did, NOW).is_err());
}

/// The operation that a tool brings is told apart from others by the door that it came by.
#[test]
fn a_door_in_is_open_for_the_operation_that_came_by_it() {
    let world = World::elsewhere("door-in-again");
    world.open(&way_in());
    let before = world.before();
    world
        .store
        .account_arrives(&before, &world.seen(), NOW)
        .unwrap();
    let signing = world.before().signing.unwrap();
    let ours: SigningKey = world.ours.clone();
    let new = world.signed(&a_key(40), |state| come_here(state, &signing, &ours));
    assert_eq!(new.state().pds(), Some(HERE));
    assert_ne!(new.state().pds(), Some(THERE));
    world.keep(&new, By::LetIn).unwrap();
    // The owner says something else of the same door.
    let terms = Terms {
        leave_missing_blobs: true,
        ..way_in()
    };
    open(&world, &terms, None, NOW).unwrap();
    world.store.close_door(&world.before(), false).unwrap();
    assert_eq!(world.before().operation, None);
}

/// What an account has in spaces is still read at its door for an hour after it has come. That
/// is so too if the owner finishes at the machine what the tool did not.
#[test]
fn an_account_that_is_activated_by_hand_has_its_hour_as_well() {
    let mut world = World::elsewhere("door-by-hand");
    world.open(&way_in());
    let before = world.before();
    world
        .store
        .account_arrives(&before, &world.seen(), NOW)
        .unwrap();
    let signing = world.before().signing.unwrap();
    let ours: SigningKey = world.ours.clone();
    let come = world.next(&a_key(40), |state| come_here(state, &signing, &ours));
    world.take(&come);
    let before = world.before();
    world
        .store
        .looked(&before, &world.seen(), None, NOW)
        .unwrap();
    let since = || world.store.door(&world.did, NOW).unwrap().unwrap().active;
    assert_eq!(since(), None);
    world.store.activate(&world.did, NOW).unwrap();
    assert_eq!(since(), Some(NOW));
}
