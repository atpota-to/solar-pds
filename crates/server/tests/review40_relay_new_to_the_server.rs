//! Review 40: a relay that does not know this server yet has to get the post
//! it was asked for.
//!
//! A relay that has never read a server, or has lost its data, comes without
//! a cursor, and without one it heard only of what was written from then on. So
//! what was written while it could not be asked, or while it was being asked,
//! stayed here for good: also the very post that had it asked "at once"
//! (docs/server.md, "asking relays"). With Bluesky's relay in a closed
//! network: the first ask failed because Caddy was not up yet, the first post
//! had the relay asked again, it said yes and `active`, and that post never
//! came out behind it. The second did.
//!
//! So a reader without a cursor that comes while a relay is asked, or within a
//! minute after, begins earlier: with the oldest event that is kept, if the
//! server has had no yes since it started. Everybody else begins as before.

#![allow(clippy::unwrap_used)]

mod review40_relay_support;
use review40_relay_support::{clock, start};
use solarpds_server::{Crawl, Failed};
use std::sync::mpsc::channel;

#[test]
fn a_relay_that_comes_without_a_cursor_hears_of_what_it_was_asked_for() {
    let (asked, is_asked) = channel();
    let (say, says) = channel::<()>();
    let request = move |_: &str| {
        asked.send(()).unwrap();
        says.recv().map_err(|e| Failed {
            why: e.to_string(),
            answered: false,
        })
    };
    let crawl = Crawl::new("pds.test", vec!["relay.test".into()], Box::new(request));
    let server = start("review40-new-relay", Some(crawl));
    is_asked.recv().unwrap();
    server.post("while-it-is-asked");
    say.send(()).unwrap();
    // Bluesky's relay says yes and connects at the same moment.
    let mut relay = server.reader(None);
    // One that gives a cursor has read something, and goes on from there.
    let mut other = server.reader(Some(clock()));
    server.post("after");
    // The account's own events, and then what was written.
    let of_the_account = ["#identity", "#account", "#commit"];
    for heard in of_the_account
        .into_iter()
        .chain(["while-it-is-asked", "after"])
    {
        assert_eq!(relay.hears(), heard);
    }
    assert_eq!(other.hears(), "after");
}
