//! What becomes of an operation that was kept, by what the PLC directory has for its DID.
//! Each test closes the store between keeping and settling, as a program does that was cut
//! short.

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
    HANDLE, HERE, NOW, World, a_key, away, come_here, did_key, follow, name_key, see, way_in,
    way_out,
};
use solarpds_repo::plc::{self, State};
use solarpds_store::{By, Copied, Done, Error, Here, Keys, Order, Settled, Signed, WriteError};
use std::os::unix::net::UnixDatagram;

const OTHER: &str = "other.example.org";

/// The kinds of the events from this one on.
fn told(world: &World, from: usize) -> Vec<String> {
    let events = world.store.events_after(0, 1000).unwrap();
    events[from..]
        .iter()
        .map(|(_, frame)| kind_of(frame))
        .collect()
}

/// What a frame says it is, in its header.
fn kind_of(frame: &[u8]) -> String {
    let frame = String::from_utf8_lossy(frame).into_owned();
    ["#commit", "#account", "#identity", "#sync"]
        .into_iter()
        .find(|kind| frame.contains(kind))
        .unwrap()
        .to_owned()
}

/// Leaves by `move-out`: the operation is kept.
fn leaving(name: &str) -> World {
    let mut world = World::new(name);
    let run = [1; 16];
    world
        .store
        .hold_writes(&world.did, &run, false, NOW)
        .unwrap();
    let copied = Copied {
        run,
        commit: world.account().commit,
        preferences: None,
    };
    let out = world.signed(&world.ours, away);
    world.keep(&out, By::MoveOut(&copied)).unwrap();
    world.reopen();
    world
}

/// Leaves by a tool's door.
fn handed_out(name: &str) -> World {
    let mut world = World::new(name);
    world.open(&way_out());
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    let out = world.signed(&world.ours, away);
    world.keep(&out, By::LetOut(&code)).unwrap();
    world.reopen();
    world
}

/// Comes in by a tool's door, and the operation is kept.
fn arriving(name: &str, handle: &str) -> World {
    let mut world = World::elsewhere(name);
    world.open(&way_in());
    let before = world.before();
    world
        .store
        .account_arrives(&before, &world.seen(), NOW)
        .unwrap();
    let keep = arrival(&world, handle);
    world.keep(&keep, By::LetIn).unwrap();
    world.reopen();
    world
}

/// The operation that brings it here, as its old server signs it.
fn arrival(world: &World, handle: &str) -> Signed {
    let signing = world.before().signing.unwrap();
    world.signed(&a_key(40), |state| {
        come_here(state, &signing, &world.ours);
        state.also_known_as = vec![format!("at://{handle}")];
    })
}

/// Has the DID say what it said before, by the owner's key: whatever followed is undone.
fn undone(world: &mut World, after: usize) {
    let log = world.ledger.log(&world.did);
    let was = plc::check_log(&world.did, &log[..=after]).unwrap().unwrap();
    let op = follow(&log[..=after], &world.owner, &was);
    world.take(&op);
}

fn is_back(settled: &Settled) -> bool {
    match settled {
        Settled::Dead { is_active_again } => *is_active_again,
        other => panic!("{other:?}"),
    }
}

#[test]
fn nothing_is_settled_where_nothing_is_on_its_way() {
    let world = World::new("settle-nothing");
    let events = world.events();
    assert_eq!(world.settle(), Settled::Nothing);
    assert_eq!(world.events(), events);
    // Nobody here either.
    let nobody = World::elsewhere("settle-nobody");
    assert_eq!(nobody.settle(), Settled::Nothing);
}

/// That the directory does not show it says nothing.
#[test]
fn an_operation_that_is_not_shown_yet_stays() {
    for world in [leaving("settle-waits"), handed_out("settle-waits-door")] {
        let kept = world.before().operation;
        for is_past in [false, true] {
            let settled = world.settle_by(&world.seen(), is_past).unwrap();
            assert_eq!(settled, Settled::Waits);
        }
        assert_eq!(world.before().operation, kept);
        assert!(!world.is_active());
    }
}

#[test]
fn an_account_that_left_is_signed_out_and_nothing_is_kept_of_the_way() {
    for mut world in [leaving("settle-left"), handed_out("settle-left-door")] {
        let account = world.account();
        world
            .store
            .create_app_password(&account, "one", false, NOW)
            .unwrap();
        world.send();
        let events = world.events();
        assert_eq!(world.settle(), Settled::Landed(Done::default()));
        let now = world.before();
        assert_eq!((now.operation, now.door), (None, None));
        assert_eq!(now.account, Here::Inactive("deactivated".into()));
        assert!(world.store.app_passwords(&account).unwrap().is_empty());
        assert_eq!(world.store.no_writes(&world.did, NOW).unwrap(), None);
        // It was said when it was kept that the account is not active.
        assert_eq!(world.events(), events);
        assert_eq!(world.settle(), Settled::Nothing);
    }
}

/// The new server went on at once, before anybody here looked.
#[test]
fn a_leave_has_landed_whatever_its_new_server_did_since() {
    let mut world = leaving("settle-left-long-ago");
    world.send();
    let on = world.next(&a_key(1), |state| {
        state.also_known_as = vec!["at://new.example".into()];
        name_key(state, &a_key(51).public());
    });
    world.take(&on);
    assert_eq!(world.settle(), Settled::Landed(Done::default()));
}

/// The account left and came back while nobody looked. That it is inactive stays.
#[test]
fn a_leave_that_was_undone_by_a_later_operation_is_overtaken() {
    let mut world = leaving("settle-came-back");
    let signing = world.before().signing.unwrap();
    world.send();
    let back = world.next(&a_key(1), |state| {
        come_here(state, &signing, &a_key(9));
    });
    world.take(&back);
    assert_eq!(world.settle(), Settled::Overtaken);
    assert_eq!(world.before().operation, None);
    assert!(!world.is_active());
    // Its DID names it here: `activate` is what is left to do.
    let before = world.before();
    let seen = world.seen();
    world.store.take_up(&before, &seen, NOW).unwrap();
    assert!(world.is_active());
}

/// Taking back: an operation that follows the same one, says what was so before, and is
/// signed by the same key. It is not kept, and shows as the death of the one that is.
#[test]
fn an_account_whose_leave_was_taken_back_is_active_again() {
    for mut world in [leaving("settle-back"), handed_out("settle-back-door")] {
        let events = world.events();
        let ours = world.ours.clone();
        // The same bytes each time that it is made.
        assert_eq!(world.taken_back(&ours), world.taken_back(&ours));
        let back = world.taken_back(&ours);
        world.take(&back);
        world.reopen();
        assert!(is_back(&world.settle()));
        assert!(world.is_active());
        assert_eq!(told(&world, events), ["#account", "#identity", "#sync"]);
        let now = world.before();
        assert_eq!((now.operation, now.door), (None, None));
        world.post().unwrap();
        // The one that is dead can never land.
        let dead = world.ledger.log(&world.did)[1].clone();
        assert_eq!(dead, back);
    }
}

/// One that was inactive before stays so.
#[test]
fn what_was_not_active_before_is_not_active_after() {
    let mut world = World::new("settle-not-before");
    world.open(&way_out());
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    world.store.deactivate(&world.did, NOW).unwrap();
    let out = world.signed(&world.ours, away);
    let kept = world.keep(&out, By::LetOut(&code)).unwrap();
    assert!(!kept.was_active);
    let back = world.taken_back(&world.ours);
    world.take(&back);
    assert!(!is_back(&world.settle()));
    assert!(!world.is_active());
}

/// Somebody else has the DID at another server: the operation is dead, and the account is
/// not to be active at two of them.
#[test]
fn an_account_that_is_elsewhere_is_not_made_active_when_its_operation_dies() {
    let mut world = leaving("settle-stolen");
    let theirs = world.next(&world.owner, |state| {
        away(state);
        name_key(state, &a_key(66).public());
    });
    world.take(&theirs);
    assert!(!is_back(&world.settle()));
    assert!(!world.is_active());
    assert_eq!(world.before().operation, None);

    // Nor one whose key here is not the one that the DID names.
    let mut world = leaving("settle-other-key");
    let other = world.next(&world.owner, |state| {
        name_key(state, &a_key(66).public());
    });
    world.take(&other);
    assert!(!is_back(&world.settle()));
    assert!(!world.is_active());
}

/// One whose DID names its key is here, whatever the address: this server has got another
/// name while the operation was on its way.
#[test]
fn an_account_whose_key_is_named_at_another_address_is_active_again() {
    let mut world = leaving("settle-other-address");
    let other = world.next(&world.owner, |state| {
        state.services[0].1.endpoint = "https://third.example.net".into();
    });
    world.take(&other);
    assert!(is_back(&world.settle()));
    world.post().unwrap();

    // The same for a change and an arrival: the key says that they were what was wanted.
    let mut world = World::new("settle-other-address-change");
    let new = world.signed(&world.ours, |state| {
        state.also_known_as = vec!["at://b.example".into()];
    });
    world.keep(&new, By::PlcChange).unwrap();
    world.send();
    let moved = world.next(&world.owner, |state| {
        state.services[0].1.endpoint = "https://third.example.net".into();
    });
    world.take(&moved);
    assert!(matches!(world.settle(), Settled::Landed(_)));
    assert_eq!(world.account().handle.as_deref(), Some("b.example"));
    assert_eq!(
        world.store.did_doc(&world.account()).unwrap(),
        Some(world.seen().document)
    );
}

/// An operation to leave by that names the key which the account has here leaves nothing.
#[test]
fn nothing_leaves_by_an_operation_that_names_the_key_here() {
    let world = World::new("settle-leave-here");
    world.open(&way_out());
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    let out = world.signed(&world.ours, |state| {
        state.services[0].1.endpoint = did::THERE.into();
    });
    let kept = world.keep(&out, By::LetOut(&code));
    assert!(matches!(kept, Err(Error::StillNamed)));
    assert!(world.is_active());
}

/// What a lower key signed after the same one can be undone by it for 72 hours, and after
/// that no more. How old it is somebody else says.
#[test]
fn an_operation_stays_while_it_can_still_undo_what_is_in_its_way() {
    let mut world = World::new("settle-rival");
    let ours = world.next(&world.ours, |state| {
        state.also_known_as.push("at://b.example".into());
    });
    let new = world.signed(&world.owner, |state| {
        state.also_known_as = vec!["at://c.example".into()];
    });
    world.keep(&new, By::PlcChange).unwrap();
    world.take(&ours);
    world.reopen();
    let rival = plc::cid(&ours).unwrap();
    assert_eq!(world.settle(), Settled::InTheWay(rival));
    assert!(world.before().operation.is_some());
    // It can indeed land.
    let mut sent = world.ledger.clone();
    sent.take_good(&world.did, &decoded(&new));
    let settled = world.settle_by(&world.seen(), true).unwrap();
    let dead = Settled::Dead {
        is_active_again: false,
    };
    assert_eq!(settled, dead);
    assert!(world.is_active(), "it was never made inactive");
}

fn decoded(signed: &Signed) -> solarpds_drisl::Value {
    solarpds_drisl::Value::decode(signed.bytes()).unwrap()
}

/// The one that it follows was undone itself.
#[test]
fn an_operation_dies_with_the_one_that_it_follows() {
    let mut world = World::new("settle-orphan");
    let first = world.next(&world.ours, |state| {
        state.also_known_as.push("at://b.example".into());
    });
    world.take(&first);
    let new = world.signed(&world.ours, |state| {
        state.also_known_as.push("at://c.example".into());
    });
    world.keep(&new, By::SpacesOn).unwrap();
    undone(&mut world, 0);
    let dead = Settled::Dead {
        is_active_again: false,
    };
    assert_eq!(world.settle(), dead);
    assert_eq!(world.before().operation, None);
}

/// An answer from before is no word of anything, whichever way it would be read.
#[test]
fn a_late_answer_settles_nothing() {
    let mut world = leaving("settle-late");
    let late = world.seen();
    world.send();
    let shown = world.seen();
    // Somebody looked, and wrote down what they saw, but settled nothing.
    let before = world.before();
    world.store.looked(&before, &shown, None, NOW).unwrap();
    assert!(matches!(world.settle_by(&late, false), Err(Error::Behind)));
    assert!(world.before().operation.is_some());
    // The owner undoes the leave. An answer that shows it landed is late by then.
    undone(&mut world, 0);
    let undone = world.seen();
    assert_eq!(undone.chain.order(&shown.chain), Order::Newer);
    let before = world.before();
    world.store.looked(&before, &undone, None, NOW).unwrap();
    assert!(matches!(world.settle_by(&shown, false), Err(Error::Behind)));
    assert!(is_back(&world.settle()));
}

#[test]
fn an_account_that_comes_in_is_active_with_what_its_did_says() {
    let mut world = arriving("settle-in", HANDLE);
    let events = world.events();
    assert_eq!(events, 0, "relays were told nothing of it");
    assert!(matches!(world.post(), Err(WriteError::Deactivated)));
    world.send();
    let settled = world.settle_by(&world.seen(), false).unwrap();
    assert_eq!(settled, Settled::Landed(Done::default()));
    assert!(world.is_active());
    let account = world.account();
    assert_eq!(account.handle.as_deref(), Some(HANDLE));
    assert_eq!(
        world.store.did_doc(&account).unwrap(),
        Some(world.seen().document)
    );
    // As `activate_as` has always told it.
    let all = ["#identity", "#account", "#identity", "#sync"];
    assert_eq!(told(&world, 0), all);
    // The door stays for an hour's reading of spaces, and says since when.
    let door = world.before().door.unwrap();
    assert_eq!(door.active, Some(NOW));
    world.post().unwrap();
}

/// A tool may have sent another than the one that was kept, or the old server has written
/// the DID itself: what matters is where it leads.
#[test]
fn whichever_operation_leads_here_has_the_account_arrive() {
    let mut world = arriving("settle-in-other", HANDLE);
    let other = arrival(&world, "new.example.org");
    world.take(&decoded(&other));
    let Settled::Landed(done) = world.settle() else {
        panic!("it has landed");
    };
    // Whoever wrote the DID chose another handle than the owner said at the machine.
    assert_eq!(done.handle_left_out.as_deref(), Some("new.example.org"));
    assert!(world.is_active());
    assert_eq!(world.account().handle, None);

    // One that names another key has not.
    let mut world = arriving("settle-in-other-key", HANDLE);
    let other = world.next(&a_key(40), |state| {
        come_here(state, &a_key(9).public(), &world.ours);
    });
    world.take(&other);
    let dead = Settled::Dead {
        is_active_again: false,
    };
    assert_eq!(world.settle(), dead);
    assert!(!world.is_active());
}

/// An account that is inactive while its DID names it here, and an operation that only takes
/// a key of others out: that the DID leads here is no sign that this one has come, nor that
/// something else follows and leads here as well.
#[test]
fn an_operation_has_not_landed_because_its_did_led_here_before() {
    let mut world = World::new("settle-led-here");
    world.store.deactivate(&world.did, NOW).unwrap();
    let new = world.signed(&world.owner, |state| {
        state.rotation_keys.push(did_key(&a_key(7)));
    });
    world.keep(&new, By::Recover).unwrap();
    assert_eq!(world.settle(), Settled::Waits);
    assert!(!world.is_active());
    let theirs = world.next(&world.ours, |state| {
        state.also_known_as = vec!["at://thief.example".into()];
    });
    world.take(&theirs);
    let rival = plc::cid(&theirs).unwrap();
    assert_eq!(world.settle(), Settled::InTheWay(rival));
    world.send();
    assert_eq!(world.settle(), Settled::Landed(Done::default()));
    assert!(world.is_active());
}

/// Another account here has the handle, or an app would find two by the same name.
#[test]
fn a_handle_that_another_account_has_does_not_come_along() {
    let mut world = arriving("settle-in-handle", HANDLE);
    let other = World::new("settle-in-handle-other").did;
    let keys = Keys::draw().unwrap();
    world
        .store
        .create_account(&other, &keys.signing, NOW)
        .unwrap();
    world
        .store
        .set_identity(&other, Some(HANDLE), b"\xa0", NOW)
        .unwrap();
    world.send();
    let Settled::Landed(done) = world.settle() else {
        panic!("it has landed");
    };
    assert_eq!(done.handle_left_out.as_deref(), Some(HANDLE));
    assert!(world.is_active());
    assert_eq!(world.account().handle, None);
}

/// What the owner said at a door of the handle is for whoever comes through it. A door that
/// nobody used says nothing any more once it is over, and one that is open nothing of a move
/// that `move-in` does.
#[test]
fn a_door_says_which_handle_comes_only_of_what_comes_through_it() {
    let hour = did::HOUR;
    for (n, later) in [(0, 0), (1, 48 * hour)] {
        let mut world = World::elsewhere(&format!("settle-other-way-{n}"));
        world.open(&way_in());
        let late = NOW + later;
        let (before, seen) = (world.before(), world.seen());
        world.store.account_arrives(&before, &seen, late).unwrap();
        let new = arrival(&world, OTHER);
        let (before, seen) = (world.before(), world.seen());
        world
            .store
            .keep(&before, &seen, &new, By::MoveIn, did::PLC, late)
            .unwrap();
        world.send();
        let (before, seen) = (world.before(), world.seen());
        let settled = world.store.settle(&before, &seen, false, late).unwrap();
        assert_eq!(settled, Settled::Landed(Done::default()));
        assert_eq!(world.account().handle.as_deref(), Some(OTHER));
    }

    // By hand, and with keys that waited: nothing is on its way that came by the door.
    for is_over in [true, false] {
        let mut world = World::elsewhere(&format!("settle-by-hand-{is_over}"));
        world.open(&way_in());
        let late = if is_over { NOW + 48 * hour } else { NOW };
        let (before, seen) = (world.before(), world.seen());
        world.store.account_arrives(&before, &seen, late).unwrap();
        let new = arrival(&world, OTHER);
        world.take(&solarpds_drisl::Value::decode(new.bytes()).unwrap());
        let (before, seen) = (world.before(), world.seen());
        let done = world.store.take_up(&before, &seen, late).unwrap();
        let handle = world.account().handle;
        let left_out = done.handle_left_out;
        if is_over {
            assert_eq!(
                (handle.as_deref(), left_out.as_deref()),
                (Some(OTHER), None)
            );
        } else {
            assert_eq!(
                (handle.as_deref(), left_out.as_deref()),
                (None, Some(OTHER))
            );
        }
    }

    // What came through the door while it was open is held to it afterwards.
    let mut world = arriving("settle-late-by-the-door", OTHER);
    world.send();
    let late = NOW + 48 * hour;
    let (before, seen) = (world.before(), world.seen());
    let settled = world.store.settle(&before, &seen, false, late).unwrap();
    let Settled::Landed(done) = settled else {
        panic!("{settled:?}");
    };
    assert_eq!(done.handle_left_out.as_deref(), Some(OTHER));
    assert_eq!(world.account().handle, None);
}

/// A thief changed no more than who may sign, so the DID names the account's key all along.
/// The owner has it back, and at once once more with another key beside: the first of the two
/// lands. The second never can, and all is as it was before.
#[test]
fn an_account_whose_did_named_it_all_along_is_active_whichever_way_back_lands() {
    for was_active in [true, false] {
        let mut world = World::new(&format!("settle-two-ways-back-{was_active}"));
        let theirs = world.next(&world.ours, |state| {
            state.rotation_keys = vec![did_key(&a_key(66))];
        });
        world.take(&theirs);
        if !was_active {
            world.store.deactivate(&world.did, NOW).unwrap();
        }
        let first = world.ledger.log(&world.did)[..1].to_vec();
        let back = |world: &World, beside: u8| {
            let mut state = plc::check_log(&world.did, &first).unwrap().unwrap();
            state.rotation_keys.insert(1, did_key(&a_key(beside)));
            follow(&first, &world.owner, &state)
        };
        let (one, two) = (back(&world, 70), back(&world, 71));
        world.keep(&world.check(&one), By::Recover).unwrap();
        world.keep(&world.check(&two), By::Recover).unwrap();
        world.reopen();
        world.take(&one);
        assert_eq!(is_back(&world.settle()), was_active);
        assert_eq!(world.is_active(), was_active);
        assert!(world.before().is_named_by(&world.seen()));
    }
}

/// Another program gave the DID another name, or an operation of ours was refused and came
/// late all the same. An account that is active here is told of it as one that is taken up.
#[test]
fn an_active_account_takes_over_what_its_did_says_now() {
    let mut world = World::new("settle-other-name");
    let nothing_new = world.events();
    let (before, seen) = (world.before(), world.seen());
    world.store.take_up(&before, &seen, NOW).unwrap();
    assert_eq!(world.events(), nothing_new, "it is said once");
    let theirs = world.next(&world.owner, |state| {
        state.also_known_as = vec![format!("at://{OTHER}")];
    });
    world.take(&theirs);
    let (before, seen) = (world.before(), world.seen());
    let done = world.store.take_up(&before, &seen, NOW).unwrap();
    assert_eq!(done, Done::default());
    let account = world.account();
    assert_eq!(account.handle.as_deref(), Some(OTHER));
    assert_eq!(
        world.store.did_doc(&account).unwrap().unwrap(),
        seen.document
    );
    assert_eq!(told(&world, nothing_new), ["#identity"]);
}

/// An arrival that is let go of can land after all, and is then taken up.
#[test]
fn an_arrival_that_was_let_go_is_finished_by_hand() {
    let mut world = arriving("settle-let-go", HANDLE);
    let sent = decoded(&world.before().operation.unwrap().signed);
    let before = world.before();
    world.store.close_door(&before, false).unwrap();
    let now = world.before();
    assert!(now.operation.is_none() && now.door.is_none());
    assert!(now.signing.is_some());
    // So is one of `recover`, which nobody but the owner has.
    let recovered = World::new("settle-let-go-recover");
    let new = recovered.signed(&recovered.owner, |_| {});
    recovered.keep(&new, By::Recover).unwrap();
    let on_its_way = recovered.before();
    recovered.store.close_door(&on_its_way, false).unwrap();
    assert_eq!(recovered.before().operation, None);
    // It names the old server still.
    let refused = world.store.take_up(&now, &world.seen(), NOW);
    assert!(matches!(refused, Err(Error::OtherKey)));
    world.take(&sent);
    world.reopen();
    let taken = world.store.take_up(&now, &world.seen(), NOW).unwrap();
    assert_eq!(taken, Done::default());
    assert!(world.is_active());
    assert_eq!(world.account().handle.as_deref(), Some(HANDLE));
    // Asked again it does nothing.
    let events = world.events();
    let before = world.before();
    world.store.take_up(&before, &world.seen(), NOW).unwrap();
    assert_eq!(world.events(), events);
}

#[test]
fn a_change_that_landed_is_what_the_store_keeps() {
    let mut world = World::new("settle-change");
    let new = world.signed(&world.ours, |state| {
        state.also_known_as = vec!["at://b.example".into()];
    });
    world.keep(&new, By::PlcChange).unwrap();
    world.reopen();
    world.send();
    let events = world.events();
    let head = world.account().commit;
    assert_eq!(world.settle(), Settled::Landed(Done::default()));
    let account = world.account();
    assert_eq!(account.handle.as_deref(), Some("b.example"));
    assert_eq!(
        world.store.did_doc(&account).unwrap(),
        Some(world.seen().document)
    );
    assert_eq!(told(&world, events), ["#identity"]);
    assert_eq!(account.commit, head, "the key is the same");
}

/// What somebody else had the DID say is known from the next command on, and is still not what
/// it is to say.
#[test]
fn the_rotation_keys_that_a_did_is_to_have_are_those_that_were_wanted_here() {
    let mut world = World::new("settle-wanted-keys");
    let wanted = |world: &World| world.store.known(&world.did).unwrap().keys;
    let change = |world: &mut World, by: By<'_>, change: fn(&mut State)| {
        let new = world.signed(&world.ours, change);
        world.keep(&new, by).unwrap();
        world.send();
        assert!(matches!(world.settle(), Settled::Landed(_)));
    };
    let at_first = world.state().rotation_keys;
    world.store.heard(&world.did, &world.seen()).unwrap();
    assert_eq!(wanted(&world), at_first);

    let theirs = world.next(&world.ours, |state| {
        state.rotation_keys.push(did_key(&a_key(50)));
    });
    world.take(&theirs);
    // `spaces on` is about other keys, and nobody was asked about these.
    change(&mut world, By::SpacesOn, |state| {
        *state = state.clone().with_method("other", &a_key(3).public());
    });
    assert_eq!(wanted(&world), at_first);
    // Whoever changes the DID by hand sees what it says.
    change(&mut world, By::PlcChange, |state| {
        state.also_known_as = vec!["at://b.example".into()];
    });
    assert_eq!(wanted(&world), world.state().rotation_keys);
    assert_ne!(wanted(&world), at_first);
}

/// A DID may give no handle, and the account is signed in to here by the one that it has.
#[test]
fn an_account_whose_did_gives_no_handle_goes_on_by_the_one_that_it_has() {
    let mut world = World::new("settle-no-handle");
    let new = world.signed(&world.ours, |state| state.also_known_as.clear());
    world.keep(&new, By::PlcChange).unwrap();
    world.send();
    assert_eq!(world.settle(), Settled::Landed(Done::default()));
    assert_eq!(world.account().handle.as_deref(), Some(HANDLE));
}

/// Relays are told once more of an account that is active. Nothing else about it changes, and
/// none is told of one that is not active or is just being copied to another server.
#[test]
fn relays_are_told_again_of_an_account_that_is_active() {
    let world = World::new("settle-tell-again");
    world.post().unwrap();
    let (account, before) = (world.account(), world.before());
    let events = world.events();
    // A server that runs on the store listens here, and looks for events when it hears.
    let server = UnixDatagram::bind(world.store.poke_path()).unwrap();
    server.set_nonblocking(true).unwrap();
    let tell = || world.store.tell_again(&world.before(), &world.seen(), NOW);
    assert_eq!(tell().unwrap(), Done::default());
    let all = ["#account", "#identity", "#sync"];
    assert_eq!(told(&world, events), all);
    // That there is something new, and not that the account is active only now.
    let mut heard = [0; 2];
    assert_eq!(server.recv(&mut heard).unwrap(), 1);
    assert_eq!(heard[0], 1);
    assert_eq!((world.account(), world.before()), (account, before));

    let run = [1; 16];
    world
        .store
        .hold_writes(&world.did, &run, false, NOW)
        .unwrap();
    assert!(matches!(tell(), Err(Error::NoWrites(_))));
    world.store.let_writes(&world.did, &run).unwrap();
    assert_eq!(told(&world, events), all);

    world.store.deactivate(&world.did, NOW).unwrap();
    let events = world.events();
    assert!(matches!(tell(), Err(Error::NoSuchAccount)));
    assert_eq!(world.events(), events);
    assert!(matches!(world.before().account, Here::Inactive(_)));
}

/// With new keys the head is signed anew and relays are told of it: they would believe no
/// commit of the old key once the DID names the new one.
#[test]
fn new_keys_come_into_use_when_the_did_names_them() {
    let mut world = World::new("settle-keys");
    world.post().unwrap();
    let old = world.account();
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let new = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
        *state = state
            .clone()
            .with_method("atproto_kem", &next.kem_public().unwrap());
    });
    world.keep(&new, By::PlcChange).unwrap();
    assert!(matches!(
        world.post(),
        Err(WriteError::Store(Error::NoWrites(_)))
    ));
    world.reopen();
    world.send();
    let events = world.events();
    assert_eq!(world.settle(), Settled::Landed(Done::default()));
    assert_eq!(told(&world, events), ["#identity", "#sync"]);
    let account = world.account();
    assert_eq!(world.before().signing_key(), Some(did_key(&next.signing)));
    assert_eq!(world.store.kem_key(&account).unwrap(), Some(next.kem));
    assert!(account.rev > old.rev && account.data == old.data);
    assert!(world.store.next_keys(&world.did).unwrap().is_none());
    world.post().unwrap();

    // An account that is not active has its head signed when it is activated.
    let mut world = World::new("settle-keys-inactive");
    world.store.deactivate(&world.did, NOW).unwrap();
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let new = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    world.keep(&new, By::PlcChange).unwrap();
    world.send();
    let old = world.account();
    assert!(matches!(world.settle(), Settled::Landed(_)));
    assert_eq!(world.account().commit, old.commit);
    let before = world.before();
    world.store.take_up(&before, &world.seen(), NOW).unwrap();
    assert_ne!(world.account().commit, old.commit);
}

/// A store that wakes looks before it settles, and finds a DID with keys that are not in
/// use yet. Once they are, the account takes writes at once and not after the next look.
#[test]
fn an_account_whose_new_keys_were_seen_before_they_were_in_use_takes_writes() {
    let mut world = World::new("settle-keys-seen");
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let new = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    world.keep(&new, By::PlcChange).unwrap();
    world.send();
    let before = world.before();
    world
        .store
        .looked(&before, &world.seen(), None, NOW)
        .unwrap();
    assert!(matches!(world.settle(), Settled::Landed(_)));
    assert_eq!(world.store.no_writes(&world.did, NOW).unwrap(), None);
    world.post().unwrap();
}

/// Keys that were named once are never thrown away, whatever became of the operation.
#[test]
fn keys_that_wait_stay_when_the_operation_that_names_them_dies() {
    let mut world = World::new("settle-keys-dead");
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let new = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    world.keep(&new, By::PlcChange).unwrap();
    let back = world.taken_back(&world.ours);
    world.take(&back);
    assert!(!is_back(&world.settle()));
    let again = world.store.next_keys_or_new(&world.did).unwrap();
    assert_eq!(did_key(&again.signing), did_key(&next.signing));
    world.post().unwrap();
}

/// What it was for is not so any more: nothing else is done.
#[test]
fn a_change_that_something_else_followed_is_overtaken() {
    let mut world = World::new("settle-overtaken");
    let new = world.signed(&world.ours, |state| {
        state.also_known_as = vec!["at://b.example".into()];
    });
    world.keep(&new, By::PlcChange).unwrap();
    world.send();
    let gone = world.next(&world.owner, away);
    world.take(&gone);
    let events = world.events();
    assert_eq!(world.settle(), Settled::Overtaken);
    assert_eq!(world.before().operation, None);
    assert_eq!(world.account().handle.as_deref(), Some(HANDLE));
    assert_eq!(world.events(), events);

    // Another change of the handle after it leaves the account here: the last one counts.
    let mut world = World::new("settle-twice");
    let new = world.signed(&world.ours, |state| {
        state.also_known_as = vec!["at://b.example".into()];
    });
    world.keep(&new, By::PlcChange).unwrap();
    world.send();
    let next = world.next(&world.owner, |state| {
        state.also_known_as = vec!["at://c.example".into()];
    });
    world.take(&next);
    assert!(matches!(world.settle(), Settled::Landed(_)));
    assert_eq!(world.account().handle.as_deref(), Some("c.example"));
}

/// The owner has a DID back that somebody took, with keys that nobody else has seen.
#[test]
fn an_account_that_was_taken_is_brought_back() {
    let mut world = World::new("settle-recover");
    let theirs = world.next(&world.ours, away);
    world.take(&theirs);
    let keys = world.store.next_keys_or_new(&world.did).unwrap();
    let mut state = world.state();
    come_here(&mut state, &keys.signing.public(), &world.ours);
    let first = &world.ledger.log(&world.did)[..1];
    let op = follow(first, &world.owner, &state);
    let kept = world.keep(&world.check(&op), By::Recover).unwrap();
    assert_eq!(kept.new_key, Some(did_key(&keys.signing)));
    world.reopen();
    // Not sent yet: what is in its way is what it is to undo.
    let rival = plc::cid(&theirs).unwrap();
    assert_eq!(world.settle(), Settled::InTheWay(rival));
    world.send();
    assert_eq!(world.settle(), Settled::Landed(Done::default()));
    assert!(world.is_active());
    assert_eq!(world.before().signing_key(), Some(did_key(&keys.signing)));
    assert_eq!(world.seen().chain.server(), Some(HERE));
}

/// New keys are in use, and then the owner undoes that with another program: the DID names a
/// key again that is no longer here. No writes are taken after a look, and `recover` has the
/// DID name the one that is.
#[test]
fn an_account_whose_new_keys_were_undone_is_brought_back_with_them() {
    let mut world = World::new("settle-keys-undone");
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let new = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    world.keep(&new, By::PlcChange).unwrap();
    world.send();
    assert!(matches!(world.settle(), Settled::Landed(_)));
    undone(&mut world, 0);
    let before = world.before();
    world
        .store
        .looked(&before, &world.seen(), None, NOW)
        .unwrap();
    assert!(world.post().is_err());
    let back = world.signed(&world.owner, |state| {
        name_key(state, &next.signing.public());
    });
    world.keep(&back, By::Recover).unwrap();
    world.reopen();
    world.send();
    assert!(matches!(world.settle(), Settled::Landed(_)));
    world.post().unwrap();
}

/// The owner names the keys that wait here with a program of their own, or an operation that
/// this store has let go of lands after all. Whoever looks next has them come into use, and
/// what the DID says besides, with nothing on its way.
#[test]
fn keys_that_wait_come_into_use_whoever_names_them() {
    let mut world = World::new("settle-keys-by-others");
    world.post().unwrap();
    let old = world.account();
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let theirs = world.next(&world.owner, |state| {
        name_key(state, &next.signing.public());
        state.also_known_as = vec!["at://b.example".into()];
    });
    world.take(&theirs);
    let events = world.events();
    let before = world.before();
    // Writes are closed: the look is written down, the keys are not touched.
    let asleep = solarpds_store::PowerState::Asleep;
    world.store.set_power(asleep, None, NOW).unwrap();
    world
        .store
        .looked(&before, &world.seen(), None, NOW)
        .unwrap();
    assert_eq!(world.before(), before);
    let awake = solarpds_store::PowerState::Awake;
    world.store.set_power(awake, None, NOW).unwrap();
    assert!(world.post().is_err());

    world
        .store
        .looked(&before, &world.seen(), None, NOW)
        .unwrap();
    assert_eq!(told(&world, events), ["#identity", "#sync"]);
    assert_eq!(world.before().signing_key(), Some(did_key(&next.signing)));
    assert!(world.store.next_keys(&world.did).unwrap().is_none());
    assert_eq!(world.account().handle.as_deref(), Some("b.example"));
    assert!(world.account().rev > old.rev);
    world.post().unwrap();
    // Whoever asked before the keys changed has to ask again.
    let late = world.store.looked(&before, &world.seen(), None, NOW);
    assert!(matches!(late, Err(Error::Moved)));

    // An account that is not active stays so, and can be activated at once.
    let mut world = World::new("settle-keys-by-others-inactive");
    world.store.deactivate(&world.did, NOW).unwrap();
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let theirs = world.next(&world.owner, |state| {
        name_key(state, &next.signing.public())
    });
    world.take(&theirs);
    let before = world.before();
    world.store.take_up(&before, &world.seen(), NOW).unwrap();
    assert_eq!(world.before().signing_key(), Some(did_key(&next.signing)));
    world.post().unwrap();
}

/// While an operation can still land that names the key in use, that one is not given up for
/// the one that waits. It is once the operation is gone.
#[test]
fn keys_that_wait_do_not_come_into_use_while_the_old_ones_may_be_named_again() {
    let mut world = World::new("settle-keys-rival");
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let wish = world.signed(&world.owner, |state| {
        state.also_known_as = vec!["at://b.example".into()];
    });
    let theirs = world.next(&world.ours, |state| name_key(state, &next.signing.public()));
    world.keep(&wish, By::PlcChange).unwrap();
    world.take(&theirs);
    let had = world.before().signing_key();
    assert!(matches!(world.settle(), Settled::InTheWay(_)));
    assert_eq!(world.before().signing_key(), had);
    let settled = world.settle_by(&world.seen(), true).unwrap();
    assert!(matches!(settled, Settled::Dead { .. }));
    assert_eq!(world.before().signing_key(), Some(did_key(&next.signing)));
    world.post().unwrap();
}

/// A refusal in plain words is believed once, from the first run, for a change that no key
/// hangs on. An account whose leave is refused is not active again on that word alone: the
/// leave may have come all the same.
#[test]
fn an_operation_that_was_refused_goes_only_where_that_is_sure() {
    let refused = |world: &World| {
        let before = world.before();
        world.store.not_taken(&before, &world.seen(), NOW).unwrap()
    };
    let world = leaving("settle-refused");
    assert!(!refused(&world));
    assert!(!world.is_active());

    let mut world = World::new("settle-refused-change");
    let new = world.signed(&world.ours, |state| {
        state.also_known_as.push("at://b.example".into());
    });
    world.keep(&new, By::PlcChange).unwrap();
    assert!(refused(&world));
    assert_eq!(world.before().operation, None);
    assert!(!refused(&world), "there is none any more");
    // It was sent again: the first may have come and its answer been lost.
    world.keep(&new, By::PlcChange).unwrap();
    assert!(world.store.send_again(&world.before()).unwrap());
    assert!(!refused(&world));
    // Something follows the same one.
    let before = world.before();
    world.store.close_door(&before, true).unwrap();
    world.keep(&new, By::PlcChange).unwrap();
    world.send();
    assert!(!refused(&world));

    let world = handed_out("settle-refused-door");
    assert!(!refused(&world));
    let world = arriving("settle-refused-in", HANDLE);
    assert!(!refused(&world));
    let world = World::new("settle-refused-keys");
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let new = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    world.keep(&new, By::PlcChange).unwrap();
    assert!(!refused(&world));
    assert!(world.before().operation.is_some());
}

/// `--forget`, for one that the directory does not let be taken back.
#[test]
fn an_operation_is_forgotten_only_if_that_is_said() {
    let world = handed_out("settle-forget");
    let before = world.before();
    let closed = world.store.close_door(&before, false);
    assert!(matches!(closed, Err(Error::OnItsWay(_))));
    world.store.close_door(&before, true).unwrap();
    let now = world.before();
    assert_eq!((now.operation, now.door), (None, None));
    // Whoever has it can still send it, so the account is not made active.
    assert!(!world.is_active());
}

/// A `did:web` has no operations: the owner writes the document, and says so here.
#[test]
fn an_account_is_taken_up_or_let_go_by_its_document_alone() {
    let mut world = World::new("settle-web");
    let before = world.before();
    let left = world.store.left(&before, &world.seen(), NOW);
    assert!(matches!(left, Err(Error::StillNamed)));
    let account = world.account();
    world
        .store
        .create_app_password(&account, "one", false, NOW)
        .unwrap();
    let away = world.next(&world.owner, away);
    world.take(&away);
    let seen = world.seen();
    let taken = world.store.take_up(&before, &seen, NOW);
    assert!(matches!(taken, Err(Error::OtherKey)));
    assert_eq!(
        world.store.left(&before, &seen, NOW).unwrap(),
        Done::default()
    );
    assert!(!world.is_active());
    assert!(world.store.app_passwords(&account).unwrap().is_empty());
}

/// Two programs settle the same operation at once: what follows is done once.
#[test]
fn of_two_connections_only_one_settles_an_operation() {
    let mut world = arriving("settle-two", HANDLE);
    world.send();
    let stores = [world.another(), world.another()];
    let (before, seen) = (world.before(), world.seen());
    let done: Vec<Result<Settled, Error>> = std::thread::scope(|scope| {
        let running: Vec<_> = stores
            .into_iter()
            .map(|store| {
                let (before, seen) = (&before, &seen);
                scope.spawn(move || store.settle(before, seen, false, NOW))
            })
            .collect();
        running.into_iter().map(|one| one.join().unwrap()).collect()
    });
    let landed = |done: &&Result<Settled, Error>| matches!(done, Ok(Settled::Landed(_)));
    let moved = |done: &&Result<Settled, Error>| matches!(done, Err(Error::Moved));
    assert_eq!(done.iter().filter(landed).count(), 1, "{done:?}");
    assert_eq!(done.iter().filter(moved).count(), 1, "{done:?}");
    assert_eq!(told(&world, 0).len(), 4);
    assert_eq!(see(&world.did, &world.ledger.log(&world.did)), seen);
}
