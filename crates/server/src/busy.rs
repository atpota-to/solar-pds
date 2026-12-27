//! A store that another program is writing to, as when a repo is taken in at the command line.
//!
//! SQLite waits for a while by itself. Here that would be with the lock in hand which every
//! answer needs, so that one write had everybody wait who only reads. So whoever is about to
//! write takes the lock by this, which lets go of it between one look and the next.

use crate::oauth::hold;
use crate::respond::App;
use solarpds_store::Error;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long somebody's request waits for that.
pub(crate) const REQUEST: Duration = Duration::from_secs(5);

/// How long the server's own work does, which nobody waits for.
pub(crate) const OWN: Duration = Duration::from_secs(60);

/// Takes the server for a write, at a moment when no other program is at one. If there is
/// none for so long, this gives the store's own error, of which [`Error::is_busy`] is so.
pub(crate) fn to_write(app: &Mutex<App>, most: Duration) -> Result<MutexGuard<'_, App>, Error> {
    let until = Instant::now() + most;
    let mut pause = Duration::from_millis(5);
    loop {
        let held = hold(app);
        match held.store().ready_to_write() {
            Err(why) if why.is_busy() => {
                drop(held);
                if Instant::now() >= until {
                    return Err(why);
                }
            }
            // Whatever else is wrong the write itself meets.
            _ => return Ok(held),
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(100));
    }
}
