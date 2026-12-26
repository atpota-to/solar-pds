//! An operation from before it is sent until it is known what became of it, against the
//! strict PLC directory: its answers come late, are lost or come twice, something else is
//! done with the DID or with the store while it is asked, and the store is closed and opened
//! between any two steps.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod identity_support;

use identity_support::did::{
    HERE, THERE, World, a_key, away, come_here, did_key, name_key, see, way_in, way_out,
};
use identity_support::{Home, Plc, call, next};
use solarpds_drisl::Value;
use solarpds_repo::SigningKey;
use solarpds_repo::plc::{self, State};
use solarpds_server::identity::{End, Halt, PAUSES, Place, key_of_ours};
use solarpds_server::{App, Config};
use solarpds_store::{By, Copied, Error, Maker, PowerState, Seen, Settled};
use solarpds_testkit::plc::{Answer, How, json};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const HOUR: Duration = Duration::from_secs(3600);
const NAME: &str = "other.example.org";

/// `plc change --handle`, signed by this key.
fn change_by(home: &Home, handle: &str, by: &SigningKey) -> Result<End, Halt> {
    home.with(|s| {
        s.carry_out(&home.did, By::PlcChange, &mut |now| {
            let mut state = now.state.clone().ok_or("it was ended")?;
            if state.handle() == Some(handle) {
                return Ok(None);
            }
            call(&mut state, handle);
            Ok(Some(after(&now.log, by, &state)))
        })
    })
}

fn change(home: &Home, handle: &str) -> Result<End, Halt> {
    change_by(home, handle, &home.ours)
}

/// The same for new keys: those that wait here.
fn change_keys(home: &Home) -> Result<End, Halt> {
    let keys = home.store.next_keys_or_new(&home.did).unwrap();
    home.with(|s| {
        s.carry_out(&home.did, By::PlcChange, &mut |now| {
            let mut state = now.state.clone().ok_or("it was ended")?;
            if state.signing_key() == Some(&did_key(&keys.signing)) {
                return Ok(None);
            }
            name_key(&mut state, &keys.signing.public());
            Ok(Some(after(&now.log, &home.ours, &state)))
        })
    })
}

/// `move-out`, after it has copied everything.
fn move_out(home: &Home) -> Result<End, Halt> {
    let run = [7; 16];
    match home
        .store
        .hold_writes(&home.did, &run, false, home.now.get())
    {
        Ok(()) | Err(Error::OnItsWay(Maker::MoveOut)) => {}
        Err(why) => return Err(why.into()),
    }
    let copied = Copied {
        run,
        commit: home.account().commit,
        preferences: None,
    };
    home.with(|s| {
        s.carry_out(&home.did, By::MoveOut(&copied), &mut |now| {
            let mut state = now.state.clone().ok_or("it was ended")?;
            away(&mut state);
            Ok(Some(after(&now.log, &home.ours, &state)))
        })
    })
}

fn after(log: &[Value], by: &SigningKey, state: &State) -> Value {
    identity_support::did::follow(log, by, state)
}

/// Takes back what moves the account.
fn close(home: &Home, forget: bool) -> Result<End, Halt> {
    home.with(|s| s.take_back(&home.did, false, None, forget))
}

/// What became of an operation, if that is known.
#[track_caller]
fn settled(end: Result<End, Halt>) -> Settled {
    match end {
        Ok(End::Settled(ending)) => ending.settled,
        other => panic!("{other:?}"),
    }
}

#[track_caller]
fn has_landed(end: Result<End, Halt>) {
    let settled = settled(end);
    assert!(matches!(settled, Settled::Landed(_)), "{settled:?}");
}

#[track_caller]
fn stays(end: Result<End, Halt>) -> String {
    match end {
        Ok(End::Stays(why)) => why,
        other => panic!("{other:?}"),
    }
}

/// The directory does what it is asked, and the answer is lost.
fn is_lost() -> How {
    How::DoesAndSays(Answer::timeout())
}

/// The operations are given as they were, however many are there by now.
fn as_before(log: &[Value]) -> How {
    How::Says(Answer::json(200, json(&Value::Array(log.to_vec()))))
}

#[test]
fn a_change_is_kept_before_it_is_sent_and_done_once_it_shows() {
    let home = Home::new("settling-change");
    let beside = Arc::new(Mutex::new(home.beside()));
    let (did, was_kept) = (home.did.clone(), Arc::new(AtomicBool::new(false)));
    let seen = was_kept.clone();
    home.plc.twist(move |_, asked| {
        if asked.is_post() {
            let kept = beside.lock().unwrap().before(&did).unwrap().operation;
            let kept = kept.expect("it is sent and not kept");
            assert_eq!(kept.signed.bytes(), encoded(&asked.op()));
            seen.store(true, Ordering::Relaxed);
        }
        How::Usual
    });
    has_landed(change(&home, NAME));
    assert!(was_kept.load(Ordering::Relaxed));
    assert!(!home.is_out());
    assert_eq!(home.account().handle.as_deref(), Some(NAME));
    assert_eq!(home.pauses.get(), 0);
    assert_eq!(home.plc.asked(), ["GET /log", "POST", "GET /log"]);
    // All is as it should be.
    assert!(matches!(change(&home, NAME), Ok(End::Nothing)));
}

fn encoded(op: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    assert!(op.encode(&mut bytes));
    bytes
}

#[test]
fn an_answer_that_is_late_is_waited_for_and_not_taken_for_a_no() {
    let home = Home::new("settling-late");
    let log = home.log();
    // It shows after the last pause.
    let late = Arc::new(AtomicUsize::new(PAUSES.len()));
    let (left, old) = (late.clone(), log.clone());
    home.plc.twist(move |there, asked| {
        let is_after = there.log(asked.did()).len() > old.len();
        if !asked.is_post() && is_after && left.load(Ordering::Relaxed) > 0 {
            left.fetch_sub(1, Ordering::Relaxed);
            return as_before(&old);
        }
        How::Usual
    });
    has_landed(change(&home, NAME));
    assert_eq!(home.pauses.get(), PAUSES.len());
    // It does not show at all, and the first answer is lost as well.
    late.store(PAUSES.len() + 1, Ordering::Relaxed);
    let old = home.log();
    let mut is_first = true;
    home.plc.twist(move |_, asked| match asked.is_post() {
        true if std::mem::take(&mut is_first) => is_lost(),
        true => How::Usual,
        false => as_before(&old),
    });
    stays(change(&home, "third.example.org"));
    assert!(home.is_out());
    let kept = home.before().operation.unwrap();
    // The same again, with the store closed between, sends the same bytes. The directory
    // has them, says no to them, and that is not believed.
    home.plc.asked();
    let old = home.log();
    home.plc.twist(move |_, asked| match asked.is_post() {
        true => How::Usual,
        false => as_before(&old[..old.len() - 1]),
    });
    let why = stays(change(&home, "third.example.org"));
    assert!(why.contains("400"), "{why}");
    let again = home.before().operation.unwrap();
    assert_eq!(again.signed, kept.signed);
    home.plc.usual();
    has_landed(change(&home, "third.example.org"));
    assert_eq!(home.log().len(), 3);
    assert_eq!(home.account().handle.as_deref(), Some("third.example.org"));
}

#[test]
fn an_answer_that_is_lost_is_found_out_by_reading_back() {
    let home = Home::new("settling-lost");
    home.plc.twist(|_, asked| match asked.is_post() {
        true => is_lost(),
        false => How::Usual,
    });
    has_landed(change(&home, NAME));
    // What never got there stays, and goes on.
    home.plc.twist(|_, asked| match asked.is_post() {
        true => How::HangsUp,
        false => How::Usual,
    });
    let why = stays(move_out(&home));
    assert!(why.contains("`solarpds move-out`"), "{why}");
    assert!(!home.is_active());
    home.plc.usual();
    has_landed(home.with(|s| s.go_on(&home.did)));
    assert!(!home.is_active());
    assert_eq!(home.state_now().pds(), Some(THERE));
    assert_eq!(home.log().len(), 3);
}

#[test]
fn one_that_something_between_sends_twice_has_landed_whatever_the_second_answer_is() {
    let home = Home::new("settling-twice");
    home.plc.twist(|there, asked| {
        if asked.is_post() {
            let first = there.ledger().answer("POST", &asked.path, &asked.body);
            assert_eq!(first.status, 200);
        }
        How::Usual
    });
    has_landed(change(&home, NAME));
    has_landed(change_keys(&home));
    has_landed(move_out(&home));
    assert_eq!(home.log().len(), 4);
}

/// The directory says no to what is sent and does nothing.
fn no(home: &Home) {
    home.plc.twist(|_, asked| match asked.is_post() {
        true => How::Says(Answer::refusal(400, "Too many operations within last hour")),
        false => How::Usual,
    });
}

#[test]
fn a_plain_no_is_believed_only_where_nothing_hangs_on_it() {
    let home = Home::new("settling-no");
    no(&home);
    // A name.
    let Ok(End::Refused(why)) = change(&home, NAME) else {
        panic!();
    };
    assert!(why.contains("Too many operations"), "{why}");
    assert!(!home.is_out());
    // A key.
    let why = stays(change_keys(&home));
    assert!(why.contains("Too many operations"), "{why}");
    assert!(home.is_out());
    home.plc.usual();
    has_landed(change_keys(&home));
    // A name again, sent for the second time.
    home.plc.twist(|_, asked| match asked.is_post() {
        true => How::HangsUp,
        false => How::Usual,
    });
    stays(change(&home, NAME));
    no(&home);
    stays(change(&home, NAME));
    assert!(home.is_out());
}

#[test]
fn a_leave_that_is_refused_is_taken_back_so_that_it_can_never_land() {
    let mut home = Home::new("settling-no-leave");
    // Only what leaves is refused.
    let refused = Arc::new(Mutex::new(None));
    let kept = refused.clone();
    home.plc.twist(move |_, asked| {
        if asked.is_post() && plc::state_of(&asked.op()).unwrap().pds() == Some(THERE) {
            *kept.lock().unwrap() = Some(asked.op());
            return How::Says(Answer::refusal(400, "no"));
        }
        How::Usual
    });
    let was = home.state_now();
    assert!(matches!(move_out(&home), Ok(End::Refused(_))));
    assert!(home.is_active() && !home.is_out());
    home.post().unwrap();
    assert_eq!((home.state_now(), home.log().len()), (was, 2));
    let leave = refused.lock().unwrap().take().unwrap();
    let did = home.did.clone();
    assert!(home.plc.directory.ledger().take(&did, &leave).is_err());

    // It says no to that as well: nobody knows, so it stays, and the account is shut.
    no(&home);
    let why = stays(move_out(&home));
    assert!(why.contains("Too many operations"), "{why}");
    assert!(home.is_out() && !home.is_active());
    stays(close(&home, false));
    home.reopen();
    assert!(home.is_out() && !home.is_active());
    // Until the owner says so. The account stays as it is, since it can still land.
    assert!(matches!(close(&home, true), Ok(End::LetGo(Maker::MoveOut))));
    assert!(!home.is_out() && !home.is_active());
}

#[test]
fn an_operation_is_taken_back_by_one_that_says_what_was_so_before() {
    let mut home = Home::new("settling-back");
    let sent = Arc::new(Mutex::new(Vec::new()));
    // Neither what leaves nor the first that takes it back gets there.
    let (all, mut left) = (sent.clone(), 2);
    home.plc.twist(move |_, asked| {
        if asked.is_post() {
            all.lock().unwrap().push(asked.op());
            if left > 0 {
                left -= 1;
                return How::HangsUp;
            }
        }
        How::Usual
    });
    let was = home.state_now();
    stays(move_out(&home));
    stays(close(&home, false));
    assert!(home.is_out());
    home.reopen();
    let back = settled(close(&home, false));
    assert_eq!(
        back,
        Settled::Dead {
            is_active_again: true
        }
    );
    assert!(home.is_active() && !home.is_out());
    home.post().unwrap();
    assert_eq!((home.state_now(), home.log().len()), (was, 2));
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[1], sent[2]);
    // What leaves cannot land any more.
    let did = home.did.clone();
    let late = home.plc.directory.ledger().take(&did, &sent[0]);
    assert!(late.is_err());
}

#[test]
fn what_has_landed_is_not_taken_back() {
    let home = Home::new("settling-back-late");
    home.plc.twist(|_, asked| match asked.is_post() {
        true => is_lost(),
        false => How::HangsUp,
    });
    // It cannot even be asked for.
    assert!(matches!(change(&home, NAME), Err(Halt::Unread(_))));
    let log = home.log();
    home.plc.twist(move |_, asked| match asked.is_post() {
        true => is_lost(),
        false => as_before(&log),
    });
    stays(move_out(&home));
    home.plc.usual();
    has_landed(close(&home, false));
    assert!(!home.is_active() && !home.is_out());
    assert_eq!(home.log().len(), 2);
    // With nothing on its way there is nothing to take back.
    assert!(matches!(close(&home, true), Ok(End::Nothing)));
}

#[test]
fn one_that_is_taken_back_needs_the_key_that_signed_it() {
    let home = Home::new("settling-back-key");
    no(&home);
    let keys = home.store.next_keys_or_new(&home.did).unwrap();
    let end = home.with(|s| {
        s.carry_out(&home.did, By::PlcChange, &mut |now| {
            let mut state = now.state.clone().unwrap();
            name_key(&mut state, &keys.signing.public());
            Ok(Some(after(&now.log, &home.owner, &state)))
        })
    });
    stays(end);
    home.plc.usual();
    let back = |key| home.with(|s| s.take_back(&home.did, true, key, false));
    let Err(Halt::Unfit(why)) = back(None) else {
        panic!();
    };
    assert!(why.contains("--key"), "{why}");
    // Nor by the command for something else.
    assert!(matches!(
        close(&home, false),
        Err(Halt::Store(Error::OnItsWay(Maker::PlcChange)))
    ));
    let is_back = settled(back(Some(&home.owner)));
    assert!(matches!(is_back, Settled::Dead { .. }));
    assert!(home.is_active());
    home.post().unwrap();
}

#[test]
fn an_arrival_is_let_go_of_and_the_account_finishes_it_if_it_lands_after_all() {
    let plc = Plc::start();
    let home = arriving("settling-arrive", &plc);
    let op = arrival(&home);
    no(&home);
    stays(arrive(&home, &op));
    plc.usual();
    assert!(matches!(close(&home, false), Ok(End::LetGo(Maker::LetIn))));
    assert!(!home.is_out());
    assert_eq!(home.store.door(&home.did, home.now.get()).unwrap(), None);
    // The old server's tool sends it all the same.
    plc.directory.take(&home.did, &op);
    let now = home.with(|s| s.ready(&home.did)).unwrap();
    let store = &home.store;
    store
        .take_up(&now.before, &now.seen, home.now.get())
        .unwrap();
    assert!(home.is_active());
}

/// An account that is coming in, with keys here and a door that is open.
fn arriving(name: &str, plc: &Plc) -> Home {
    let mut home = Home::elsewhere(name, plc);
    let keys = home.store.next_keys_or_new(&home.did).unwrap();
    home.store
        .create_account_with_kem(&home.did, &keys.signing, &keys.kem, home.now.get())
        .unwrap();
    home.store.deactivate(&home.did, home.now.get()).unwrap();
    let mut terms = way_in();
    terms.directory.clone_from(&plc.directory.url);
    let (before, seen) = (home.before(), see(&home.did, &home.log()));
    home.store
        .open_door(&before, &seen, &terms, None, false, home.now.get())
        .unwrap();
    home.reopen();
    home
}

/// The operation that the old server signs for it.
fn arrival(home: &Home) -> Value {
    let signing = home.before().signing.unwrap();
    next(&home.plc.directory, &home.did, &a_key(40), |state| {
        come_here(state, &signing, &home.ours);
    })
}

/// Brings it to the door.
fn arrive(home: &Home, op: &Value) -> Result<End, Halt> {
    home.with(|s| {
        s.carry_out(&home.did, By::LetIn, &mut |now| {
            // Asked again once it has landed, it is active by then.
            Ok((!now.log.contains(op)).then(|| op.clone()))
        })
    })
}

#[test]
fn an_arrival_makes_the_account_active_and_another_takes_its_place() {
    let plc = Plc::start();
    let home = arriving("settling-arrive-active", &plc);
    let first = arrival(&home);
    no(&home);
    stays(arrive(&home, &first));
    // Another code of the old server gave another operation.
    let signing = home.before().signing.unwrap();
    let second = next(&plc.directory, &home.did, &a_key(40), |state| {
        come_here(state, &signing, &home.ours);
        state.also_known_as.push("https://me.example.com".into());
    });
    plc.usual();
    has_landed(arrive(&home, &second));
    assert!(home.is_active());
    home.post().unwrap();
    // Asked once more, there is nothing to do.
    assert!(matches!(arrive(&home, &second), Ok(End::Nothing)));
}

#[test]
fn a_command_that_was_cut_short_goes_on_with_the_bytes_that_are_kept() {
    // After it was kept, and after it was sent.
    for is_sent in [false, true] {
        let mut home = Home::new(&format!("settling-cut-{is_sent}"));
        let now = home.with(|s| s.seen(&home.did)).unwrap();
        let mut state = now.state.clone().unwrap();
        call(&mut state, NAME);
        let op = after(&now.log, &home.ours, &state);
        let kept = home.with(|s| s.keep(&now, &op, By::PlcChange)).unwrap();
        home.reopen();
        if is_sent {
            home.plc.directory.take(&home.did, &op);
        }
        // Whoever else comes is told whose it is, and nothing is sent for that.
        home.plc.asked();
        let other = home.with(|s| s.ready(&home.did));
        assert!(!home.plc.asked().contains(&"POST".to_owned()));
        if is_sent {
            other.unwrap();
            assert!(home.said.borrow()[0].contains("has landed"));
        } else {
            let why = other.unwrap_err().to_string();
            assert!(why.contains("`solarpds plc change`"), "{why}");
            has_landed(home.with(|s| s.go_on(&home.did)));
            assert_eq!(encoded(&home.log()[1]), kept.signed.bytes());
        }
        assert_eq!(home.account().handle.as_deref(), Some(NAME));
    }
}

#[test]
fn one_that_was_handed_out_is_never_sent_from_here() {
    let home = Home::new("settling-out");
    let store = &home.store;
    let mut terms = way_out();
    terms.directory.clone_from(&home.plc.directory.url);
    let (before, seen) = (home.before(), see(&home.did, &home.log()));
    let now = home.now.get();
    store
        .open_door(&before, &seen, &terms, None, false, now)
        .unwrap();
    let code = store.new_door_code(&home.did, now).unwrap();
    let op = next(&home.plc.directory, &home.did, &home.ours, away);
    home.with(|s| {
        let now = s.seen(&home.did).unwrap();
        s.keep(&now, &op, By::LetOut(&code)).unwrap();
    });
    home.plc.asked();
    let why = stays(home.with(|s| s.go_on(&home.did)));
    assert!(why.contains("whoever it was given to"), "{why}");
    assert_eq!(home.plc.asked(), ["GET /log"]);
    // It is taken back all the same.
    let is_back = settled(close(&home, false));
    assert_eq!(
        is_back,
        Settled::Dead {
            is_active_again: true
        }
    );
    let did = home.did.clone();
    assert!(home.plc.directory.ledger().take(&did, &op).is_err());
}

#[test]
fn what_follows_beside_it_by_a_lower_key_is_in_its_way_for_72_hours_and_an_hour() {
    let (owner, low) = (a_key(1), a_key(60));
    // Who does something else with the DID, and whether that is the end of what waits here.
    for (what, is_dead) in [("above", true), ("equal", true), ("below", false)] {
        let home = Home::new(&format!("settling-rival-{what}"));
        home.by_others(&home.owner, |state| {
            state.rotation_keys.push(did_key(&low));
        });
        no(&home);
        stays(change_keys(&home));
        home.plc.usual();
        let by = match what {
            "above" => &owner,
            "equal" => &home.ours,
            _ => &low,
        };
        home.by_others(by, |state| call(state, NAME));
        home.plc.asked();
        let settle = || home.with(|s| s.settle(&home.did)).unwrap().0;
        let dead = Settled::Dead {
            is_active_again: false,
        };
        if is_dead {
            assert_eq!(settle(), dead);
            // No age is asked where none is needed.
            assert_eq!(home.plc.asked(), ["GET /log"]);
            continue;
        }
        for hours in [0, 71, 1] {
            home.go_on(HOUR * hours);
            assert!(matches!(settle(), Settled::InTheWay(_)));
            assert_eq!(home.plc.asked(), ["GET /log", "GET /log/audit"]);
            assert!(home.is_out());
        }
        home.go_on(HOUR + Duration::from_secs(5));
        // Without an answer to that nobody knows.
        home.plc
            .twist(|_, asked| match asked.path.contains("audit") {
                true => How::Says(Answer::timeout()),
                false => How::Usual,
            });
        assert!(matches!(settle(), Settled::InTheWay(_)));
        home.plc.usual();
        assert_eq!(settle(), dead);
        home.post().unwrap();
    }
}

#[test]
fn one_that_undoes_what_a_lower_key_did_is_sent_and_lands() {
    let (home, low) = (Home::new("settling-undoes"), a_key(60));
    home.by_others(&home.owner, |state| {
        state.rotation_keys.push(did_key(&low));
    });
    no(&home);
    stays(change_keys(&home));
    home.plc.usual();
    home.by_others(&low, away);
    has_landed(home.with(|s| s.go_on(&home.did)));
    assert_eq!(home.log().len(), 3);
    home.post().unwrap();
}

#[test]
fn it_is_asked_anew_if_anything_changes_here_meanwhile() {
    let home = Home::new("settling-moved");
    let (did, now) = (home.did.clone(), home.now.get());
    // Another command makes the account inactive while the directory is asked for the first
    // time, and active while it is asked for the second.
    let (beside, mut times) = (home.beside(), 0);
    home.plc.twist(move |_, asked| {
        if !asked.is_post() {
            times += 1;
            match times {
                1 => beside.deactivate(&did, now).unwrap(),
                2 => beside.activate(&did, now).unwrap(),
                _ => {}
            }
        }
        How::Usual
    });
    has_landed(change(&home, NAME));
    let gets = |asked: Vec<String>| asked.iter().filter(|a| *a == "GET /log").count();
    assert_eq!(gets(home.plc.asked()), 4);

    // It never stops. Nothing is done, but what was read is known.
    home.by_others(&home.owner, |state| call(state, "third.example.org"));
    let (did, beside, mut is_on) = (home.did.clone(), home.beside(), true);
    home.plc.twist(move |_, _| {
        match is_on {
            true => beside.deactivate(&did, now).unwrap(),
            false => beside.activate(&did, now).unwrap(),
        }
        is_on = !is_on;
        How::Usual
    });
    assert!(matches!(
        change(&home, NAME),
        Err(Halt::Store(Error::Moved))
    ));
    assert_eq!(home.plc.asked(), ["GET /log"; 4]);
    let known = home.store.known(&home.did).unwrap().chain.unwrap();
    assert_eq!(known.links().len(), 3);
    assert_eq!(home.account().handle.as_deref(), Some(NAME));
}

#[test]
fn an_answer_that_is_older_than_one_before_is_not_acted_on() {
    let home = Home::new("settling-behind");
    let old = home.log();
    has_landed(change(&home, NAME));
    home.plc.twist(move |_, _| as_before(&old));
    assert!(matches!(
        change(&home, "third.example.org"),
        Err(Halt::Store(Error::Behind))
    ));
    assert!(matches!(
        home.with(|s| s.look(&home.did, HERE)),
        Err(Halt::Store(Error::Behind))
    ));
    assert!(!home.is_out());
}

#[test]
fn a_server_does_not_hold_the_store_while_the_directory_is_asked() {
    let home = Home::new("settling-server");
    let app = App::new(
        home.beside(),
        Config {
            hostname: "pds.example.com".into(),
        },
    )
    .unwrap();
    let shared = Arc::new(Mutex::new(app));
    let (there, asked) = (shared.clone(), Arc::new(AtomicUsize::new(0)));
    let times = asked.clone();
    let failed = Arc::new(OnceLock::new());
    let held = failed.clone();
    home.plc.twist(move |_, asked| {
        times.fetch_add(1, Ordering::Relaxed);
        if there.try_lock().is_err() {
            let _ = held.set(asked.path.clone());
        }
        How::Usual
    });
    let place = Place::Server(&shared);
    home.with_store(place, |s| {
        let end = s.carry_out(&home.did, By::PlcChange, &mut |now| {
            let mut state = now.state.clone().unwrap();
            if state.handle() == Some(NAME) {
                return Ok(None);
            }
            call(&mut state, NAME);
            Ok(Some(after(&now.log, &home.ours, &state)))
        });
        has_landed(end);
        s.look(&home.did, HERE).unwrap();
        s.ready(&home.did).unwrap();
        s.take_back(&home.did, false, None, false).unwrap();
    });
    assert_eq!(failed.get(), None);
    assert!(asked.load(Ordering::Relaxed) > 5);
}

#[test]
fn nothing_is_settled_or_kept_while_writes_are_closed() {
    let home = Home::new("settling-closed");
    no(&home);
    stays(change_keys(&home));
    home.plc.usual();
    home.store
        .set_power(PowerState::WindingDown, None, home.now.get())
        .unwrap();
    for end in [change(&home, NAME), home.with(|s| s.go_on(&home.did))] {
        assert!(matches!(end, Err(Halt::Store(Error::WritesClosed))));
    }
    assert_eq!(home.log().len(), 1);
    // A look is taken all the same, and leaves it alone.
    let look = home.with(|s| s.look(&home.did, HERE)).unwrap();
    assert_eq!((look.settled.is_some(), look.found), (false, None));
    assert!(home.is_out());
}

#[test]
fn a_door_and_what_is_on_its_way_go_by_the_directory_they_were_made_with() {
    let home = Home::new("settling-directory");
    no(&home);
    stays(change_keys(&home));
    home.plc.usual();
    let other = Plc::start();
    let nowhere = World::new("settling-directory-other");
    // Whoever settles it was given another directory, which has never heard of the DID.
    let settled = home.with(|s| {
        let s = solarpds_server::identity::Settling {
            directory: &other.directory.url,
            ..*s
        };
        assert!(s.seen(&nowhere.did).is_err());
        s.go_on(&home.did)
    });
    has_landed(settled);
    assert_eq!(other.asked(), ["GET /log"]);
}

#[test]
fn what_does_not_follow_the_chain_or_has_bad_keys_is_not_kept() {
    let home = Home::new("settling-checked");
    let now = home.with(|s| s.seen(&home.did)).unwrap();
    let state = now.state.clone().unwrap();
    let made = |change: &dyn Fn(&mut State), by: &SigningKey| {
        let mut state = state.clone();
        change(&mut state);
        after(&now.log, by, &state)
    };
    let six = |state: &mut State| {
        state.rotation_keys = (1..7).map(|n| did_key(&a_key(n))).collect();
    };
    let twice = |state: &mut State| {
        let key = state.rotation_keys[1].clone();
        state.rotation_keys.push(key);
    };
    let long = |state: &mut State| state.also_known_as.push("a".repeat(4000));
    for (op, why) in [
        (made(&|_| {}, &a_key(9)), "signature"),
        (made(&six, &home.ours), "one to five"),
        (made(&twice, &home.ours), "none twice"),
        (
            made(&|state| state.rotation_keys.clear(), &home.ours),
            "one to five",
        ),
        (made(&long, &home.ours), "too long"),
        (
            plc::sign(&state.operation(None), &home.ours).unwrap(),
            "prev",
        ),
    ] {
        let Err(Halt::Unfit(said)) = home.with(|s| s.keep(&now, &op, By::PlcChange)) else {
            panic!("{why}");
        };
        assert!(said.contains(why) && said.contains(&home.did), "{said}");
    }
    assert!(!home.is_out());
}

#[test]
fn the_key_of_ours_is_the_one_that_ranks_highest() {
    let home = Home::new("settling-ours");
    let keys = |keys: &[&SigningKey]| keys.iter().map(|key| did_key(key)).collect::<Vec<_>>();
    let store = &home.store;
    let found = |named: &[&SigningKey]| {
        let found = key_of_ours(store, &keys(named)).unwrap();
        found.map(|key| did_key(&key))
    };
    assert_eq!(found(&[&home.owner]), None);
    assert_eq!(found(&[&home.owner, &home.ours]), Some(did_key(&home.ours)));
}

#[test]
fn a_did_web_is_read_at_its_own_host() {
    let home = Home::new("settling-web");
    let did = "did:web:me.example.org";
    let mut state = home.state_now();
    let read = |document: Vec<u8>| {
        home.with(|s| {
            let s = solarpds_server::identity::Settling {
                read: &|url| {
                    assert_eq!(url, "https://me.example.org/.well-known/did.json");
                    Ok(document.clone())
                },
                ..*s
            };
            s.seen(did)
        })
    };
    let now = read(json(&plc::document(did, &state))).unwrap();
    assert_eq!(now.seen.chain.server(), Some(HERE));
    assert_eq!(now.seen.chain.signing_key(), state.signing_key());
    assert_eq!(now.seen.handle.as_deref(), state.handle());
    assert!(now.log.is_empty() && !now.is_ended());
    // Of another DID, or no document at all.
    state.also_known_as.clear();
    for (document, why) in [
        (
            json(&plc::document("did:web:example.org", &state)),
            "another DID",
        ),
        (b"<html>".to_vec(), "me.example.org"),
    ] {
        let Err(Halt::Unread(said)) = read(document) else {
            panic!("{why}");
        };
        assert!(said.contains(why), "{said}");
    }
    // One that is no domain is not asked for.
    let Err(Halt::Unread(_)) = home.with(|s| s.seen("did:web:example.org:me")) else {
        panic!();
    };
    assert_eq!(home.plc.asked(), [""; 0]);
}

#[test]
fn what_is_seen_is_checked() {
    let home = Home::new("settling-forged");
    let mut log = home.log();
    let mut state = home.state_now();
    away(&mut state);
    log.push(after(&log, &a_key(9), &state));
    home.plc.twist(move |_, _| as_before(&log));
    let Err(Halt::Unread(why)) = home.with(|s| s.settle(&home.did)) else {
        panic!();
    };
    assert!(why.contains(&home.did), "{why}");
    let seen: Seen = see(&home.did, &home.log());
    assert_eq!(seen.chain.server(), Some(HERE));
}
