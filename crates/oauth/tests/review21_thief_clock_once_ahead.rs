//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! A box whose clock was once a year ahead, and that made one commit then.
//! The clock is put right, and `solarpds wake --trust-clock` opens writes, as
//! docs/power.md says. From then on the newest thing written down is a year
//! ahead, so that is the time OAuth's ages are judged by, and it is what the
//! time goes back to at every start: how long the server was up before is
//! written nowhere. On a box that is started each morning nothing grows older
//! than a day until the year has passed. A session of two weeks does not end,
//! the document of an app with a key is not looked at again on a box up for
//! under six hours at a time, and an access token whose twenty-five minutes
//! were over last night is good again this morning.
//!
//! This asked the store what time it was until the review of 58add5f. Since
//! then a session's own last refresh is asked for that session alone, and not
//! of the store, so this asks the rules, with the store played by a number.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{
    Hour, Look, RefreshBrought, Row, Seen, Verdict, access_is_over, judge_refresh, session_end,
};
use solarpds_oauth::tokens::SessionId;

const NOW: u64 = 1_800_000_000_000_000;
const MINUTE: u64 = 60 * 1_000_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const ID: SessionId = SessionId::from_bytes([7; 16]);

/// A box that made its last commit with the clock this far ahead, and is
/// started afresh each morning.
struct Morning {
    ahead: u64,
    day: u64,
}

impl Morning {
    /// The server's own reckoning (`Memory::hour`) once it has been up for so
    /// long: the newest time written down as of the start and what has gone
    /// by since, or the clock's if that is later.
    fn hour(&self, up: u64) -> Hour {
        let clock = NOW + self.day * DAY + up;
        let written = NOW + self.ahead;
        Hour {
            now: clock.max(written + up),
            behind: clock < written,
        }
    }
}

/// Signs in to an app there, which then refreshes every hour. Returns the day
/// on which its session is found to be over, which is looked for a month long.
fn day_it_ends(ahead: u64) -> Option<u64> {
    let signed_in = Morning { ahead, day: 0 }.hour(0).now;
    let mut row = Row {
        client_id: "client",
        jkt: Some("key"),
        redirect_uri: None,
        challenge: None,
        refreshes: true,
        generation: 1,
        brought: 0,
        created: signed_in,
        refreshed: signed_in,
        expires: session_end(signed_in, false),
        key_checked: None,
    };
    (0..31).find(|day| {
        let morning = Morning { ahead, day: *day };
        let mut seen = Seen::new();
        (0..24).any(|hour| {
            let up = hour * HOUR;
            let recall = seen.recall(&ID, up / 1000);
            let brought = RefreshBrought {
                client_id: "client",
                jkt: "key",
                generation: row.generation,
                replayed_proof: false,
                look: Look::Nothing,
            };
            let now = morning.hour(up).for_session(row.refreshed, &recall);
            match judge_refresh(&row, &brought, recall, true, now) {
                Verdict::Move(change, _) => {
                    row.generation = change.generation;
                    row.brought = change.brought;
                    row.refreshed = change.refreshed;
                    seen.gave(ID, change.generation, change.brought, up / 1000);
                    false
                }
                Verdict::Refuse("the session is over") => true,
                other => panic!("{other:?}"),
            }
        })
    })
}

#[test]
fn a_session_of_two_weeks_ends_after_two_weeks() {
    assert_eq!(day_it_ends(0), Some(14));
}

#[test]
fn a_session_of_two_weeks_ends_on_a_box_whose_clock_was_once_ahead() {
    let day = day_it_ends(365 * DAY);
    assert!(day.is_some_and(|day| day < 16), "ended on day {day:?}");
}

/// Nor is last night's access token good for longer than one given now would
/// be. How long the box was off is written nowhere, so it can be good again
/// for that long after a start.
#[test]
fn last_nights_token_is_good_for_no_longer_than_a_new_one() {
    let last_night = Morning {
        ahead: 365 * DAY,
        day: 0,
    };
    let given = last_night.hour(12 * HOUR).now;
    let row = Row {
        client_id: "client",
        jkt: Some("key"),
        redirect_uri: None,
        challenge: None,
        refreshes: true,
        generation: 2,
        brought: 1,
        created: given - 12 * HOUR,
        refreshed: given,
        expires: session_end(given, false),
        key_checked: None,
    };
    let ends = (given + 25 * MINUTE) / 1_000_000;
    let good_for = (0..)
        .find(|minutes| {
            let up = minutes * MINUTE;
            let hour = Morning {
                ahead: 365 * DAY,
                day: 1,
            }
            .hour(up);
            let recall = Seen::new().recall(&ID, up / 1000);
            access_is_over(&row, 2, ends, &recall, hour)
        })
        .unwrap();
    assert_eq!(good_for, 25);
}
