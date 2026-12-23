//! What each answer comes to, what is said of it in the log, and who is never
//! told anything over the network. What is sent, and when, is held by the
//! tests of the round.

use super::super::round::tests::{
    READER, after, asked_at, note, owed, refuses, rests, says, settle, two, writers,
};
use super::*;
use crate::space::caller::tests::start;
use crate::space_support::{Ill, Person, World, by_members, until};
use serde_json::json;

#[test]
fn an_answer_is_a_yes_or_a_no_or_none_yet() {
    use Verdict::{Barred, Later, NotNow, NotThere, Refused, Taken, TooMuch, TooNew, Unsigned};
    for (status, want) in [
        (100, Later(None)),
        (200, Taken),
        (204, Taken),
        (299, Taken),
        (300, NotThere),
        (302, NotThere),
        (308, NotThere),
        (400, Refused),
        (401, Unsigned),
        (402, Refused),
        (403, Barred),
        (404, Refused),
        (405, Refused),
        (408, Later(None)),
        (413, Refused),
        (418, Refused),
        (425, Later(None)),
        (429, Later(None)),
        (451, Refused),
        (499, Refused),
        (500, Later(None)),
        (501, NotThere),
        (502, Later(None)),
        (503, Later(None)),
        (530, Later(None)),
        (599, Later(None)),
        (600, Later(None)),
        (999, Later(None)),
    ] {
        assert_eq!(verdict(&says(status, "")), want, "{status}");
    }
    let in_7 = |told: Told| Told {
        retry_after: Some(7),
        ..told
    };
    assert_eq!(verdict(&in_7(says(503, ""))), Later(Some(7)));
    // One that has a name for it is there, and it is about this.
    for status in [408, 425, 500, 502, 503, 504, 530, 599] {
        let named = refuses(status, "UpstreamFailure");
        assert_eq!(verdict(&named), NotNow(None), "{status}");
        assert_eq!(verdict(&in_7(named)), NotNow(Some(7)), "{status}");
    }
    let named = refuses(429, "RateLimitExceeded");
    assert_eq!(verdict(&in_7(named)), TooMuch(Some(7)));
    for body in ["{\"error\":{\"code\":502}}", "{\"message\":\"no\"}", "<p>"] {
        assert_eq!(verdict(&says(502, body)), Later(None), "{body}");
    }
    // Only one error of a 400 is another, and only of a 400.
    assert_eq!(verdict(&refuses(400, "FutureRev")), TooNew);
    assert_eq!(verdict(&refuses(400, "futurerev")), Refused);
    assert_eq!(verdict(&refuses(404, "FutureRev")), Refused);
    for body in ["", "FutureRev", "[]", "{\"error\":[\"FutureRev\"]}", "{"] {
        assert_eq!(verdict(&says(400, body)), Refused, "{body}");
    }
}

#[test]
fn a_line_about_an_answer_is_short_and_has_nothing_in_it_that_moves_the_cursor() {
    let said = |error: &str| line("https://two.test", "word", &refuses(400, error));
    assert_eq!(
        said("SpaceNotFound"),
        "https://two.test would not take word: it answered 400 (SpaceNotFound)"
    );
    let none = "https://two.test would not take word: it answered 400";
    assert_eq!(said(""), none);
    assert_eq!(line("https://two.test", "word", &says(400, "<p>")), none);
    let long = said(&"x\u{1b}[2J\n".repeat(10_000));
    assert!(long.len() < none.len() + 5 * MAX_ERROR, "{}", long.len());
    assert!(!long.contains(['\u{1b}', '\n']), "{long}");
}

#[test]
fn a_revision_from_the_future_waits_until_it_is_five_minutes_ahead() {
    let rev = Tid::from_parts(1_000_000_000_000, 0).unwrap();
    let minutes = |n: u64| n * 60 * 1_000_000;
    let at = 1_000_000_000_000;
    assert_eq!(until_past(rev, at), 0);
    assert_eq!(until_past(rev, at - minutes(5)), 0);
    assert_eq!(until_past(rev, at - minutes(5) - 1), 1);
    assert_eq!(until_past(rev, at - minutes(65)), 60 * MINUTE_MS);
    assert_eq!(until_past(rev, 0), 999_700_000);
}

#[test]
fn this_server_is_never_told_anything_over_the_network() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "home.test");
    let home = start(&world, "home.test", &[&ann, &ben]);
    let space = ann.space("a");
    home.server
        .keep_space(&ann, &space, &by_members(true, true), &[]);
    let path = "com.example.note/a";
    home.server.write(&ben, &space, path, &note("a"));
    settle(&home);
    assert_eq!((writers(&home, &space).len(), owed(&home)), (1, vec![]));
    // Ann leaves, and takes the space with her. Her document has yet to say
    // where she has gone.
    home.server.deactivate(&ann);
    let db = rusqlite::Connection::open(&home.server.path).unwrap();
    db.execute(
        "UPDATE space SET host = NULL, policy = NULL WHERE uri = ?1",
        [&space],
    )
    .unwrap();
    home.server.write(&ben, &space, path, &note("b"));
    until("she is not looked up", || world.count_asked(&ann.at()) > 0);
    settle(&home);
    assert_eq!(world.count_asked("https://home.test"), 0);
    assert_eq!(owed(&home), [1]);
    let mut moved = Person::new("ann", "new.test");
    moved.host = "new.test".into();
    moved.publish(&world);
    let at = format!("https://new.test/xrpc/{REPO_UPDATE}");
    world.put(&at, "");
    after(&home, 2 * HOUR_MS);
    assert_eq!(world.count_asked(&at), 1);
    assert!(owed(&home).is_empty());
    assert_eq!(world.count_asked("https://home.test"), 0);
}

#[test]
fn a_listener_that_will_not_hear_that_it_has_ended_is_told_no_more() {
    // The last of them is that nothing is answered.
    for (status, tries) in [
        (404, 1),
        (400, 1),
        (403, 1),
        (301, 2),
        (501, 2),
        (503, 2),
        (0, 2),
    ] {
        let two = two();
        two.listen("secret");
        two.world.say(READER, status, None, "");
        if status == 0 {
            two.world.make("reader.test", Ill::Down);
        }
        let store = two.home.server.store();
        let space = SpaceRef::new(&two.space).unwrap();
        let hosted = store.hosted_space(space).unwrap().unwrap();
        let now = two.home.memory.spaces.now_micros();
        store.space_delete(&hosted, now).unwrap();
        settle(&two.home);
        after(&two.home, MINUTE_MS);
        assert_eq!(asked_at(&two.world, READER).len(), tries, "{status}");
        let failed: &[u32] = if tries == 2 { &[2] } else { &[] };
        assert_eq!(owed(&two.home), failed, "{status}");
        two.world.heal("reader.test");
        two.world.put(READER, "");
        after(&two.home, HOUR_MS);
        rests(&two.home);
        assert_eq!(asked_at(&two.world, READER).len(), tries - 1, "{status}");
    }
}

#[test]
fn what_is_sent_reads_back_as_what_was_meant() {
    let value = object([
        ("b", text("\"quoted\" \u{1f600} \u{7}")),
        ("a", Value::Bytes(vec![255, 254, 253])),
    ]);
    let read: serde_json::Value = serde_json::from_slice(&json(&value)).unwrap();
    let want = json!({"a": {"$bytes": "//79"}, "b": "\"quoted\" \u{1f600} \u{7}"});
    assert_eq!(read, want);
}
