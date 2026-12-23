//! One time round: looking at what there is to tell, and handing it out.
//!
//! The thread itself tells nobody anything. It looks at the store, starts as
//! many others as there is work for and there may be, and looks again when it
//! is poked or when some of it has been done. So a server that takes its time
//! holds up what is for that server, and no look at the store. The others
//! last for as long as there is something for them, and all have gone when
//! the round is over.

use super::desk::End;
use super::sending::one;
use super::updates::Listener;
use super::whom::More;
use super::{Notifier, STACK, State};
use crate::oauth::{SENDERS, random};
use crate::respond::log;
use crate::space::Office;
use solarpds_store::space::Owed;
use solarpds_store::{Error, PowerState, Store};
use std::sync::PoisonError;
use std::thread::{Builder, Scope, ScopedJoinHandle};
use std::time::{Duration, Instant};

/// How long to wait before the store is asked again if it could not say what
/// there is to tell.
const STORE_AGAIN: Duration = Duration::from_secs(60);

/// How many writers elsewhere are taken from the store at once.
const PAGE: usize = 16;

/// How many are asked, after a start or a sleep, of those who may write in the
/// spaces here and have never been heard of. For each a stranger's server learns
/// that they are on a list here, and most have written nothing.
const UNHEARD: usize = 64;

/// Whoever is telling somebody something, for as long as they last.
type Hands<'s> = Vec<ScopedJoinHandle<'s, ()>>;

/// Tells what is due, and says when something is that is not yet. The store
/// gives nothing while the server winds down, sleeps or wakes, so it ends
/// then as soon as what is on its way has been answered or given up, and does
/// not keep the board from being switched off.
pub(super) fn round(office: Office<'_>) -> Option<Instant> {
    let notifier = office.notifier;
    std::thread::scope(|scope| {
        let mut hands = Hands::new();
        loop {
            // The count first, and then the store.
            let seen = notifier.state().pokes;
            if let Err(why) = look(office, seen) {
                let line = format!("looking for what other servers are to be told: {why}");
                notifier.say(office.memory.now_ms(), &line);
                stop(notifier);
                rest(hands);
                return Some(Instant::now() + STORE_AGAIN);
            }
            if hand_out(office, scope, &mut hands, seen) {
                continue;
            }
            rest(hands);
            note_told(office);
            let now_ms = office.memory.now_ms();
            let next_ms = notifier.state().desk.next_ms()?;
            let wait = Duration::from_millis(next_ms.saturating_sub(now_ms));
            return Some(Instant::now() + wait);
        }
    })
}

/// Once all has been told that there was to tell after a start or a sleep:
/// writes down what the hosts of spaces have heard, or each start would tell
/// them all of it again. Not after every round: that would be a sync for nearly
/// every notice.
fn note_told(office: Office<'_>) {
    if !std::mem::take(&mut office.notifier.state().noting) {
        return;
    }
    let written = office.app().store().space_write_told();
    if let Err(why) = written {
        let line = format!("writing down what other servers have heard: {why}");
        office.notifier.say(office.memory.now_ms(), &line);
    }
}

/// Waits for whoever is still there to be gone. One that a defect has ended
/// has said so at the desk: see [`Going`].
fn rest(hands: Hands<'_>) {
    for hand in hands {
        let _ = hand.join();
    }
}

/// Has everything done that can be done now. Returns whether the store is to
/// be looked at again, or else that there is nothing left and nobody at
/// anything.
fn hand_out<'s, 'e: 's>(
    office: Office<'e>,
    scope: &'s Scope<'s, 'e>,
    hands: &mut Hands<'s>,
    seen: u64,
) -> bool {
    let notifier = office.notifier;
    let mut state = notifier.state();
    loop {
        let now_ms = office.memory.now_ms();
        if state.pokes != seen || state.desk.wants_look(now_ms) {
            return true;
        }
        if let Some(job) = state.desk.next() {
            drop(state);
            rest(hands.extract_if(.., |hand| hand.is_finished()).collect());
            start(office, scope, hands, job);
            state = notifier.state();
            continue;
        }
        if state.desk.going() == 0 {
            return false;
        }
        let next_ms = state.desk.next_ms();
        let wait = next_ms.map_or(STORE_AGAIN, |next_ms| {
            Duration::from_millis(next_ms.saturating_sub(now_ms)).min(STORE_AGAIN)
        });
        let idle = |state: &mut State| {
            state.pokes == seen
                && state.desk.going() > 0
                && !state.desk.has_work()
                && !state.desk.wants_look(now_ms)
        };
        let waited = notifier.0.changed.wait_timeout_while(state, wait, idle);
        state = waited.unwrap_or_else(PoisonError::into_inner).0;
    }
}

/// Starts somebody on a job. If the system has no thread to give, it is done
/// here, and everything else waits for it.
fn start<'s, 'e: 's>(
    office: Office<'e>,
    scope: &'s Scope<'s, 'e>,
    hands: &mut Hands<'s>,
    job: u64,
) {
    let notifier = office.notifier;
    let started = Builder::new()
        .name("notice".into())
        .stack_size(STACK)
        .spawn_scoped(scope, move || {
            // What the round was given to work with cannot be handed on.
            let inner = &*notifier.0;
            work(Office::new(&inner.app, &inner.memory, notifier), job);
        });
    match started {
        Ok(hand) => hands.push(hand),
        Err(why) => {
            log(format_args!("starting a thread: {why}"));
            work(office, job);
        }
    }
}

/// Held by whoever is at a job. If a defect ends them in the middle of it,
/// this says so, or its server would be told nothing more, and whoever waits
/// for it would wait in vain. What brought them down is not tried again until
/// it changes or the server starts anew.
struct Going<'a> {
    /// Whose job it is.
    office: Office<'a>,
    /// Its number.
    job: u64,
}

impl Drop for Going<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let mut state = self.office.notifier.state();
            let now_ms = self.office.memory.now_ms();
            state.desk.done(self.job, End::Held(None), 0, now_ms, 0);
            drop(state);
            self.office.notifier.0.changed.notify_all();
        }
    }
}

/// Does one job after another, as long as there is one, and says what came of
/// each.
fn work(office: Office<'_>, job: u64) {
    let notifier = office.notifier;
    let mut next = Some(job);
    while let Some(job) = next {
        let going = Going { office, job };
        let began = Instant::now();
        let end = one(office, job);
        let took_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
        let luck = random::<2>().map_or(u16::MAX, u16::from_be_bytes);
        let now_ms = office.memory.now_ms();
        let mut state = notifier.state();
        state.desk.done(job, end, took_ms, now_ms, luck);
        drop(going);
        next = state.desk.next();
        drop(state);
        notifier.0.changed.notify_all();
    }
}

/// Looks at the store for what there is to tell, all of it that was there
/// when the poke `seen` came. The store is taken first, and the notifier's
/// own lock for a moment at a time after that.
fn look(office: Office<'_>, seen: u64) -> Result<(), Error> {
    let notifier = office.notifier;
    let (now_ms, now_micros) = (office.memory.now_ms(), office.memory.spaces.now_micros());
    let app = office.app();
    let store = app.store();
    if !store.has_spaces()? {
        // Nor was there anything to miss.
        notifier.state().settled = true;
        stop(notifier);
        return Ok(());
    }
    let power = store.power()?;
    {
        let mut state = notifier.state();
        if !state.see(&power) {
            drop(state);
            stop(notifier);
            return Ok(());
        }
        // One at a time while there is little power.
        state.desk.begin_look(match power.state {
            PowerState::Thrifty => 1,
            _ => SENDERS,
        });
        if !std::mem::replace(&mut state.settled, true) {
            state.desk.begin_anew();
            state.noting = true;
        }
    }
    store.space_each_owed(&mut |owed: Owed| {
        notifier.state().desk.offer(owed, now_ms);
        true
    })?;
    notifier.state().desk.end_look(seen);
    // Whoever waits for something that there is nothing to do about has waited
    // long enough.
    notifier.0.changed.notify_all();
    listeners(notifier, store, (now_ms, now_micros))?;
    writers(notifier, store, (now_ms, now_micros))
}

/// Has everything stop but what is on its way, and lets go whoever waits for
/// some of it.
fn stop(notifier: &Notifier) {
    notifier.state().desk.stop();
    notifier.0.changed.notify_all();
}

/// Has those who listen to a space hear what is due.
fn listeners(notifier: &Notifier, store: &Store, now: (u64, u64)) -> Result<(), Error> {
    let (now_ms, now_micros) = now;
    let due = notifier.state().desk.updates.due(now_ms);
    for space in due {
        let there = store.space_listening(&space, now_micros)?;
        let there: Vec<Listener> = there
            .into_iter()
            .map(|(endpoint, token, expires)| Listener {
                space: space.clone(),
                endpoint,
                token,
                expires,
            })
            .collect();
        notifier.state().desk.spread(&space, &there, now_ms);
    }
    Ok(())
}

/// Has the writers elsewhere asked where their repos are, after a start or a
/// sleep: what they said while this server was not there may never be said
/// again.
fn writers(notifier: &Notifier, store: &Store, now: (u64, u64)) -> Result<(), Error> {
    let (now_ms, now_micros) = now;
    let mut state = notifier.state();
    state.desk.begin_asking(now_micros, now_ms);
    while let Some(more) = state.desk.wants_writers() {
        let after = match more {
            More::Writers(after) => Some(after.cloned()),
            More::Unheard => None,
        };
        drop(state);
        let page = match after {
            Some(after) => store.space_writers_elsewhere(after.as_ref(), now_micros, PAGE)?,
            None => {
                let luck = random::<8>().map_or(now_micros, u64::from_be_bytes);
                store.space_members_unheard(luck, UNHEARD)?
            }
        };
        state = notifier.state();
        state.desk.writers(page, now_ms);
    }
    Ok(())
}

#[cfg(test)]
#[path = "round_tests.rs"]
pub(super) mod tests;
