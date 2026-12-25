//! Review 40: a relay that does not know this server yet never gets the post
//! it was asked for.
//!
//! A relay that has never read a server, or has lost its data, comes without
//! a cursor, and without one it hears only of what is written from then on. So
//! what was written while it could not be asked, or while it was being asked,
//! stays here for good: also the very post that had it asked "at once"
//! (docs/server.md, "asking relays"). With Bluesky's relay in a closed
//! network: the first ask failed because Caddy was not up yet, the first post
//! had the relay asked again, it said yes and `active`, and that post never
//! came out behind it. The second did.
//!
//! What would do: a reader without a cursor that comes within a minute of a
//! relay's yes begins with what was written since the yes before, or since the
//! server started if there was none. Everybody else begins as now.

#![allow(clippy::unwrap_used)]

mod review40_relay_support;
use review40_relay_support::start;
use solarpds_server::Crawl;
use std::sync::mpsc::channel;

#[test]
fn a_relay_that_comes_without_a_cursor_hears_of_what_it_was_asked_for() {
    let (asked, is_asked) = channel();
    let (say, says) = channel::<()>();
    let request = move |_: &str| {
        asked.send(()).unwrap();
        says.recv().map_err(|e| e.to_string())
    };
    let crawl = Crawl::new("pds.test", vec!["relay.test".into()], Box::new(request));
    let server = start("review40-new-relay", Some(crawl));
    is_asked.recv().unwrap();
    server.post("while-it-is-asked");
    say.send(()).unwrap();
    // Bluesky's relay says yes and connects at the same moment.
    let mut relay = server.reader(None);
    server.post("after");
    assert_eq!(relay.hears(), "while-it-is-asked");
}
