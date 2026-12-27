//! Review of asking relays (round 40): a relay that says yes and gives the server up
//! all the same.
//!
//! Bluesky's relay (indigo, `cmd/relay/relay/slurper.go` and `crawl.go`) dials a
//! server it has lost sixteen times, for some four and a half minutes, sleeps for
//! another thirty seconds after the last try, and only then gives it up. Until it has,
//! the server still counts as subscribed to, and `SubscribeToHost` says yes to
//! whoever asks and does nothing. So an ask within those thirty seconds, with the
//! line just back, is answered with a yes that nothing follows from. When that yes
//! ended the tries, what was written was not asked for again, and the relay had it only
//! once somebody wrote something else, which may be days.
//!
//! Seen with that code in a closed network: the relay said yes, logged "host does not
//! appear to be online, disabling for now" 28 seconds later, and stayed away, with
//! the server within reach and the post unread.
//!
//! The test plays it through for lines that are down for up to a quarter of an hour,
//! with a post written at any moment of it or in the minute after. The figure it
//! prints if it fails is how many of these posts are left behind: 24 of 9174 before
//! what was written was asked for once more twenty minutes after the yes.

use super::*;

/// How a relay stands to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stands {
    /// It reads.
    Reads,
    /// It has lost the server and dials it again at this time.
    Dials(u64),
    /// It has given the server up.
    GaveUp,
}

/// Bluesky's relay as far as its connection to one server goes, by the second.
struct Bluesky {
    stands: Stands,
    /// Tries that failed, since it last read something.
    backoff: u64,
    /// The newest event it has.
    has: i64,
}

impl Bluesky {
    /// `sleepForBackoff`: in seconds, without the part of one that is random.
    fn sleep(backoff: u64) -> u64 {
        match backoff {
            0 => 0,
            1..=9 => 2 * backoff,
            _ => 30,
        }
    }

    /// `subscribeWithRedialer`, as far as it gets in this second.
    fn second(&mut self, now: u64, line: bool, newest: i64) {
        match self.stands {
            Stands::Reads if line => {
                if self.has < newest {
                    (self.has, self.backoff) = (newest, 0);
                }
            }
            Stands::Reads => self.stands = Stands::Dials(now),
            Stands::Dials(at) if now < at => {}
            Stands::Dials(_) if self.backoff > 15 => self.stands = Stands::GaveUp,
            Stands::Dials(_) if line => self.stands = Stands::Reads,
            Stands::Dials(_) => {
                self.stands = Stands::Dials(now + Bluesky::sleep(self.backoff));
                self.backoff += 1;
            }
            Stands::GaveUp => {}
        }
    }

    /// `requestCrawl`.
    fn asked(&mut self, now: u64, line: bool) -> Result<(), Failed> {
        if !line {
            return Err(Failed {
                why: "relay.test: connecting: no answer in time".into(),
                answered: false,
            });
        }
        // `CheckIfSubscribed`: also while it dials.
        if self.stands == Stands::GaveUp {
            (self.stands, self.backoff) = (Stands::Dials(now), 0);
        }
        Ok(())
    }
}

/// How long the relay is given once the line is back: longer than any wait there is.
const LATER: u64 = 3 * 60 * 60;

/// A server that has been read for an hour, a line that is down for `down` seconds,
/// and a post `written` seconds after it went, while it is down or not. Whether the relay has the post hours
/// after the line is back.
fn has_the_post(down: u64, written: u64) -> bool {
    let mut relay = Bluesky {
        stands: Stands::GaveUp,
        backoff: 0,
        has: 0,
    };
    let mut asking = Relay::default();
    let hour = 60 * 60;
    for now in 0..hour + down + LATER {
        let line = !(hour..hour + down).contains(&now);
        let newest = if now >= hour + written { 2 } else { 1 };
        let clock = Duration::from_secs(now);
        if asking.due(newest).is_some_and(|due| due <= clock) {
            let said = relay.asked(now, line);
            let _ = asking.asked(clock, newest, said, "pds.test");
        }
        relay.second(now, line, newest);
    }
    relay.has == 2
}

#[test]
fn a_post_written_about_when_the_line_was_down_reaches_the_relay_once_it_is_back() {
    let (mut tried, mut left) = (0, Vec::new());
    for down in (5..15 * 60).step_by(5) {
        for written in (0..down + 60).step_by(10) {
            tried += 1;
            if !has_the_post(down, written) {
                left.push((down, written));
            }
        }
    }
    assert!(
        left.is_empty(),
        "{} of {tried} posts are not read, for so many seconds without a line and so many from \
         there to the post: {left:?}",
        left.len()
    );
}
