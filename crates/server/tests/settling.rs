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
    HERE, NOW, THERE, World, a_key, away, come_here, did_key, name_key, see, way_in, way_out,
};
use identity_support::{Home, Plc, call, next};
use solarpds_drisl::Value;
use solarpds_repo::SigningKey;
use solarpds_repo::plc::{self, State};
use solarpds_server::identity::{Answers, End, Halt, PAUSES, Place, Settling, key_of_ours, told};
use solarpds_server::plc_directory::{self, SubmitError};
use solarpds_server::{App, Config};
use solarpds_store::{By, Copied, Error, Maker, PowerState, RecordWrite, Seen, Settled};
use solarpds_testkit::plc::{Answer, How, json};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const HOUR: Duration = Duration::from_secs(3600);
const NAME: &str = "other.example.org";

/// `plc change --handle`, signed by this key.
fn change_by(home: &Home, handle: &str, by: &SigningKey) -> Result<End, Halt> {
    home.with(|s| change_with(s, home, handle, by))
}

fn change_with(s: &Settling<'_>, home: &Home, handle: &str, by: &SigningKey) -> Result<End, Halt> {
    s.carry_out(&home.did, By::PlcChange, &mut |now| {
        let mut state = now.state.clone().ok_or("it was ended")?;
        if state.handle() == Some(handle) {
            return Ok(None);
        }
        call(&mut state, handle);
        Ok(Some(after(&now.log, by, &state)))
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

/// The command was cut off as its operation landed, and a server finds that out. Nobody who
/// runs the command again hears more than that there is nothing to do.
#[test]
fn a_look_says_what_a_command_would_have_said_of_what_is_left() {
    let looks_after = |name: &str, act: fn(&Home) -> Result<End, Halt>| {
        let home = Home::new(name);
        let log = home.log();
        home.plc.twist(move |_, asked| match asked.is_post() {
            true => is_lost(),
            false => as_before(&log),
        });
        stays(act(&home));
        home.plc.usual();
        let look = home.with(|s| s.look(&home.did, HERE)).unwrap();
        let (_, settled, told) = look.settled.unwrap();
        assert!(matches!(settled, Settled::Landed(_)), "{settled:?}");
        told
    };
    let left = looks_after("settling-left-keys", change_keys);
    assert!(left.contains("restart the server"), "{left}");
    assert!(left.contains("make a copy of the store"), "{left}");
    let left = looks_after("settling-left-out", move_out);
    assert!(left.contains("run it again"), "{left}");
    let left = looks_after("settling-left-none", |home| change(home, NAME));
    assert!(
        left.ends_with("names https://pds.example.com now"),
        "{left}"
    );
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

/// What somebody else did once an account had come is told of, whoever goes on with that. What
/// was done where it was before is nothing that this store was to know, whether that kept it from
/// coming or was what another code of the old server had it come by.
#[test]
fn what_was_done_after_an_arrival_is_told_of_and_what_was_done_instead_is_not() {
    for (first, by_others) in [(true, true), (true, false), (false, true)] {
        let home = arriving("settling-arrive-since", &Plc::start());
        let further = |name: &str| {
            let name = name.to_owned();
            move |state: &mut State| state.also_known_as.push(name)
        };
        let op = arrival(&home);
        no(&home);
        stays(arrive(&home, &op));
        if !by_others {
            let mut state = plc::state_of(&op).unwrap();
            further("https://me.example.com")(&mut state);
            stays(arrive(&home, &after(&home.log(), &a_key(40), &state)));
        }
        home.plc.usual();
        if first {
            home.plc.directory.take(&home.did, &op);
        }
        if by_others {
            let by = [a_key(40), home.ours.clone()];
            home.by_others(&by[usize::from(first)], further("https://else.example.com"));
        }
        let settled = settled(home.with(|s| s.go_on(&home.did)));
        assert_eq!(matches!(settled, Settled::Landed(_)), first);
        assert_eq!(home.is_active(), first);
        let found = home.store.known(&home.did).unwrap().found;
        assert_eq!(found.is_some(), first && by_others, "{found:?}");
    }
}

/// An account that is off and whose DID names its key: `recover` has it arrive where it is. What
/// somebody else did in the place of that is told of. That the account was elsewhere, and nobody
/// here is to know what was done there, is not so then.
#[test]
fn what_was_done_in_the_place_of_a_recovery_is_told_of() {
    let home = Home::new("settling-recover");
    home.store.deactivate(&home.did, home.now.get()).unwrap();
    let mut state = home.state_now();
    call(&mut state, NAME);
    let op = after(&home.log(), &home.ours, &state);
    let now = home.with(|s| s.seen(&home.did)).unwrap();
    home.with(|s| s.keep(&now, &op, By::Recover)).unwrap();
    home.by_others(&home.ours, |state| call(state, "thief.example.org"));
    home.with(|s| s.ready(&home.did)).unwrap();
    let found = home.store.known(&home.did).unwrap().found;
    assert!(found.is_some_and(|found| found.contains("knows nothing of")));
}

/// Keys that wait here come into use by whatever names them, and the DID is looked at once more
/// after that. By then it is known.
#[test]
fn what_brings_waiting_keys_into_use_is_told_of_if_it_is_not_from_here() {
    let home = Home::new("settling-waiting-keys");
    home.with(|s| s.ready(&home.did)).unwrap();
    let keys = home.store.next_keys_or_new(&home.did).unwrap();
    home.by_others(&home.ours, |state| {
        name_key(state, &keys.signing.public());
        state.also_known_as.push("https://else.example.com".into());
    });
    let now = home.with(|s| s.ready(&home.did)).unwrap();
    assert!(now.before.is_named_by(&now.seen));
    let found = home.store.known(&home.did).unwrap().found;
    assert!(found.is_some_and(|found| found.contains("knows nothing of")));
}

/// What was agreed to holds if another command here changed the DID since. It does not if
/// somebody else did, nor if the other command's own operation was lost over that.
#[test]
fn what_was_agreed_to_holds_over_what_was_done_here_and_over_nothing_else() {
    for is_lost in [false, true] {
        let home = Home::new("settling-agreed");
        let agreed = home.with(|s| s.ready(&home.did)).unwrap();
        if is_lost {
            let mut state = home.state_now();
            call(&mut state, NAME);
            let op = after(&agreed.log, &home.ours, &state);
            home.with(|s| s.keep(&agreed, &op, By::PlcChange)).unwrap();
            home.by_others(&home.ours, |state| {
                state.also_known_as.push("https://else.example.com".into());
            });
        } else {
            has_landed(change(&home, NAME));
        }
        let end = home.with(|s| {
            s.carry_out(&home.did, By::PlcChange, &mut |now| {
                s.is_as_agreed(&agreed, now).map(|()| None)
            })
        });
        assert_eq!(matches!(end, Err(Halt::Unfit(_))), is_lost, "{end:?}");
        let found = home.store.known(&home.did).unwrap().found;
        assert_eq!(found.is_some(), is_lost, "{found:?}");
    }
}

/// The same button pressed twice, or a page and a command at once: what one of them has land
/// while the other asks the directory is not somebody else's. What is somebody else's is found
/// all the same.
#[test]
fn what_another_command_here_has_land_meanwhile_is_not_taken_for_a_strangers() {
    // While the first is asked, or once it has read what is on its way.
    for (at, by_stranger) in [(1, false), (1, true), (2, false), (2, true)] {
        let home = Home::new("settling-meanwhile");
        let (did, ours) = (home.did.clone(), home.ours.clone());
        let (beside, now) = (home.beside(), home.now.get());
        let agreed = home.with(|s| s.ready(&home.did)).unwrap();
        if at == 2 {
            // One is on its way already, and lands now.
            let mut state = home.state_now();
            call(&mut state, "first.example.org");
            let op = after(&agreed.log, &home.ours, &state);
            home.with(|s| s.keep(&agreed, &op, By::PlcChange)).unwrap();
            home.plc.directory.take(&home.did, &op);
        }
        let mut times = 0;
        home.plc.twist(move |there, asked| {
            times += usize::from(!asked.is_post());
            // Only the first one's question, and not those that this makes by itself.
            if times == at && !asked.is_post() {
                times = 100;
                let settling = Settling {
                    place: Place::Store(&beside),
                    directory: &there.url,
                    read: &|url| panic!("{url} was read"),
                    now: &|| now,
                    say: &|_| {},
                    pause: &|_| {},
                    until: None,
                    answers: None,
                };
                let end = settling.carry_out(&did, By::PlcChange, &mut |now| {
                    let mut state = now.state.clone().ok_or("it was ended")?;
                    call(&mut state, NAME);
                    Ok(Some(after(&now.log, &ours, &state)))
                });
                has_landed(end);
                if by_stranger {
                    let op = next(there, &did, &ours, |state| {
                        state.also_known_as.push("https://else.example.com".into());
                    });
                    there.take(&did, &op);
                }
            }
            How::Usual
        });
        let there = home.with(|s| s.ready(&home.did)).unwrap();
        assert_eq!(there.log.len(), home.log().len());
        let found = home.store.known(&home.did).unwrap().found;
        let said = home.said.borrow();
        let alarm = said.iter().any(|line| line.contains("knows nothing of"));
        assert_eq!(
            (found.is_some(), alarm),
            (by_stranger, by_stranger),
            "{said:?}"
        );
    }
}

/// A server looks as it starts and once a day, and somebody may press a button meanwhile. What
/// was on its way as the look began is over then, and the next has landed: neither is somebody
/// else's.
#[test]
fn a_look_does_not_take_what_was_done_here_meanwhile_for_a_strangers() {
    // While what is on its way is settled, or once that is over.
    for (at, by_stranger) in [(1, false), (1, true), (2, false), (2, true)] {
        let home = Home::new("settling-look-meanwhile");
        let (did, ours) = (home.did.clone(), home.ours.clone());
        let (beside, now) = (home.beside(), home.now.get());
        let agreed = home.with(|s| s.ready(&home.did)).unwrap();
        let mut state = home.state_now();
        call(&mut state, "first.example.org");
        let op = after(&agreed.log, &home.ours, &state);
        home.with(|s| s.keep(&agreed, &op, By::PlcChange)).unwrap();
        home.plc.directory.take(&home.did, &op);
        let mut times = 0;
        home.plc.twist(move |there, asked| {
            times += usize::from(!asked.is_post());
            if times == at && !asked.is_post() {
                times = 100;
                let settling = Settling {
                    place: Place::Store(&beside),
                    directory: &there.url,
                    read: &|url| panic!("{url} was read"),
                    now: &|| now,
                    say: &|_| {},
                    pause: &|_| {},
                    until: None,
                    answers: None,
                };
                settling.ready(&did).unwrap();
                has_landed(settling.carry_out(&did, By::PlcChange, &mut |now| {
                    let mut state = now.state.clone().ok_or("it was ended")?;
                    call(&mut state, NAME);
                    Ok(Some(after(&now.log, &ours, &state)))
                }));
                if by_stranger {
                    let op = next(there, &did, &ours, |state| {
                        state.also_known_as.push("https://else.example.com".into());
                    });
                    there.take(&did, &op);
                }
            }
            How::Usual
        });
        let look = home.with(|s| s.look(&home.did, HERE)).unwrap();
        let found = home.store.known(&home.did).unwrap().found;
        assert_eq!(look.found, found);
        assert_eq!(found.is_some(), by_stranger, "{at}: {found:?}");
        assert_eq!(home.log().len(), 3 + usize::from(by_stranger));
    }
}

/// What somebody else did beside one that is on its way is told of whether that one is dead by
/// it or stays, and by each look after that.
#[test]
fn a_look_tells_of_what_was_done_beside_what_is_on_its_way() {
    for what in ["nothing", "equal", "below"] {
        let home = Home::new(&format!("settling-look-beside-{what}"));
        let low = a_key(60);
        home.by_others(&home.owner, |state| {
            state.rotation_keys.push(did_key(&low));
        });
        // That one is known, and nothing that anybody is told of again.
        home.with(|s| s.ready(&home.did)).unwrap();
        home.store
            .keys_are_right(&home.did, &home.state_now().rotation_keys)
            .unwrap();
        no(&home);
        stays(change_keys(&home));
        home.plc.usual();
        match what {
            "nothing" => {}
            "equal" => home.by_others(&home.ours, |state| call(state, NAME)),
            _ => home.by_others(&low, |state| call(state, NAME)),
        }
        for _ in 0..3 {
            let look = home.with(|s| s.look(&home.did, HERE)).unwrap();
            assert_eq!(look.found.is_some(), what != "nothing", "{what}");
            assert_eq!(home.store.known(&home.did).unwrap().found, look.found);
        }
        assert_eq!(home.is_out(), what != "equal", "{what}");
    }
}

/// A command that asks nothing can go on top of what somebody else did, and is no yes to it: a
/// key that nobody here put in does not pass for agreed to by that.
#[test]
fn a_key_that_another_command_only_went_over_is_not_agreed_to() {
    let home = Home::new("settling-agreed-keys");
    has_landed(change(&home, "first.example.org"));
    let agreed = home.with(|s| s.ready(&home.did)).unwrap();
    home.by_others(&home.ours, |state| {
        state.rotation_keys.push(did_key(&a_key(9)));
    });
    has_landed(home.with(|s| {
        s.carry_out(&home.did, By::SpacesOn, &mut |now| {
            let mut state = now.state.clone().ok_or("it was ended")?;
            call(&mut state, NAME);
            Ok(Some(after(&now.log, &home.ours, &state)))
        })
    }));
    let end = home.with(|s| {
        s.carry_out(&home.did, By::PlcChange, &mut |now| {
            s.is_as_agreed(&agreed, now).map(|()| None)
        })
    });
    assert!(matches!(end, Err(Halt::Unfit(_))), "{end:?}");
    assert!(home.store.known(&home.did).unwrap().found.is_some());
}

/// A move that was lost, and somebody else who took the account to a server of theirs in its
/// place: whoever calls the move off hears what has the account back, as there are 72 hours
/// for it. Not where the account still has its key here.
#[test]
fn a_lost_move_names_the_way_back_if_the_account_was_taken() {
    for is_taken in [true, false] {
        let home = Home::new("settling-taken");
        no(&home);
        stays(move_out(&home));
        home.plc.usual();
        home.by_others(&home.ours, |state| {
            call(state, "else.example.com");
            if is_taken {
                name_key(state, &a_key(9).public());
            }
        });
        let ending = match close(&home, false) {
            Ok(End::Settled(ending)) => ending,
            other => panic!("{other:?}"),
        };
        let said = told(
            &home.did,
            &ending.operation,
            &ending.settled,
            &ending.now.seen,
        );
        assert!(said.contains("can never land"), "{said}");
        assert_eq!(said.contains("solarpds recover"), is_taken, "{said}");
        assert_eq!(home.is_active(), !is_taken);
    }
}

/// The directory is needed only for what may still land and has to be undone there.
#[test]
fn what_needs_no_directory_is_closed_without_one() {
    let mut home = Home::new("settling-close-alone");
    home.open(&way_out());
    home.plc.twist(|_, _| How::Says(Answer::timeout()));
    assert!(matches!(close(&home, false), Ok(End::Nothing)));
    assert_eq!(home.store.door(&home.did, home.now.get()).unwrap(), None);
    assert!(home.plc.asked().is_empty());

    let plc = Plc::start();
    let coming = arriving("settling-close-arrival", &plc);
    let op = arrival(&coming);
    no(&coming);
    stays(arrive(&coming, &op));
    plc.twist(|_, _| How::Says(Answer::timeout()));
    let gone = close(&coming, false);
    assert!(matches!(gone, Ok(End::LetGo(Maker::LetIn))), "{gone:?}");
    assert!(!coming.is_out());

    // What leaves stays, and it is said why.
    no(&home);
    stays(move_out(&home));
    home.reopen();
    home.plc.twist(|_, _| How::Says(Answer::timeout()));
    assert!(matches!(close(&home, false), Err(Halt::Unread(_))));
    assert!(home.is_out());
    // Nor is another command's closed by this one.
    assert!(matches!(
        home.with(|s| s.take_back(&home.did, true, None, false)),
        Err(Halt::Store(Error::OnItsWay(Maker::MoveOut)))
    ));
}

/// What does not read stops everything that is done with the account, and only the owner can
/// say that it is to go.
#[test]
fn what_does_not_read_goes_only_if_that_is_said() {
    let home = Home::new("settling-odd");
    let beside = rusqlite::Connection::open(home.path()).unwrap();
    beside
        .execute(
            "INSERT INTO secret (name, value) VALUES ('operation:' || ?1, x'a1616101')",
            [&home.did],
        )
        .unwrap();
    let why = close(&home, false).unwrap_err().to_string();
    assert!(why.contains("--close --forget"), "{why}");
    assert!(matches!(close(&home, true), Ok(End::Nothing)));
    assert!(
        home.said
            .borrow()
            .iter()
            .any(|line| line.contains(&home.did))
    );
    has_landed(change(&home, NAME));
}

/// A change that was refused, and came late all the same, or that another program made: the
/// command that wants the very same has nothing to send, and the store has it all the same.
#[test]
fn a_change_that_the_did_has_already_comes_into_the_store() {
    let home = Home::new("settling-there-already");
    home.by_others(&home.owner, |state| call(state, NAME));
    assert_ne!(home.account().handle.as_deref(), Some(NAME));
    assert!(matches!(change(&home, NAME), Ok(End::Nothing)));
    assert_eq!(home.log().len(), 2);
    assert_eq!(home.account().handle.as_deref(), Some(NAME));
    // Once. And nothing comes into one that is not active, or is with somebody else.
    let events = home.events();
    assert!(matches!(change(&home, NAME), Ok(End::Nothing)));
    assert_eq!(home.events(), events);
    home.by_others(&home.owner, |state| {
        call(state, "third.example.org");
        name_key(state, &a_key(9).public());
    });
    assert!(matches!(
        change(&home, "third.example.org"),
        Ok(End::Nothing)
    ));
    assert_eq!(home.account().handle.as_deref(), Some(NAME));
    assert!(home.is_active());
}

/// The owner has the account back twice, and the first of the two operations lands: the
/// second never can, and the account is active or it is said how it gets so.
#[test]
fn an_arrival_that_is_not_needed_any_more_says_what_is_left_to_do() {
    let home = Home::new("settling-twice-back");
    let first = home.log();
    let back = |n: u8| {
        let mut state = home.state();
        state.rotation_keys.insert(1, did_key(&a_key(n)));
        after(&first, &home.owner, &state)
    };
    home.by_others(&home.ours, |state| {
        state.rotation_keys = vec![did_key(&a_key(66))]
    });
    home.store.deactivate(&home.did, home.now.get()).unwrap();
    let recover = |op: &Value| {
        home.with(|s| s.carry_out(&home.did, By::Recover, &mut |_| Ok(Some(op.clone()))))
    };
    no(&home);
    stays(recover(&back(70)));
    stays(recover(&back(71)));
    home.plc.usual();
    home.plc.directory.take(&home.did, &back(70));
    let Ok(End::Settled(ending)) = home.with(|s| s.go_on(&home.did)) else {
        panic!();
    };
    let kept = &ending.operation;
    let said = told(&home.did, kept, &ending.settled, &ending.now.seen);
    assert!(said.contains("solarpds activate"), "{said}");
}

/// Anybody with a pass can have a server ask the directory. So it remembers what that said.
#[test]
fn an_answer_from_before_does_until_something_is_done_with_the_did() {
    let home = Home::new("settling-answers");
    let answers = Answers::new();
    let with = |act: &dyn Fn(&Settling<'_>)| {
        home.with(|s| {
            act(&Settling {
                answers: Some(&answers),
                ..*s
            });
        });
    };
    with(&|s| {
        s.seen(&home.did).unwrap();
        s.ready(&home.did).unwrap();
    });
    assert_eq!(home.plc.asked(), ["GET /log"]);
    // What is sent is read back from the directory itself, as often as that takes.
    let before = home.log();
    let late = AtomicUsize::new(2);
    home.plc.twist(move |_, asked| {
        let is_late = |n: usize| n.checked_sub(1);
        if asked.is_post() || late.fetch_update(SeqCst, SeqCst, is_late).is_err() {
            return How::Usual;
        }
        as_before(&before)
    });
    with(&|s| has_landed(change_with(s, &home, NAME, &home.ours)));
    let thrice = ["GET /log"; 3];
    assert_eq!(home.plc.asked(), [&["POST"], &thrice[..]].concat());
    // A command beside the server has it changed again. The store knows of it, and that the
    // answer from before is none any more.
    home.plc.usual();
    has_landed(change(&home, "third.example.org"));
    home.plc.asked();
    with(&|s| {
        let now = s.ready(&home.did).unwrap();
        assert_eq!(now.seen.handle.as_deref(), Some("third.example.org"));
    });
    assert_eq!(home.plc.asked(), ["GET /log"]);
}

/// A server has only so long for an answer, whether it reads or sends.
#[test]
fn what_is_sent_is_waited_for_no_longer_than_what_is_read() {
    let home = Home::new("settling-bounded");
    home.plc.twist(|_, asked| {
        if asked.is_post() {
            std::thread::sleep(Duration::from_secs(8));
        }
        How::HangsUp
    });
    let asked = Instant::now();
    let log = home.log();
    let mut state = home.state_now();
    call(&mut state, NAME);
    let op = after(&log, &home.ours, &state);
    let until = Some(asked + Duration::from_millis(300));
    let sent = plc_directory::submit_by(&home.plc.directory.url, &home.did, &op, until);
    assert!(matches!(sent, Err(SubmitError::Unknown(_))), "{sent:?}");
    assert!(asked.elapsed() < Duration::from_secs(4));
    // The same for whoever goes on with what is kept.
    home.plc.usual();
    no(&home);
    stays(change_keys(&home));
    home.plc.twist(|_, asked| {
        if asked.is_post() {
            std::thread::sleep(Duration::from_secs(8));
        }
        How::Usual
    });
    let asked = Instant::now();
    home.with(|s| {
        let until = Some(Instant::now() + Duration::from_secs(1));
        stays(Settling { until, ..*s }.go_on(&home.did));
    });
    assert!(asked.elapsed() < Duration::from_secs(5));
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

/// `plc change` by the owner's key, which puts this one in its place, and perhaps a handle. It
/// follows the first operation, so that nothing that a lower key signed since can be undone by
/// the key that goes, and the change with it.
fn exchange(home: &Home, new: &SigningKey, handle: Option<&str>) -> Result<End, Halt> {
    home.with(|s| {
        s.carry_out(&home.did, By::PlcChange, &mut |now| {
            let mut state = now.state.clone().ok_or("it was ended")?;
            if state.rotation_keys[0] == did_key(new) {
                return Ok(None);
            }
            state.rotation_keys[0] = did_key(new);
            if let Some(handle) = handle {
                call(&mut state, handle);
            }
            Ok(Some(after(&now.log[..1], &home.owner, &state)))
        })
    })
}

#[test]
fn a_change_that_undoes_what_a_lower_key_signed_loses_nothing_of_it() {
    let home = Home::new("settling-exchange");
    assert_eq!(home.with(|s| s.look(&home.did, HERE)).unwrap().found, None);
    has_landed(change(&home, NAME));
    let was = home.before().signing_key();
    has_landed(exchange(&home, &a_key(60), None));
    let is = home.state_now();
    assert_eq!(
        (is.handle(), is.signing_key()),
        (Some(NAME), was.as_deref())
    );
    assert_eq!(home.log().len(), 2);
    assert_eq!(home.account().handle.as_deref(), Some(NAME));
    assert_eq!(home.with(|s| s.look(&home.did, HERE)).unwrap().found, None);
}

#[test]
fn one_that_undoes_what_a_lower_key_signed_is_taken_back_to_what_was_so_then() {
    let home = Home::new("settling-exchange-back");
    assert_eq!(home.with(|s| s.look(&home.did, HERE)).unwrap().found, None);
    has_landed(change(&home, NAME));
    home.plc.twist(|_, asked| match asked.is_post() {
        true => How::Says(Answer::timeout()),
        false => How::Usual,
    });
    let why = stays(exchange(&home, &a_key(60), Some("third.example.org")));
    assert!(why.contains("does not show it yet"), "{why}");
    // The same command goes on with it, and the same is sent.
    let kept = home.before().operation.unwrap();
    stays(exchange(&home, &a_key(60), Some("third.example.org")));
    assert_eq!(home.before().operation.unwrap().signed, kept.signed);
    home.plc.usual();
    let was = home.state_now();
    let back = home.with(|s| s.take_back(&home.did, true, Some(&home.owner), false));
    assert!(matches!(settled(back), Settled::Dead { .. }));
    assert_eq!(home.state_now(), was);
    assert_eq!(home.log().len(), 2);
    assert!(
        home.plc
            .directory
            .ledger()
            .clone()
            .take(&home.did, &op_of(&kept))
            .is_err()
    );
    assert_eq!(home.with(|s| s.look(&home.did, HERE)).unwrap().found, None);
    assert_eq!(home.account().handle.as_deref(), Some(NAME));
}

fn op_of(kept: &solarpds_store::Operation) -> Value {
    Value::decode(kept.signed.bytes()).unwrap()
}

#[test]
fn a_plain_no_to_one_that_undoes_what_a_lower_key_signed_is_the_end_of_it() {
    let home = Home::new("settling-exchange-no");
    has_landed(change(&home, NAME));
    no(&home);
    let end = exchange(&home, &a_key(60), None);
    assert!(matches!(end, Ok(End::Refused(_))), "{end:?}");
    assert!(!home.is_out());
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

/// Once it is settled the store has nothing of it any more, so no later look could say it.
#[test]
fn a_look_says_what_it_has_settled_even_if_it_then_comes_to_nothing() {
    let home = Home::new("settling-said-once");
    let log = home.log();
    home.plc.twist(move |_, asked| match asked.is_post() {
        true => is_lost(),
        false => as_before(&log),
    });
    stays(change(&home, NAME));
    let times = AtomicUsize::new(0);
    home.plc
        .twist(move |_, _| match times.fetch_add(1, Ordering::Relaxed) {
            0 => How::Usual,
            _ => is_lost(),
        });
    let looked = home.with(|s| s.look(&home.did, HERE));
    assert!(matches!(looked, Err(Halt::Unread(_))), "{looked:?}");
    assert!(!home.is_out());
    let said = home.said.borrow();
    let landed = said.iter().filter(|line| line.contains("has landed"));
    assert_eq!(landed.count(), 1, "{said:?}");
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
    assert!(asked.load(Ordering::Relaxed) >= 5);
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
        let s = Settling {
            directory: &other.directory.url,
            ..*s
        };
        assert!(s.seen(&nowhere.did).is_err());
        s.go_on(&home.did)
    });
    has_landed(settled);
    assert_eq!(other.asked(), ["GET /log"]);
}

/// Whether a door is open is for the store to say. Its time stands still while a repo here
/// has a revision from the future.
#[test]
fn a_door_made_while_time_stands_still_goes_by_its_own_directory_too() {
    let home = Home::new("settling-door-ahead");
    let other = Plc::start();
    let mut record = Vec::new();
    let post = solarpds_drisl::from_json(br#"{"$type":"app.bsky.feed.post"}"#).unwrap();
    assert!(post.encode(&mut record));
    let write = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "from-next-year",
        record: &record,
    };
    let next_year = NOW + 365 * 24 * 3600 * 1_000_000;
    home.store.write(&home.did, &[write], next_year).unwrap();
    let has_it = || {
        let by_other = |s: &Settling<'_>| {
            let directory = &other.directory.url;
            Settling { directory, ..*s }.seen(&home.did).is_ok()
        };
        home.with(by_other)
    };
    assert!(!has_it());
    let there = home.with(|s| s.seen(&home.did)).unwrap();
    let mut terms = way_out();
    terms.directory.clone_from(&home.plc.directory.url);
    let (before, seen) = (&there.before, &there.seen);
    let opened = home.store.open_door(before, seen, &terms, None, true, NOW);
    let (door, _) = opened.unwrap();
    assert_eq!(home.store.door(&home.did, NOW).unwrap(), Some(door));
    assert!(has_it());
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
            let s = Settling {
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
