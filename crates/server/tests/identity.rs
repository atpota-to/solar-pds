//! What the commands and the server do with a DID's state: how patiently the PLC
//! directory is read back, and that this says and waits only as whoever asks for it
//! has it do.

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
use std::cell::{Cell, RefCell};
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
    let genesis = plc::sign(&at("https://one.example.com").operation(None), &key(1)).unwrap();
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
