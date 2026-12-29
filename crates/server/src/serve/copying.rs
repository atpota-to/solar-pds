//! The copy of the store that a server makes by itself once a day, in a folder that it was told
//! of, which is best on another disk.
//!
//! There is no timer: it is done beside a request, as the look at the identities is, on a thread
//! of its own for as long as it takes. Everybody goes on reading and writing meanwhile. It is
//! not done while the store is asleep or on its way there, and one that is under way ends when
//! writes are closed, since whoever closes them waits for the store to be let go of. While power
//! is short it is done once a week.
//!
//! How old the copy is it says itself, so that one is not made anew at each start, and another
//! stick in the place of the first has one soon. What came of the last is on the page of the box.

use super::Shared;
use crate::busy::write;
use crate::oauth::{hold, unix_micros};
use crate::respond::log;
use solarpds_store::{Copies, CopyMade, Error, PowerState, Stop, Store};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// How old a copy is when the next is made.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The same while power is short.
const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// How long after one that could not be made it is tried again, and how often it is looked
/// whether there is power enough.
const HOUR: Duration = Duration::from_secs(60 * 60);

/// How long after writes were found closed it is looked at again.
const CLOSED: Duration = Duration::from_secs(5 * 60);

/// The folder for copies, and what is known of the one in it.
#[derive(Debug, Default)]
pub(crate) struct Keeping {
    /// None if none are made.
    pub(crate) folder: Option<PathBuf>,
    now: Mutex<Now>,
}

#[derive(Debug, Default)]
struct Now {
    /// When it is to be looked at again. Nothing before the start, and while that is done. By
    /// two clocks, and whichever is there first: one stands still while the machine is suspended,
    /// and the other can be put back.
    due: Option<(Instant, SystemTime)>,
    /// What ends the one that is being made.
    stop: Option<Arc<Stop>>,
    known: Known,
}

/// What is to be said of the copy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Known {
    /// When the newest was made, in microseconds since 1970, if there is one and it has been
    /// looked at.
    pub(crate) made: Option<u64>,
    /// Why the last try came to nothing.
    pub(crate) why: Option<String>,
    /// What is not as it should be about the one that is there.
    pub(crate) but: Vec<String>,
}

impl Keeping {
    /// One for this folder.
    pub(crate) fn new(folder: PathBuf) -> Keeping {
        Keeping {
            folder: Some(folder),
            now: Mutex::default(),
        }
    }

    /// What is to be said of the copy just now.
    pub(crate) fn known(&self) -> Known {
        hold(&self.now).known.clone()
    }

    /// Has it looked at so long from now.
    fn wait(&self, how_long: Duration) {
        hold(&self.now).due = Some((Instant::now() + how_long, SystemTime::now() + how_long));
    }

    /// Whether it is time to look at it. If so that is under way from now on.
    fn begins(&self) -> bool {
        let mut now = hold(&self.now);
        let is_due = |(at, by): &mut _| *at <= Instant::now() || *by <= SystemTime::now();
        now.due.take_if(is_due).is_some()
    }

    /// Ends the one that is being made, if writes are closed. For whoever hears that something
    /// about the store has changed.
    pub(super) fn heard(&self, store: &Store) {
        if self.folder.is_none() {
            return;
        }
        let stop = hold(&self.now).stop.clone();
        if let Some(stop) = stop
            && store.power().is_ok_and(|p| !p.state.writes_open())
        {
            stop.stop();
        }
    }

    /// Notes how it stands, and gives the lines for the log: what is not as it was the last time.
    fn note(&self, known: Known) -> Vec<String> {
        let mut now = hold(&self.now);
        let was = std::mem::replace(&mut now.known, known);
        let is = &now.known;
        let mut lines = Vec::new();
        if let Some(why) = &is.why
            && was.why != is.why
        {
            lines.push(format!(
                "no copy of the store was made: {why}. That is tried again in an hour, beside a \
                 request"
            ));
        }
        if was.why.is_some() && is.why.is_none() {
            lines.push("a copy of the store was made again".to_owned());
        }
        lines.extend(is.but.iter().filter(|but| !was.but.contains(but)).cloned());
        lines
    }
}

/// What is not as it should be about a copy that was made.
pub fn shortcomings(made: &CopyMade) -> Vec<String> {
    let mut all = Vec::new();
    if made.is_beside {
        all.push(format!(
            "the copy {} is on the same disk as the store, and is lost along with it",
            made.path.display()
        ));
    }
    if made.is_open {
        all.push(format!(
            "others on this machine can read the copy {}, which has the keys of all accounts: \
             mount that disk so that its files are the server's alone (umask=077)",
            made.path.display()
        ));
    }
    if let Some(first) = made.damaged.first() {
        all.push(format!(
            "the copy is without {} pictures or videos whose files here are missing or damaged, of \
             which one is {}. `solarpds blobs <store> <did> <file>` puts one back that you have elsewhere",
            made.damaged.len(),
            first.display()
        ));
    }
    all
}

/// How long it is until a copy from then is this old. `None` if it is.
fn until(made: u64, now: u64, old: Duration) -> Option<Duration> {
    // One that is ahead was made with a wrong clock, now or then.
    let age = Duration::from_micros(now.checked_sub(made)?);
    old.checked_sub(age).filter(|left| !left.is_zero())
}

impl Shared {
    /// Before the first request: has the copy looked at beside that, if there is to be one.
    pub(super) fn begin_copying(&self) {
        if self.oauth.keeping.folder.is_some() {
            self.oauth.keeping.wait(Duration::ZERO);
        }
    }

    /// Has a copy made if it is time for that.
    pub(super) fn copy(self: &Arc<Self>) {
        let keeping = &self.oauth.keeping;
        if keeping.folder.is_none() || !keeping.begins() {
            return;
        }
        let shared = self.clone();
        let spawned = std::thread::Builder::new()
            .name("copy".into())
            .stack_size(self.limits.stack)
            .spawn(move || {
                let next = shared.copy_if_old();
                shared.app().store().give_memory_back();
                shared.oauth.keeping.wait(next);
            });
        if let Err(e) = spawned {
            log(format_args!("starting a thread: {e}"));
            keeping.wait(HOUR);
        }
    }

    /// Makes a copy if the one that is there is old enough, and says when to look again.
    fn copy_if_old(&self) -> Duration {
        let keeping = &self.oauth.keeping;
        let Some(folder) = &keeping.folder else {
            return DAY;
        };
        let state = self.app().store().power().map(|power| power.state);
        let old = match state {
            Ok(PowerState::Awake) => DAY,
            Ok(PowerState::Thrifty) => WEEK,
            _ => return CLOSED,
        };
        let mut known = keeping.known();
        let next = match self.copy_into(folder, old, &mut known) {
            Ok(next) => {
                known.why = None;
                next
            }
            // The rest of the story is that of whoever closed writes.
            Err(Error::CopyStopped) => return CLOSED,
            Err(why) => {
                known.why = Some(why.to_string());
                HOUR
            }
        };
        for line in keeping.note(known) {
            log(format_args!("{line}"));
        }
        next
    }

    /// The same for this folder, noting what is found and what is made.
    fn copy_into(
        &self,
        folder: &Path,
        old: Duration,
        known: &mut Known,
    ) -> Result<Duration, Error> {
        // The first time this writes the secret by which copies are known.
        let copies: Copies = write(&self.app, crate::busy::OWN, &mut |store| store.copies())?;
        known.made = copies.made(folder)?;
        // Of the clock as it is now, since it may have been set since.
        let now = unix_micros();
        if let Some(left) = known.made.and_then(|made| until(made, now, old)) {
            // Power may be back before that.
            return Ok(left.min(if old == DAY { DAY } else { HOUR }));
        }
        if known.made.is_none() && copies.is_on_own_disk(folder) {
            return Err(Error::BadFolder(format!(
                "{} is on this machine's own disk. If another disk is to be there, it is not \
                 mounted. If this is meant, make the first with `solarpds copy <store> <folder>`",
                folder.display()
            )));
        }
        let copying = copies.begin(folder)?;
        let keeping = &self.oauth.keeping;
        hold(&keeping.now).stop = Some(copying.stop());
        // Writes may have been closed before there was something to stop.
        keeping.heard(self.app().store());
        let made = copying.run(now);
        hold(&keeping.now).stop = None;
        known.but = shortcomings(&made?);
        known.made = Some(now);
        Ok(DAY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_old_after_a_day_and_one_from_a_wrong_clock_at_once() {
        let day = 86_400_000_000;
        assert_eq!(until(day, day, DAY), Some(DAY));
        assert_eq!(
            until(day, 2 * day - 1_000_000, DAY),
            Some(Duration::from_secs(1))
        );
        for now in [2 * day, 9 * day, day - 1] {
            assert_eq!(until(day, now, DAY), None);
        }
        assert_eq!(until(day, 2 * day, WEEK), Some(DAY * 6));
    }

    /// One of the two clocks stands still while the machine is suspended.
    #[test]
    fn it_is_looked_at_again_once_either_clock_says_so() {
        let keeping = Keeping::new("/mnt/stick".into());
        assert!(!keeping.begins());
        keeping.wait(HOUR);
        assert!(!keeping.begins());
        let (now, clock) = (Instant::now(), SystemTime::now());
        for due in [(now + HOUR, clock), (now, clock + HOUR)] {
            hold(&keeping.now).due = Some(due);
            assert!(keeping.begins());
            // It is under way now.
            assert!(!keeping.begins());
        }
    }

    #[test]
    fn the_log_has_what_is_new_and_no_more() {
        let keeping = Keeping::new("/mnt/stick".into());
        let known = |why: Option<&str>, but: &[&str]| Known {
            made: Some(1),
            why: why.map(str::to_owned),
            but: but.iter().map(|&but| but.to_owned()).collect(),
        };
        let said = |known| keeping.note(known).join("\n");
        assert_eq!(said(known(None, &[])), "");
        assert!(said(known(Some("it is not there"), &[])).contains("made: it is not there. "));
        assert_eq!(said(known(Some("it is not there"), &[])), "");
        assert!(said(known(Some("it is full"), &[])).contains("it is full"));
        assert_eq!(
            said(known(None, &["a"])),
            "a copy of the store was made again\na"
        );
        assert_eq!(said(known(None, &["a", "b"])), "b");
        assert_eq!(keeping.known().but.len(), 2);
    }
}
