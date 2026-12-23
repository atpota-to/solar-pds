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

use super::Office;
use crate::oauth::{Memory, SENDERS, hold};
use crate::respond::{App, log};
use solarpds_store::space::{Changed, SpaceStep};
use solarpds_syntax::Tid;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How much stack its thread has, in bytes: as much as a connection's.
const STACK: usize = 256 * 1024;

/// How long to wait before the store is asked again if it could not say what
/// there is to tell.
const STORE_AGAIN: Duration = Duration::from_secs(60);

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
    /// Rung at every poke, and whenever a round is over.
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
        Notifier::with(app, memory, Box::new(round))
    }

    /// The same, doing this each time round.
    pub(crate) fn with(app: Arc<Mutex<App>>, memory: Arc<Memory>, round: Box<Round>) -> Notifier {
        Notifier(Arc::new(Inner {
            app,
            memory,
            round,
            state: Mutex::default(),
            changed: Condvar::new(),
        }))
    }

    /// Says that there may be something to tell. It never waits, and may be
    /// called with the store in hand, after the commit or before it: the
    /// thread looks at the store once that is free.
    pub(crate) fn poke(&self) {
        self.count();
    }

    /// Says that `space`, whose authority is here, has taken this step, for
    /// those who listen to it. It is told once and not kept on any list: a
    /// listener that missed one sees that by the revision before. It never
    /// waits, and may be called with the store in hand, after the commit.
    pub(crate) fn changed(&self, _space: &str, _news: News, _step: SpaceStep) {
        self.count();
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

    /// The same, and then waits until all there was to tell has been tried
    /// once, or for `most` if that takes longer. Not to be called with the
    /// store in hand, which would be waiting for something that waits for it.
    pub(crate) fn poke_and_wait(&self, most: Duration) {
        let poke = self.count();
        let state = self.state();
        // A round that began before the poke may have looked too soon. If the
        // thread could not be started there is nothing to wait for.
        let waited = |state: &mut State| state.running && state.seen < poke;
        drop(self.0.changed.wait_timeout_while(state, most, waited));
    }

    /// Counts a poke, and starts the thread if it is not there. Returns the
    /// number of the poke.
    fn count(&self) -> u64 {
        let mut state = self.state();
        state.pokes += 1;
        if state.running {
            self.0.changed.notify_all();
        } else {
            self.start(&mut state);
        }
        state.pokes
    }

    /// The part of it that is shared.
    fn state(&self) -> MutexGuard<'_, State> {
        hold(&self.0.state)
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

/// Looks at what there is to tell. The store gives nothing while the server
/// winds down, sleeps or wakes, so the thread ends then and does not keep
/// the board from being switched off.
///
/// Nothing is sent yet, and what is on the list stays there.
fn round(office: Office<'_>) -> Option<Instant> {
    match office.app().store().space_owed(SENDERS) {
        Ok(_) => None,
        Err(e) => {
            log(format_args!(
                "looking for what other servers are to be told: {e}"
            ));
            Some(Instant::now() + STORE_AGAIN)
        }
    }
}

#[cfg(test)]
#[path = "notifier_tests.rs"]
mod tests;
