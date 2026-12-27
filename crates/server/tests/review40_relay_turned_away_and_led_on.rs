//! Review 40: a relay that is told `FutureCursor`, and what has it read on.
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
//! The protocol has the server send that error, so it stays, and `solarpds
//! number-past` is the way out: what is written after it has numbers past the
//! relay's, and what was written before it stays here. So it was in that network
//! too, with Bluesky's relay.

#![allow(clippy::unwrap_used)]

mod review40_relay_support;
use review40_relay_support::{MINUTE, clock, start};

#[test]
fn a_relay_that_read_while_the_clock_was_ahead_reads_on_once_events_are_numbered_past_it() {
    let server = start("review40-turned-away", None);
    let read = clock() + 120 * MINUTE;
    let mut relay = server.reader(Some(read));
    assert_eq!(relay.hears(), "FutureCursor");
    // Asked again after a post, it is no better off.
    server.post("before");
    let mut relay = server.reader(Some(read));
    assert_eq!(relay.hears(), "FutureCursor");

    // The server has the store open all the while.
    server.number_past(read);
    let mut relay = server.reader(Some(read));
    server.post("now");
    assert_eq!(relay.hears(), "now");
    // And comes back with the number of that one, which is ahead as well.
    drop(relay);
    server.post("meanwhile");
    let mut relay = server.reader(Some(read + 1));
    assert_eq!(relay.hears(), "meanwhile");
}

/// Up to five minutes ahead it needs none of that.
#[test]
fn one_that_read_while_it_was_four_minutes_ahead_hears_of_what_is_written_now() {
    let server = start("review40-not-turned-away", None);
    let mut relay = server.reader(Some(clock() + 4 * MINUTE));
    server.post("now");
    assert_eq!(relay.hears(), "now");
}
