//! The desk by itself, with a store, servers and time that are all made up:
//! whatever happens and in whatever order, in the end everybody must have heard
//! what a model of a few lines says they have to have heard, and until then
//! nobody may be asked sooner than they said, or two things at once, or be told
//! something wrong. An hour takes no longer here than a second, so there can be
//! hundreds of nights.

use super::News;
use super::desk::tests::far;
use super::desk::{Desk, End, Task};
use super::hosts::{HOUR_MS, MINUTE_MS};
use super::updates::{Listener, Update};
use super::whom::More;
use solarpds_store::space::{FarWriter, Owed, SpaceStep};
use solarpds_syntax::Tid;
use std::collections::{BTreeMap, BTreeSet};

/// The time at which everything begins, by the clock that is never set.
const NOW: u64 = 10_000_000;
/// The same by the wall clock, in microseconds.
const WALL: u64 = 1_790_000_000_000_000;
/// The longest wait a server is given that asks for one.
const LONGEST_MS: u64 = 6 * HOUR_MS;

/// Numbers in no order, the same each time for the same seed.
struct Luck(u64);

impl Luck {
    /// One below `below`.
    fn next(&mut self, below: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (x ^ (x >> 31)) % below
    }

    /// Whether something happens that does once in so many times.
    fn one_in(&mut self, n: u64) -> bool {
        self.next(n) == 0
    }
}

/// How a server is just now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// It takes what it is told.
    Well,
    /// Nothing answers.
    Down,
    /// What stands before it says that it is not there, and perhaps for how
    /// many seconds.
    Gone(Option<u64>),
    /// It says of this one thing that it cannot take it now.
    NotNow(Option<u64>),
    /// It says that there was too much of this one.
    TooMuch(Option<u64>),
    /// It refuses, as if it did not know the key.
    Refuses,
}

/// A server elsewhere.
#[derive(Debug, Clone)]
struct Place {
    /// Its address.
    at: String,
    /// How it is.
    how: How,
    /// How long it takes to answer, in milliseconds.
    takes_ms: u64,
    /// When it was asked anything.
    asked: Vec<u64>,
    /// Until when it said that it wants to be left alone.
    alone_until: u64,
}

/// A repo here, in a space elsewhere.
#[derive(Debug, Clone)]
struct Repo {
    /// Whose space it is, by number.
    keeper: usize,
    /// Its revision.
    rev: u64,
    /// The one its host has taken.
    told: u64,
    /// How often it failed.
    tries: u32,
    /// Until when the host wants to hear nothing more of this one.
    alone_until: u64,
}

/// The end of a registration, owed to somebody.
#[derive(Debug, Clone)]
struct Ended {
    /// Which server.
    place: usize,
    /// How often it failed.
    tries: u32,
}

/// One who listens to a space here, and keeps a copy of who wrote what.
#[derive(Debug, Clone)]
struct Reader {
    /// The space.
    space: usize,
    /// The server.
    place: usize,
    /// What they are told with.
    token: String,
    /// The last step they know of.
    last: u64,
    /// The last they were told of.
    told: u64,
    /// What they know: who, and at which revision, or that they are out.
    knows: BTreeMap<usize, Option<u64>>,
    /// How often they saw that they had missed something.
    gaps: usize,
    /// Until when they said they want to hear nothing.
    alone_until: u64,
}

/// A space here.
#[derive(Debug, Clone, Default)]
struct Space {
    /// The number of its last step.
    rev: u64,
    /// Who wrote in it.
    writers: BTreeMap<usize, Option<u64>>,
}

/// Something that is on its way.
#[derive(Debug)]
struct Flight {
    /// The job.
    job: u64,
    /// What it is.
    task: Task,
    /// When it was begun.
    began: u64,
    /// When it goes on.
    until: u64,
    /// The server that is asked at this moment, once it is known which.
    at: Option<usize>,
    /// The answer that it will get.
    how: How,
}

/// Everything.
struct Model {
    /// What there is to do.
    desk: Desk,
    /// Numbers.
    luck: Luck,
    /// The clock that is never set.
    now: u64,
    /// How far the wall clock is from it.
    wall: u64,
    /// The servers.
    places: Vec<Place>,
    /// At which server each keeper of a space is.
    keepers: Vec<usize>,
    /// Whether it can be found out where anybody is, and how long that takes.
    directory: (bool, u64),
    /// The repos here.
    repos: Vec<Repo>,
    /// The ends that are owed.
    ends: BTreeMap<i64, Ended>,
    /// The spaces here.
    spaces: Vec<Space>,
    /// Who listens.
    readers: Vec<Reader>,
    /// Writers elsewhere, with where they are, and what is known of them.
    far: Vec<(FarWriter, usize)>,
    /// Who of those was missed.
    missed: BTreeSet<usize>,
    /// Those who were never heard of.
    unheard: Vec<FarWriter>,
    /// What is on its way.
    flights: Vec<Flight>,
    /// How many times it was poked, and how many of them were seen.
    pokes: u64,
    /// The last of them that a look has seen.
    seen: u64,
    /// How many pokes there were when this round began, if one is going on.
    round: Option<u64>,
    /// Whether the thread is there.
    running: bool,
    /// Whether it is awake.
    awake: bool,
    /// Whether little power is left.
    thrifty: bool,
    /// Whether the store has been looked at since it woke.
    settled: bool,
    /// How many looks there were.
    looks: u64,
    /// Those who wait: their number, the repo and since when.
    waits: Vec<(u64, usize, u64)>,
    /// How long each waited, and for which repo.
    waited: Vec<(u64, usize, bool)>,
    /// What was found to be wrong.
    wrong: Vec<String>,
    /// How long word took to get to its host, by the host, where that was well
    /// all the time.
    since: BTreeMap<usize, u64>,
    /// See there.
    slowest: BTreeMap<usize, u64>,
}

/// The name of who keeps a space.
fn keeper(n: usize) -> String {
    format!("did:web:keeper{n}.test")
}

/// A revision by its number.
fn rev(n: u64) -> Tid {
    Tid::from_parts(WALL + n, 0).unwrap()
}

/// The number of a revision.
fn number(rev: Tid) -> u64 {
    rev.timestamp_micros() - WALL
}

/// The name of a space here.
fn here(n: usize) -> String {
    format!("at:space/did:web:own.test/com.example.room/{n}")
}

impl Model {
    /// Nothing has happened yet.
    fn new(seed: u64) -> Model {
        Model {
            desk: Desk::default(),
            luck: Luck(seed),
            now: NOW,
            wall: WALL + 1_000_000_000,
            places: Vec::new(),
            keepers: Vec::new(),
            directory: (true, 5),
            repos: Vec::new(),
            ends: BTreeMap::new(),
            spaces: Vec::new(),
            readers: Vec::new(),
            far: Vec::new(),
            missed: BTreeSet::new(),
            unheard: Vec::new(),
            flights: Vec::new(),
            pokes: 0,
            seen: 0,
            round: None,
            running: false,
            awake: true,
            thrifty: false,
            settled: true,
            looks: 0,
            waits: Vec::new(),
            waited: Vec::new(),
            wrong: Vec::new(),
            since: BTreeMap::new(),
            slowest: BTreeMap::new(),
        }
    }

    /// Adds a server.
    fn place(&mut self, name: &str, takes_ms: u64) -> usize {
        self.places.push(Place {
            at: format!("https://{name}.test"),
            how: How::Well,
            takes_ms,
            asked: Vec::new(),
            alone_until: 0,
        });
        self.places.len() - 1
    }

    /// Adds a repo in a space that `keeper` keeps, which nobody has to be told
    /// of.
    fn repo(&mut self, keeper: usize) -> usize {
        self.repos.push(Repo {
            keeper,
            rev: 1,
            told: 1,
            tries: 0,
            alone_until: 0,
        });
        self.repos.len() - 1
    }

    /// Adds one who listens.
    fn reader(&mut self, space: usize, place: usize, token: &str) {
        self.readers.push(Reader {
            space,
            place,
            token: token.into(),
            last: 0,
            told: 0,
            knows: BTreeMap::new(),
            gaps: 0,
            alone_until: 0,
        });
    }

    /// The wall clock.
    fn micros(&self) -> u64 {
        self.wall + (self.now - NOW) * 1000
    }

    /// What is owed for a repo, if it is.
    fn owed(&self, n: usize) -> Option<Owed> {
        let repo = &self.repos[n];
        (repo.told < repo.rev).then(|| Owed::Repo {
            repo: n as i64,
            space: format!("at:space/{}/com.example.room/{n}", keeper(repo.keeper)),
            did: "did:web:writer.test".into(),
            rev: rev(repo.rev),
            data: [0; 32],
            owed_since: None,
            tries: repo.tries,
        })
    }

    /// The end that is owed under this number.
    fn end(&self, row: i64) -> Option<Owed> {
        self.ends.get(&row).map(|end| Owed::Listener {
            row,
            space: here(0),
            authority: "did:web:own.test".into(),
            endpoint: self.places[end.place].at.clone(),
            token: format!("end{row}"),
            deleted: false,
            space_rev: Some(rev(1)),
            owed_since: Some(5),
            tries: end.tries,
        })
    }

    /// Somebody writes in a repo here. They may wait for it.
    fn writes(&mut self, n: usize, waits: bool) {
        self.repos[n].rev += 1 + self.luck.next(3);
        self.repos[n].tries = 0;
        self.since.entry(n).or_insert(self.now);
        if waits {
            let poke = self.pokes + 1;
            let wait = self.desk.wait_for(n as i64, poke);
            self.waits.push((wait, n, self.now));
        }
        self.poke();
    }

    /// Somebody writes in a space here, or is taken out of it.
    fn step(&mut self, space: usize, who: usize) {
        let there = &mut self.spaces[space];
        let prev = there.rev;
        there.rev += 1;
        let out = there.writers.get(&who).is_some_and(Option::is_some) && self.luck.one_in(8);
        let did = format!("did:web:w{who}.test");
        let news = if out {
            there.writers.insert(who, None);
            News::Removed { did }
        } else {
            there.writers.insert(who, Some(there.rev));
            News::Wrote {
                did,
                rev: rev(there.rev),
                data: [0; 32],
            }
        };
        let step = SpaceStep {
            rev: rev(there.rev),
            prev: (prev > 0).then(|| rev(prev)),
        };
        self.desk.updates.add(&here(space), news, step, self.now);
        self.poke();
    }

    /// Wakes the thread.
    fn poke(&mut self) {
        self.pokes += 1;
        self.running = true;
    }

    /// One look at the store.
    fn look(&mut self) {
        self.looks += 1;
        let seen = self.pokes;
        self.round.get_or_insert(seen);
        if !self.awake {
            self.desk.stop();
            self.seen = seen;
            return;
        }
        self.desk.begin_look(if self.thrifty { 1 } else { 3 });
        if !std::mem::replace(&mut self.settled, true) {
            self.desk.begin_anew();
            for place in &mut self.places {
                place.alone_until = 0;
            }
            for reader in &mut self.readers {
                reader.alone_until = 0;
            }
            for repo in &mut self.repos {
                repo.alone_until = 0;
            }
        }
        for n in 0..self.repos.len() {
            if let Some(owed) = self.owed(n) {
                self.desk.offer(owed, self.now);
            }
        }
        let rows: Vec<i64> = self.ends.keys().copied().collect();
        for row in rows {
            let owed = self.end(row).unwrap();
            self.desk.offer(owed, self.now);
        }
        self.desk.end_look(seen);
        for space in self.desk.updates.due(self.now) {
            let n: usize = space.rsplit('/').next().unwrap().parse().unwrap();
            let there: Vec<Listener> = self
                .readers
                .iter()
                .filter(|reader| reader.space == n)
                .map(|reader| Listener {
                    space: space.clone(),
                    endpoint: self.places[reader.place].at.clone(),
                    token: reader.token.clone(),
                    expires: 9,
                    is_known: reader.place % 2 == 0,
                })
                .collect();
            self.desk.spread(&space, &there, self.now);
        }
        let micros = self.micros();
        self.desk.begin_asking(micros, self.now);
        while let Some(more) = self.desk.wants_writers() {
            let page = match more {
                More::Members(after) | More::Writers(after) => {
                    let from = after.map_or(0, |after| {
                        1 + self.far.iter().position(|(one, _)| one == after).unwrap()
                    });
                    // Every other one is on the list.
                    let listed = matches!(more, More::Members(_));
                    let rest = self.far.iter().enumerate().skip(from);
                    let rest = rest.filter(|(n, _)| (n % 2 == 0) == listed).take(16);
                    rest.map(|(_, (one, _))| one.clone()).collect()
                }
                More::Unheard => self.unheard.clone(),
            };
            self.desk.writers(page, self.now);
        }
        self.seen = seen;
    }

    /// Does what the thread and those it starts can do at this moment.
    fn works(&mut self) {
        while self.running {
            if self.pokes != self.seen || self.desk.wants_look(self.now) {
                let before = self.looks;
                self.look();
                assert!(self.looks - before < 1000);
                if !self.awake {
                    // The thread waits for whoever is still at something.
                    self.running = !self.flights.is_empty();
                    self.round = self.round.filter(|_| self.running);
                    break;
                }
                continue;
            }
            if let Some(job) = self.desk.next() {
                self.begins(job);
                continue;
            }
            assert_eq!(self.desk.going(), self.flights.len());
            if self.flights.is_empty() {
                // Whoever poked during the round has another one for it.
                if self.round.take().is_some_and(|began| began != self.pokes) {
                    self.look();
                    continue;
                }
                self.running = self.desk.next_ms().is_some();
            }
            break;
        }
        // Those who wait look for themselves.
        let (desk, now) = (&self.desk, self.now);
        let is_there = |running: bool, wait: u64| running && !desk.is_over(wait);
        let running = self.running;
        let (on, over): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waits)
            .into_iter()
            .partition(|(wait, _, since)| is_there(running, *wait) && now - since < 3000);
        self.waits = on;
        for (wait, repo, since) in over {
            let timed_out = running && !self.desk.is_over(wait);
            self.desk.stops_waiting(wait);
            self.waited.push((now - since, repo, timed_out));
        }
    }

    /// Somebody begins with a job.
    fn begins(&mut self, job: u64) {
        let Some(task) = self.desk.take(job) else {
            panic!("a job with nothing in it");
        };
        let (at, until) = match &task {
            // Where they are is found out first.
            Task::Owed(Owed::Repo { .. }) | Task::Far(_) => (None, self.now + self.directory.1),
            Task::Owed(Owed::Listener { endpoint, .. }) => {
                let at = self.at(endpoint);
                (Some(at), self.now + self.places[at].takes_ms)
            }
            Task::Owed(Owed::Judge { .. }) => panic!("nobody is judged here"),
            Task::Live(listener, _) => {
                let at = self.at(&listener.endpoint);
                (Some(at), self.now + self.places[at].takes_ms)
            }
        };
        let how = at.map_or(How::Well, |at| self.places[at].how);
        if let Some(at) = at {
            self.asks(at, &task);
        }
        self.flights.push(Flight {
            job,
            task,
            began: self.now,
            until,
            at,
            how,
        });
    }

    /// The server with this address.
    fn at(&self, endpoint: &str) -> usize {
        self.places.iter().position(|p| p.at == endpoint).unwrap()
    }

    /// A server is asked something now. Sees whether it may be.
    fn asks(&mut self, at: usize, task: &Task) {
        let now = self.now;
        if self.flights.iter().any(|flight| flight.at == Some(at)) {
            let line = format!("{now}: {} is asked two things at once", self.places[at].at);
            self.wrong.push(line);
        }
        let until = match task {
            Task::Owed(Owed::Repo { repo, .. }) => self.repos[*repo as usize].alone_until,
            Task::Live(listener, _) => {
                let mut readers = self.readers.iter();
                readers.find(|r| is(r, listener)).unwrap().alone_until
            }
            _ => 0,
        };
        let place = &mut self.places[at];
        if now < place.alone_until.max(until) {
            let line = format!(
                "{now}: {} is asked before {}: {task:?}",
                place.at,
                place.alone_until.max(until)
            );
            self.wrong.push(line);
        }
        place.asked.push(now);
    }

    /// The next thing that happens by itself, if there is one.
    fn next(&self) -> Option<u64> {
        let flights = self.flights.iter().map(|flight| flight.until);
        let timer = self.desk.next_ms().filter(|_| self.running && self.awake);
        let waits = self.waits.iter().map(|(_, _, since)| since + 3000);
        flights.chain(timer).chain(waits).min()
    }

    /// Lets time go by until then, with all that happens in it.
    fn goes_by(&mut self, until: u64) {
        self.works();
        while let Some(next) = self.next().filter(|next| *next <= until) {
            self.now = self.now.max(next);
            self.lands();
            self.works();
        }
        self.now = until;
        self.works();
    }

    /// Has everything go on that is to go on now.
    fn lands(&mut self) {
        while let Some(n) = self.flights.iter().position(|f| f.until <= self.now) {
            let mut flight = self.flights.swap_remove(n);
            if flight.at.is_none() {
                match self.finds(&flight) {
                    Ok(at) => {
                        self.asks(at, &flight.task);
                        flight.how = self.places[at].how;
                        flight.at = Some(at);
                        flight.until = self.now + self.places[at].takes_ms;
                        self.flights.push(flight);
                    }
                    Err(end) => self.ends_with(&flight, end),
                }
                continue;
            }
            let end = self.answered(&flight);
            self.ends_with(&flight, end);
        }
    }

    /// Finds out where somebody is, and takes their server.
    fn finds(&mut self, flight: &Flight) -> Result<usize, End> {
        let at = match &flight.task {
            Task::Owed(Owed::Repo { repo, .. }) => self.keepers[self.repos[*repo as usize].keeper],
            Task::Far(writer) => {
                let mut all = self.far.iter();
                let there =
                    all.find(|(one, _)| (&one.space, &one.did) == (&writer.space, &writer.did));
                there.map_or(0, |(_, at)| *at)
            }
            _ => panic!("where they are is known"),
        };
        if !self.directory.0 {
            if let Task::Owed(Owed::Repo { repo, .. }) = &flight.task {
                self.repos[*repo as usize].tries += 1;
            }
            return Err(End::Nowhere);
        }
        let address = self.places[at].at.clone();
        if let Some(end) = self.desk.claim(flight.job, &address, self.now) {
            return Err(end);
        }
        if let Task::Owed(Owed::Repo { repo, .. }) = &flight.task {
            match self.owed(*repo as usize) {
                Some(now) => self.desk.renew(flight.job, &now),
                None => return Err(End::Nothing),
            };
        }
        Ok(at)
    }

    /// What a server says.
    fn answered(&mut self, flight: &Flight) -> End {
        let at = flight.at.unwrap();
        let now = self.now;
        let until =
            |asked: Option<u64>, most: u64| now + asked.unwrap_or(0).saturating_mul(1000).min(most);
        match &flight.task {
            Task::Owed(owed) => {
                let end = match flight.how {
                    How::Well => End::Answered,
                    How::Down => End::Failed(None),
                    How::Gone(asked) => {
                        self.places[at].alone_until = until(asked, LONGEST_MS);
                        End::Failed(asked)
                    }
                    How::NotNow(asked) => End::NotNow(asked),
                    How::TooMuch(asked) if matches!(owed, Owed::Repo { .. }) => {
                        if let Owed::Repo { repo, .. } = owed {
                            let repo = &mut self.repos[*repo as usize];
                            repo.alone_until = until(asked, LONGEST_MS);
                        }
                        End::TooMuch(asked)
                    }
                    How::TooMuch(asked) => End::NotNow(asked),
                    How::Refuses if matches!(owed, Owed::Repo { .. }) => End::Refused,
                    How::Refuses => End::Answered,
                };
                let is_told = end == End::Answered;
                match owed {
                    Owed::Repo { repo, .. } => {
                        // What was said is what it stood at when it was sent,
                        // which is no later than now. The desk is told of what
                        // came since by a look.
                        let said = self.said(flight);
                        let repo = &mut self.repos[*repo as usize];
                        if is_told {
                            repo.told = repo.told.max(said);
                            repo.tries = 0;
                        } else {
                            repo.tries += u32::from(end != End::Refused);
                        }
                    }
                    Owed::Listener { row, .. } => {
                        if is_told {
                            self.ends.remove(row);
                        } else if let Some(end) = self.ends.get_mut(row) {
                            end.tries += 1;
                        }
                    }
                    Owed::Judge { .. } => panic!("nobody is judged here"),
                }
                end
            }
            Task::Live(listener, update) => {
                let n = self.readers.iter().position(|r| is(r, listener)).unwrap();
                match flight.how {
                    How::Well | How::Refuses => {
                        self.hears(n, update);
                        End::Answered
                    }
                    // Half of those that fail have heard it all the same.
                    How::Down => {
                        if self.luck.one_in(2) {
                            self.hears(n, update);
                        }
                        End::Failed(None)
                    }
                    How::Gone(asked) | How::NotNow(asked) | How::TooMuch(asked) => {
                        self.readers[n].alone_until = until(asked, HOUR_MS);
                        End::Unheard(asked)
                    }
                }
            }
            Task::Far(writer) => {
                let mut all = self.far.iter();
                let n =
                    all.position(|(one, _)| (&one.space, &one.did) == (&writer.space, &writer.did));
                match flight.how {
                    How::Well => {
                        if let Some(n) = n {
                            self.missed.remove(&n);
                        }
                        End::Answered
                    }
                    How::Down => End::Failed(None),
                    How::Gone(asked) => {
                        self.places[at].alone_until = until(asked, LONGEST_MS);
                        End::Failed(asked)
                    }
                    How::TooMuch(asked) => {
                        self.places[at].alone_until = until(asked, LONGEST_MS);
                        End::Failed(asked)
                    }
                    How::NotNow(asked) => End::NotNow(asked),
                    How::Refuses => End::NotNow(None),
                }
            }
        }
    }

    /// The revision that was sent: what the repo was at when its server was
    /// found, which the desk has.
    fn said(&mut self, flight: &Flight) -> u64 {
        match self.desk.take(flight.job) {
            Some(Task::Owed(Owed::Repo { rev, .. })) => number(rev),
            _ => 0,
        }
    }

    /// One who listens hears of a step, and does what whoever keeps a copy
    /// does.
    fn hears(&mut self, n: usize, update: &Update) {
        let now = self.now;
        let there = self.spaces[self.readers[n].space].clone();
        let reader = &mut self.readers[n];
        let (at, prev) = (number(update.rev), update.prev.map_or(0, number));
        if at <= reader.told {
            let line = format!("{now}: reader {n} hears of {at} after {}", reader.told);
            self.wrong.push(line);
        }
        reader.told = reader.told.max(at);
        if prev > reader.last {
            // They ask for all that they have missed.
            reader.gaps += 1;
            reader.knows = there.writers;
            reader.last = there.rev;
        } else if at > reader.last {
            let (did, is_at) = match &*update.news {
                News::Wrote { did, rev, .. } => (did, Some(number(*rev))),
                News::Removed { did } => (did, None),
            };
            let who = did["did:web:w".len()..].split('.').next().unwrap();
            reader.knows.insert(who.parse().unwrap(), is_at);
            reader.last = at;
        }
    }

    /// Hands back what came of it.
    fn ends_with(&mut self, flight: &Flight, end: End) {
        let took = self.now - flight.began;
        let luck = self.luck.next(1 << 16) as u16;
        self.desk.done(flight.job, end, took, self.now, luck);
        for n in 0..self.repos.len() {
            if self.repos[n].told >= self.repos[n].rev
                && let Some(since) = self.since.remove(&n)
            {
                let slowest = self.slowest.entry(n).or_default();
                *slowest = (*slowest).max(self.now - since);
            }
        }
        // Whoever has done one thing takes the next before anybody looks.
        if self.awake
            && let Some(job) = self.desk.next()
        {
            self.begins(job);
        }
    }

    /// Every server is well, and stays so.
    fn heal(&mut self) {
        self.directory = (true, 5);
        for place in &mut self.places {
            place.how = How::Well;
            place.takes_ms = place.takes_ms.min(500);
        }
    }

    /// What is still owed.
    fn left(&self) -> (Vec<usize>, Vec<i64>) {
        let repos = (0..self.repos.len()).filter(|n| self.owed(*n).is_some());
        (repos.collect(), self.ends.keys().copied().collect())
    }
}

/// Whether a listener is this one.
fn is(reader: &Reader, listener: &Listener) -> bool {
    here(reader.space) == listener.space && reader.token == listener.token
}

/// Something that ails a server.
fn ails(luck: &mut Luck) -> How {
    let asked = match luck.next(5) {
        0 => Some(luck.next(100)),
        1 => Some(600 + luck.next(6000)),
        2 => Some(u64::MAX),
        _ => None,
    };
    match luck.next(10) {
        0..4 => How::Down,
        4 | 5 => How::Gone(asked),
        6 => How::NotNow(asked),
        7 => How::TooMuch(asked),
        8 => How::Refuses,
        _ => How::Well,
    }
}

/// One evening, one night and the next morning, of a server with this many of
/// everything.
fn night(seed: u64, all: &[FarWriter]) -> Model {
    let mut model = Model::new(seed);
    let mut luck = Luck(seed ^ 0xABCD);
    let most = if luck.one_in(2) { 2 } else { 7 };
    let places = 1 + luck.next(most) as usize;
    for n in 0..places {
        let takes = [3, 20, 200, 1500, 9000][luck.next(5) as usize];
        model.place(&format!("p{n}"), takes);
    }
    for _ in 0..1 + luck.next(8) {
        let at = luck.next(places as u64) as usize;
        model.keepers.push(at);
    }
    for _ in 0..luck.next(60) {
        let keeper = luck.next(model.keepers.len() as u64) as usize;
        model.repo(keeper);
    }
    for space in 0..luck.next(20) as usize {
        model.spaces.push(Space::default());
        for n in 0..luck.next(5) {
            let place = luck.next(places as u64) as usize;
            model.reader(space, place, &format!("t{n}"));
        }
    }
    let far = luck.next(all.len() as u64) as usize;
    for writer in &all[..far] {
        let at = luck.next(places as u64) as usize;
        model.far.push((writer.clone(), at));
    }
    // It has just started.
    model.settled = false;
    model.missed = (0..far).collect();
    model.poke();
    let busy = 1 + luck.next(60_000);
    // Now and then a great deal happens at once.
    let mut crowded = 0;
    for _ in 0..400 {
        if luck.one_in(30) {
            crowded = 60;
        }
        crowded = u64::saturating_sub(crowded, 1);
        let ms = if crowded > 0 {
            luck.next(30)
        } else if luck.one_in(20) {
            luck.next(3 * HOUR_MS)
        } else {
            luck.next(busy)
        };
        let then = model.now + ms;
        model.goes_by(then);
        match luck.next(24) {
            0..8 if !model.repos.is_empty() => {
                let repo = luck.next(model.repos.len() as u64) as usize;
                let waits = luck.one_in(4);
                if model.awake {
                    model.writes(repo, waits);
                }
            }
            8..15 if !model.spaces.is_empty() => {
                let space = luck.next(model.spaces.len() as u64) as usize;
                let who = luck.next(6) as usize;
                if model.awake {
                    model.step(space, who);
                }
            }
            15 | 16 => {
                let at = luck.next(places as u64) as usize;
                model.places[at].how = ails(&mut luck);
            }
            17 => {
                let at = luck.next(places as u64) as usize;
                model.places[at].how = How::Well;
            }
            18 => model.directory = (luck.one_in(2), [5, 700, 9000][luck.next(3) as usize]),
            19 => {
                // Some who listened have let that lapse.
                for _ in 0..luck.next(30) {
                    let row = 1000 + luck.next(1000) as i64;
                    let place = luck.next(places as u64) as usize;
                    model.ends.entry(row).or_insert(Ended { place, tries: 0 });
                }
                model.poke();
            }
            20 => {
                model.awake = !model.awake;
                if model.awake {
                    model.settled = false;
                    // While it slept some wrote elsewhere.
                    model.missed = (0..far).collect();
                }
                model.poke();
            }
            21 => {
                model.thrifty = !model.thrifty;
                model.poke();
            }
            22 => {
                // The wall clock is set.
                let by = luck.next(20 * HOUR_MS) * 1000;
                model.wall = if luck.one_in(2) {
                    model.wall + by
                } else {
                    model.wall.saturating_sub(by)
                };
            }
            _ => model.poke(),
        }
        model.works();
    }
    if !model.awake {
        model.awake = true;
        model.settled = false;
        model.missed = (0..far).collect();
        model.poke();
    }
    model
}

/// Those there can be elsewhere.
fn crowd(n: usize) -> Vec<FarWriter> {
    let names: Vec<String> = (0..n).map(|n| format!("f{n:03}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    far(&names)
}

/// Whatever happened: once everybody is well again everybody hears what they
/// have to, by the timers alone and with nobody to poke, and then there is
/// silence. `NIGHTS` and `FROM` say how many are tried, and from which on.
#[test]
fn whatever_happened_everybody_hears_all_of_it_in_the_end() {
    let all = crowd(40);
    let nights: u64 = std::env::var("NIGHTS").map_or(100, |n| n.parse().unwrap());
    let from: u64 = std::env::var("FROM").map_or(1070, |n| n.parse().unwrap());
    let mut wrong = Vec::new();
    let (mut gaps, mut asked) = (0, 0);
    for seed in from..from + nights {
        let mut model = night(seed, &all);
        model.heal();
        let looks = model.looks;
        // Each thing that a server has named can have a time of its own.
        let (repos, ends) = model.left();
        let most = 120 + 2 * (repos.len() + ends.len()) as u64;
        // Seven hours are longer than anybody can ask for, and an hour is the
        // longest wait between two tries.
        let then = model.now + 9 * HOUR_MS;
        model.goes_by(then);
        let (repos, ends) = model.left();
        if !repos.is_empty() || !ends.is_empty() {
            let next = model
                .desk
                .next_ms()
                .map(|next| next.saturating_sub(model.now));
            wrong.push(format!(
                "{seed}: nobody hears of {repos:?} and {ends:?}, and the next look is in {next:?}"
            ));
        }
        if !model.missed.is_empty() {
            wrong.push(format!("{seed}: not asked: {:?}", model.missed));
        }
        let quiet = model.looks - looks;
        if quiet > most {
            wrong.push(format!("{seed}: {quiet} looks in nine quiet hours"));
        }
        // One more step in each space, which everybody can hear.
        for space in 0..model.spaces.len() {
            model.step(space, 0);
            let then = model.now + MINUTE_MS;
            model.goes_by(then);
        }
        for (n, reader) in model.readers.iter().enumerate() {
            let there = &model.spaces[reader.space];
            if reader.knows != there.writers || reader.last != there.rev {
                wrong.push(format!(
                    "{seed}: reader {n} knows {:?} at {} and it is {:?} at {}",
                    reader.knows, reader.last, there.writers, there.rev
                ));
            }
            gaps += reader.gaps;
        }
        let then = model.now + 9 * HOUR_MS;
        model.goes_by(then);
        if model.running {
            wrong.push(format!("{seed}: it still runs, {:?}", model.desk.next_ms()));
        }
        if !model.waits.is_empty() {
            wrong.push(format!("{seed}: somebody waits: {:?}", model.waits));
        }
        asked += model.places.iter().map(|p| p.asked.len()).sum::<usize>();
        wrong.extend(model.wrong.iter().map(|line| format!("{seed}: {line}")));
    }
    eprintln!(
        "{nights} nights, {asked} questions, {gaps} gaps seen, {} wrong",
        wrong.len()
    );
    wrong.truncate(20);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A server that listens to sixteen spaces here has something to hear of each,
/// and takes half a second over it. Meanwhile somebody here writes in a space
/// that this same server keeps. All is well with everybody, and nothing else
/// happens.
#[test]
fn word_for_a_server_that_listens_to_many_spaces_here_is_not_left_lying() {
    let mut model = Model::new(1);
    let at = model.place("both", 500);
    model.keepers.push(at);
    let repo = model.repo(0);
    // It has heard of that repo before, so it is known where that space is.
    model.writes(repo, false);
    let then = model.now + MINUTE_MS;
    model.goes_by(then);
    assert_eq!(model.left(), (vec![], vec![]));
    for space in 0..16 {
        model.spaces.push(Space::default());
        model.reader(space, at, "t");
    }
    for space in 0..16 {
        model.step(space, 1);
    }
    model.works();
    model.writes(repo, false);
    let then = model.now + 24 * HOUR_MS;
    model.goes_by(then);
    let heard = model
        .readers
        .iter()
        .filter(|reader| reader.last == 1)
        .count();
    assert_eq!(heard, 16, "each has heard of its space");
    assert_eq!(
        model.left(),
        (vec![], vec![]),
        "a day later the word is still owed, and there is a thread: {}",
        model.running
    );
}

/// Nothing ever fails: then nobody is told that they have missed anything, and
/// everybody has all of it a few seconds after the last step, whatever goes on
/// at once.
#[test]
fn nobody_sees_a_gap_where_there_is_none() {
    let nights: u64 = std::env::var("NIGHTS").map_or(100, |n| n.parse().unwrap());
    let from: u64 = std::env::var("FROM").map_or(0, |n| n.parse().unwrap());
    let mut wrong = Vec::new();
    for seed in from..from + nights {
        let mut model = Model::new(seed);
        let mut luck = Luck(seed ^ 0x77);
        let places = 1 + luck.next(5) as usize;
        for n in 0..places {
            model.place(&format!("p{n}"), 1 + luck.next(60));
            model.keepers.push(n);
        }
        for _ in 0..luck.next(30) {
            let keeper = luck.next(places as u64) as usize;
            model.repo(keeper);
        }
        for space in 0..1 + luck.next(5) as usize {
            model.spaces.push(Space::default());
            for n in 0..1 + luck.next(4) {
                let place = luck.next(places as u64) as usize;
                model.reader(space, place, &format!("t{n}"));
            }
        }
        for _ in 0..600 {
            let then = model.now + luck.next(400);
            model.goes_by(then);
            if luck.one_in(3) && !model.repos.is_empty() {
                let repo = luck.next(model.repos.len() as u64) as usize;
                model.writes(repo, luck.one_in(4));
            } else {
                let space = luck.next(model.spaces.len() as u64) as usize;
                model.step(space, luck.next(9) as usize);
            }
            if luck.one_in(40) {
                model.thrifty = !model.thrifty;
                model.poke();
            }
            model.works();
        }
        let then = model.now + 15_000;
        model.goes_by(then);
        for (n, reader) in model.readers.iter().enumerate() {
            let there = &model.spaces[reader.space];
            if reader.gaps > 0 || reader.knows != there.writers || reader.last != there.rev {
                wrong.push(format!(
                    "{seed}: reader {n} saw {} gaps and is at {} of {}",
                    reader.gaps, reader.last, there.rev
                ));
            }
        }
        if model.left() != (vec![], vec![]) || model.running {
            wrong.push(format!("{seed}: left {:?}", model.left()));
        }
        wrong.extend(model.wrong.iter().map(|line| format!("{seed}: {line}")));
    }
    eprintln!("{nights} nights, {} wrong", wrong.len());
    wrong.truncate(20);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Two hundred people of one server write in spaces here, and it is known where
/// they are. This server wakes, asks after the first of them, and one
/// connection is cut. A second later all is well, and stays so for a week.
#[test]
fn one_lost_answer_does_not_have_anybody_forgotten() {
    let mut model = Model::new(3);
    let at = model.place("all", 20);
    let all = crowd(200);
    model.far = all.iter().map(|one| (one.clone(), at)).collect();
    let everybody: BTreeSet<usize> = (0..all.len()).collect();
    for hiccup in [false, true] {
        model.settled = false;
        model.missed.clone_from(&everybody);
        if hiccup {
            model.places[at].how = How::Down;
        }
        model.poke();
        let then = model.now + 100;
        model.goes_by(then);
        model.places[at].how = How::Well;
        let asked = model.places[at].asked.len();
        let then = model.now + 7 * 24 * HOUR_MS;
        model.goes_by(then);
        let more = model.places[at].asked.len() - asked;
        eprintln!("asked {more} more, {} never", model.missed.len());
        assert_eq!(
            model.missed.len(),
            0,
            "never asked, after one lost answer: {hiccup}"
        );
        assert!(!model.running);
    }
}

/// The boxes of some friends are off for the night, and whoever connects to one
/// waits until they give up. Each is owed something that has failed a dozen
/// times. This server has a nap, and after that somebody writes a line every
/// five seconds for a server that is quick. Gives the longest that a line was
/// on its way, in milliseconds.
fn the_longest_wait_beside(friends: usize) -> u64 {
    let mut model = Model::new(9);
    let quick = model.place("quick", 30);
    model.keepers.push(quick);
    let mine = model.repo(0);
    for n in 0..friends {
        let at = model.place(&format!("friend{n}"), 13_000);
        model.places[at].how = How::Down;
        model.keepers.push(at);
        let repo = model.repo(n + 1);
        model.writes(repo, false);
    }
    model.works();
    let then = model.now + 24 * HOUR_MS;
    model.goes_by(then);
    let least = model.repos[1..].iter().map(|repo| repo.tries).min();
    assert!(least >= Some(12), "{least:?}");
    model.settled = false;
    model.poke();
    for _ in 0..120 {
        model.writes(mine, false);
        let then = model.now + 5_000;
        model.goes_by(then);
    }
    assert!(model.owed(mine).is_none());
    model.slowest[&mine]
}

/// One hand is to be free for servers that are quick to be told.
#[test]
fn servers_that_have_failed_all_night_do_not_hold_up_a_quick_one() {
    let waits: Vec<(usize, u64)> = [1, 2, 4, 10, 20]
        .into_iter()
        .map(|friends| (friends, the_longest_wait_beside(friends)))
        .collect();
    eprintln!("friends that are off, and the longest wait: {waits:?}");
    // Two that nobody can know to be slow can be in the way once.
    assert!(waits.iter().all(|(_, ms)| *ms <= 15_000), "{waits:?}");
}

#[cfg(test)]
#[path = "review33_desk_outage.rs"]
mod review33_desk_outage;

#[cfg(test)]
#[path = "review34_word_heard.rs"]
mod review34_word_heard;
