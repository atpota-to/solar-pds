//! What the commands and the server do with a DID's state: how patiently the PLC
//! directory is read back, what is known of an operation that was sent, and that this
//! says and waits only as whoever asks for it has it do.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::Value;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::{PAUSES, Sent, read_back, send_operation};
use solarpds_testkit::plc::{Answer, Directory, How, json};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// An address that nothing listens at.
const NOWHERE: &str = "http://127.0.0.1:1";

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[n; 32]).unwrap()
}

fn at(pds: &str) -> State {
    let rotation = vec![key(1).public().to_did_key()];
    State::new(rotation, &key(2).public(), "alice.example.com", pds)
}

/// A DID with its first operation.
fn begun() -> (String, Vec<Value>) {
    begun_with(&[1])
}

/// The same with these rotation keys, which the first signs with.
fn begun_with(keys: &[u8]) -> (String, Vec<Value>) {
    let mut state = at("https://one.example.com");
    state.rotation_keys = keys.iter().map(|n| key(*n).public().to_did_key()).collect();
    let genesis = plc::sign(&state.operation(None), &key(keys[0])).unwrap();
    (plc::did_for_genesis(&genesis).unwrap(), vec![genesis])
}

/// What was said and waited for while something was done.
#[derive(Default)]
struct Meanwhile {
    said: RefCell<Vec<String>>,
    waited: RefCell<Vec<Duration>>,
}

impl Meanwhile {
    fn say(&self, line: &str) {
        self.said.borrow_mut().push(line.to_owned());
    }

    fn pause(&self, wait: Duration) {
        self.waited.borrow_mut().push(wait);
    }
}

#[test]
fn it_is_read_back_until_it_shows_and_whoever_asks_does_the_waiting() {
    let wanted = at("https://two.example.com");
    // How often the directory still says what was before, and how long is waited for that.
    for late in 0..=PAUSES.len() + 1 {
        let (meanwhile, asked) = (Meanwhile::default(), Cell::new(0));
        let ask = || {
            asked.set(asked.get() + 1);
            Ok(Some(if asked.get() > late {
                wanted.clone()
            } else {
                at("https://one.example.com")
            }))
        };
        let found = read_back(
            &ask,
            "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
            &wanted,
            &|line| meanwhile.say(line),
            &|wait| meanwhile.pause(wait),
        );
        let waits = late.min(PAUSES.len());
        assert_eq!(*meanwhile.waited.borrow(), PAUSES[..waits]);
        assert_eq!(asked.get(), waits + 1);
        // One line, and none if there was nothing to wait for.
        let said = meanwhile.said.borrow();
        assert_eq!(said.len(), waits.min(1));
        assert!(said.iter().all(|line| {
            line == "waiting for the PLC directory to show what was sent for \
                     did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"
        }));
        // What it said last is given, though it is not what was wanted.
        let shows = found.unwrap().unwrap() == wanted;
        assert_eq!(shows, late <= PAUSES.len());
    }
}

#[test]
fn what_does_not_follow_the_chain_that_was_seen_is_not_sent() {
    let (did, log) = begun();
    let wanted = at("https://two.example.com");
    let last = plc::cid(&log[0]).unwrap();
    let follows = wanted.operation(Some(&last));
    let sends = |log: &[Value], op: Value, wanted: &State| {
        let meanwhile = Meanwhile::default();
        let sent = send_operation(
            NOWHERE,
            &did,
            log,
            op,
            wanted,
            &|line| meanwhile.say(line),
            &|wait| meanwhile.pause(wait),
        );
        assert!(meanwhile.said.borrow().is_empty() && meanwhile.waited.borrow().is_empty());
        let stop = sent.unwrap_err();
        assert_eq!(stop.sent, Sent::No, "{}", stop.why);
        stop.why
    };

    let by_another = plc::sign(&follows, &key(9)).unwrap();
    let why = sends(&log, by_another, &wanted);
    assert!(why.contains("does not follow its chain"), "{why}");

    let op = plc::sign(&follows, &key(1)).unwrap();
    let why = sends(&log, op.clone(), &at("https://three.example.com"));
    assert!(why.contains("does not say what was asked of it"), "{why}");

    // This one would go, if anything were there to take it.
    let why = sends(&log, op, &wanted);
    assert!(why.contains("sending"), "{why}");
}

/// Sends an operation for a DID that whoever sends it has seen this log of. Gives what
/// came of it, how many times was waited for it, and what was said meanwhile.
fn send(
    directory: &Directory,
    (did, log): &(String, Vec<Value>),
    op: &Value,
    wanted: &State,
) -> (Result<State, (Sent, String)>, usize, Vec<String>) {
    let meanwhile = Meanwhile::default();
    let sent = send_operation(
        &directory.url,
        did,
        log,
        op.clone(),
        wanted,
        &|line| meanwhile.say(line),
        &|wait| meanwhile.pause(wait),
    );
    let waits = meanwhile.waited.borrow().len();
    assert_eq!(*meanwhile.waited.borrow(), PAUSES[..waits]);
    let sent = sent.map_err(|stop| (stop.sent, stop.why));
    (sent, waits, meanwhile.said.into_inner())
}

/// The operation that has a DID be at two.example.com, signed with the first key.
fn onwards(begun: &(String, Vec<Value>)) -> (State, Value) {
    let wanted = at("https://two.example.com");
    let last = plc::cid(begun.1.last().unwrap()).unwrap();
    let op = plc::sign(&wanted.operation(Some(&last)), &key(1)).unwrap();
    (wanted, op)
}

#[test]
fn what_the_directory_takes_is_shown_at_once_or_a_little_later() {
    let begun = begun();
    let (wanted, op) = onwards(&begun);
    for late in [0, 2, PAUSES.len(), PAUSES.len() + 1] {
        // The first times that it is read it still says what was before.
        let (old, reads) = (json(&Value::Array(begun.1.clone())), AtomicUsize::new(0));
        let directory = Directory::start_with(move |_, asked| {
            match !asked.is_post() && reads.fetch_add(1, Ordering::SeqCst) < late {
                true => How::Says(Answer::json(200, old.clone())),
                false => How::Usual,
            }
        });
        directory.take(&begun.0, &begun.1[0]);
        let (sent, waits, said) = send(&directory, &begun, &op, &wanted);
        assert_eq!(waits, late.min(PAUSES.len()));
        assert_eq!(said.len(), waits.min(1), "{said:?}");
        if late <= PAUSES.len() {
            assert_eq!(sent, Ok(wanted.clone()));
        } else {
            let (sent, why) = sent.unwrap_err();
            assert_eq!(sent, Sent::Yes);
            assert!(why.contains("does not show it yet"), "{why}");
        }
        assert_eq!(directory.state(&begun.0), wanted);
    }
}

/// The directory judges by all that it has, and whoever sends an operation has perhaps not
/// seen all of it.
#[test]
fn what_somebody_else_did_meanwhile_stands_unless_a_higher_key_undoes_it() {
    let begun = begun_with(&[1, 3]);
    let (did, log) = &begun;
    let last = plc::cid(&log[0]).unwrap();
    let theirs = |by: u8| {
        let mut state = at("https://elsewhere.example.com");
        state.rotation_keys = vec![key(3).public().to_did_key()];
        plc::sign(&state.operation(Some(&last)), &key(by)).unwrap()
    };
    let (wanted, op) = onwards(&begun);

    // Theirs was signed with the same key: ours is refused, in the directory's words.
    let directory = Directory::start();
    directory.take(did, &log[0]);
    directory.take(did, &theirs(1));
    let (sent, why) = send(&directory, &begun, &op, &wanted).0.unwrap_err();
    assert_eq!(sent, Sent::No);
    assert!(why.contains("400"), "{why}");
    assert!(why.contains("Invalid signature on op"), "{why}");
    assert_eq!(
        directory.state(did).pds(),
        Some("https://elsewhere.example.com")
    );

    // With one that ranks lower: it is undone, for 72 hours.
    for (hours, is_taken) in [(71, true), (73, false)] {
        let directory = Directory::start();
        directory.take(did, &log[0]);
        directory.take(did, &theirs(3));
        directory
            .ledger()
            .go_on(Duration::from_secs(hours * 60 * 60));
        let (sent, _, _) = send(&directory, &begun, &op, &wanted);
        if is_taken {
            assert_eq!(sent, Ok(wanted.clone()));
            assert_eq!(directory.log(did), [log[0].clone(), op.clone()]);
        } else {
            let (sent, why) = sent.unwrap_err();
            assert_eq!(sent, Sent::No);
            assert!(why.contains("72 hr recovery window"), "{why}");
            assert_eq!(directory.log(did), [log[0].clone(), theirs(3)]);
        }
    }
}

#[test]
fn what_is_known_of_an_operation_when_its_answer_is_lost_or_another_follows() {
    let begun = begun();
    let (did, log) = &begun;
    let (wanted, op) = onwards(&begun);

    // It took it, and nobody hears so: it is not asked again, since what it says next may
    // be from before.
    let silent = Directory::start_with(|there, asked| {
        there.take(asked.did(), &asked.op());
        How::HangsUp
    });
    let late = Directory::start_with(|there, asked| {
        there.take_later(asked, Duration::from_millis(1));
        How::Says(Answer::timeout())
    });
    for directory in [silent, late] {
        directory.take(did, &log[0]);
        let (sent, waits, _) = send(&directory, &begun, &op, &wanted);
        assert_eq!((sent.unwrap_err().0, waits), (Sent::Maybe, 0));
    }

    // It took it, and another followed at once from whoever has the keys.
    let third = at("https://three.example.com");
    let next = plc::sign(&third.operation(plc::cid(&op).as_ref()), &key(1)).unwrap();
    let directory = Directory::start_with(move |there, asked| {
        if !asked.is_post() {
            return How::Usual;
        }
        there.take(asked.did(), &asked.op());
        there.take(asked.did(), &next);
        How::Says(Answer::ok())
    });
    directory.take(did, &log[0]);
    let (sent, why) = send(&directory, &begun, &op, &wanted).0.unwrap_err();
    assert_eq!(sent, Sent::Changed);
    assert!(why.contains("https://three.example.com"), "{why}");
}
