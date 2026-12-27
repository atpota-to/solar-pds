//! The thread that tells other servers that a space has changed.
//!
//! The store keeps the list of what is still to be told and to whom, so
//! nothing of it is lost if the server stops. The thread is there only
//! while something is on that list, or waits for its next try. It ends when
//! there is nothing left, and whoever adds to the list pokes it, which
//! starts it again. So a server that has nothing to tell has no such thread
//! and no timer.
//!
//! It must not end just as something is added. So pokes are counted. The
//! thread notes the count, then looks at the store with nothing else in its
//! hands, and looks again if the count has moved by the time it is done. It
//! says that it has gone in the same breath as it looks at the count for the
//! last time, and whoever pokes after that starts another.
//!
//! What it does while it is there is in the parts of this:
//!
//! - [`round`] looks at the store and hands out what there is to do to a few
//!   threads that last as long as there is something.
//! - [`desk`] is what there is to do, with [`hosts`], the servers that are
//!   left alone for a while, and [`updates`], what those who listen to a space
//!   are to hear.
//! - [`sending`] tells somebody something and judges the answer, and
//!   [`asking`] asks a writer's server where a repo is. [`whom`] is which
//!   writers are asked that, and when.

mod asking;
mod desk;
mod hosts;
mod round;
mod sending;
mod updates;
mod whom;

use super::Office;
use crate::oauth::{Memory, hold};
use crate::respond::{App, log};
use desk::Desk;
use hosts::HOUR_MS;
use solarpds_store::space::{Changed, SpaceStep};
use solarpds_store::{Power, PowerState, Store};
use solarpds_syntax::Tid;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How much stack its thread has, in bytes: as much as a connection's.
const STACK: usize = 256 * 1024;

/// How many lines about what other servers would not take go to the log in
/// [`LINES_MS`]. Whoever runs them chooses how many there could be, and the
/// log is on the SD card.
const LINES: u32 = 10;
/// Five minutes, in milliseconds.
const LINES_MS: u64 = 5 * 60 * 1000;

/// How many may wait for the first try of something at once, each of whom keeps a
/// connection with it: a quarter of those there are. Anybody can name spaces on
/// servers that take their time.
const MOST_WAITING: usize = 16;

/// One look at what there is to tell, and the telling of what is due. It
/// says when something is due that is not yet, or `None` if there is nothing
/// more.
type Round = dyn Fn(Office<'_>) -> Option<Instant> + Send + Sync;

/// What a step of a space's own revision was, for those who listen to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum News {
    /// Someone wrote in it.
    Wrote {
        /// Who.
        did: String,
        /// The revision their repo is at.
        rev: Tid,
        /// The digest of the repo at that revision.
        data: [u8; 32],
    },
    /// Someone was taken out of its writers.
    Removed {
        /// Who.
        did: String,
    },
}

/// Tells other servers that a space has changed. Every copy is the same one.
#[derive(Clone)]
pub(crate) struct Notifier(Arc<Inner>);

/// What there is one of.
struct Inner {
    /// The server, with the store.
    app: Arc<Mutex<App>>,
    /// The way to other servers.
    memory: Arc<Memory>,
    /// What the thread does each time round.
    round: Box<Round>,
    /// Whether the thread is there, and what it has yet to see.
    ///
    /// Someone who has the store may take this. Nobody who has this takes
    /// the store.
    state: Mutex<State>,
    /// Rung at every poke, whenever something has been told or could not be,
    /// and whenever a round is over.
    changed: Condvar,
}

/// What the thread and those who poke it both look at.
#[derive(Debug, Default)]
struct State {
    /// How many times it has been poked.
    pokes: u64,
    /// How many of those had come when the last round that is over began.
    seen: u64,
    /// Whether the thread is there.
    running: bool,
    /// What there is to do.
    desk: Desk,
    /// The power state when the store was last asked, or `None` before that.
    power: Option<PowerState>,
    /// Whether the store has been looked at since the server started or last
    /// woke.
    settled: bool,
    /// When that was, by the memory's clock, if there was a space in it.
    awake_ms: Option<u64>,
    /// The lines that went to the log lately.
    lines: Lines,
}

/// How many lines have gone to the log lately.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Lines {
    /// When the count began, by the memory's clock.
    began_ms: u64,
    /// How many since, those not written included.
    n: u32,
}

/// What becomes of a line for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Room {
    /// It is written.
    Yes,
    /// It is the first that is not. That is written instead.
    NoMore,
    /// Nothing is.
    No,
}

impl Lines {
    /// Counts one more, and says what becomes of it.
    pub(crate) fn count(&mut self, now_ms: u64) -> Room {
        if now_ms.saturating_sub(self.began_ms) >= LINES_MS {
            *self = Lines {
                began_ms: now_ms,
                n: 0,
            };
        }
        self.n = self.n.saturating_add(1);
        match self.n {
            ..LINES => Room::Yes,
            LINES => Room::NoMore,
            _ => Room::No,
        }
    }
}

impl State {
    /// Whether the server started or woke less than an hour ago. After a power
    /// cut the box is there before the router is.
    fn is_new(&self, now_ms: u64) -> bool {
        self.awake_ms
            .is_some_and(|awake| now_ms.saturating_sub(awake) < HOUR_MS)
    }

    /// Notes the power state, which the store has just given, and that the
    /// server has woken if it has. Returns whether the store lets anything be
    /// told.
    fn see(&mut self, power: &Power) -> bool {
        let open = power.state.writes_open();
        let before = self.power.replace(power.state);
        if open && before.is_some_and(|before| !before.writes_open()) {
            self.settled = false;
        }
        open
    }
}

/// Held by the thread for as long as it is there. If a defect ends it in the
/// middle of a round, this says that it has gone, or no poke would ever
/// start another.
struct Here<'a> {
    /// Whose thread it is.
    notifier: &'a Notifier,
    /// The count when this round began.
    seen: u64,
}

impl Drop for Here<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let mut state = self.notifier.state();
        state.running = false;
        // Whoever poked meanwhile was told that the thread was there. What
        // brought this one down is not tried again for that alone: with no
        // new poke there is no new thread.
        if state.pokes != self.seen {
            self.notifier.start(&mut state);
        }
        state.seen = self.seen;
        drop(state);
        self.notifier.0.changed.notify_all();
    }
}

impl Notifier {
    /// One for this server, with nothing to tell yet. To be made once the
    /// server starts and not before: from then on `App::set_outside` has no
    /// memory to change that nobody else has.
    pub(crate) fn new(app: Arc<Mutex<App>>, memory: Arc<Memory>) -> Notifier {
        Notifier::with(app, memory, Box::new(round::round))
    }

    /// The same, doing this each time round.
    pub(crate) fn with(app: Arc<Mutex<App>>, memory: Arc<Memory>, round: Box<Round>) -> Notifier {
        let notifier = Notifier(Arc::new(Inner {
            app,
            memory,
            round,
            state: Mutex::default(),
            changed: Condvar::new(),
        }));
        #[cfg(test)]
        let _ = notifier.0.memory.spaces.notifier.set(notifier.clone());
        notifier
    }

    /// Says that there may be something to tell. It never waits, and may be
    /// called with the store in hand, after the commit or before it: the
    /// thread looks at the store once that is free.
    pub(crate) fn poke(&self) {
        let mut state = self.state();
        self.count(&mut state);
    }

    /// Hears that somebody has written to the store, or said that they have,
    /// and pokes only if there is something to do about it: something to tell
    /// that could be told now or for which a time has to be set, a server that
    /// has just started or woken, or one that is to stop telling. `store` is in
    /// hand already.
    ///
    /// Every commit to a public repo is heard of like this, and in a store
    /// that no space has ever been in it costs one small question.
    pub(crate) fn heard(&self, store: &Store) {
        // What the store cannot say, the thread will hear from it too.
        if self.is_news(store).unwrap_or(true) {
            self.poke();
        }
    }

    /// Hears that an account has become active here. What was written elsewhere in
    /// its spaces while it was not may have been said to a server that could not
    /// take it, as this one, and is not said again. So the writers elsewhere are to
    /// be asked, as after a start, which begins when this is next said to be
    /// [heard](Notifier::heard) of.
    pub(crate) fn has_come(&self) {
        let now_micros = self.0.memory.spaces.now_micros();
        self.state().desk.has_come(now_micros);
    }

    /// Whether there is something to do.
    fn is_news(&self, store: &Store) -> Result<bool, solarpds_store::Error> {
        if !store.has_spaces()? {
            // Nor was there anything to miss before the server started.
            self.state().settled = true;
            return Ok(false);
        }
        let power = store.power()?;
        {
            let mut state = self.state();
            if !state.see(&power) {
                return Ok(state.running);
            }
            if !state.settled || state.desk.is_to_ask() {
                return Ok(true);
            }
        }
        let now_ms = self.0.memory.now_ms();
        let mut news = false;
        store.space_each_owed(&mut |owed| {
            news = self.state().desk.is_news(&owed, now_ms);
            !news
        })?;
        Ok(news)
    }

    /// Says that `space`, whose authority is here, has taken this step, for
    /// those who listen to it. It is told once and not kept on any list: a
    /// listener that missed one sees that by the revision before. It never
    /// waits, and may be called with the store in hand, after the commit.
    pub(crate) fn changed(&self, space: &str, news: News, step: SpaceStep) {
        let now_ms = self.0.memory.now_ms();
        let mut state = self.state();
        state.desk.updates.add(space, news, step, now_ms);
        self.count(&mut state);
    }

    /// The same for all that a change by the authority of `space` did, in the
    /// order it was done in.
    pub(crate) fn all_changed(&self, space: &str, authority: &str, changed: &Changed) {
        for (did, step) in &changed.removed {
            self.changed(space, News::Removed { did: did.clone() }, *step);
        }
        if let Some(repo) = &changed.repo
            && let Some(step) = repo.step
        {
            let news = News::Wrote {
                did: authority.to_owned(),
                rev: repo.rev,
                data: repo.data,
            };
            self.changed(space, news, step);
        }
    }

    /// Pokes, and then waits until word of `repo` has been tried once, which
    /// is the number a commit has for it. It is over as soon as that one try
    /// is, however it went, whoever else is still being told something, and at
    /// once if there is nothing to try now: the server it is for may have been
    /// down a moment ago. After `most` it is over in any case. If a good many
    /// wait already it only pokes.
    ///
    /// Not to be called with the store in hand, which would be waiting for
    /// something that waits for it.
    pub(crate) fn poke_and_wait(&self, repo: i64, most: Duration) {
        let mut state = self.state();
        if state.desk.waiting() >= MOST_WAITING {
            self.count(&mut state);
            return;
        }
        // They are known to wait before anything can be done about it.
        let poke = state.pokes + 1;
        let wait = state.desk.wait_for(repo, poke);
        self.count(&mut state);
        // A round that began before the poke may have looked too soon. If the
        // thread could not be started there is nothing to wait for.
        let waited =
            |state: &mut State| state.running && state.seen < poke && !state.desk.is_over(wait);
        let waited = self.0.changed.wait_timeout_while(state, most, waited);
        let (mut state, _) = waited.unwrap_or_else(PoisonError::into_inner);
        state.desk.stops_waiting(wait);
    }

    /// Counts a poke, and starts the thread if it is not there.
    fn count(&self, state: &mut State) {
        state.pokes += 1;
        if state.running {
            self.0.changed.notify_all();
        } else {
            self.start(state);
        }
    }

    /// Writes a line to the log about what another server did or did not do,
    /// unless there have been a good many lately.
    pub(super) fn say(&self, now_ms: u64, line: &str) {
        let room = self.state().lines.count(now_ms);
        match room {
            Room::Yes => log(format_args!("{line}")),
            Room::NoMore => log(format_args!(
                "there is more to say of what other servers would not take than is written here, \
                 and the next few minutes are left out"
            )),
            Room::No => {}
        }
    }

    /// The part of it that is shared.
    fn state(&self) -> MutexGuard<'_, State> {
        hold(&self.0.state)
    }

    /// Whether the writers elsewhere are to be asked as soon as it looks.
    #[cfg(test)]
    pub(crate) fn is_to_ask(&self) -> bool {
        self.state().desk.is_to_ask()
    }

    /// Has everything that comes to it from now on wait for ever, as if the
    /// process had ended.
    #[cfg(test)]
    pub(super) fn stops_for_good(&self) {
        std::mem::forget(self.state());
    }

    /// Starts the thread. If the system has none to give, what there is to
    /// tell stays on the list until the next poke.
    fn start(&self, state: &mut State) {
        let own = self.clone();
        let spawned = std::thread::Builder::new()
            .name("notifier".into())
            .stack_size(STACK)
            .spawn(move || own.run());
        match spawned {
            Ok(_) => state.running = true,
            Err(e) => log(format_args!("starting a thread: {e}")),
        }
    }

    /// What the thread does: round after round until there is nothing left.
    fn run(&self) {
        let inner = &*self.0;
        let mut here = Here {
            notifier: self,
            seen: 0,
        };
        loop {
            // The count first, and then the store. Whoever adds to the list
            // after that look has yet to poke.
            here.seen = self.state().pokes;
            let due = (inner.round)(Office::new(&inner.app, &inner.memory, self));
            let mut state = self.state();
            state.seen = here.seen;
            inner.changed.notify_all();
            if state.pokes != here.seen {
                continue;
            }
            let Some(due) = due else {
                state.running = false;
                return;
            };
            let wait = due.saturating_duration_since(Instant::now());
            let unpoked = |state: &mut State| state.pokes == here.seen;
            let waited = inner.changed.wait_timeout_while(state, wait, unpoked);
            drop(waited.unwrap_or_else(PoisonError::into_inner));
        }
    }
}

/// Only that it is there.
impl std::fmt::Debug for Notifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notifier").finish_non_exhaustive()
    }
}

#[cfg(test)]
pub(in crate::space) use round::tests::{is_running, settle};

#[cfg(test)]
#[path = "notifier/heard_tests.rs"]
mod heard_tests;

#[cfg(test)]
#[path = "notifier_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "notifier/review31_notifier_managed.rs"]
mod review31_notifier_managed;

#[cfg(test)]
#[path = "notifier/review31_notifier_crowd.rs"]
mod review31_notifier_crowd;

#[cfg(test)]
#[path = "notifier/review31_notifier_queue.rs"]
mod review31_notifier_queue;

#[cfg(test)]
#[path = "notifier/review31_notifier_hiccup.rs"]
mod review31_notifier_hiccup;

#[cfg(test)]
#[path = "notifier/review31_notifier_night.rs"]
mod review31_notifier_night;

#[cfg(test)]
#[path = "notifier/review31_notifier_storm.rs"]
mod review31_notifier_storm;

#[cfg(test)]
#[path = "notifier/review31_notifier_rest.rs"]
mod review31_notifier_rest;

#[cfg(test)]
#[path = "notifier/review31_notifier_again.rs"]
mod review31_notifier_again;

#[cfg(test)]
#[path = "notifier/review31_notifier_held.rs"]
mod review31_notifier_held;

#[cfg(test)]
#[path = "notifier/review32_queue_model.rs"]
mod review32_queue_model;

#[cfg(test)]
#[path = "notifier/review32_queue_stuck.rs"]
mod review32_queue_stuck;

#[cfg(test)]
#[path = "notifier/review32_queue_lookup.rs"]
mod review32_queue_lookup;

#[cfg(test)]
#[path = "notifier/review32_queue_away.rs"]
mod review32_queue_away;

#[cfg(test)]
#[path = "notifier/review32_queue_idle.rs"]
mod review32_queue_idle;

#[cfg(test)]
#[path = "notifier/review33_desk_days.rs"]
mod review33_desk_days;

#[cfg(test)]
#[path = "notifier/review33_judge_unpoked.rs"]
mod review33_judge_unpoked;

#[cfg(test)]
#[path = "notifier/review33_wayout_former_home.rs"]
mod review33_wayout_former_home;

#[cfg(test)]
#[path = "notifier/review34_word_looks.rs"]
mod review34_word_looks;
