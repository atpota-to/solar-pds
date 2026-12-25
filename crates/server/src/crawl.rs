//! Asking relays to read this server, and when.
//!
//! A relay reads a server's firehose once it has been asked to, and after a
//! short break it comes back of its own accord. After a longer one it does
//! not: Bluesky's relay gives a server up after some five minutes out of
//! reach, and reads it no more until it is asked again. Nothing here shows
//! that this has happened, since whoever reads the firehose may be anybody.
//! So a relay is asked again when something has been written, which is when it
//! matters, whether anybody reads or not.
//!
//! For each relay on its own:
//!
//! - It is asked when the server starts.
//! - Once it has said yes, it is asked again if something has been written
//!   since that ask, and no sooner than twenty minutes after it. What is
//!   written within those is asked for when they are over.
//! - A yes may mean nothing. Bluesky's relay also says it in the half minute
//!   before it gives the server up. So a yes to an ask that was for something,
//!   as the first is, and one after a write or a failure, is followed by one
//!   more ask twenty minutes later, though nothing was written.
//! - If no answer comes, it is asked again after a minute, then after ten, and
//!   then every hour until it says yes. What is written meanwhile is asked for
//!   at once, if a minute has gone by since the last try, and has these waits
//!   begin afresh: the line is down, and may be back.
//! - If it answers with anything but a yes, it is asked again after the same
//!   waits. What is written does not have them begin afresh, or somebody who
//!   says no would be asked every minute. It is asked for twenty minutes after
//!   the last ask, if the wait is longer than that.
//! - While writes are closed, as when the box winds down, sleeps or wakes,
//!   nothing is asked. What is due by then is asked when they open.
//!
//! A relay that has read nothing here yet comes without a cursor, and such a
//! reader hears of what is written from then on. That would leave out the very
//! post the relay was asked for. So one that comes while a relay is asked, or
//! soon after, is told of what was written before as well: see [`Expected`].
//!
//! [`Relay`] is these rules and what is said of it on standard error, told
//! what time it is and how an ask went. [`Crawl`] is all the relays with the
//! way to ask one, and [`start`] the thread that does it. When there is
//! nothing to ask, that thread waits without a time for the next word of
//! [`Events`](crate::Events). So a server where nobody writes has no timer
//! for this, once every relay has said yes twice.

use crate::oauth::{Memory, hold};
use crate::respond::{App, log};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How much stack the thread has, in bytes: as much as a connection's.
const STACK: usize = 256 * 1024;

/// How long after a relay's answer it is asked for what is written: as long as
/// the reference leaves it alone.
const AFTER_ANSWER: Duration = Duration::from_secs(20 * 60);

/// How long after a try that failed the next one comes: after the first in a
/// row, after the second, and after every other.
const AFTER_NO: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(60 * 60),
];

/// How long after a look at the store that failed the next one comes.
const LOOK_AGAIN: Duration = Duration::from_secs(10 * 60);

/// How long after it was asked a relay is [`Expected`]. Bluesky's comes at the
/// moment it says yes, and tries again within seconds if that fails.
const COMES: Duration = Duration::from_secs(60);

/// How long a failure that goes on is not said again.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// How many lines about failures one relay gets in a [`DAY`]. What it says is
/// its own choice and may be different each time, as with the number of a
/// connection in it, and the log is on the SD card.
const LINES: u32 = 5;

/// One request to a relay, by the name it was given here, to read this
/// server.
type Request = dyn Fn(&str) -> Result<(), Failed> + Send;

/// A request to a relay that did not end with a yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// Why, in words that name the relay.
    pub why: String,
    /// Whether it answered, whatever that was. A line that is down is tried
    /// again sooner than somebody who has said no.
    pub answered: bool,
}

/// A relay, and what came of asking it. The time is counted from any moment
/// that stays the same, and never goes back.
#[derive(Debug, Default)]
struct Relay {
    /// Its name, as it was given.
    name: String,
    /// The last ask, or `None` before the first.
    last: Option<Last>,
    /// The newest event as the last ask began that got a yes, 0 before there
    /// was one.
    told: i64,
    /// The same for the yes before that one. A relay that comes without a
    /// cursor is told from here, since the last yes may have meant nothing.
    sure: i64,
    /// What was said of its failures.
    failures: Failures,
}

/// The last ask of a relay.
#[derive(Debug)]
struct Last {
    /// When it was over.
    at: Duration,
    /// The number of the newest event as it began. One written while it went
    /// on may have come too late for it.
    newest: i64,
    /// How many have failed in a row, none if this one did not. What is written
    /// after one without an answer has the count begin afresh.
    failed: usize,
    /// Whether the relay answered.
    answered: bool,
    /// Whether it said yes to an ask that was for something, so that one more
    /// is to follow.
    again: bool,
}

/// What was said of failures, and when.
#[derive(Debug, Default)]
struct Failures {
    /// The one said last and when, or `None` if what was said last is that it
    /// went well, or nothing was.
    said: Option<(String, Duration)>,
    /// When the day began in which `lines` are counted.
    day: Duration,
    /// How many were said in it.
    lines: u32,
}

impl Relay {
    /// When it is to be asked next, if there is anything to ask it for:
    /// `newest` is the number of the newest event, which only grows. A time
    /// that has passed means now.
    fn due(&self, newest: i64) -> Option<Duration> {
        let Some(last) = &self.last else {
            return Some(Duration::ZERO);
        };
        let written = newest > last.newest;
        let wait = match last.failed {
            0 if written || last.again => AFTER_ANSWER,
            0 => return None,
            failed if !written => after_no(failed),
            failed if last.answered => after_no(failed).min(AFTER_ANSWER),
            _ => after_no(1),
        };
        Some(last.at.saturating_add(wait))
    }

    /// Notes how an ask went that is over `now` and began when `newest` was
    /// the newest event. Returns what is to be said of it, if anything is.
    fn asked(
        &mut self,
        now: Duration,
        newest: i64,
        result: Result<(), Failed>,
        hostname: &str,
    ) -> Option<String> {
        let first = self.last.is_none();
        let (failed, again) = match (&result, &self.last) {
            (Ok(()), None) => (0, true),
            (Ok(()), Some(last)) => (0, newest > last.newest || last.failed > 0),
            (Err(_), Some(last)) if newest <= last.newest || last.answered => {
                (last.failed.saturating_add(1), false)
            }
            (Err(_), _) => (1, false),
        };
        self.last = Some(Last {
            at: now,
            newest,
            failed,
            answered: result
                .as_ref()
                .map_or_else(|failed| failed.answered, |()| true),
            again,
        });
        match result {
            Ok(()) => {
                (self.sure, self.told) = (self.told, newest);
                // Said the first time and after a failure that was said. A
                // routine ask after a write is nothing to read about.
                (self.failures.said.take().is_some() || first)
                    .then(|| format!("{} was asked to read {hostname}", self.name))
            }
            Err(Failed { why, .. }) => self.failures.say(now, &why).map(|more| {
                format!(
                    "asking a relay to read this server: {why}; it is asked again until it says \
                     yes{more}"
                )
            }),
        }
    }
}

impl Failures {
    /// Whether this one is to be said: the first after it went well, and then
    /// one that differs from what was said last, or that is a day old by now.
    /// Returns what its line ends with, or `None` if it is to have none.
    fn say(&mut self, now: Duration, why: &str) -> Option<&'static str> {
        if let Some((said, when)) = &self.said
            && said == why
            && now.saturating_sub(*when) < DAY
        {
            return None;
        }
        if now.saturating_sub(self.day) >= DAY {
            self.day = now;
            self.lines = 0;
        }
        if self.lines >= LINES {
            return None;
        }
        self.lines += 1;
        self.said = Some((why.to_owned(), now));
        Some(if self.lines == LINES {
            ", and no more of its failures are written here for up to a day"
        } else {
            ""
        })
    }
}

/// How long to wait after the last of so many failures in a row.
fn after_no(failed: usize) -> Duration {
    let [first, second, every_other] = AFTER_NO;
    match failed {
        0 | 1 => first,
        2 => second,
        _ => every_other,
    }
}

/// Where a reader of the firehose begins that comes without a cursor while a
/// relay may be on its way, since one has just been asked.
///
/// Having none says that it has read nothing here. So it is told of everything
/// since the last yes but one, or of all that is kept if there were not two
/// since the server started. Whoever else comes without a cursor in that minute
/// is told the same, which is no more than anybody can have who gives one.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Expected {
    /// It begins after the event of this number.
    after: i64,
    /// Until when one is expected: for ever while one is asked, and never
    /// where none is.
    until: Duration,
}

impl Expected {
    /// The number to begin after, if one is expected now.
    fn after(&self, now: Duration) -> Option<i64> {
        (now < self.until).then_some(self.after)
    }
}

/// After which event a reader begins that comes `now` without a cursor, if a
/// relay is [`Expected`] and there is something to tell it. That is just before
/// the first that is kept, so that it is not told that it has missed those which
/// are trimmed: it has asked for none of them.
pub(crate) fn expected(app: &App, now: Duration) -> Option<i64> {
    let after = app.expected.after(now)?;
    let (first, _) = app.store().events_after(after, 1).ok()?.pop()?;
    Some(first.saturating_sub(1))
}

/// The time asks and visits are counted by: since the server started, by a
/// clock that nobody sets.
pub(crate) fn clock(memory: &Memory) -> Duration {
    Duration::from_millis(memory.now_ms())
}

/// The relays that are asked to read this server while it runs, and the way
/// to ask one. See [`App::set_crawl`].
pub struct Crawl {
    /// The name relays are to read this server by.
    hostname: String,
    /// The relays, in the order they were given.
    relays: Vec<Relay>,
    /// How one is asked.
    request: Box<Request>,
    /// What was said of looks at the store that failed.
    looks: Failures,
}

impl Crawl {
    /// These relays, asked with `request` to read the server called
    /// `hostname`. It is given the relay's name as it is here, may take its
    /// time, and has to come to an end: the relays are asked one at a time.
    pub fn new(hostname: &str, relays: Vec<String>, request: Box<Request>) -> Crawl {
        Crawl {
            hostname: hostname.to_owned(),
            relays: relays
                .into_iter()
                .map(|name| Relay {
                    name,
                    ..Relay::default()
                })
                .collect(),
            request,
            looks: Failures::default(),
        }
    }

    /// Looks at the store, and asks the relay that has waited longest for it,
    /// if one is due. Returns how long from now it is worth looking again:
    /// `None` if nothing is to be asked before the store has changed.
    ///
    /// It asks one at a time and no more, since much can have changed by the
    /// time that is over: there may be more to ask for, or writes may be
    /// closed. The store is free while it asks.
    fn turn(&mut self, app: &Mutex<App>, now: &dyn Fn() -> Duration) -> Option<Duration> {
        let newest = match newest(app) {
            Ok(newest) => newest?,
            Err(e) => {
                let why = e.to_string();
                if let Some(more) = self.looks.say(now(), &why) {
                    log(format_args!(
                        "looking in the store whether relays are to be asked: {why}; none is \
                         asked now, and it is looked at again in ten minutes{more}"
                    ));
                }
                return Some(LOOK_AGAIN);
            }
        };
        let (due, relay) = self
            .relays
            .iter_mut()
            .filter_map(|relay| Some((relay.due(newest)?, relay)))
            .min_by_key(|(due, _)| *due)?;
        let began = now();
        let wait = due.saturating_sub(began);
        if wait.is_zero() {
            let after = {
                let mut app = hold(app);
                // Another may still be on its way that was asked before.
                let other = app.expected.after(began).unwrap_or(relay.sure);
                let after = other.min(relay.sure);
                // Before it is asked, since it can be here before its yes is.
                app.expected = Expected {
                    after,
                    until: Duration::MAX,
                };
                after
            };
            let result = (self.request)(&relay.name);
            let over = now();
            hold(app).expected = Expected {
                after,
                until: over.saturating_add(COMES),
            };
            if let Some(line) = relay.asked(over, newest, result, &self.hostname) {
                log(format_args!("{line}"));
            }
        }
        Some(wait)
    }
}

/// Only which relays they are.
impl std::fmt::Debug for Crawl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Crawl")
            .field("relays", &self.relays)
            .finish_non_exhaustive()
    }
}

/// The number of the newest event, 0 if there is none yet, or `None` while
/// writes are closed.
fn newest(app: &Mutex<App>) -> Result<Option<i64>, solarpds_store::Error> {
    let app = hold(app);
    if !app.store().power()?.state.writes_open() {
        return Ok(None);
    }
    Ok(Some(app.store().newest_event()?))
}

/// Starts the thread that asks the relays, which is there from then on. If
/// the system has none to give, that is said, and none is asked.
pub(crate) fn start(app: Arc<Mutex<App>>, mut crawl: Crawl) {
    let spawned = std::thread::Builder::new()
        .name("crawl".into())
        .stack_size(STACK)
        .spawn(move || {
            let (events, memory) = {
                let app = hold(&app);
                (app.events().clone(), app.oauth().clone())
            };
            loop {
                // The count first, and then the store, so that what is written
                // in between is not missed.
                let seen = events.count();
                let wait = crawl.turn(&app, &|| clock(&memory));
                events.wait_for(seen, wait);
            }
        });
    if let Err(e) = spawned {
        log(format_args!("starting a thread: {e}"));
    }
}

#[cfg(test)]
#[path = "crawl_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "crawl/review40_asking_model.rs"]
mod review40_asking_model;

#[cfg(test)]
#[path = "crawl/review40_asking_gives_up.rs"]
mod review40_asking_gives_up;

#[cfg(test)]
#[path = "crawl/review40_asking_turned_away.rs"]
mod review40_asking_turned_away;

#[cfg(test)]
#[path = "crawl/review40_asking_words.rs"]
mod review40_asking_words;

#[cfg(test)]
#[path = "crawl/review41_relay_behind_a_proxy.rs"]
mod review41_relay_behind_a_proxy;
