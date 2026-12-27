//! Review of 58add5f. What is said here is so, and is left as it is: see the
//! end.
//!
//! It is about what is given for a refresh token that is brought a second
//! time.
//!
//! A session has several programs behind it where an app is a website whose
//! server is more than one process, or runs afresh for each request, and they
//! keep its tokens in one place. One of them refreshes, and the answer is
//! more than a minute on its way: the home's line is down for that long, say,
//! and what the server sent gets through once it is back. The other needs a
//! token before that, and brings the same refresh token, since it is still
//! the one that is kept. Then the late answer comes, and is kept in the place
//! of the newer one.
//!
//! The reference's client for Node does just that. It gives a refresh no time
//! limit of its own, and keeps what comes however late it is. The lock its
//! README shows for several processes runs out after 45 seconds.
//!
//! Until e3860b5 both were given the same tokens, so it did not matter whose
//! were kept. Since then the second is given the generation after, and is
//! using it. The app comes with the late one next, is told that its token was
//! used before, and forgets the session: its person is signed out by a line
//! that was down for a minute. The same goes for two servers over one store,
//! each of which knows only its own part of the last minute: there the two
//! need only be at once.
//!
//! docs/oauth.md said that "the tokens in the answer that was lost are of no
//! more use: if someone brings them, someone else had them". An answer that is
//! late is not lost.
//!
//! What it would take is to give the same tokens again for longer than a
//! minute. They are what a thief with a copy of the app's token and key gets
//! as well, and whoever comes that long before the app each time is not
//! noticed: with five minutes, one in five of those who come when they like
//! and not one in twenty-five. It takes an app of several programs, a line
//! that is down for just over a minute at the wrong moment, and it costs
//! signing in to that app once more. So the minute stays, docs/oauth.md says
//! what it does, and the tests here hold it to that.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{
    Look, RefreshBrought, Row, Seen, Verdict, judge_refresh, session_end,
};
use solarpds_oauth::tokens::SessionId;

const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
const BEGAN: u64 = 1_798_000_000_000_000;
const ID: SessionId = SessionId::from_bytes([7; 16]);

/// The one session of a store, and how far it has got.
struct Store {
    generation: u32,
    brought: u32,
    refreshed: u64,
}

/// A session that was just signed in to, at a server that saw its first
/// token in use.
fn signed_in() -> (Store, Seen) {
    let store = Store {
        generation: 1,
        brought: 0,
        refreshed: BEGAN,
    };
    let mut seen = Seen::new();
    seen.gave(ID, 1, 0, 0);
    seen.note(ID, 1);
    (store, seen)
}

/// Brings the refresh token of a generation to a server over the store, and
/// returns the generation that is given out for it, or `None` if that ended
/// the session.
fn refresh(store: &mut Store, seen: &mut Seen, generation: u32, now_ms: u64) -> Option<u32> {
    let now = BEGAN + now_ms * 1000;
    let row = Row {
        client_id: "client",
        jkt: Some("key"),
        redirect_uri: None,
        challenge: None,
        refreshes: true,
        generation: store.generation,
        brought: store.brought,
        created: BEGAN,
        refreshed: store.refreshed,
        expires: session_end(BEGAN, false),
        key_checked: None,
    };
    let brought = RefreshBrought {
        client_id: "client",
        jkt: "key",
        generation,
        replayed_proof: false,
        look: Look::Nothing,
    };
    let recall = seen.recall(&ID, now_ms);
    let given = match judge_refresh(&row, &brought, recall, true, now) {
        Verdict::Move(change, _) => {
            store.brought = change.brought;
            store.refreshed = change.refreshed;
            change.generation
        }
        Verdict::Again(grant) => grant.generation,
        Verdict::End(_) => return None,
        other => panic!("{other:?}"),
    };
    store.generation = given;
    seen.gave(ID, store.generation, store.brought, now_ms);
    Some(given)
}

/// One program refreshes, and another does with the same token after `wait`,
/// and uses what it gets. Then the first one's answer comes and is kept, and
/// at their next refresh that is what they bring. Whether they are still
/// signed in after it.
fn stay_in_after(wait: u64) -> bool {
    let (mut store, mut seen) = signed_in();
    let mut now = 25 * MINUTE;
    let late = refresh(&mut store, &mut seen, 1, now).unwrap();
    now += wait;
    let newer = refresh(&mut store, &mut seen, 1, now).unwrap();
    seen.note(ID, newer);
    let kept = late;
    now += SECOND;
    seen.note(ID, kept);
    now += 25 * MINUTE;
    refresh(&mut store, &mut seen, kept, now).is_some()
}

#[test]
fn an_answer_that_comes_after_another_program_asked_again_is_taken_for_stolen() {
    assert!(!stay_in_after(65 * SECOND));
}

/// So is one of two that were given at the same time by two servers over one
/// store. The second to start says in its log that there should be one.
#[test]
fn of_two_answers_by_two_servers_at_once_the_first_is_taken_for_stolen() {
    let (mut store, mut one) = signed_in();
    let mut other = Seen::new();
    other.gave(ID, 1, 0, 0);
    let mut now = 25 * MINUTE;
    let first = refresh(&mut store, &mut one, 1, now).unwrap();
    now += 5;
    let second = refresh(&mut store, &mut other, 1, now).unwrap();
    other.note(ID, second);
    now += 25 * MINUTE;
    assert_eq!((first, second), (2, 3));
    assert_eq!(refresh(&mut store, &mut one, first, now), None);
}

/// The control: the same with an answer that is less than a minute late.
#[test]
fn an_answer_that_is_less_than_a_minute_late_signs_nobody_out() {
    assert!(stay_in_after(50 * SECOND));
}

/// Another: the answer is lost for good and not late, which is what the
/// change was made for.
#[test]
fn an_answer_that_never_comes_signs_nobody_out() {
    let (mut store, mut seen) = signed_in();
    refresh(&mut store, &mut seen, 1, 25 * MINUTE).unwrap();
    let newer = refresh(&mut store, &mut seen, 1, 27 * MINUTE).unwrap();
    seen.note(ID, newer);
    assert!(refresh(&mut store, &mut seen, newer, 52 * MINUTE).is_some());
}
