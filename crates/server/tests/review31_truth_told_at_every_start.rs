//! A repo in a space elsewhere, whose host has had word of all of it, is told
//! of again at every start of the server, for as long as nobody writes in it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{NOTE, Own, note};
use serde_json::json;
use space_support::oauth::Client;
use space_support::{Person, World, start, until};
use std::time::Duration;

/// Where the space's host hears of what is written.
const HEARD: &str = "https://group.test/xrpc/com.atproto.space.notifyRepoUpdate";

/// Kay writes twice in each of five spaces of a group elsewhere, and their host
/// takes word of every write. The server is then started again each morning.
/// One notice more of each is what the design allows for; the same five every
/// morning are requests for nothing, and there is one for each space that
/// anybody here is in.
#[test]
fn a_host_that_has_heard_all_is_not_told_again_at_every_start() {
    let world = World::new();
    let kay = Person::new("kay", "home.test");
    let group = Person::new("group", "group.test");
    group.publish(&world);
    world.put(HEARD, "{}");
    let mut server = start(&world, "home.test", &[&kay]);
    let app = Client::public(1);
    let own = Own::of(&server, &kay, &app, &group.space("room0"));
    let mut writes = 0;
    for round in 0..2 {
        for n in 0..5 {
            let more = json!({
                "space": group.space(&format!("room{n}")),
                "collection": NOTE,
                "rkey": format!("n{round}"),
                "record": note("words"),
            });
            let written = own.post("putRecord", more);
            assert_eq!(written.status, 200, "{}", written.text());
            writes += 1;
            until("the host was not told", || {
                world.count_asked(HEARD) >= writes
            });
        }
    }
    std::thread::sleep(Duration::from_secs(1));
    drop(own);
    let mut mornings = Vec::new();
    for _ in 0..4 {
        let before = world.count_asked(HEARD);
        server.restart();
        std::thread::sleep(Duration::from_secs(4));
        mornings.push(world.count_asked(HEARD) - before);
    }
    println!("told in {writes} writes, and then at each start: {mornings:?}");
    assert!(mornings[0] <= 5, "{mornings:?}");
    assert_eq!(mornings[1..], [0, 0, 0], "{mornings:?}");
}
