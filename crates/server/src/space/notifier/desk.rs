//! What there is to tell just now, who is telling it, and what has to wait.
//!
//! The store has the list of what is owed, and this has a small part of it:
//! what can be told at this moment. Each look at the store puts it here, and
//! the threads that tell take it from here, one thing each, and say what came
//! of it. There is never more than one on its way to one server.
//!
//! All of it is behind the notifier's one lock, which is never held while the
//! store is waited for or anybody is asked. So nothing here waits, and every
//! time is given: milliseconds by the clock of the server's memory.

use super::hosts::{Hosts, MINUTE_MS, given, make_room, pause};
use super::updates::{Listener, Queue, Quiet, Update, Updates};
use super::whom::{Asking, More, Next};
use crate::space::identities::origin;
use solarpds_store::space::{FarWriter, Owed};
use solarpds_syntax::{SpaceRef, Tid};
use std::collections::BTreeMap;

/// How many things that are owed there are here at most, but for what somebody
/// waits for. More of it stays in the store until some of it is done.
const MOST: usize = 128;

/// How many of those may be the ends of registrations and of spaces. There can
/// be as many of them as ever listened, most of whom may be gone, and what
/// people write is not to stay in the store for them.
const MOST_ENDS: usize = 64;

/// How many of those may be for one server, so that a crowd of them leaves
/// room for the others.
const MOST_AT_PLACE: usize = 16;

/// How many who listen can be told something at once. Whoever there is no
/// room for has missed it, and sees that.
const MOST_LISTENERS: usize = 256;

/// How many of those may be there for somebody who is not known in the space.
/// Anybody can have as many as there are places in a space that anybody may
/// read, and who is known is not to miss anything for them.
const MOST_STRANGERS: usize = 128;

/// How many repos and listeners are remembered that have to wait by
/// themselves, whatever their server does for the others. If there are more,
/// it is their server that waits, or they would be tried again and again for
/// want of anything that says not to.
const MOST_HELD: usize = 1024;

/// How long a refusal is waited over that may be only of the moment, in
/// milliseconds: whoever refused may be reading the sender's new document.
const REFUSED_MS: u64 = MINUTE_MS;

/// How long nothing is tried again that this server could not do, in
/// milliseconds.
const OURS_MS: u64 = MINUTE_MS;

/// How long an answer took that counts as slow, in milliseconds.
const SLOW_MS: u64 = 1000;

/// How many slow servers are remembered, and how many that were given
/// something lately.
const MOST_SLOW: usize = 256;

/// How many kinds of things to do there are: see [`Desk::kind`].
const KINDS: usize = 10;

/// How long it is at least from one asking of all the writers elsewhere to the
/// next, in microseconds: an hour. A server that naps does not ask everybody
/// each time.
const ASK_AGAIN_MICROS: u64 = 60 * 60 * 1_000_000;

/// What is owed, by its number in the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Key {
    /// Word of a repo's head.
    Repo(i64),
    /// Word to a listener, of an end.
    Listener(i64),
}

impl Key {
    /// Which this is.
    fn of(owed: &Owed) -> Key {
        match owed {
            Owed::Repo { repo, .. } | Owed::Judge { repo, .. } => Key::Repo(*repo),
            Owed::Listener { row, .. } => Key::Listener(*row),
        }
    }
}

/// What tells one state of a thing that is owed from the next: a repo's
/// revision and whether it is for this server to judge, which is another
/// question than what the server that its space was at has said of it; or what a
/// listener is owed and since when.
type Stage = (Option<Tid>, bool, Option<u64>);

/// The one this is at.
fn stage(owed: &Owed) -> Stage {
    match owed {
        Owed::Repo { rev, .. } => (Some(*rev), false, None),
        Owed::Judge { rev, .. } => (Some(*rev), true, None),
        Owed::Listener {
            deleted,
            owed_since,
            ..
        } => (None, *deleted, *owed_since),
    }
}

/// How often something failed before.
fn tries(owed: &Owed) -> u32 {
    match owed {
        Owed::Repo { tries, .. } | Owed::Judge { tries, .. } | Owed::Listener { tries, .. } => {
            *tries
        }
    }
}

/// What stands for the server something is for, until it is known which that
/// is.
pub(super) fn name(owed: &Owed) -> String {
    match owed {
        Owed::Repo { space, .. } => match SpaceRef::new(space) {
            Ok(space) => space.authority().as_str().into(),
            Err(_) => space.clone(),
        },
        // Whom to ask is in the space's policy, if anybody has to be.
        Owed::Judge { space, .. } => space.clone(),
        Owed::Listener { endpoint, .. } => origin(endpoint).unwrap_or_else(|| endpoint.clone()),
    }
}

/// One thing to do.
#[derive(Debug, Clone)]
pub(super) enum What {
    /// To tell somebody what they are owed.
    Owed(Owed),
    /// To tell someone who listens the next of what happened.
    Live(Listener, Queue),
    /// To ask a writer's server where their repo is.
    Far(FarWriter),
}

impl What {
    /// What goes first of the kinds of things to do, if there are several whose
    /// turn it is: what people here wrote, then what the listeners of those who
    /// are known hear, then asking, then what the listeners of strangers hear.
    /// Last come the ends that listeners are owed. Those keep for days, and are
    /// often for somebody who is gone.
    fn rank(&self) -> usize {
        match self {
            What::Owed(Owed::Repo { .. } | Owed::Judge { .. }) => 0,
            What::Live(listener, _) if listener.is_known => 1,
            What::Far(_) => 2,
            What::Live(..) => 3,
            What::Owed(Owed::Listener { .. }) => 4,
        }
    }

    /// Whether it is something to tell the listener of a stranger.
    fn is_strangers(&self) -> bool {
        matches!(self, What::Live(listener, _) if !listener.is_known)
    }
}

/// What somebody was given to do.
#[derive(Debug, Clone)]
pub(super) enum Task {
    /// See [`What::Owed`].
    Owed(Owed),
    /// See [`What::Live`]. This is the next.
    Live(Listener, Update),
    /// See [`What::Far`].
    Far(FarWriter),
}

/// One thing to do, and how it stands with it.
#[derive(Debug)]
struct Job {
    /// Its number.
    id: u64,
    /// What it is.
    what: What,
    /// The server it is for, or what stands for that.
    place: String,
    /// Whether somebody is at it.
    going: bool,
    /// Whether it is about something that has changed since they began.
    stale: bool,
    /// The last look at the store that found it.
    look: u64,
}

impl Job {
    /// What stands for the server it is for.
    fn name(&self) -> String {
        match &self.what {
            What::Owed(owed) => name(owed),
            What::Live(..) => self.place.clone(),
            What::Far(writer) => writer.did.clone(),
        }
    }

    /// What it is owed as, if it is.
    fn key(&self) -> Option<Key> {
        match &self.what {
            What::Owed(owed) => Some(Key::of(owed)),
            _ => None,
        }
    }

    /// The revision it is about, if it is word of a repo here.
    fn rev(&self) -> Option<Tid> {
        match &self.what {
            What::Owed(owed) => stage(owed).0,
            _ => None,
        }
    }
}

/// Why one thing waits though its server is there.
#[derive(Debug, Clone, Copy)]
struct Hold {
    /// The state of it that this is about.
    stage: Stage,
    /// Until when it waits in that state, or `None` for as long as nothing
    /// changes.
    until_ms: Option<u64>,
    /// Until when it waits in any other state, which is long over but for
    /// what there has been too much of.
    others_ms: u64,
    /// Whether it has been refused in this state. The next refusal counts.
    refused: bool,
    /// How often in a row it could not be taken in this state.
    fails: u32,
    /// The last look at the store that found it.
    look: u64,
}

impl Hold {
    /// Until when something waits as it stands, or `None` for as long as
    /// nothing changes.
    fn until_ms(&self, owed: &Owed) -> Option<u64> {
        if self.stage == stage(owed) {
            self.until_ms
        } else {
            Some(self.others_ms)
        }
    }
}

/// Someone who waits until a repo's first word has been tried.
#[derive(Debug)]
struct Wait {
    /// Their number.
    id: u64,
    /// The repo.
    repo: i64,
    /// The poke they came with. A look before that may have been too soon.
    poke: u64,
    /// Whether it has been.
    over: bool,
}

/// What came of one thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// Whoever it was for has answered, and it is settled.
    Answered,
    /// There was nothing to do any more. Nobody was asked.
    Nothing,
    /// The server it is for turned out to be one that is left alone just now.
    /// Nobody was asked.
    Alone,
    /// It could not be found out which server it is for.
    Nowhere,
    /// Whoever it was for could not be asked, or not answer. They want to be
    /// left alone for so many seconds, if they said so.
    Failed(Option<u64>),
    /// They answered, and it waits until then, or until something changes.
    Held(Option<u64>),
    /// They answered that they cannot take it now, and want to be asked again
    /// in so many seconds, if they said so. That is about this one thing: they
    /// are there, and what stands in its way may be nowhere else.
    NotNow(Option<u64>),
    /// They answered that there has been too much of this one, and it may be
    /// told again in so many seconds, if they said so.
    TooMuch(Option<u64>),
    /// They refused it, which may be only of the moment.
    Refused,
    /// A listener said that it cannot hear anything now, and may want to be
    /// left alone for so many seconds.
    Unheard(Option<u64>),
    /// Something went wrong on this side.
    Ours,
    /// It is not what it was, and is to be looked up again.
    Changed,
    /// It went back to the desk before anybody was asked: see
    /// [`Desk::claim`].
    Returned,
}

/// What there is to tell just now.
#[derive(Debug, Default)]
pub(super) struct Desk {
    /// Everything to do.
    jobs: Vec<Job>,
    /// The number of the last job, or of the last who waits.
    last_id: u64,
    /// The number of the last look at the store.
    look: u64,
    /// The last poke there had been when the last look began that saw
    /// everything.
    seen: u64,
    /// How many may be at something at once. None while the store gives
    /// nothing.
    most: usize,
    /// Which servers are left alone, and until when.
    hosts: Hosts,
    /// What waits by itself.
    held: BTreeMap<Key, Hold>,
    /// The servers that were slow to answer the last time, or to be found not
    /// to answer, with how long it took. They come after the others.
    slow: BTreeMap<String, u64>,
    /// The number of the last job that was given to somebody.
    turn: u64,
    /// By the server, the number of the last that was given out for it. The one
    /// whose turn was longest ago comes first, or one server that is owed a
    /// great deal would be told all of it before the next hears anything.
    turns: BTreeMap<String, u64>,
    /// The same by the kind of thing: see [`Desk::kind`].
    kinds: [u64; KINDS],
    /// What happened in the spaces here.
    pub updates: Updates,
    /// Who does not answer.
    quiet: Quiet,
    /// The writers elsewhere who are being asked.
    asking: Option<Asking>,
    /// Whether the store is to be looked at again.
    again: bool,
    /// Whether something was left in the store for want of room.
    more: bool,
    /// Whether the writers elsewhere are to be asked once that may be done.
    ask: bool,
    /// When they were last begun with, by the wall clock, in microseconds, if
    /// there was anybody to ask.
    asked_micros: Option<u64>,
    /// When an account last became active here and they were begun with at once
    /// for that, however long ago the last time was.
    came_micros: Option<u64>,
    /// When that is long enough ago, if they are to be asked again and it is
    /// not.
    ask_ms: Option<u64>,
    /// When the first of what was passed over may be tried.
    due_ms: Option<u64>,
    /// Who waits for something.
    waits: Vec<Wait>,
}

impl Desk {
    /// Begins a look at the store. So many may be at something at once from
    /// now on.
    pub(super) fn begin_look(&mut self, most: usize) {
        self.look += 1;
        self.most = most;
        self.again = false;
        self.more = false;
        self.due_ms = None;
    }

    /// How many looks there have been.
    #[cfg(test)]
    pub(super) fn looked(&self) -> u64 {
        self.look
    }

    /// How many pokes there had been when the last look began that saw everything.
    #[cfg(test)]
    pub(super) fn saw(&self) -> u64 {
        self.seen
    }

    /// Takes one thing that is owed, unless it has to wait or there is no
    /// room for it.
    pub(super) fn offer(&mut self, owed: Owed, now_ms: u64) {
        let key = Key::of(&owed);
        let look = self.look;
        if let Some(hold) = self.held.get_mut(&key) {
            hold.look = look;
        }
        if let Some(job) = self.jobs.iter_mut().find(|job| job.key() == Some(key)) {
            job.look = look;
            let What::Owed(there) = &mut job.what else {
                return;
            };
            if !job.going {
                *there = owed;
            } else if stage(there) != stage(&owed) {
                job.stale = true;
            }
            return;
        }
        let name = name(&owed);
        let place = self.hosts.place_of(&name).to_owned();
        if let Some(until) = self.waits_until(key, &owed, &place, now_ms) {
            self.due(until);
            return;
        }
        if !self.has_room(key, &place) {
            self.more = true;
            let Some(at) = self.gives_way(&place, tries(&owed)) else {
                return;
            };
            self.jobs.swap_remove(at);
        }
        self.put(What::Owed(owed), place);
    }

    /// Whether there is room for something that is owed. For what somebody
    /// waits for there always is.
    fn has_room(&self, key: Key, place: &str) -> bool {
        let is_end = |key: &Key| matches!(key, Key::Listener(_));
        let (mut all, mut ends, mut at_place) = (0, 0, 0);
        for job in &self.jobs {
            // Those who listen have a bound of their own, and one at most is asked.
            if let Some(key) = job.key() {
                all += 1;
                ends += usize::from(is_end(&key));
                at_place += usize::from(job.place == place);
            }
        }
        let ends_fit = !is_end(&key) || ends < MOST_ENDS;
        self.is_waited_for(key) || all < MOST && ends_fit && at_place < MOST_AT_PLACE
    }

    /// Which job for the same server goes back to the store for one that has
    /// failed only so many times: the one that has failed most. So a server
    /// that takes nothing is tried with each of them in turn, and not for ever
    /// with those that happen to be the first.
    fn gives_way(&self, place: &str, than: u32) -> Option<usize> {
        let jobs = self.jobs.iter().enumerate();
        let could = jobs.filter_map(|(at, job)| match &job.what {
            What::Owed(owed) if !job.going && job.place == place && !self.is_urgent(job) => {
                Some((tries(owed), at))
            }
            _ => None,
        });
        let (most, at) = could.max()?;
        (most > than).then_some(at)
    }

    /// Whether something that is owed is news: whether it could be told now
    /// and is not here yet, or has to wait until a time by which there would be
    /// no look at the store. What there is only no room for is no news, and is
    /// looked for once there is some.
    pub(super) fn is_news(&mut self, owed: &Owed, now_ms: u64) -> bool {
        let key = Key::of(owed);
        let there = self.jobs.iter().find(|job| job.key() == Some(key));
        if let Some(What::Owed(there)) = there.map(|job| &job.what) {
            return stage(there) != stage(owed);
        }
        let name = name(owed);
        let place = self.hosts.place_of(&name);
        if let Some(until) = self.waits_until(key, owed, place, now_ms) {
            let next = self.next_ms();
            return until.is_some_and(|until| next.is_none_or(|next| next > until));
        }
        let has_room = self.has_room(key, place);
        self.more |= !has_room;
        has_room
    }

    /// Until when something has to wait, if it has to: `Some(None)` is until
    /// something changes.
    fn waits_until(&self, key: Key, owed: &Owed, place: &str, now_ms: u64) -> Option<Option<u64>> {
        match self.held.get(&key).map(|hold| hold.until_ms(owed)) {
            Some(None) => return Some(None),
            Some(Some(until)) if until > now_ms => return Some(Some(until)),
            _ => {}
        }
        let until = self.hosts.until_with(place, stage(owed).0, now_ms);
        until.map(Some)
    }

    /// Notes when something that was passed over may be tried.
    fn due(&mut self, until: Option<u64>) {
        self.due_ms = self.due_ms.into_iter().chain(until).min();
    }

    /// Adds something to do.
    fn put(&mut self, what: What, place: String) {
        self.last_id += 1;
        self.jobs.push(Job {
            id: self.last_id,
            what,
            place,
            going: false,
            stale: false,
            look: self.look,
        });
    }

    /// Ends a look that has seen everything the store has, and everything
    /// that was there when the poke `seen` came. What it did not find is owed
    /// no more. Whoever waits for something that is not here waits for
    /// nothing: it has been told, or has to wait itself.
    pub(super) fn end_look(&mut self, seen: u64) {
        let look = self.look;
        self.jobs
            .retain(|job| job.going || job.key().is_none() || job.look == look);
        self.held.retain(|_, hold| hold.look == look);
        self.forget_turns();
        self.seen = seen;
        self.end_waits();
    }

    /// Has those who listen to a space hear what waits for them.
    pub(super) fn spread(&mut self, space: &str, listeners: &[Listener], now_ms: u64) {
        let steps = self.updates.take(space, !listeners.is_empty(), now_ms);
        for listener in listeners {
            let Some(place) = origin(&listener.endpoint) else {
                continue;
            };
            let alone = self.hosts.until_newer(&place, now_ms).is_some();
            if self.quiet.has(listener, now_ms) || alone {
                continue;
            }
            let there = self.jobs.iter_mut().find_map(|job| match &mut job.what {
                What::Live(other, queue) if other.is(listener) => Some((other, queue)),
                _ => None,
            });
            if let Some((other, queue)) = there {
                other.clone_from(listener);
                queue.add_all(&steps);
                continue;
            }
            let count = |is: fn(&What) -> bool| self.jobs.iter().filter(|j| is(&j.what)).count();
            let has_room = listener.is_known || count(What::is_strangers) < MOST_STRANGERS;
            if has_room && count(|what| matches!(what, What::Live(..))) < MOST_LISTENERS {
                self.put(What::Live(listener.clone(), steps.clone()), place);
            }
        }
    }

    /// Whether the store is to be asked for writers elsewhere, and for whom.
    pub(super) fn wants_writers(&self) -> Option<More<&FarWriter>> {
        let more = self.asking.as_ref()?.wants_more()?;
        let under_way = self.jobs.iter().any(|job| matches!(job.what, What::Far(_)));
        (!under_way).then_some(more)
    }

    /// Has the writers elsewhere asked from the first one on, if that is wanted
    /// and the last time is long enough ago. If it is not, there is a time for
    /// it. Or has those asked who were missed, if it is time for them.
    ///
    /// How long ago the last time was is by the wall clock, for the other may
    /// stand still while the board sleeps. A clock that has been put back since
    /// says nothing of it.
    pub(super) fn begin_asking(&mut self, now_micros: u64, now_ms: u64) {
        let left = |asked| ask_again_in(asked, now_micros);
        self.ask_ms = None;
        if self.ask {
            let left = self.asked_micros.and_then(left);
            self.ask_ms = left.map(|left| now_ms.saturating_add(left.div_ceil(1000)));
            if left.is_none() {
                self.ask = false;
                // Whoever was still to be asked is asked again. One who is being
                // asked is waited for.
                self.jobs
                    .retain(|job| job.going || !matches!(job.what, What::Far(_)));
                self.asking = Some(Asking::new(now_micros, now_ms));
            }
        }
        if let Some(asking) = &mut self.asking
            && asking.begins_again(now_ms)
        {
            self.next_writer(now_ms);
        }
    }

    /// Takes a page of them, or none if there are no more.
    pub(super) fn writers(&mut self, page: Vec<FarWriter>, now_ms: u64) {
        if let Some(asking) = &mut self.asking {
            asking.more(page);
            self.next_writer(now_ms);
        }
    }

    /// Has the next of them asked. One whose server is left alone just now is
    /// missed without a question: it was not there a moment ago. If it has failed
    /// only once that is waited for, and nobody is missed for it.
    fn next_writer(&mut self, now_ms: u64) {
        while let Some(asking) = &mut self.asking {
            match asking.next(now_ms) {
                Next::Ask(writer) => {
                    let place = self.hosts.place_of(&writer.did).to_owned();
                    match self.hosts.until_asked(&place, now_ms) {
                        Some((until_ms, true)) => {
                            asking.wait(writer, until_ms);
                            return;
                        }
                        Some(_) => {
                            asking.came(writer, End::Alone, now_ms);
                            continue;
                        }
                        None => {}
                    }
                    self.asked_micros = Some(asking.began_micros);
                    self.put(What::Far(writer), place);
                }
                // It is in the store.
                Next::Page => self.again = true,
                Next::Wait => {}
                Next::Over => self.asking = None,
            }
            return;
        }
    }

    /// Which job is to be done next, if there is one that somebody can start
    /// on now.
    ///
    /// The last of those who may be at something is kept for what somebody
    /// waits for, so that they do not wait for two slow servers first. Of the
    /// others no more than one is at something that may take long, so that a
    /// server that is quick to answer is told at once whatever the slow ones are
    /// owed. And one is, as soon as there is anything like that, so that it gets
    /// done as well, however much there is for the others.
    ///
    /// Each kind of thing has its turn, and within it each server, so that
    /// however much there is of one or for one, the next is not kept waiting
    /// for all of it. Where there is one at a time altogether, no kind has its
    /// turn before all of the one before it is done. What has failed least goes
    /// before what has failed more: when a server is tried again, another repo's
    /// word goes each time.
    fn next_id(&self) -> Option<u64> {
        let going: Vec<&Job> = self.jobs.iter().filter(|job| job.going).collect();
        if going.len() >= self.most {
            return None;
        }
        // Where there is only one at a time there is nothing to share out.
        let is_long = |job: &Job| self.most > 1 && self.is_long(job);
        let ordinary = going.iter().filter(|job| !self.is_urgent(job));
        let (ordinary, long) = ordinary.fold((0, false), |(count, long), job| {
            (count + 1, long || is_long(job))
        });
        let spare = self.most > 1 && ordinary >= self.most - 1;
        let is_busy = |place: &str| going.iter().any(|job| job.place == place);
        let ready = self.jobs.iter().filter(|job| {
            let fits = !spare && !(long && is_long(job));
            !job.going && (fits || self.is_urgent(job)) && !is_busy(&job.place)
        });
        let first = ready.min_by_key(|job| {
            let kind = self.kinds.get(self.kind(job)).filter(|_| self.most > 1);
            let tries = match &job.what {
                What::Owed(owed) => tries(owed),
                _ => 0,
            };
            (
                !self.is_urgent(job),
                // The first of them takes what is quick, if there is any, and
                // the next what may take long.
                is_long(job) == (ordinary == 0),
                kind.copied().unwrap_or(0),
                job.what.rank(),
                self.slow.contains_key(&job.place),
                self.turns.get(&job.place).copied().unwrap_or(0),
                tries,
                job.id,
            )
        });
        first.map(|job| job.id)
    }

    /// Whether a job may take long. Its server was slow the last time, or it is
    /// of a kind of which there can be very many for servers that are gone,
    /// which is known of each only once it has not answered. The store says of
    /// what has failed before that its server may be gone still, when nothing is
    /// known yet of who was slow. And whoever is not known in a space may listen
    /// to it with many servers that are quick once and slow the next time, so
    /// their quickness counts for nothing.
    fn is_long(&self, job: &Job) -> bool {
        let is_kind = match &job.what {
            What::Far(_) | What::Owed(Owed::Listener { .. }) => true,
            What::Owed(owed) => tries(owed) > 0,
            What::Live(..) => job.what.is_strangers(),
        };
        is_kind || self.slow.contains_key(&job.place)
    }

    /// Which kind of thing a job is, by its number: what may take long is
    /// another kind than what is quick.
    fn kind(&self, job: &Job) -> usize {
        2 * job.what.rank() + usize::from(self.is_long(job))
    }

    /// Whether there is something that somebody could start on.
    pub(super) fn has_work(&self) -> bool {
        self.next_id().is_some()
    }

    /// Gives somebody something to do.
    pub(super) fn next(&mut self) -> Option<u64> {
        let id = self.next_id()?;
        let job = self.jobs.iter().find(|job| job.id == id)?;
        let (place, kind) = (job.place.clone(), self.kind(job));
        self.turn += 1;
        if let Some(kind) = self.kinds.get_mut(kind) {
            *kind = self.turn;
        }
        self.has_turn(&place);
        self.job(id)?.going = true;
        Some(id)
    }

    /// Notes that something was given out for a server just now.
    fn has_turn(&mut self, place: &str) {
        if !self.turns.contains_key(place) {
            make_room(&mut self.turns, MOST_SLOW, |turn| *turn);
        }
        self.turns.insert(place.into(), self.turn);
    }

    /// Whether somebody waits for a job.
    fn is_urgent(&self, job: &Job) -> bool {
        job.key().is_some_and(|key| self.is_waited_for(key))
    }

    /// Whether somebody waits for something that is owed.
    fn is_waited_for(&self, key: Key) -> bool {
        let mut waits = self.waits.iter();
        waits.any(|wait| !wait.over && Key::Repo(wait.repo) == key)
    }

    /// How many are at something.
    pub(super) fn going(&self) -> usize {
        self.jobs.iter().filter(|job| job.going).count()
    }

    /// The job with this number.
    fn job(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    /// What a job is. Of what a listener is to hear only the next is taken
    /// out.
    pub(super) fn take(&mut self, id: u64) -> Option<Task> {
        Some(match &mut self.job(id)?.what {
            What::Owed(owed) => Task::Owed(owed.clone()),
            What::Live(listener, queue) => Task::Live(listener.clone(), queue.next()?),
            What::Far(writer) => Task::Far(writer.clone()),
        })
    }

    /// Whether something that is owed has been refused once, as it stands.
    fn was_refused(&self, owed: &Owed) -> bool {
        let held = self.held.get(&Key::of(owed));
        held.is_some_and(|hold| hold.refused && hold.stage == stage(owed))
    }

    /// Says how what a job is about stands now, which is how it is told, and
    /// gives whether it has been refused once like that. To be called with the
    /// store in hand, so that what a look at the store finds after this is
    /// newer than this.
    pub(super) fn renew(&mut self, id: u64, now: &Owed) -> bool {
        if let Some(job) = self.job(id) {
            job.what = What::Owed(now.clone());
            job.stale = false;
        }
        self.was_refused(now)
    }

    /// Says which server a job turned out to be for, and asks for it. `None`
    /// if it is that job's now. If somebody else is at that server, or it is
    /// left alone, the job goes back, and this is what came of it.
    pub(super) fn claim(&mut self, id: u64, place: &str, now_ms: u64) -> Option<End> {
        let others = |job: &Job| job.going && job.id != id && job.place == place;
        let busy = self.jobs.iter().any(others);
        let job = self.job(id)?;
        let (name, rev, is_owed) = (job.name(), job.rev(), job.key().is_some());
        let alone = match job.what {
            What::Far(_) => self
                .hosts
                .until_asked(place, now_ms)
                .map(|(until, _)| until),
            _ => self.hosts.until_with(place, rev, now_ms),
        };
        self.hosts.is_at(&name, place);
        if name != place {
            // Where they are is known, whatever kept it from being so before.
            self.again |= self.hosts.passed(&name);
        }
        // Whatever else is for the same account goes to the same server.
        for job in &mut self.jobs {
            if job.id == id || job.place == name && !job.going {
                job.place = place.into();
            }
        }
        if alone.is_some() {
            self.due(alone.filter(|_| is_owed));
            return Some(End::Alone);
        }
        if busy {
            self.job(id)?.going = false;
            return Some(End::Returned);
        }
        self.has_turn(place);
        None
    }

    /// Says that a space's authority may be on another server than was
    /// thought.
    pub(super) fn may_have_moved(&mut self, name: &str) {
        self.hosts.may_have_moved(name);
    }

    /// Says what came of a job, and how long the server took over it. `luck`
    /// is any number, and another each time.
    pub(super) fn done(&mut self, id: u64, end: End, took_ms: u64, now_ms: u64, luck: u16) {
        if end == End::Returned {
            return;
        }
        let Some(at) = self.jobs.iter().position(|job| job.id == id) else {
            return;
        };
        let mut job = self.jobs.swap_remove(at);
        if !matches!(
            end,
            End::Nothing | End::Alone | End::Nowhere | End::Ours | End::Changed | End::Returned
        ) {
            self.note_slow(&job.place, took_ms);
        }
        let end = match end {
            End::NotNow(asked) | End::TooMuch(asked) if self.is_crowded(&job) => End::Failed(asked),
            End::Held(_) | End::Refused | End::Ours if self.is_crowded(&job) => End::Failed(None),
            end => end,
        };
        match end {
            End::Answered | End::Held(_) | End::NotNow(_) | End::TooMuch(_) | End::Refused => {
                self.again |= self.hosts.passed(&job.place)
            }
            End::Failed(asked) => {
                let place = job.place.clone();
                self.fail(&job, &place, asked, now_ms, luck);
            }
            End::Nowhere => {
                let name = job.name();
                self.hosts.may_have_moved(&name);
                self.fail(&job, &name, None, now_ms, luck);
            }
            End::Unheard(_)
            | End::Nothing
            | End::Alone
            | End::Ours
            | End::Changed
            | End::Returned => {}
        }
        match &mut job.what {
            What::Owed(owed) => {
                let hold = Hold {
                    stage: stage(owed),
                    until_ms: None,
                    others_ms: 0,
                    refused: false,
                    fails: 0,
                    look: self.look,
                };
                let until = |wait_ms: u64| Some(now_ms.saturating_add(wait_ms));
                match end {
                    End::Answered => {
                        self.held.remove(&Key::of(owed));
                    }
                    End::Held(until_ms) => self.hold(owed, Hold { until_ms, ..hold }),
                    End::NotNow(asked) | End::TooMuch(asked) => {
                        let before = self.held.get(&Key::of(owed));
                        let before = before.filter(|before| before.stage == stage(owed));
                        let fails = before.map_or(0, |before| before.fails).saturating_add(1);
                        let others_ms = match end {
                            End::TooMuch(_) => now_ms.saturating_add(given(asked)),
                            _ => 0,
                        };
                        let hold = Hold {
                            until_ms: until(pause(fails, asked, luck)),
                            others_ms,
                            refused: self.was_refused(owed),
                            fails,
                            ..hold
                        };
                        self.hold(owed, hold);
                    }
                    End::Refused => {
                        let hold = Hold {
                            until_ms: until(REFUSED_MS),
                            refused: true,
                            ..hold
                        };
                        self.hold(owed, hold);
                    }
                    End::Ours => {
                        let until_ms = until(OURS_MS);
                        self.hold(owed, Hold { until_ms, ..hold });
                    }
                    _ => {}
                }
                job.stale |= end == End::Changed;
                self.settle(&job);
            }
            What::Live(listener, queue) => {
                match end {
                    End::Failed(asked) | End::Unheard(asked) => {
                        self.quiet.add(listener, asked, now_ms);
                    }
                    End::Answered => {
                        self.quiet.remove(listener);
                        if !queue.is_empty() {
                            // Behind the others who are to hear something.
                            self.last_id += 1;
                            job.id = self.last_id;
                            job.going = false;
                            self.jobs.push(job);
                        }
                    }
                    _ => {}
                }
            }
            What::Far(writer) => {
                if let Some(asking) = &mut self.asking {
                    match end {
                        // It is known now where they are, and that says the rest.
                        End::Alone => asking.put_back(writer.clone()),
                        _ => asking.came(writer.clone(), end, now_ms),
                    }
                }
                self.next_writer(now_ms);
            }
        }
        self.forget_turns();
    }

    /// Notes that a server could not be asked, by a job that is off the desk
    /// already. All else that is for it waits as well, or is let go if it
    /// cannot.
    fn fail(&mut self, failed: &Job, place: &str, asked: Option<u64>, now_ms: u64, luck: u16) {
        self.hosts.failed(place, asked, now_ms, luck);
        let is_for_it = |job: &Job| !job.going && job.place == place;
        let with_it = || {
            let others = self.jobs.iter().filter(|job| is_for_it(job));
            others.chain([failed])
        };
        self.hosts
            .missed(place, with_it().filter_map(Job::rev).max());
        // No timer is kept for what cannot wait.
        if with_it().any(|job| job.key().is_some()) {
            self.due(self.hosts.until(place, now_ms));
        }
        let far = self.jobs.iter().find_map(|job| match &job.what {
            What::Far(writer) if is_for_it(job) => Some(writer.clone()),
            _ => None,
        });
        self.jobs.retain(|job| !is_for_it(job));
        // There may be room now for what is for others.
        self.again |= self.more;
        self.end_waits();
        if let Some(writer) = far {
            if let Some(asking) = &mut self.asking {
                asking.put_back(writer);
            }
            self.next_writer(now_ms);
        }
    }

    /// Remembers that something has to wait by itself.
    fn hold(&mut self, owed: &Owed, hold: Hold) {
        self.due(hold.until_ms);
        self.held.insert(Key::of(owed), hold);
    }

    /// Whether too much waits by itself already for this to be remembered as
    /// well.
    fn is_crowded(&self, job: &Job) -> bool {
        let is_new = |key| !self.held.contains_key(&key);
        self.held.len() >= MOST_HELD && job.key().is_some_and(is_new)
    }

    /// After something that was owed has been tried: sees whether the store
    /// has more, and lets those go who waited for this.
    fn settle(&mut self, job: &Job) {
        let mut waiting = self.jobs.iter().filter(|other| !other.going);
        // Not at every single one, if there are thousands for one server. What is
        // not from the store has nobody look at it when it is done.
        let last = !waiting.any(|other| other.key().is_some() && other.place == job.place);
        self.again |= job.stale || (self.more && last);
        if job.stale {
            // It has not been looked at as it stands now, so whoever waits for
            // it waits on, and for that it is as if nothing had been looked at.
            self.seen = 0;
        }
        self.end_waits();
    }

    /// Lets those go who wait for something that is not here any more, if they
    /// came before the last look.
    fn end_waits(&mut self) {
        for wait in &mut self.waits {
            let key = Some(Key::Repo(wait.repo));
            if wait.poke <= self.seen && !self.jobs.iter().any(|job| job.key() == key) {
                wait.over = true;
            }
        }
    }

    /// Forgets whose turn it was when there is nothing to do any more.
    fn forget_turns(&mut self) {
        if self.jobs.is_empty() {
            self.turns = BTreeMap::new();
        }
    }

    /// Remembers whether a server was slow to answer, or to be found not to.
    fn note_slow(&mut self, place: &str, took_ms: u64) {
        if took_ms < SLOW_MS {
            self.slow.remove(place);
            return;
        }
        if !self.slow.contains_key(place) {
            make_room(&mut self.slow, MOST_SLOW, |took| *took);
        }
        self.slow.insert(place.into(), took_ms);
    }

    /// Says that somebody waits until word of a repo has been tried, who came
    /// with this poke. Gives their number.
    pub(super) fn wait_for(&mut self, repo: i64, poke: u64) -> u64 {
        self.last_id += 1;
        self.waits.push(Wait {
            id: self.last_id,
            repo,
            poke,
            over: false,
        });
        self.last_id
    }

    /// How many wait for something.
    pub(super) fn waiting(&self) -> usize {
        self.waits.len()
    }

    /// Whether what they wait for is over.
    pub(super) fn is_over(&self, wait: u64) -> bool {
        let waits = self.waits.iter().find(|other| other.id == wait);
        waits.is_none_or(|wait| wait.over)
    }

    /// Says that they wait no longer.
    pub(super) fn stops_waiting(&mut self, wait: u64) {
        self.waits.retain(|other| other.id != wait);
    }

    /// Whether the store is to be looked at now.
    pub(super) fn wants_look(&self, now_ms: u64) -> bool {
        self.most > 0 && (self.again || self.next_ms().is_some_and(|due| due <= now_ms))
    }

    /// When the store is to be looked at next, if nobody pokes.
    pub(super) fn next_ms(&self) -> Option<u64> {
        if self.most == 0 {
            return None;
        }
        let asking = self.asking.as_ref().and_then(Asking::again_ms);
        let times = [self.due_ms, self.updates.next_ms(), asking, self.ask_ms];
        times.into_iter().flatten().min()
    }

    /// Lets go of what nobody is at, as while the store gives nothing. What is
    /// owed is still on its list.
    pub(super) fn stop(&mut self) {
        self.most = 0;
        self.jobs.retain(|job| job.going);
        self.forget_turns();
        self.updates.clear();
        // Those who were not asked yet are to be, some other time.
        self.ask |= self.asking.take().is_some();
        self.ask_ms = None;
        self.again = false;
        self.more = false;
        self.due_ms = None;
        self.waits.iter_mut().for_each(|wait| wait.over = true);
    }

    /// Has the writers elsewhere asked, because an account has become active
    /// here: at once, or, if that was so for another within the hour, once an hour
    /// has gone by since they were last begun with.
    pub(super) fn has_come(&mut self, now_micros: u64) {
        self.ask = true;
        self.ask_ms = None;
        let came = self.came_micros;
        if came.is_none_or(|came| ask_again_in(came, now_micros).is_none()) {
            self.came_micros = Some(now_micros);
            self.asked_micros = None;
        }
    }

    /// Whether the writers elsewhere are to be asked and there is no time for that
    /// yet, so that a look at the store has to see to it.
    pub(super) fn is_to_ask(&self) -> bool {
        self.ask && self.ask_ms.is_none()
    }

    /// Leaves nobody alone any more, as after a sleep.
    pub(super) fn begin_anew(&mut self) {
        self.hosts.begin_anew();
        self.held.clear();
        self.quiet.clear();
        self.slow.clear();
        self.ask = true;
    }
}

/// How long it is still, in microseconds, until an hour has gone by since then by
/// the wall clock, if it has not. A clock that has been put back since says
/// nothing of it.
fn ask_again_in(then_micros: u64, now_micros: u64) -> Option<u64> {
    let since = now_micros.checked_sub(then_micros)?;
    ASK_AGAIN_MICROS.checked_sub(since).filter(|left| *left > 0)
}

#[cfg(test)]
#[path = "desk_tests.rs"]
pub(super) mod tests;
