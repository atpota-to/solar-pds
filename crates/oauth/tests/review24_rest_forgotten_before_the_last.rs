//! Review of cc2dc87. A rule that holds and that no test held.
//!
//! The token an app had before it refreshed is over once the session was last
//! given that 25 minutes ago, by what the server remembers. It remembers 1,024
//! sessions. Of one that it has forgotten it knows only that nothing was given
//! since the last that it forgot, and has to say no more than that: neither
//! while the session is unknown nor once it is known again. If it said that
//! nothing had been given since it started, a token that is good for 20
//! minutes yet would be refused.
//!
//! It fails if `brought_ago` of a session that is not remembered, or `before`
//! of one that is made anew, is counted from the start and not from
//! `unknown_until`. No other test does.

#![allow(clippy::unwrap_used)]

use solarpds_oauth::session::Seen;
use solarpds_oauth::tokens::SessionId;

const MINUTE: u64 = 60_000;

fn id(n: u32) -> SessionId {
    let mut bytes = [0; 16];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    SessionId::from_bytes(bytes)
}

/// A server that has been up for a day when the first session is given its
/// second tokens, and five minutes later as many others that it is forgotten,
/// if there are 1,024.
fn after(others: u32) -> (Seen, u64) {
    let day = 24 * 60 * MINUTE;
    let mut seen = Seen::new();
    seen.gave(id(0), 1, 0, day - 20 * MINUTE);
    seen.gave(id(0), 2, 1, day);
    for n in 1..=others {
        seen.gave(id(n), 1, 0, day + 5 * MINUTE);
    }
    (seen, day + 5 * MINUTE)
}

#[test]
fn what_was_given_before_the_last_is_no_older_than_is_known_once_a_session_is_forgotten() {
    let (mut seen, now) = after(1024);
    let forgotten = seen.recall(&id(0), now);
    assert_eq!(forgotten.given_ago, 5 * MINUTE);
    assert_eq!(forgotten.brought_ago, 5 * MINUTE);

    // It comes back with the token from before its last, which was given it
    // five minutes ago at the least.
    seen.note(id(0), 1);
    let known = seen.recall(&id(0), now);
    assert_eq!(known.seen, 1);
    assert!(known.brought_ago <= 5 * MINUTE, "{known:?}");
}

/// The control: of a session that is remembered it is known.
#[test]
fn control_it_is_known_of_one_that_is_remembered() {
    let (seen, now) = after(1023);
    let known = seen.recall(&id(0), now);
    assert_eq!(known.given_ago, 5 * MINUTE);
    assert_eq!(known.brought_ago, 25 * MINUTE);
}
