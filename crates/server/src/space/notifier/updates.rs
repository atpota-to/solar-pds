//! What happened in the spaces here that those who listen to them have still
//! to hear, and which of those do not answer.
//!
//! It is told once and is on no list in the store. What cannot be told is let
//! go, and whoever missed it sees that by the revision before: each step says
//! which one it follows. So of two steps by one writer the later is enough,
//! as long as what came after the first is said to follow what came before
//! it, and what is let go for want of room leaves the gap that it is.

use super::News;
use super::hosts::{HOUR_MS, MINUTE_MS, growing, make_room};
use crate::space::memory::short;
use solarpds_store::space::SpaceStep;
use solarpds_syntax::Tid;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

/// How many steps of one space wait to be told, and how many for one
/// listener.
const MOST_WAITING: usize = 64;

/// How many spaces have steps waiting. The one that has waited longest makes
/// room.
const MOST_SPACES: usize = 256;

/// How long it is at least from one round for a space to the next, in
/// milliseconds: many who write at once are told of together.
const PACE_MS: u64 = 2_000;

/// How long a listener that did not answer twice in a row is told nothing, in
/// milliseconds. It doubles with every failure after that, up to an hour.
const QUIET_MS: u64 = MINUTE_MS;

/// How many listeners that did not answer are remembered.
const MOST_QUIET: usize = 1024;

/// A step of a space's own revision, for one who listens to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Update {
    /// What it was. Everyone who listens is told the same.
    pub news: Arc<News>,
    /// The revision the space is at with it.
    pub rev: Tid,
    /// The one that whoever hears it is to have heard before.
    pub prev: Option<Tid>,
}

impl News {
    /// Whose repo it is about.
    fn did(&self) -> &str {
        match self {
            News::Wrote { did, .. } | News::Removed { did } => did,
        }
    }
}

/// The steps that wait to be told, the oldest first.
#[derive(Debug, Clone, Default)]
pub(super) struct Queue(VecDeque<Update>);

impl Queue {
    /// Puts a step where it belongs, which is not always last: two who make one
    /// each at the same moment may say so in either order.
    ///
    /// Of two by one writer the first is left out once there is one that says
    /// it follows it, which then follows what came before. Until there is,
    /// something was lost or is still to come, and which it is cannot be seen.
    pub(super) fn add(&mut self, new: Update) {
        let later = self.0.iter().rev().take_while(|one| one.rev > new.rev);
        let at = self.0.len() - later.count();
        let (news, before) = (new.news.clone(), new.prev);
        self.0.insert(at, new);
        // It can make a difference to those by the same writer, and to the one
        // it follows. For the others all is as it was.
        let mut at = 0;
        while let Some(old) = self.0.get(at) {
            let is_touched = old.news.did() == news.did() || Some(old.rev) == before;
            if !(is_touched && self.fold(at)) {
                at += 1;
            }
        }
        if self.0.len() > MOST_WAITING {
            // The oldest, so that whoever has fallen behind sees it at once.
            self.0.pop_front();
        }
    }

    /// Leaves out the step there if its writer has made another since and the
    /// one that follows it is here, and says whether it did.
    fn fold(&mut self, at: usize) -> bool {
        let Some(old) = self.0.get(at) else {
            return false;
        };
        let (rev, prev) = (old.rev, old.prev);
        let since = || self.0.iter().skip(at + 1);
        if !since().any(|one| one.news.did() == old.news.did()) {
            return false;
        }
        let Some(next) = since().position(|one| one.prev == Some(rev)) else {
            return false;
        };
        if let Some(next) = self.0.get_mut(at + 1 + next) {
            next.prev = prev;
        }
        self.0.remove(at).is_some()
    }

    /// Takes the oldest.
    pub(super) fn next(&mut self) -> Option<Update> {
        self.0.pop_front()
    }

    /// Whether there is none.
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Puts all of another's behind these.
    pub(super) fn add_all(&mut self, more: &Queue) {
        for one in &more.0 {
            self.add(one.clone());
        }
    }
}

/// What waits for one space.
#[derive(Debug)]
struct Waiting {
    /// The space.
    space: String,
    /// Its steps.
    steps: Queue,
    /// When they may be told.
    from_ms: u64,
}

/// The steps of all spaces that wait to be told.
#[derive(Debug, Default)]
pub(super) struct Updates(Vec<Waiting>);

impl Updates {
    /// Adds a step of a space. It is due at once if the space has been quiet.
    pub(super) fn add(&mut self, space: &str, news: News, step: SpaceStep, now_ms: u64) {
        let update = Update {
            news: Arc::new(news),
            rev: step.rev,
            prev: step.prev,
        };
        if let Some(there) = self.0.iter_mut().find(|there| there.space == space) {
            there.steps.add(update);
            return;
        }
        self.0
            .retain(|there| !there.steps.is_empty() || there.from_ms > now_ms);
        if self.0.len() >= MOST_SPACES {
            self.0.remove(0);
        }
        let mut steps = Queue::default();
        steps.add(update);
        self.0.push(Waiting {
            space: space.into(),
            steps,
            from_ms: now_ms,
        });
    }

    /// The spaces with something to tell now.
    pub(super) fn due(&self, now_ms: u64) -> Vec<String> {
        let due = |there: &&Waiting| !there.steps.is_empty() && there.from_ms <= now_ms;
        self.0
            .iter()
            .filter(due)
            .map(|there| there.space.clone())
            .collect()
    }

    /// When the next of them is due.
    pub(super) fn next_ms(&self) -> Option<u64> {
        let waiting = self.0.iter().filter(|there| !there.steps.is_empty());
        waiting.map(|there| there.from_ms).min()
    }

    /// Takes all that waits for a space. If anybody is told of it there is no
    /// more for a while.
    pub(super) fn take(&mut self, space: &str, told: bool, now_ms: u64) -> Queue {
        let Some(at) = self.0.iter().position(|there| there.space == space) else {
            return Queue::default();
        };
        if !told {
            return self.0.remove(at).steps;
        }
        let Some(there) = self.0.get_mut(at) else {
            return Queue::default();
        };
        there.from_ms = now_ms.saturating_add(PACE_MS);
        std::mem::take(&mut there.steps)
    }

    /// Lets go of everything.
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

/// One who listens to a space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Listener {
    /// The space.
    pub space: String,
    /// Where they are told.
    pub endpoint: String,
    /// The secret they are told with.
    pub token: String,
    /// When their registration ends, which changes whenever they register
    /// again.
    pub expires: u64,
    /// Whether whoever they are there for is known in the space. They cost
    /// nothing to be if not, so what is told them is taken to be slow.
    pub is_known: bool,
}

impl Listener {
    /// What they are known by among those that do not answer.
    fn name(&self) -> u64 {
        short(&[&self.space, &self.endpoint, &self.token])
    }

    /// Whether they are the same, registered again or not.
    pub(super) fn is(&self, other: &Listener) -> bool {
        (&self.space, &self.endpoint, &self.token) == (&other.space, &other.endpoint, &other.token)
    }
}

/// One who did not answer.
#[derive(Debug, Clone, Copy)]
struct Silence {
    /// How often in a row.
    fails: u32,
    /// Until when they are told nothing.
    until_ms: u64,
    /// When their registration was to end then.
    expires: u64,
}

/// Those who listen and did not answer when they were last told something.
#[derive(Debug, Default)]
pub(super) struct Quiet(BTreeMap<u64, Silence>);

impl Quiet {
    /// Whether a listener is told nothing for now. One that has registered
    /// again since is there after all.
    pub(super) fn has(&mut self, listener: &Listener, now_ms: u64) -> bool {
        let name = listener.name();
        match self.0.get(&name) {
            Some(silence) if silence.expires == listener.expires => silence.until_ms > now_ms,
            Some(_) => {
                self.0.remove(&name);
                false
            }
            None => false,
        }
    }

    /// Notes that a listener did not answer. `asked` is for how many seconds
    /// they want to be left alone, if they said so. One miss by itself is
    /// mostly one of the moment: they are told of the next step, and only if
    /// they miss that too is there silence.
    pub(super) fn add(&mut self, listener: &Listener, asked: Option<u64>, now_ms: u64) {
        let name = listener.name();
        let before = self.0.get(&name);
        if before.is_none() {
            make_room(&mut self.0, MOST_QUIET, |silence| silence.until_ms);
        }
        let fails = self.0.get(&name).map_or(0, |silence| silence.fails);
        let fails = fails.saturating_add(1);
        let asked_ms = asked.unwrap_or(0).saturating_mul(1000).min(HOUR_MS);
        let quiet_ms = match fails {
            1 => 0,
            _ => growing(QUIET_MS, fails - 1),
        };
        let silence = Silence {
            fails,
            until_ms: now_ms.saturating_add(quiet_ms.max(asked_ms)),
            expires: listener.expires,
        };
        self.0.insert(name, silence);
    }

    /// Notes that a listener has answered.
    pub(super) fn remove(&mut self, listener: &Listener) {
        self.0.remove(&listener.name());
    }

    /// Lets go of everyone, as after a sleep.
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
#[path = "updates_tests.rs"]
mod tests;
