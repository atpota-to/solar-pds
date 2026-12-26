//! What answers say of this machine's clock.
//!
//! What is written here is dated and numbered by the clock, for good, and a relay
//! takes nothing that is more than five minutes ahead of its own. Nothing on the
//! machine can tell that its clock is wrong. But nearly every answer has a `Date`, and
//! one that comes over TLS from a host that the owner named, as a relay, the PLC
//! directory or the AppView, was written there and not on the way. So the time is
//! learned from what is asked anyway, and nobody is asked for it.
//!
//! The last such answer counts. From it on the time is known by how long the machine
//! has run, which nothing that sets the clock changes: a clock that is put ahead later
//! is noticed without another answer, and so is one that is put right. That count is
//! `/proc/uptime`, since the one in the standard library stands still while a
//! machine sleeps. Where there is no such file, nothing is said of the clock.
//!
//! A clock that is months ahead is not found out this way if it was so before the
//! first answer: every certificate looks as if it had run out, and no answer comes.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How wrong a clock may be. It is what Bluesky's relay bears of a revision from the
/// future.
pub const TOLERATED: Duration = Duration::from_secs(5 * 60);

/// A clock that is wrong by more than [`TOLERATED`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrong {
    /// Whether it is ahead. If not it is behind.
    pub ahead: bool,
    /// By how much.
    pub by: Duration,
    /// The host that says so.
    pub says: String,
}

/// An answer, and how long the machine had run when it came.
#[derive(Debug, Clone)]
struct Heard {
    from: String,
    date: Duration,
    at: Duration,
}

/// The last answer that had a date. Times are counted from 1970.
static HEARD: Mutex<Option<Heard>> = Mutex::new(None);

/// What the last answer says of the clock, if that is wrong.
pub fn wrong() -> Option<Wrong> {
    let heard = HEARD.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let clock = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    heard?.judge(clock, uptime()?)
}

/// That the clock is ahead, and by whose word, if it is. Nothing is to be dated by it then.
pub fn ahead() -> Option<String> {
    let wrong = wrong().filter(|wrong| wrong.ahead)?;
    Some(format!(
        "this machine's clock is {} minutes ahead, by what {} says",
        wrong.by.as_secs() / 60,
        wrong.says
    ))
}

/// Takes in the `Date` of an answer from this host. [`request`](crate::request) and
/// [`open`](crate::open) do this themselves where it can be relied on.
pub fn hear(from: &str, date: &str) {
    if let Some((date, at)) = seconds(date).zip(uptime()) {
        let date = Duration::from_secs(date);
        let from = from.to_owned();
        *HEARD.lock().unwrap_or_else(PoisonError::into_inner) = Some(Heard { from, date, at });
    }
}

impl Heard {
    /// What it says of a clock that shows `clock` once the machine has run for
    /// `uptime`.
    fn judge(&self, clock: Duration, uptime: Duration) -> Option<Wrong> {
        let time = self.date.saturating_add(uptime.saturating_sub(self.at));
        let by = clock.abs_diff(time);
        (by > TOLERATED).then(|| Wrong {
            ahead: clock > time,
            by,
            says: self.from.clone(),
        })
    }
}

/// How long this machine has run, with the time it slept.
fn uptime() -> Option<Duration> {
    let text = std::fs::read_to_string("/proc/uptime").ok()?;
    let seconds = text.split(['.', ' ']).next()?.parse().ok()?;
    Some(Duration::from_secs(seconds))
}

/// The seconds from 1970 to a date as HTTP has it, `Sun, 06 Nov 1994 08:49:37 GMT`.
///
/// None is taken from before this was written. A machine that says so does not know
/// the time.
fn seconds(date: &str) -> Option<u64> {
    const MONTHS: [&str; 12] = [
        "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec", "Jan", "Feb",
    ];
    let mut parts = date.split_once(", ")?.1.split([' ', ':']);
    let mut part = || parts.next();
    let day = number(part()?, 31)?;
    // Counted from March, so that the leap day is the last of a year.
    let month = part()?;
    let month = MONTHS.iter().position(|name| *name == month)? as u64;
    let year = number(part()?, 9999)?;
    let (hour, minute, second) = (
        number(part()?, 23)?,
        number(part()?, 59)?,
        number(part()?, 60)?,
    );
    if year < 2026 || (part(), part()) != (Some("GMT"), None) {
        return None;
    }
    let year = if month < 10 { year } else { year - 1 };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day;
    // Less the days to 1 January 1970, counted so.
    Some(((days.checked_sub(719_469)? * 24 + hour) * 60 + minute) * 60 + second)
}

/// A number of digits alone, and no more than `most`.
fn number(text: &str, most: u64) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    text.parse().ok().filter(|n| digits && *n <= most)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const RIGHT: &str = "Sat, 26 Dec 2026 01:02:03 GMT";
    const RIGHT_SECS: u64 = 1_798_246_923;

    #[test]
    fn a_date_is_read_and_nothing_else_is_one() {
        assert_eq!(seconds(RIGHT), Some(RIGHT_SECS));
        assert_eq!(
            seconds("Tue, 29 Feb 2028 00:00:00 GMT"),
            Some(1_835_395_200)
        );
        assert_eq!(
            seconds("Wed, 01 Mar 2028 00:00:00 GMT"),
            Some(1_835_481_600)
        );
        assert_eq!(
            seconds("Fri, 01 Jan 2100 23:59:60 GMT"),
            Some(4_102_531_200)
        );
        for wrong in [
            "",
            ", ",
            "Sat, 26 Dec 2026 01:02:03",
            "Sat, 26 Dec 2026 01:02:03 CET",
            "Sat, 26 Dec 2026 01:02:03 GMT ",
            "Sat, 26 dec 2026 01:02:03 GMT",
            "Sat, 32 Dec 2026 01:02:03 GMT",
            "Sat, 26 Dec 2026 24:02:03 GMT",
            "Sat, 26 Dec 2026 +1:02:03 GMT",
            "Sat, 26 Dec 2026 01:02 GMT",
            "Saturday, 26-Dec-26 01:02:03 GMT",
            "Sat Dec 26 01:02:03 2026",
            // A host that does not know the time itself.
            "Thu, 01 Jan 1970 00:00:12 GMT",
            "Sat, 26 Dec 99999999999999999999 01:02:03 GMT",
        ] {
            assert_eq!(seconds(wrong), None, "{wrong:?}");
        }
    }

    /// The clock and how long the machine has run, both in seconds since the answer.
    fn judged(clock: i64, uptime: u64) -> Option<(bool, u64)> {
        let heard = Heard {
            from: "relay.example".into(),
            date: Duration::from_secs(RIGHT_SECS),
            at: Duration::from_secs(1_000),
        };
        let clock = Duration::from_secs(RIGHT_SECS.checked_add_signed(clock).unwrap());
        let wrong = heard.judge(clock, Duration::from_secs(1_000 + uptime))?;
        assert_eq!(wrong.says, "relay.example");
        Some((wrong.ahead, wrong.by.as_secs()))
    }

    #[test]
    fn a_clock_is_wrong_from_five_minutes_on_whenever_it_was_set() {
        assert_eq!(judged(0, 0), None);
        assert_eq!(judged(300, 0), None);
        assert_eq!(judged(301, 0), Some((true, 301)));
        assert_eq!(judged(-300, 0), None);
        assert_eq!(judged(-301, 0), Some((false, 301)));
        // A month later, and set by five years, back, and to 1970.
        let month = 30 * 86_400;
        assert_eq!(judged(month as i64, month), None);
        let years = 5 * 365 * 86_400;
        assert_eq!(judged((month + years) as i64, month), Some((true, years)));
        assert_eq!(judged(month as i64 + 10, month), None);
        assert_eq!(judged(-(RIGHT_SECS as i64), 0), Some((false, RIGHT_SECS)));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_machine_says_how_long_it_has_run() {
        assert!(uptime().unwrap() > Duration::ZERO);
    }
}
