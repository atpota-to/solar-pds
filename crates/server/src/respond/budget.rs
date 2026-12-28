//! How much an account may write in an hour and in a day.
//!
//! The count is the reference implementation's (`rate-limits.js`): a new record
//! is three points, one put in another's place two and one taken out one, and an
//! account has 5,000 of them for an hour and 35,000 for a day. That is 1,666
//! posts in an hour.
//!
//! The reference does not count bytes. A record may be a million of them, so its
//! 1,666 records an hour are 1.7 gigabytes, and here the disk is a card in a
//! small board. An account may send 64 megabytes of writes in an hour and 256
//! in a day. Somebody whose records are 15 KB or smaller has used up their
//! points before that, whether they make them or change them, and in one hour
//! or in a day.
//!
//! Records in spaces have as much of both to themselves. An app that was let
//! into a space and nowhere else can then not keep its person from posting.
//!
//! An hour begins with the first write that is counted, and ends an hour later
//! whatever is written, as at the reference. A write is counted before anything
//! is done for it, so one that is refused for what is in it costs the same, and so
//! does one to an account that takes none while it is on its way: only the store can
//! say that, in the transaction of the write, and an app that does not wait as it is
//! told is held back by this. One that there is no room for is not counted, so that a
//! batch which is too large does not take the place of a single post, nor is what an
//! app asks for that may write nothing of the kind.
//!
//! It is all in memory, a few numbers for each account that has written in a
//! day, and starts from nothing when the server does. What the command line
//! writes and what comes with a move is not counted: a door has a bound of its own.

use super::procedure::text;
use super::{Failure, Handled, Response};
use crate::oauth::{add, unix_secs};
use solarpds_drisl::Value;
use solarpds_store::Account;
use std::cell::RefCell;
use std::time::Instant;

/// An hour and a day, in seconds.
const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;

/// What a new record costs, one put in another's place, and one taken out.
pub(crate) const CREATE: u64 = 3;
pub(crate) const UPDATE: u64 = 2;
pub(crate) const DELETE: u64 = 1;

/// How many points there are for an hour and for a day.
const POINTS: [u64; 2] = [5_000, 35_000];

/// How many bytes, for the same.
const BYTES: [u64; 2] = [64 * 1024 * 1024, 256 * 1024 * 1024];

/// The headers a page's script may read of what is said here.
const TOLD: &str =
    "RateLimit-Limit, RateLimit-Reset, RateLimit-Remaining, RateLimit-Policy, Retry-After";

/// Where a write goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum To {
    /// The public repo.
    Repo,
    /// A space, or the list of who is in it.
    Space,
}

/// How far an account is through one of its bounds, as an answer says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Left {
    /// How much there is in all.
    most: u64,
    /// For how many seconds.
    lasts: u64,
    /// How much of it is left.
    left: u64,
    /// In how many seconds all of it is there again.
    ends: u64,
}

impl Left {
    /// Says it on an answer, a refusal or not.
    pub(crate) fn on(self, answered: Handled) -> Handled {
        match answered {
            Ok(mut response) => {
                self.say(&mut response);
                Ok(response)
            }
            Err(failure) => Err(failure.having(self)),
        }
    }

    /// Says it in the headers that the reference has for it.
    pub(super) fn say(self, response: &mut Response) {
        let headers = &mut response.headers;
        let ends = unix_secs().saturating_add(self.ends);
        headers.push(("ratelimit-limit", self.most.to_string().into()));
        headers.push(("ratelimit-reset", ends.to_string().into()));
        headers.push(("ratelimit-remaining", self.left.to_string().into()));
        let policy = format!("{};w={}", self.most, self.lasts);
        headers.push(("ratelimit-policy", policy.into()));
        add(headers, "access-control-expose-headers", TOLD);
    }
}

/// What was spent since an hour or a day began.
#[derive(Debug, Clone, Copy, Default)]
struct Spent {
    /// When it is over, in seconds since the server started.
    ends: u64,
    /// How much was spent since it began.
    spent: u64,
}

impl Spent {
    /// The same with `more` spent, of `most` for `lasts` seconds, and what is
    /// left then. Refused with what is left now if that is less.
    fn with(self, more: u64, most: u64, lasts: u64, now: u64) -> Result<(Spent, Left), Left> {
        let so = if self.ends > now {
            self
        } else {
            Spent {
                ends: now.saturating_add(lasts),
                spent: 0,
            }
        };
        let left = |left| Left {
            most,
            lasts,
            left,
            ends: so.ends.saturating_sub(now),
        };
        let rest = most.saturating_sub(so.spent);
        let after = rest.checked_sub(more).ok_or(left(rest))?;
        let spent = so.spent.saturating_add(more);
        Ok((Spent { spent, ..so }, left(after)))
    }
}

/// What was spent of one kind of thing.
#[derive(Debug, Clone, Copy, Default)]
struct Both {
    /// In this hour.
    hour: Spent,
    /// In this day.
    day: Spent,
}

impl Both {
    /// The same with `more` spent, of so much for an hour and for a day, and
    /// what is left of whichever has less.
    fn with(self, more: u64, most: [u64; 2], now: u64) -> Result<(Both, Left), Left> {
        let [an_hour, a_day] = most;
        let (hour, of_hour) = self.hour.with(more, an_hour, HOUR, now)?;
        let (day, of_day) = self.day.with(more, a_day, DAY, now)?;
        let left = if of_day.left < of_hour.left {
            of_day
        } else {
            of_hour
        };
        Ok((Both { hour, day }, left))
    }
}

/// What was spent on one kind of repo. Both of these begin and end together.
#[derive(Debug, Clone, Copy, Default)]
struct Writes {
    /// Points.
    points: Both,
    /// Bytes.
    bytes: Both,
}

/// What one account has spent.
#[derive(Debug, Clone, Copy, Default)]
struct Purse {
    /// The store's number for it.
    account: i64,
    /// On its public repo.
    repo: Writes,
    /// On spaces.
    space: Writes,
}

/// What each account has spent that has written in the last day.
#[derive(Debug)]
pub(crate) struct Budget {
    /// When the server started, which every time here is counted from. It is
    /// not a time of day, so that a clock put right gives nobody a new hour.
    began: Instant,
    /// The accounts, in no order. A server has a few.
    purses: RefCell<Vec<Purse>>,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            began: Instant::now(),
            purses: RefCell::default(),
        }
    }
}

impl Budget {
    /// Takes `points` and `bytes` off what `account` may still write, or
    /// refuses and takes nothing. What is said to be left is points, as the
    /// reference says it.
    pub(crate) fn spend(
        &self,
        account: &Account,
        to: To,
        points: u64,
        bytes: usize,
    ) -> Result<Left, Failure> {
        let now = self.began.elapsed().as_secs();
        self.spend_at(now, account.id, to, points, bytes)
            .map_err(|(left, of)| {
                let time = if left.lasts == HOUR {
                    "an hour"
                } else {
                    "a day"
                };
                let why = format!("Rate Limit Exceeded: too many {of} for {time}");
                let refused = Failure::new(429, "RateLimitExceeded", why);
                refused.after(left.ends.max(1)).having(left)
            })
    }

    /// The same at a moment, in seconds since the server started. A refusal
    /// comes with the bound that was met, and a word for what it is of.
    fn spend_at(
        &self,
        now: u64,
        account: i64,
        to: To,
        points: u64,
        bytes: usize,
    ) -> Result<Left, (Left, &'static str)> {
        let mut purses = self.purses.borrow_mut();
        // An hour is over before its day is, or begins after it.
        let is_going = |of: Writes| of.points.hour.ends.max(of.points.day.ends) > now;
        purses.retain(|purse| is_going(purse.repo) || is_going(purse.space));
        let at = purses.iter().position(|purse| purse.account == account);
        let mut purse = at
            .and_then(|at| purses.get(at))
            .copied()
            .unwrap_or_default();
        purse.account = account;
        let of = match to {
            To::Repo => &mut purse.repo,
            To::Space => &mut purse.space,
        };
        let (points, left) = of
            .points
            .with(points, POINTS, now)
            .map_err(|left| (left, "records"))?;
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        let (bytes, _) = of
            .bytes
            .with(bytes, BYTES, now)
            .map_err(|left| (left, "bytes"))?;
        *of = Writes { points, bytes };
        match at.and_then(|at| purses.get_mut(at)) {
            Some(there) => *there = purse,
            None => purses.push(purse),
        }
        Ok(left)
    }
}

/// What a write to a public repo costs, by its method and its body.
pub(super) fn repo_points(nsid: &str, body: &Value) -> u64 {
    match nsid {
        "com.atproto.repo.createRecord" => CREATE,
        "com.atproto.repo.putRecord" => UPDATE,
        "com.atproto.repo.deleteRecord" => DELETE,
        _ => batch_points(body),
    }
}

/// What a batch of writes costs, to a public repo or in a space: what each of
/// them would alone. One of no known kind costs nothing, and has the whole
/// batch refused.
pub(crate) fn batch_points(body: &Value) -> u64 {
    let Some(Value::Array(writes)) = body.get("writes") else {
        return 0;
    };
    let one = |write: &Value| {
        let kind = text(write, "$type").and_then(|kind| kind.rsplit_once('#'));
        match kind.map(|(_, kind)| kind) {
            Some("create") => CREATE,
            Some("update") => UPDATE,
            Some("delete") => DELETE,
            _ => 0,
        }
    };
    writes.iter().map(one).sum()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// What is left after spending at a moment, of what there is for how long,
    /// or the same of the bound that was met.
    fn spend(budget: &Budget, now: u64, points: u64, bytes: usize) -> Result<[u64; 4], [u64; 4]> {
        let of = |left: Left| [left.left, left.most, left.lasts, left.ends];
        budget
            .spend_at(now, 1, To::Repo, points, bytes)
            .map(of)
            .map_err(|(left, _)| of(left))
    }

    #[test]
    fn an_hour_begins_with_its_first_write_and_is_whole_again_after_it() {
        let budget = Budget::default();
        assert_eq!(spend(&budget, 100, 3, 0), Ok([4_997, 5_000, HOUR, HOUR]));
        assert_eq!(spend(&budget, 3_600, 4_997, 0), Ok([0, 5_000, HOUR, 100]));
        assert_eq!(spend(&budget, 3_699, 1, 0), Err([0, 5_000, HOUR, 1]));
        assert_eq!(spend(&budget, 3_700, 1, 0), Ok([4_999, 5_000, HOUR, HOUR]));
    }

    #[test]
    fn what_there_is_no_room_for_takes_nothing() {
        let budget = Budget::default();
        spend(&budget, 0, 4_900, 1_000).unwrap();
        // Too many points, and then too many bytes with points to spare.
        assert_eq!(spend(&budget, 1, 101, 1), Err([100, 5_000, HOUR, 3_599]));
        let most = BYTES[0];
        let too_many = usize::try_from(most).unwrap();
        let refused = Err([most - 1_000, most, HOUR, 3_599]);
        assert_eq!(spend(&budget, 1, 1, too_many), refused);
        assert_eq!(spend(&budget, 1, 100, 0), Ok([0, 5_000, HOUR, 3_599]));
    }

    #[test]
    fn a_day_has_seven_hours_of_points_and_four_of_bytes() {
        let budget = Budget::default();
        for hour in 0..6 {
            let left = spend(&budget, hour * HOUR, 5_000, 0).unwrap();
            assert_eq!(left, [0, 5_000, HOUR, HOUR]);
        }
        // The day is nearer its end than the hour.
        let left = spend(&budget, 6 * HOUR, 4_999, 0);
        assert_eq!(left, Ok([1, 5_000, HOUR, HOUR]));
        let left = spend(&budget, 7 * HOUR, 1, 0);
        assert_eq!(left, Ok([0, 35_000, DAY, 17 * HOUR]));
        let refused = spend(&budget, 23 * HOUR, 1, 0);
        assert_eq!(refused, Err([0, 35_000, DAY, HOUR]));
        assert!(spend(&budget, 24 * HOUR, 5_000, 0).is_ok());

        let budget = Budget::default();
        let an_hour = usize::try_from(BYTES[0]).unwrap();
        for hour in 0..4 {
            assert!(spend(&budget, hour * HOUR, 1, an_hour).is_ok());
        }
        let refused = spend(&budget, 4 * HOUR, 1, 1);
        assert_eq!(refused, Err([0, BYTES[1], DAY, 20 * HOUR]));
    }

    #[test]
    fn whoever_writes_fifteen_kilobytes_at_a_time_runs_out_of_points_first() {
        // With what is around a record in a request.
        let size = 15_300;
        for cost in [CREATE, UPDATE] {
            let budget = Budget::default();
            for hour in 0..24 {
                let most = loop {
                    if let Err([_, most, ..]) = spend(&budget, hour * HOUR, cost, size) {
                        break most;
                    }
                };
                assert!(POINTS.contains(&most), "{cost} each, hour {hour}: {most}");
            }
        }
    }

    #[test]
    fn an_account_is_forgotten_when_its_day_is_over() {
        let budget = Budget::default();
        for account in 0..100 {
            let spent = budget.spend_at(0, account, To::Space, 1, 1);
            assert_eq!(spent.unwrap().left, 4_999);
        }
        budget.spend_at(DAY - 1, 1, To::Repo, 1, 1).unwrap();
        assert_eq!(budget.purses.borrow().len(), 100);
        budget.spend_at(DAY, 2, To::Repo, 1, 1).unwrap();
        // The one who wrote at the end of the day is still known, and so is
        // the one who wrote just now.
        assert_eq!(budget.purses.borrow().len(), 2);
    }
}
