//! A clock that is wrong, and what is done about it.
//!
//! What is written is dated by the clock for good. A relay takes no commit from more
//! than five minutes ahead of its own clock, and none that is older than the newest it
//! has. So one post that is written while the clock is a year ahead keeps everything
//! after it from everybody for a year. While the clock is known to be ahead, nothing is
//! written then: see [`writes_closed`](crate::respond::writes_closed). A clock that is
//! behind does no such harm, since a revision never goes back, and is only told of.
//!
//! How it is known is in [`solarpds_fetch::clock`]. As soon as the clock is right
//! again, however that comes, writes are open again.

use crate::oauth::hold;
use crate::respond::log;
use solarpds_fetch::clock::{Wrong, wrong};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long the same is not said again. Two hosts that do not agree on the time would
/// have it said at every answer.
const AGAIN: Duration = Duration::from_secs(60 * 60);

/// What was said last: whether the clock is ahead, and when.
type Said = Option<(bool, Instant)>;

/// Whether the clock is ahead. If it is wrong either way, the log has a line.
pub(crate) fn is_ahead() -> bool {
    static SAID: Mutex<Said> = Mutex::new(None);
    let Some(wrong) = wrong() else {
        return false;
    };
    let line = line(&mut hold(&SAID), &wrong, Instant::now());
    if let Some(line) = line {
        log(format_args!("{line}"));
    }
    wrong.ahead
}

/// The line for the log, unless it was said a while ago.
fn line(said: &mut Said, wrong: &Wrong, now: Instant) -> Option<String> {
    let is_said =
        said.is_some_and(|(ahead, at)| ahead == wrong.ahead && now.duration_since(at) < AGAIN);
    if is_said {
        return None;
    }
    *said = Some((wrong.ahead, now));
    let minutes = wrong.by.as_secs() / 60;
    let by = match minutes {
        0..120 => format!("{minutes} minutes"),
        120..2_880 => format!("{} hours", minutes / 60),
        _ => format!("{} days", minutes / 1_440),
    };
    let says = &wrong.says;
    Some(if wrong.ahead {
        format!(
            "THE CLOCK OF THIS MACHINE IS {by} AHEAD, by what {says} says. Nothing is written until \
             it is right, and an app that tries is told so: a relay would not take it, nor what \
             comes after it, for as long. Set the clock (timedatectl)"
        )
    } else {
        format!(
            "the clock of this machine is {by} behind, by what {says} says, and what is written \
             is dated by it"
        )
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn it_is_said_once_an_hour_and_again_when_it_is_wrong_the_other_way() {
        let mut said = None;
        let start = Instant::now();
        let mut at = |ahead, by, after| {
            let wrong = Wrong {
                ahead,
                by: Duration::from_secs(by),
                says: "relay.example".into(),
            };
            line(&mut said, &wrong, start + Duration::from_secs(after))
        };
        let first = at(true, 20 * 60 + 9, 0).unwrap();
        let begins = "THE CLOCK OF THIS MACHINE IS 20 minutes AHEAD, by what relay.example says. ";
        assert!(first.starts_with(begins), "{first}");
        assert_eq!(at(true, 20 * 60, 1), None);
        assert_eq!(at(true, 86_400, 3_599), None);
        assert!(at(true, 86_400, 3_600).unwrap().contains("24 hours AHEAD"));
        let other = at(false, 5 * 365 * 86_400, 3_601).unwrap();
        assert!(other.contains("is 1825 days behind, by what relay.example says"));
        assert!(at(true, 301, 3_602).unwrap().contains("5 minutes AHEAD"));
    }
}
