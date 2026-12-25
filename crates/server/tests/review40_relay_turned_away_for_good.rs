//! Review 40: what a relay does not get after `FutureCursor`, it never gets.
//!
//! The clock was two hours ahead while a relay was reading, and then the store
//! was begun anew, or a copy from before was put back. The relay comes back
//! with a number from two hours ahead, is told `FutureCursor`, and takes
//! nothing until that time has come. It then goes on from that number, so
//! everything that was written in those two hours has a lower one and stays
//! here for good. With Bluesky's relay in a closed network, 27 posts of 27
//! stayed here, also after it was asked by hand. The program from before
//! events were numbered by the clock did better in the same history: it had
//! the relay back once a few new events had passed the old number, and 8 posts
//! stayed.
//!
//! What would do: such a reader begins at the newest event, as one does
//! already whose cursor is up to five minutes ahead. With that, tried in the
//! same network, the posts got out at once: that relay takes lower numbers as
//! they come.

#![allow(clippy::unwrap_used)]

mod review40_relay_support;
use review40_relay_support::{MINUTE, clock, start};

#[test]
fn a_relay_that_read_while_the_clock_was_ahead_hears_of_what_is_written_now() {
    let server = start("review40-turned-away", None);
    let mut relay = server.reader(Some(clock() + 120 * MINUTE));
    server.post("now");
    assert_eq!(relay.hears(), "now");
}

/// This one holds: up to five minutes ahead it is as it should be.
#[test]
fn one_that_read_while_it_was_four_minutes_ahead_does() {
    let server = start("review40-not-turned-away", None);
    let mut relay = server.reader(Some(clock() + 4 * MINUTE));
    server.post("now");
    assert_eq!(relay.hears(), "now");
}
