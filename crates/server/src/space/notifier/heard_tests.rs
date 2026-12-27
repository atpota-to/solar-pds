//! That what is written is heard of at once, whatever else the same host has
//! not taken or cannot take: a space whose app is gone, a write that was
//! refused before, a night when nobody was there. And that a host which takes
//! nothing is asked no more for all that than it has to be.

use super::hosts::MINUTE_MS;
use super::round::tests::{
    CHECK, HOME, HOUR_MS, READER, Two, after, asked_at, hosted, managed, note, owed, refuses,
    rests, says, settle, two, writers,
};
use crate::oauth::Told;
use crate::space_support::{Ill, until};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a write is called in these.
const PATH: &str = "com.example.note/one";

/// Whether Ann's server has heard that Ben's repo in her space is at this
/// revision.
fn has_heard(two: &Two, rev: &str) -> bool {
    writers(&two.home, &two.space).contains(&(two.ben.did.clone(), rev.to_owned()))
}

/// Ann keeps another space, and leaves it to an app who may write there. The
/// app is not there.
fn left_to_an_app(two: &Two) -> String {
    let space = two.ann.space("managed");
    let policy = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    });
    two.home.server.keep_space(&two.ann, &space, &policy, &[]);
    space
}

#[test]
fn a_space_whose_app_is_gone_holds_up_no_word_of_the_others_at_its_host() {
    let two = two();
    let managed = left_to_an_app(&two);
    two.away.server.write(&two.ben, &managed, PATH, &note("a"));
    settle(&two.away);
    assert_eq!(asked_at(&two.world, HOME).len(), 1);
    assert_eq!(owed(&two.away), [1], "nobody has said no");
    // No time goes by.
    let rev = two.ben_writes("b");
    settle(&two.away);
    assert!(has_heard(&two, &rev));
    let bea = two.write(&two.bea, "b");
    settle(&two.away);
    let heard = writers(&two.home, &two.space);
    assert!(heard.contains(&(two.bea.did.clone(), bea)));
    // Nor does it later, as that one goes on failing.
    two.world.asked();
    let mut again = 0;
    for hour in 0..12 {
        after(&two.away, HOUR_MS);
        let rev = two.ben_writes(&format!("{hour}"));
        settle(&two.away);
        assert!(has_heard(&two, &rev), "hour {hour}");
        let asked = asked_at(&two.world, HOME);
        again += asked
            .iter()
            .filter(|asked| asked.json["space"] == managed.as_str())
            .count();
    }
    assert!((6..=12).contains(&again), "{again}");
    assert_eq!(owed(&two.away).len(), 1);
}

#[test]
fn an_error_with_a_name_is_about_one_thing_and_one_without_is_about_the_server() {
    // The reference says 502 of an app that does not answer. What stands in
    // front of a server that is gone has no name for it, or a page.
    let page = says(502, "<html>Bad Gateway</html>");
    let other = says(502, json!({"message": "Application failed to respond"}));
    for (answer, goes) in [
        (refuses(502, "UpstreamFailure"), true),
        (refuses(503, "ServiceUnavailable"), true),
        (refuses(500, "InternalServerError"), true),
        (refuses(429, "RateLimitExceeded"), true),
        (page, false),
        (other, false),
        (says(503, ""), false),
        (says(429, ""), false),
    ] {
        let two = two();
        let bad = two.ann.space("bad");
        let (of, said) = (bad.clone(), answer.clone());
        two.world.does(HOME, move |asked| {
            if asked.json["space"] == of.as_str() {
                said.clone()
            } else {
                says(200, "")
            }
        });
        two.away.server.write(&two.ben, &bad, PATH, &note("a"));
        settle(&two.away);
        two.write(&two.bea, "b");
        settle(&two.away);
        let asked = asked_at(&two.world, HOME).len();
        assert_eq!(asked, if goes { 2 } else { 1 }, "{answer:?}");
        // A minute later whatever has not been taken is tried again.
        after(&two.away, MINUTE_MS);
        let asked = asked_at(&two.world, HOME).len();
        assert_eq!(asked, if goes { 1 } else { 2 }, "{answer:?}");
        assert_eq!(owed(&two.away), [2], "{answer:?}");
    }
}

/// Has Ann's server answer every notice like this.
fn answers_all(two: &Two, answer: Told) {
    two.world.does(HOME, move |_| answer.clone());
}

#[test]
fn a_host_that_refuses_everything_is_asked_once_for_each_write_and_once_more_after_a_minute() {
    let two = two();
    answers_all(&two, refuses(403, "Forbidden"));
    for n in 0..5 {
        two.ben_writes(&format!("{n}"));
        settle(&two.away);
        settle(&two.away);
        assert_eq!(asked_at(&two.world, HOME).len(), 1, "{n}");
    }
    // Only the last of them is said again, and only once.
    after(&two.away, MINUTE_MS);
    assert_eq!(asked_at(&two.world, HOME).len(), 1);
    for _ in 0..48 {
        after(&two.away, HOUR_MS);
    }
    assert_eq!(asked_at(&two.world, HOME).len(), 0);
    rests(&two.away);
    assert!(owed(&two.away).is_empty());
}

/// It may be that one of the two clocks is wrong, so that every token is from
/// too long ago. It is told again less and less, everything else there is told as
/// ever, and once it believes one it has heard.
#[test]
fn a_host_that_does_not_believe_a_token_is_told_again_and_loses_nothing() {
    let two = two();
    let answer = Arc::new(std::sync::Mutex::new(refuses(401, "BadJwtExpiration")));
    let ben = two.ben.did.clone();
    let own = answer.clone();
    two.world.does(HOME, move |asked| {
        if asked.json["repo"] == ben.as_str() {
            own.lock().unwrap().clone()
        } else {
            says(200, "")
        }
    });
    for n in 0..5 {
        two.ben_writes(&format!("{n}"));
        settle(&two.away);
        settle(&two.away);
        assert_eq!(asked_at(&two.world, HOME).len(), 1, "{n}");
    }
    let mut tries = Vec::new();
    for _ in 0..4 {
        let mut asked = 0;
        for _ in 0..60 {
            after(&two.away, MINUTE_MS);
            asked += asked_at(&two.world, HOME).len();
        }
        tries.push(asked);
    }
    assert!((4..=8).contains(&tries[0]), "{tries:?}");
    assert!(tries[1..].iter().all(|tries| *tries <= 2), "{tries:?}");
    assert_eq!(owed(&two.away).len(), 1);
    // Bea writes there and is heard of at once.
    two.write(&two.bea, "good morning");
    settle(&two.away);
    assert_eq!(asked_at(&two.world, HOME).len(), 1);
    assert_eq!(owed(&two.away).len(), 1);
    *answer.lock().unwrap() = says(200, "");
    after(&two.away, HOUR_MS);
    assert_eq!(asked_at(&two.world, HOME).len(), 1);
    assert!(owed(&two.away).is_empty());
    rests(&two.away);
}

#[test]
fn a_host_that_can_take_nothing_is_asked_once_for_each_write_and_then_less_and_less() {
    let two = two();
    answers_all(&two, refuses(500, "InternalServerError"));
    for n in 0..5 {
        two.ben_writes(&format!("{n}"));
        settle(&two.away);
        settle(&two.away);
        assert_eq!(asked_at(&two.world, HOME).len(), 1, "{n}");
    }
    let mut tries = Vec::new();
    for _ in 0..4 {
        let mut asked = 0;
        for _ in 0..60 {
            after(&two.away, MINUTE_MS);
            asked += asked_at(&two.world, HOME).len();
        }
        tries.push(asked);
    }
    assert!((5..=7).contains(&tries[0]), "{tries:?}");
    assert!(tries[1..].iter().all(|tries| *tries <= 2), "{tries:?}");
    // It has got over it, and hears of the next at once.
    two.world.living.lock().unwrap().remove(HOME);
    let rev = two.ben_writes("at last");
    settle(&two.away);
    assert!(has_heard(&two, &rev));
    rests(&two.away);
}

#[test]
fn a_host_that_is_back_after_a_night_hears_within_a_minute_of_the_next_write() {
    let two = two();
    two.world.make("home.test", Ill::Down);
    two.ben_writes("evening");
    let bea = two.write(&two.bea, "evening");
    settle(&two.away);
    for _ in 0..10 {
        after(&two.away, HOUR_MS);
    }
    two.world.asked();
    // Nobody has knocked since it came back.
    two.world.heal("home.test");
    let rev = two.ben_writes("morning");
    settle(&two.away);
    after(&two.away, MINUTE_MS);
    let mut want = vec![(two.ben.did.clone(), rev), (two.bea.did.clone(), bea)];
    want.sort();
    // And with that everything else goes, whoever wrote it.
    assert_eq!(writers(&two.home, &two.space), want);
    assert_eq!(asked_at(&two.world, HOME).len(), 2);
    rests(&two.away);
}

#[test]
fn a_listener_that_cannot_take_one_end_is_told_of_the_other() {
    let two = two();
    for token in ["bad", "good"] {
        two.listen(token);
    }
    two.world
        .does(READER, |asked| match asked.json["token"].as_str() {
            Some("bad") => refuses(500, "InternalServerError"),
            _ => says(200, ""),
        });
    let store = two.home.server.store();
    let now = two.home.memory.spaces.now_micros();
    store
        .space_delete(&hosted(&two.home, &two.space), now)
        .unwrap();
    settle(&two.home);
    assert_eq!(asked_at(&two.world, READER).len(), 2);
    assert_eq!(owed(&two.home), [1]);
    after(&two.home, MINUTE_MS);
    assert_eq!(asked_at(&two.world, READER).len(), 1);
}

#[test]
fn an_app_that_cannot_say_of_one_space_is_asked_of_the_next() {
    let (world, home, ann, ben, space) = managed();
    let other = ann.space("other");
    let policy = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    });
    home.server.keep_space(&ann, &other, &policy, &[]);
    let is_well = Arc::new(AtomicBool::new(false));
    let well = is_well.clone();
    world.does(CHECK, move |asked| {
        if asked.at.contains("other") || well.load(Ordering::Relaxed) {
            says(200, json!({"read": true, "write": true}))
        } else {
            says(500, "")
        }
    });
    home.server.write(&ben, &space, PATH, &note("a"));
    until("the app is not asked", || world.count_asked(CHECK) == 1);
    settle(&home);
    assert_eq!(writers(&home, &space), []);
    let rev = home.server.write(&ben, &other, PATH, &note("b"));
    until("the app is not asked", || world.count_asked(CHECK) == 2);
    settle(&home);
    assert_eq!(writers(&home, &other), [(ben.did.clone(), rev)]);
    is_well.store(true, Ordering::Relaxed);
    after(&home, MINUTE_MS);
    assert_eq!(writers(&home, &space).len(), 1);
    rests(&home);
}
