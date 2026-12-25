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
//! - Once it has said yes, it is asked again only if something has been
//!   written since that ask, and no sooner than twenty minutes after it. What
//!   is written within those is asked for when they are over.
//! - If it cannot be asked or says no, it is asked again after a minute, then
//!   after ten, and then every hour until it says yes. What is written
//!   meanwhile is asked for at once, if a minute has gone by since the last
//!   try, and has these waits begin afresh.
//! - While writes are closed, as when the box winds down, sleeps or wakes,
//!   nothing is asked. What is due by then is asked when they open.
//!
//! [`Relay`] is these rules and what is said of it on standard error, told
//! what time it is and how an ask went. [`Crawl`] is all the relays with the
//! way to ask one, and [`start`] the thread that does it. When there is
//! nothing to ask, that thread waits without a time for the next word of
//! [`Events`](crate::Events). So a server where nobody writes has no timer
//! for this, once every relay has said yes.

use crate::oauth::hold;
use crate::respond::{App, log};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How much stack the thread has, in bytes: as much as a connection's.
const STACK: usize = 256 * 1024;

/// How long a relay that said yes is left alone, whatever is written: as long
/// as the reference leaves it.
const AFTER_YES: Duration = Duration::from_secs(20 * 60);

/// How long after a try that failed the next one comes: after the first in a
/// row, after the second, and after every other.
const AFTER_NO: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(60 * 60),
];

/// How long a failure that goes on is not said again.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// How many lines about failures one relay gets in a [`DAY`]. What it says is
/// its own choice and may be different each time, as with the number of a
/// connection in it, and the log is on the SD card.
const LINES: u32 = 5;

/// One request to a relay, by the name it was given here, to read this
/// server. If it fails it says why, in words that name the relay.
type Request = dyn Fn(&str) -> Result<(), String> + Send;

/// A relay, and what came of asking it. The time is counted from any moment
/// that stays the same, and never goes back.
#[derive(Debug, Default)]
struct Relay {
    /// Its name, as it was given.
    name: String,
    /// The last ask, or `None` before the first.
    last: Option<Last>,
    /// The failure said last and when, or `None` if what was said last is that
    /// it was asked, or nothing was.
    said: Option<(String, Duration)>,
    /// When the day began in which `lines` are counted.
    day: Duration,
    /// How many failures were said in it.
    lines: u32,
}

/// The last ask of a relay.
#[derive(Debug)]
struct Last {
    /// When it was over.
    at: Duration,
    /// The number of the newest event as it began. One written while it went
    /// on may have come too late for it.
    newest: i64,
    /// How many have failed in a row, since something was last written: none
    /// if this one did not.
    failed: usize,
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
            0 if written => AFTER_YES,
            0 => return None,
            _ if written => after_no(1),
            failed => after_no(failed),
        };
        Some(last.at.saturating_add(wait))
    }

    /// Notes how an ask went that is over `now` and began when `newest` was
    /// the newest event. Returns what is to be said of it, if anything is.
    fn asked(
        &mut self,
        now: Duration,
        newest: i64,
        result: Result<(), String>,
        hostname: &str,
    ) -> Option<String> {
        let first = self.last.is_none();
        let failed = match (&result, &self.last) {
            (Ok(()), _) => 0,
            (Err(_), Some(last)) if newest <= last.newest => last.failed.saturating_add(1),
            (Err(_), _) => 1,
        };
        self.last = Some(Last {
            at: now,
            newest,
            failed,
        });
        match result {
            // Said the first time and after a failure that was said. A routine
            // ask after a write is nothing to read about.
            Ok(()) => (self.said.take().is_some() || first)
                .then(|| format!("{} was asked to read {hostname}", self.name)),
            Err(why) => self.failure(now, why),
        }
    }

    /// What is to be said of a failure: the first after it went well, and then
    /// one that differs from what was said last, or that is a day old by now.
    fn failure(&mut self, now: Duration, why: String) -> Option<String> {
        if let Some((said, when)) = &self.said
            && *said == why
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
        let more = if self.lines == LINES {
            ", and no more of its failures are written here for up to a day"
        } else {
            ""
        };
        let line = format!(
            "asking a relay to read this server: {why}; it is asked again until it says yes{more}"
        );
        self.said = Some((why, now));
        Some(line)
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

/// The relays that are asked to read this server while it runs, and the way
/// to ask one. See [`App::set_crawl`].
pub struct Crawl {
    /// The name relays are to read this server by.
    hostname: String,
    /// The relays, in the order they were given.
    relays: Vec<Relay>,
    /// How one is asked.
    request: Box<Request>,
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
                // Whoever writes next will have it looked at again.
                log(format_args!("looking whether relays are to be asked: {e}"));
                return None;
            }
        };
        let (due, relay) = self
            .relays
            .iter_mut()
            .filter_map(|relay| Some((relay.due(newest)?, relay)))
            .min_by_key(|(due, _)| *due)?;
        let wait = due.saturating_sub(now());
        if wait.is_zero() {
            let result = (self.request)(&relay.name);
            if let Some(line) = relay.asked(now(), newest, result, &self.hostname) {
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
            let events = hold(&app).events().clone();
            let began = Instant::now();
            loop {
                // The count first, and then the store, so that what is written
                // in between is not missed.
                let seen = events.count();
                let wait = crawl.turn(&app, &|| began.elapsed());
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
