//! Second review, of the mends up to 8df2cce. Word of a write by somebody
//! whom nothing here knows is counted three times: 60 an hour from one of
//! them, 600 for one space, and 300 from one network. The last is a count that
//! all spaces share: it does not look at which space the word is about, nor
//! whether there is one.
//!
//! Word is not sent by whoever writes but by their server, and a server with
//! many accounts is one network. Anybody can have an account on it, write in
//! a repo of theirs for a space that never was, and their server sends word of
//! it, once for each write. So five accounts with sixty writes each use up what
//! that server may send of newcomers. Nobody else who lives there and writes
//! for the first time is heard of for the rest of the hour, in any space here.
//!
//! The commit that made it so says that there is no count any more that all
//! spaces share, and docs/spaces.md that it takes ten strangers at two
//! networks, and that they shut out newcomers from the one space they name.
//!
//! The controls: a newcomer from another server is heard, and so is whoever
//! of that same server has written there before.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_syntax::Tid;
use space_support::oauth::{Reply, now};
use space_support::{Person, Server, World, by_members, start};
use std::sync::atomic::{AtomicU64, Ordering};

/// The large server's address.
const LARGE: &str = "203.0.113.9";

/// The server at an address sends word that a repo of `who`, who lives there,
/// has changed in a space.
fn tell(home: &Server, from: &str, who: &Person, space: &str) -> Reply {
    const METHOD: &str = "com.atproto.space.notifyRepoUpdate";
    static CLOCK: AtomicU64 = AtomicU64::new(1);
    let authority = space.split('/').nth(1).unwrap();
    let token = who.service_token(authority, METHOD, json!({}));
    let micros = now() * 1_000_000 + CLOCK.fetch_add(1, Ordering::SeqCst);
    let body = json!({
        "space": space,
        "repo": who.did,
        "repoRev": Tid::from_parts(micros, 1).unwrap().to_string(),
        "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"},
    });
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {from}\r\n{token}");
    home.ask("POST", METHOD, &headers, &body.to_string())
}

/// Ann keeps a space where anybody may write. Ben, of a large server, has
/// written there. Then five others of that server write sixty times each, for
/// a space of hers that never was. What becomes of the next word of `who`,
/// sent from an address: Ben, Gil of the same server, or Fay of another.
fn after_five_accounts(who: &str, from: &str) -> Reply {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let open = ann.space("open");
    home.keep_space(&ann, &open, &by_members(true, true), &[]);
    let person = |name: &str| {
        let person = Person::new(name, "elsewhere.test");
        person.publish(&world);
        person
    };
    assert_eq!(tell(&home, LARGE, &person("ben"), &open).status, 200);
    let never = ann.space("never");
    let five: Vec<Person> = (0..5).map(|n| person(&format!("one{n}"))).collect();
    std::thread::scope(|scope| {
        for one in &five {
            let (home, never) = (&home, &never);
            scope.spawn(move || {
                for _ in 0..60 {
                    // Ben's own first word counted too, so one may be too many.
                    assert_ne!(tell(home, LARGE, one, never).status, 200);
                }
            });
        }
    });
    tell(&home, from, &person(who), &open)
}

#[test]
fn a_newcomer_is_heard_whatever_five_others_of_their_server_write_elsewhere() {
    let reply = after_five_accounts("gil", LARGE);
    let again = reply.header("retry-after").unwrap_or("none");
    assert_eq!(
        reply.status,
        200,
        "come back in {again} s: {}",
        reply.text()
    );
}

/// The first control.
#[test]
fn a_newcomer_of_another_server_is_heard() {
    assert_eq!(after_five_accounts("fay", "198.51.100.9").status, 200);
}

/// The second.
#[test]
fn whoever_of_that_server_has_written_there_is_heard() {
    assert_eq!(after_five_accounts("ben", LARGE).status, 200);
}
