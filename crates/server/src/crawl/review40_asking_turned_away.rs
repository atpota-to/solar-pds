//! Review of asking relays (round 40), where two of the five fixes meet: a relay whose
//! cursor is in the future.
//!
//! It is turned away with `FutureCursor`, and one long line in the log says so. It does
//! not come back by itself. Before, whoever ran the server asked it again by hand, if
//! at all. Now `serve --crawl` asks it after each twenty minutes in which something was
//! written, and each time it says yes, comes with the same cursor and is turned away.
//! That goes on for as long as the clock needs to get there, a year if it was a year
//! ahead.
//!
//! When this was reviewed the line was written each time. The count of lines about such
//! readers starts anew every five minutes, so it never held: 72 lines a day of some 500
//! bytes, where the rule for this log is "never one line an hour for a week". Seen with
//! Bluesky's relay code in a closed network: one line for each ask. Since then the same
//! cursor from the same address is said once a day.

use super::*;
use crate::cursor::{Reader, TurnedAway, turned_away};

#[test]
fn a_relay_that_is_turned_away_after_every_ask_does_not_fill_the_log() {
    let mut asking = Relay::default();
    let mut lines = TurnedAway::default();
    let relay = Reader {
        cursor: Some(1_830_297_600_000_000),
        address: None,
        agent: Some("indigo-relay (atproto-relay)"),
    };
    let (mut now, mut newest, mut said) = (Duration::ZERO, 1_798_164_978_073_481, Vec::new());
    while now < 7 * DAY {
        // It is asked and says yes, comes, and is turned away.
        let _ = asking.asked(now, newest, Ok(()), "pds.test");
        let now_ms = u64::try_from(now.as_millis()).unwrap();
        said.extend(turned_away(&mut lines, now_ms, &relay, newest));
        // Somebody writes.
        newest += 1;
        now = asking.due(newest).unwrap();
    }
    let bytes: usize = said.iter().map(String::len).sum();
    let most = usize::try_from(LINES).unwrap() * 7;
    assert!(
        said.len() <= most,
        "{} lines in a week, {bytes} bytes, all of them the same but for the newest event",
        said.len()
    );
}
