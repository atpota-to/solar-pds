//! The thread that tells others (skeleton of lane 0).

use crate::oauth::{Errand, Memory, SENDERS, hold};
use crate::respond::{App, log};
use solarpds_store::space::Owed;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Tells others that a space has changed. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Notifier(Arc<Inner>);

struct Inner {
    app: Arc<Mutex<App>>,
    memory: Arc<Memory>,
    state: Mutex<State>,
    changed: Condvar,
}

/// Taken after the store if both are, never before it.
#[derive(Default)]
struct State {
    /// Counts the pokes.
    pokes: u64,
    /// Whether the thread is there.
    running: bool,
    /// Senders on their way.
    sending: usize,
}

/// Says the thread has gone, however it went.
struct Gone<'a>(&'a Inner);

impl Drop for Gone<'_> {
    fn drop(&mut self) {
        hold(&self.0.state).running = false;
    }
}

impl Notifier {
    pub(crate) fn new(app: Arc<Mutex<App>>, memory: Arc<Memory>) -> Notifier {
        Notifier(Arc::new(Inner {
            app,
            memory,
            state: Mutex::default(),
            changed: Condvar::new(),
        }))
    }

    /// There may be something to tell. Never waits, and may be called with
    /// the store held.
    pub(crate) fn poke(&self) {
        let mut state = hold(&self.0.state);
        state.pokes = state.pokes.wrapping_add(1);
        self.0.changed.notify_all();
        if state.running {
            return;
        }
        let own = self.clone();
        let spawned = std::thread::Builder::new()
            .name("notifier".into())
            .stack_size(256 * 1024)
            .spawn(move || own.run());
        match spawned {
            Ok(_) => state.running = true,
            Err(e) => log(format_args!("starting the notifier: {e}")),
        }
    }

    fn run(&self) {
        let inner = &*self.0;
        let gone = Gone(inner);
        loop {
            // The count first, then the store, with nothing else held: a
            // write that lands after the look has poked since the count.
            let seen = hold(&inner.state).pokes;
            let owed = hold(&inner.app).store().space_owed(SENDERS);
            let owed = owed.unwrap_or_default();
            let again: Option<Duration> = None;
            for one in owed {
                self.send(one);
            }
            let mut state = hold(&inner.state);
            if state.pokes != seen {
                continue;
            }
            match again {
                Some(after) => {
                    let _ = inner
                        .changed
                        .wait_timeout_while(state, after, |state| state.pokes == seen);
                }
                None if state.sending == 0 => {
                    // Under the one lock with the last look at the count, so
                    // that no poke falls between.
                    state.running = false;
                    std::mem::forget(gone);
                    return;
                }
                None => {
                    drop(inner.changed.wait_while(state, |state| state.pokes == seen));
                }
            }
        }
    }

    fn send(&self, owed: Owed) {
        let own = self.clone();
        hold(&self.0.state).sending += 1;
        let spawned = std::thread::Builder::new()
            .name("notice".into())
            .spawn(move || {
                let mut errand =
                    Errand::own(&own.0.memory, Instant::now() + Duration::from_secs(20));
                let _ = errand.get("https://plc.directory/x", crate::oauth::Wanted::Identity);
                drop(errand);
                let _ = owed;
                let app = hold(&own.0.app);
                let _ = app.store().power();
                drop(app);
                hold(&own.0.state).sending -= 1;
                own.poke();
            });
        if spawned.is_err() {
            hold(&self.0.state).sending -= 1;
        }
    }
}
