//! A store that another program is writing to, as when a repo is taken in at the command line.
//!
//! SQLite waits for a while by itself. Here that would be with the lock in hand which every
//! answer needs, so that one write had everybody wait who only reads. So whoever is about to
//! write takes the lock by this, which lets go of it between one look and the next.
//!
//! There are two ways. [`to_write`] finds out that a write could begin, and another program
//! can still get in before it does. [`write`] tries the write itself, and nothing is in
//! between. That takes one that can be tried again, so it is for one transaction.

use crate::oauth::hold;
use crate::respond::App;
use solarpds_store::{Error, Store};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long somebody's request waits for that.
pub(crate) const REQUEST: Duration = Duration::from_secs(5);

/// How long the server's own work does, which nobody waits for.
pub(crate) const OWN: Duration = Duration::from_secs(60);

/// The time between one try and the next, with nothing held.
struct Pauses {
    until: Instant,
    next: Duration,
}

impl Pauses {
    fn new(most: Duration) -> Pauses {
        Pauses {
            until: Instant::now() + most,
            next: Duration::from_millis(5),
        }
    }

    /// Waits for the next try, or gives back `why` there is none.
    fn pause(&mut self, why: Error) -> Result<(), Error> {
        if Instant::now() >= self.until {
            return Err(why);
        }
        std::thread::sleep(self.next);
        self.next = (self.next * 2).min(Duration::from_millis(100));
        Ok(())
    }
}

/// Takes the server for a write, at a moment when no other program is at one. If there is
/// none for so long, this gives the store's own error, of which [`Error::is_busy`] is so.
pub(crate) fn to_write(app: &Mutex<App>, most: Duration) -> Result<MutexGuard<'_, App>, Error> {
    let mut pauses = Pauses::new(most);
    loop {
        let held = hold(app);
        match held.store().ready_to_write() {
            Err(why) if why.is_busy() => {
                drop(held);
                pauses.pause(why)?;
            }
            // Whatever else is wrong the write itself meets.
            _ => return Ok(held),
        }
    }
}

/// Has `act` write to the store, which is one transaction and nothing before it that lasts:
/// while another program is writing it is tried again and again, for as long as [`to_write`]
/// tries.
pub(crate) fn write<T>(
    app: &Mutex<App>,
    most: Duration,
    act: &mut dyn FnMut(&Store) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut pauses = Pauses::new(most);
    loop {
        let done = {
            let held = hold(app);
            let store = held.store();
            store.at_once(|| act(store)).flatten()
        };
        match done {
            Err(why) if why.is_busy() => pauses.pause(why)?,
            done => return done,
        }
    }
}

#[cfg(test)]
#[path = "busy_tests.rs"]
mod tests;
