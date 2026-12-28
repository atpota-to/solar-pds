//! When a server looks at the identities of the accounts on it: as it starts, and once a day
//! beside a request of any kind.
//!
//! There is no timer, so a server that nobody asks anything does not wake for it. Nobody
//! waits for it either: it has a thread of its own for as long as it takes, and holds the
//! store only for a moment at a time. Without an answer from the directory it was no look.
//! Whoever had none is looked at again soon, beside a request as well.

use super::Shared;
use crate::busy::{self, to_write};
use crate::identity::{EACH, Place, Settling, everybody, is_asked, read_by, say_standing};
use crate::oauth::{hold, unix_micros};
use crate::respond::log;
use solarpds_store::{PowerState, Served, Store};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long after a look the next one is due.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// How long after one that could not read somebody, for the third time in a row or more.
const HOUR: Duration = Duration::from_secs(60 * 60);

/// The same for the first time in a row and the second: a box that has just been switched
/// on may be on the network in a minute.
const SOON: [Duration; 2] = [Duration::from_secs(60), Duration::from_secs(10 * 60)];

/// What is known of the looks.
#[derive(Debug)]
pub(super) struct Looking {
    /// When the next is due. Nothing while one is under way.
    due: Option<Instant>,
    /// When everybody is to be looked at again. Until then it is only at those that could
    /// not be read.
    everybody: Instant,
    /// Whom the last could not read.
    left: Vec<String>,
    /// How many in a row could not read somebody.
    failed: usize,
}

impl Looking {
    /// The first is due now.
    pub(super) fn new(now: Instant) -> Looking {
        Looking {
            due: Some(now),
            everybody: now,
            left: Vec::new(),
            failed: 0,
        }
    }

    /// Whether one is due. If so it is under way from now on.
    fn begins(&mut self, now: Instant) -> bool {
        self.due.take_if(|due| *due <= now).is_some()
    }

    /// Whom to look at, if these are all there are.
    fn whom(&mut self, everybody: Vec<String>, now: Instant) -> Vec<String> {
        if now < self.everybody {
            return self.left.clone();
        }
        self.everybody = now + DAY;
        everybody
    }

    /// Notes how it ended: whom it could not read. Says whether that is news of anybody.
    fn is_over(&mut self, left: Vec<String>, now: Instant) -> bool {
        let is_news = left.iter().any(|did| !self.left.contains(did));
        let mut due = self.everybody;
        self.failed = match left.is_empty() {
            true => 0,
            false => {
                let wait = SOON.get(self.failed).copied().unwrap_or(HOUR);
                due = due.min(now + wait);
                self.failed.saturating_add(1)
            }
        };
        self.due = Some(due);
        self.left = left;
        is_news
    }

    /// Has one that was none begin again soon, as there was nothing that it could do.
    fn is_put_off(&mut self, now: Instant) {
        self.due = Some(now + SOON[0]);
    }
}

impl Shared {
    /// What this server goes by.
    fn served(&self) -> Served {
        Served {
            address: self.oauth.origin.clone(),
            directory: self.oauth.directory.base().to_owned(),
        }
    }

    /// Before the first request: says which accounts are on their way somewhere or take no
    /// writes, and has the identities looked at.
    pub(super) fn begin_looking(self: &Arc<Self>) {
        say_standing(self.app().store(), unix_micros(), &|line| {
            log(format_args!("{line}"));
        });
        if !hold(&self.looking).begins(Instant::now()) {
            return;
        }
        let whom = self.whom_to_look_at(Duration::ZERO);
        self.app().store().give_memory_back();
        match whom {
            None => hold(&self.looking).is_put_off(Instant::now()),
            whom => self.look_beside(whom),
        }
    }

    /// Has the identities looked at if that is due.
    pub(super) fn look(self: &Arc<Self>) {
        if hold(&self.looking).begins(Instant::now()) {
            self.look_beside(None);
        }
    }

    /// Has a thread of its own look at these, or at whom it is time to look at.
    fn look_beside(self: &Arc<Self>, whom: Option<Vec<String>>) {
        let shared = self.clone();
        let spawned = std::thread::Builder::new()
            .name("look".into())
            .stack_size(self.limits.stack)
            .spawn(
                move || match whom.or_else(|| shared.whom_to_look_at(busy::OWN)) {
                    None => hold(&shared.looking).is_put_off(Instant::now()),
                    Some(dids) => shared.look_round(dids),
                },
            );
        if let Err(e) = spawned {
            log(format_args!("starting a thread: {e}"));
            hold(&self.looking).is_put_off(Instant::now());
        }
    }

    /// Whom the next look is at, once the store is put in order for it, which waits this long
    /// for another program that writes to it. Nobody while the store sleeps or is about to: it
    /// is to be left alone then, as somebody may be copying it.
    fn whom_to_look_at(&self, most: Duration) -> Option<Vec<String>> {
        let served = self.served();
        let app = to_write(&self.app, most).ok()?;
        let store = app.store();
        let in_order = || {
            let power = store.power().ok()?;
            if matches!(power.state, PowerState::Asleep | PowerState::WindingDown) {
                return None;
            }
            // For `wake`, which goes by the same.
            store.serve_as(&served).ok()?;
            close_doors(store);
            match is_asked(&served) {
                true => everybody(store).ok(),
                false => Some(Vec::new()),
            }
        };
        // Another program may have begun to write by now, and nothing here waits for it. The
        // look is put off if what this server goes by is still to be noted. Doors that are over
        // stay for the next time.
        let everybody = store.at_once(in_order).ok()??;
        Some(hold(&self.looking).whom(everybody, Instant::now()))
    }

    /// One look at these.
    fn look_round(&self, dids: Vec<String>) {
        let served = self.served();
        let all = dids.len();
        let settling = Settling {
            place: Place::Server(&self.app),
            directory: &served.directory,
            read: &|url| read_by(&*self.oauth.outside, url, Instant::now() + EACH),
            now: &unix_micros,
            say: &|line| log(format_args!("{line}")),
            pause: &std::thread::sleep,
            until: None,
            answers: None,
        };
        let (left, why) = settling.round(dids, &served.address);
        // The next is in a day.
        self.app().store().give_memory_back();
        let (now, number) = (Instant::now(), left.len());
        if hold(&self.looking).is_over(left, now)
            && let Some(why) = why
        {
            log(format_args!(
                "the identities of {number} of {all} accounts could not be looked at: {why}. That \
                 is done again beside a request"
            ));
        }
    }
}

/// Closes the doors that are over. Nothing goes through one, whether its row is there or
/// not. While writes are closed it stays, for the next time.
fn close_doors(store: &Store) {
    for did in store.clear_doors(unix_micros()).unwrap_or_default() {
        log(format_args!("{did}: its door was over, and is closed"));
    }
}

#[cfg(test)]
#[path = "looking_tests.rs"]
mod tests;
