//! Who is a writer of a space whose keeper moves from server to server and home
//! again, while others write in it, are put on its list and taken off, and are
//! taken out of its writers and let in again.
//!
//! Two stores stand in for two servers, and a few lines for what ought to be so,
//! which goes by `docs/spaces.md` as if there had been one host all the time:
//! whoever may write is in by what they write next, and whoever is taken out stays
//! out until then. All word is heard at once. A move goes as `move-in` does it, as
//! `move-out` does, or as an app does.
//!
//! `SEEDS` and `FROM` say how many histories are played, and from which on.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use solarpds_space::{Member, Policy};
use solarpds_store::space::{CameFrom, Fault, Hosted, Outcome, Owed, SpaceError};
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, Tid};
use solarpds_testkit::Rng;
use space_support::{ALICE, START, account, put, record, space, uri, without_taken_out};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};

const SECOND: u64 = 1_000_000;
const MINUTE: u64 = 60 * SECOND;
const ANYONE: &str = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;
const MEMBERS: &str = r#"{"$type":"com.atproto.memberspace.policy"}"#;

/// Everybody but the keeper. The last lives on a third server.
const PEOPLE: [&str; 5] = [
    "did:plc:bobbobbobbobbobbobbobbob",
    "did:plc:carolcarolcarolcarolcaro",
    "did:plc:davedavedavedavedavedave",
    "did:plc:evelevelevelevelevelevel",
    "did:plc:farfarfarfarfarfarfarfar",
];
const FAR: usize = 4;

/// How a keeper goes from one server to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    /// `move-in` at the server they go to: it knows when it asked for the copy.
    MoveIn,
    /// `move-out` at the server they leave: what stays there is let go of.
    MoveOut,
    /// An app: all of it stays where it was, too.
    App,
}

/// What may happen in a history.
#[derive(Debug, Clone, Copy)]
struct Ways {
    by: &'static [By],
    /// Others move as well.
    all_move: bool,
    /// Something happens between the last copy and the end of a move.
    gap: bool,
    /// Neither server says in a copy who was taken out, as the reference does not.
    silent: bool,
}

/// A person as they are.
#[derive(Debug, Clone, Default)]
struct Who {
    /// Where they live: at one of the two servers, or at the third.
    at: usize,
    /// Whether they ought to be a writer.
    is_in: bool,
    /// What they may do, if they are on the list.
    member: Option<Member>,
    /// When they last wrote, and whether the host does not know of it, since it
    /// refused it or was one no more: if they may write by now they may be in by
    /// that, too.
    wrote: u64,
    unheard: bool,
    /// Whether they could write at any time since then.
    could: bool,
    /// Whether they were taken out and have not written since. That goes along
    /// with the space, and whoever it is so of is back by no move.
    taken_out: bool,
    /// The revision of who lives at the third server.
    rev: Option<Tid>,
}

impl Who {
    /// Whether a move may let them in by what they wrote before it: they are not in,
    /// and nobody took them out. So they were refused, by a rule that may be another
    /// by now.
    fn may_be_back(&self) -> bool {
        !self.is_in && !self.taken_out
    }
}

/// One who keeps a copy, and asks the space's host for what is new.
#[derive(Debug, Default)]
struct Reader {
    last: Option<Tid>,
    knows: BTreeSet<String>,
}

struct World {
    stores: [Store; 2],
    /// At which of them the keeper is.
    host: usize,
    people: Vec<Who>,
    anyone: bool,
    now: u64,
    rng: Rng,
    space: String,
    ways: Ways,
    log: Vec<String>,
    reader: Reader,
    /// Who may be let in by a move though they were refused before it, by what the
    /// docs say: whoever wrote after the time of the copy, or of the last write that it
    /// knows of if it does not say when it was asked for. Whoever is asked has five
    /// minutes on top, since their clock may be behind.
    loose: BTreeSet<usize>,
    /// Who wrote between the last copy and the end of the move, and was no writer:
    /// the server that was the host then took that word along to nowhere.
    lost: BTreeSet<usize>,
    _dir: TempDir,
}

fn policy(anyone: bool) -> Policy {
    let json = if anyone { ANYONE } else { MEMBERS };
    Policy::read(&solarpds_drisl::from_json(json.as_bytes()).unwrap()).unwrap()
}

impl World {
    fn new(seed: u64, ways: Ways) -> World {
        // Two tests can be at the same seed at once.
        static WORLDS: AtomicU64 = AtomicU64::new(0);
        let n = WORLDS.fetch_add(1, Ordering::Relaxed);
        let dir = TempDir::new(&format!("r34-histories-{seed}-{n}"));
        let stores = ["a.db", "b.db"].map(|name| Store::open(&dir.file(name)).unwrap());
        for store in &stores {
            account(store, ALICE, true);
        }
        stores[1].deactivate(ALICE, START).unwrap();
        let mut people = vec![Who::default(); PEOPLE.len()];
        for (n, who) in people.iter_mut().enumerate() {
            who.at = [0, 0, 0, 1, 2][n];
            if n != FAR {
                account(&stores[who.at], PEOPLE[n], true);
            }
        }
        let own = uri(ALICE, "own");
        let mut world = World {
            stores,
            host: 0,
            people,
            anyone: true,
            now: START + MINUTE,
            rng: Rng::new(seed),
            space: own,
            ways,
            log: Vec::new(),
            reader: Reader::default(),
            loose: BTreeSet::new(),
            lost: BTreeSet::new(),
            _dir: dir,
        };
        let anyone = world.rng.below(2) == 0;
        world.anyone = anyone;
        world.stores[0]
            .space_create(
                &world.alice(0),
                space(&world.space),
                &policy(anyone),
                world.now,
            )
            .unwrap();
        world
    }

    fn alice(&self, at: usize) -> Account {
        self.stores[at].account(ALICE).unwrap().unwrap()
    }

    fn hosted(&self, at: usize) -> Hosted {
        let found = self.stores[at].hosted_space(space(&self.space));
        found.unwrap().unwrap()
    }

    fn may(&self, n: usize) -> bool {
        self.people[n].member.map_or(self.anyone, |may| may.write)
    }

    fn minutes(&self) -> u64 {
        (self.now - START) / MINUTE
    }

    fn tick(&mut self) -> u64 {
        self.now += SECOND + self.rng.below(10 * MINUTE);
        self.now
    }

    /// Both servers do all that they owe, and all of it is heard.
    fn settle(&mut self) {
        let mut heard = Vec::new();
        for _ in 0..4 {
            for at in 0..2 {
                for owed in self.stores[at].space_owed(1000).unwrap() {
                    let (Owed::Judge { did, rev, data, .. } | Owed::Repo { did, rev, data, .. }) =
                        &owed
                    else {
                        continue;
                    };
                    let to = match &owed {
                        Owed::Judge { .. } => at,
                        _ => self.host,
                    };
                    let took = self.stores[to].space_wrote(
                        &self.hosted(to),
                        None,
                        Did::new(did).unwrap(),
                        *rev,
                        data,
                        self.now,
                    );
                    let who = PEOPLE.iter().position(|one| one == did);
                    let took_it = took.is_ok();
                    let wrote = (rev.timestamp_micros() - START) / MINUTE;
                    heard.push(format!(
                        "  {to} hears from {at} of {who:?}, who wrote at {wrote}: {took_it}"
                    ));
                    let outcome = match took {
                        Ok(_) => Outcome::Told,
                        Err(SpaceError::MayNotWrite) => Outcome::Refused,
                        Err(why) => panic!("{why}"),
                    };
                    self.stores[at]
                        .space_outcome(&owed, outcome, self.now)
                        .unwrap();
                }
            }
        }
        self.log.append(&mut heard);
        assert_eq!(self.stores[0].space_owed(9).unwrap(), []);
        assert_eq!(self.stores[1].space_owed(9).unwrap(), []);
    }

    fn writes(&mut self, n: usize) {
        let now = self.tick();
        let at = self.people[n].at;
        if n == FAR {
            let rev = Tid::from_parts(now, 0).unwrap();
            self.people[n].rev = Some(rev);
            let took = self.stores[self.host].space_wrote(
                &self.hosted(self.host),
                None,
                Did::new(PEOPLE[n]).unwrap(),
                rev,
                &[7; 32],
                now,
            );
            assert!(matches!(took, Ok(_) | Err(SpaceError::MayNotWrite)));
        } else {
            let who = self.stores[at].account(PEOPLE[n]).unwrap().unwrap();
            let bytes = record("com.example.note", &format!("at {now}"), &[]);
            self.stores[at]
                .space_write(
                    &who,
                    space(&self.space),
                    &[put("com.example.note/a", &bytes)],
                    now,
                )
                .unwrap()
                .unwrap();
        }
        self.settle();
        // What somebody writes who may not is told to nobody else, and they stay
        // where they were.
        let may = self.may(n);
        self.people[n].wrote = now;
        self.people[n].taken_out = false;
        let still = self.people[n].unheard && self.people[n].could;
        self.people[n].unheard = !may;
        self.people[n].could = may || still;
        self.log.push(format!(
            "  that was at {}, and they may: {may}",
            self.minutes()
        ));
        if may {
            self.people[n].is_in = true;
            self.loose.remove(&n);
        }
    }

    fn acts(&mut self) {
        let n = self.rng.below(PEOPLE.len() as u64) as usize;
        let who = Did::new(PEOPLE[n]).unwrap();
        match self.rng.below(12) {
            0..5 => {
                self.log
                    .push(format!("{n} writes at {}", self.people[n].at));
                self.writes(n);
            }
            5 | 6 => {
                let now = self.tick();
                self.log.push(format!("{n} is taken out at {}", self.host));
                self.stores[self.host]
                    .space_writer_remove(&self.hosted(self.host), who, now)
                    .unwrap();
                self.out(n);
            }
            7 | 8 => {
                let now = self.tick();
                let write = self.rng.below(3) != 0;
                let may = Member { read: true, write };
                self.log
                    .push(format!("{n} is put on the list, writes: {write}"));
                self.stores[self.host]
                    .space_members_put(&self.hosted(self.host), &[(who, may)], now)
                    .unwrap();
                self.people[n].member = Some(may);
                if !write {
                    self.out(n);
                }
            }
            9 => {
                let now = self.tick();
                self.log.push(format!("{n} is taken off the list"));
                self.stores[self.host]
                    .space_members_remove(&self.hosted(self.host), &[who], now)
                    .unwrap();
                if self.people[n].member.take().is_some() {
                    self.out(n);
                }
            }
            10 => {
                let now = self.tick();
                self.anyone = !self.anyone;
                self.log.push(format!("anybody may write: {}", self.anyone));
                self.stores[self.host]
                    .space_update(&self.hosted(self.host), &policy(self.anyone), now)
                    .unwrap();
            }
            _ if self.ways.all_move && n != FAR => self.moves_too(n),
            _ => self.follows(),
        }
        for n in 0..PEOPLE.len() {
            self.people[n].could |= self.may(n);
        }
    }

    fn out(&mut self, n: usize) {
        if std::mem::take(&mut self.people[n].is_in) {
            self.people[n].taken_out = true;
        }
        self.loose.remove(&n);
    }

    /// Somebody who writes there goes to the other server, with their repo.
    fn moves_too(&mut self, n: usize) {
        let now = self.tick();
        let (from, to) = (self.people[n].at, 1 - self.people[n].at);
        self.log.push(format!("{n} moves to {to}"));
        let there = match self.stores[to].account(PEOPLE[n]).unwrap() {
            Some(there) => there,
            None => {
                account(&self.stores[to], PEOPLE[n], true);
                self.stores[to].deactivate(PEOPLE[n], now).unwrap();
                self.stores[to].account(PEOPLE[n]).unwrap().unwrap()
            }
        };
        let own = self.space.clone();
        let here = self.stores[from].account(PEOPLE[n]).unwrap().unwrap();
        let mut archive = Vec::new();
        let head = self.stores[from].space_export_repo(&here, space(&own), &mut archive);
        if head.unwrap().is_some() {
            self.stores[to]
                .space_import_repo(&there, space(&own), &mut Cursor::new(archive), now)
                .unwrap();
        }
        self.stores[to].activate(PEOPLE[n], now + 1).unwrap();
        self.stores[from].deactivate(PEOPLE[n], now + 2).unwrap();
        self.people[n].at = to;
        self.now += 3;
        self.settle();
        // Their repo has a new revision there, which is as good as a write.
        if self.people[n].wrote > 0 {
            self.people[n].wrote = self.now;
            self.people[n].unheard = !self.may(n);
            self.people[n].taken_out = false;
            if self.may(n) {
                self.people[n].is_in = true;
            }
        }
    }

    /// The one who keeps a copy asks for what is new.
    fn follows(&mut self) {
        let hosted = self.hosted(self.host);
        let reader = &mut self.reader;
        self.stores[self.host]
            .space_writers(&hosted, reader.last, &mut |writer| {
                reader.last = Some(writer.space_rev);
                if writer.removed {
                    reader.knows.remove(&writer.did);
                } else {
                    reader.knows.insert(writer.did);
                }
                true
            })
            .unwrap();
    }

    fn copy(&self, from: usize) -> Vec<u8> {
        let mut copy = Vec::new();
        self.stores[from]
            .space_meta_export(&self.hosted(from), &mut copy)
            .unwrap();
        if self.ways.silent {
            without_taken_out(&copy)
        } else {
            copy
        }
    }

    /// The keeper goes to the other server.
    fn moves(&mut self) {
        let by = self.ways.by[self.rng.below(self.ways.by.len() as u64) as usize];
        let (from, to) = (self.host, 1 - self.host);
        let at = self.minutes();
        self.log
            .push(format!("the keeper goes to {to} by {by:?} at {at}"));
        let own = self.space.clone();
        let looks = if by == By::MoveIn { 2 } else { 1 };
        for look in 0..looks {
            let now = self.tick();
            let since = self.stores[to].space_copy_since(space(&own), now).unwrap();
            let copy = self.copy(from);
            // If the copy does not say when it was asked for, the last write that it
            // knows of stands for that.
            let mut newest = since.timestamp_micros();
            if by != By::MoveIn {
                newest = 0;
                self.stores[from]
                    .space_writers(&self.hosted(from), None, &mut |writer| {
                        if !writer.removed {
                            newest = newest.max(writer.space_rev.timestamp_micros());
                        }
                        true
                    })
                    .unwrap();
            }
            for (n, who) in self.people.iter().enumerate() {
                if who.may_be_back() && who.wrote + 5 * MINUTE >= newest {
                    self.loose.insert(n);
                }
            }
            // What it shows last is left out here as well: whoever was a
            // writer when the space was last at the server that it comes to is told
            // of again, and the oldest of that stands for the time of the copy.
            if by != By::MoveIn && self.has(to) {
                let was = self.writers_at(to);
                let wrote = |n: &usize| self.people[*n].wrote;
                let here = was.iter().filter(|n| self.people[**n].at == to);
                let first = here.map(wrote).min().unwrap_or(u64::MAX / 2);
                for (n, who) in self.people.iter().enumerate() {
                    if who.may_be_back() && who.wrote + 5 * MINUTE >= first {
                        self.loose.insert(n);
                    }
                }
            }
            if look + 1 == looks && self.ways.gap {
                // In between somebody writes for the first time or again.
                let n = self.rng.below(PEOPLE.len() as u64) as usize;
                self.log
                    .push(format!("{n} writes at {} meanwhile", self.people[n].at));
                if !self.people[n].is_in {
                    self.lost.insert(n);
                }
                self.writes(n);
            }
            let alice = self.alice(to);
            let archive = &mut Cursor::new(copy);
            if by == By::MoveIn {
                let came = CameFrom {
                    server: "https://old.example.com",
                    repo_follows: false,
                    since: Some(since),
                    listed: None,
                };
                self.stores[to]
                    .space_meta_import_from(&alice, space(&own), archive, came, now + 1)
                    .unwrap();
            } else {
                self.stores[to]
                    .space_meta_import(&alice, space(&own), archive, now + 1)
                    .unwrap();
            }
            self.now = self.now.max(now) + 2;
            self.settle();
            if look + 1 < looks {
                // The code comes by mail, and life goes on.
                for _ in 0..self.rng.below(5) {
                    self.acts();
                }
            }
        }
        self.stores[to].activate(ALICE, self.now + 1).unwrap();
        self.stores[from].deactivate(ALICE, self.now + 2).unwrap();
        if by == By::MoveOut {
            // The new server is told of everybody here who wrote in it, and judges
            // for itself those who were refused.
            for (n, who) in self.people.iter().enumerate() {
                if who.at == from && who.may_be_back() {
                    self.loose.insert(n);
                }
            }
            self.stores[from].spaces_left(&self.alice(from)).unwrap();
        }
        self.host = to;
        self.now += 3;
        self.asks();
        self.settle();
    }

    /// The server asks those who write elsewhere what they have, as it does when
    /// an account has become active.
    fn asks(&mut self) {
        let store = &self.stores[self.host];
        let writers = |listed| store.space_writers_elsewhere(listed, None, self.now, 100);
        let mut asked = writers(true).unwrap();
        asked.extend(writers(false).unwrap());
        asked.extend(store.space_members_unheard(self.now, 64).unwrap());
        let mut asks = Vec::new();
        for one in asked {
            let n = PEOPLE.iter().position(|who| *who == one.did).unwrap();
            let who = &self.people[n];
            let head = if n == FAR {
                who.rev.map(|rev| (rev, [7; 32]))
            } else {
                let at = &self.stores[who.at];
                let account = at.account(PEOPLE[n]).unwrap().unwrap();
                let head = at.space_head(&account, space(&self.space)).unwrap();
                head.map(|head| (head.rev, head.data))
            };
            let Some((rev, data)) = head.filter(|(rev, _)| Some(*rev) > one.repo_rev) else {
                continue;
            };
            let did = Did::new(PEOPLE[n]).unwrap();
            let took = store.space_wrote(&self.hosted(self.host), None, did, rev, &data, self.now);
            assert!(matches!(took, Ok(_) | Err(SpaceError::MayNotWrite)));
            asks.push(format!("  {n} is asked: {}", took.is_ok()));
        }
        self.log.append(&mut asks);
    }

    /// Whether a server has the space, as its host of now or of before.
    fn has(&self, at: usize) -> bool {
        let found = self.stores[at].hosted_space(space(&self.space));
        found.unwrap().is_some()
    }

    /// Who is a writer.
    fn is(&self) -> BTreeSet<usize> {
        self.writers_at(self.host)
    }

    /// Who is one by what a server knows.
    fn writers_at(&self, at: usize) -> BTreeSet<usize> {
        let mut is = BTreeSet::new();
        self.stores[at]
            .space_writers(&self.hosted(at), None, &mut |writer| {
                if !writer.removed {
                    is.insert(PEOPLE.iter().position(|who| *who == writer.did).unwrap());
                }
                true
            })
            .unwrap();
        is
    }

    fn ought(&self) -> BTreeSet<usize> {
        let people = self.people.iter().enumerate();
        people
            .filter(|(_, who)| who.is_in)
            .map(|(n, _)| n)
            .collect()
    }
}

/// What was wrong in how many histories: who is kept out that ought to be in, and
/// who is in that ought to be out, without the cases that the docs name.
fn play(ways: Ways, steps: u64) -> BTreeMap<&'static str, Vec<String>> {
    let seeds: u64 = std::env::var("SEEDS").map_or(10, |n| n.parse().unwrap());
    let from: u64 = std::env::var("FROM").map_or(0, |n| n.parse().unwrap());
    let mut wrong: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for seed in from..from + seeds {
        let mut world = World::new(seed, ways);
        'history: for step in 0..steps {
            if world.rng.below(8) == 0 {
                world.moves();
            } else {
                world.acts();
            }
            let (is, ought) = (world.is(), world.ought());
            let kept_out: Vec<_> = ought
                .difference(&is)
                .filter(|n| !world.lost.contains(n))
                .collect();
            let let_in: Vec<_> = is
                .difference(&ought)
                .filter(|n| !ways.silent && !world.loose.contains(n))
                .filter(|n| !(world.people[**n].unheard && world.people[**n].could))
                .collect();
            for (what, who) in [("kept out", kept_out), ("let in", let_in)] {
                if !who.is_empty() {
                    let last = world.log.len().saturating_sub(40);
                    wrong.entry(what).or_default().push(format!(
                        "seed {seed}, step {step}: {who:?}: {:#?}",
                        &world.log[last..]
                    ));
                    break 'history;
                }
            }
            // By what the docs name somebody is back, and is so from now on.
            for (n, who) in world.people.iter_mut().enumerate() {
                let is_in = is.contains(&n);
                if is_in && !who.is_in {
                    who.unheard = false;
                    who.taken_out = false;
                }
                who.unheard |= who.is_in && !is_in;
                who.is_in = is_in;
            }
            world.loose.clear();
            world.lost.clear();
            // Whoever follows the space from wherever they were hears of everybody
            // who is in, and is told of nobody that they are gone who is not.
            world.follows();
            let knows = &world.reader.knows;
            let unknown = is.iter().find(|n| !knows.contains(PEOPLE[**n]));
            assert_eq!(unknown, None, "seed {seed}: {:#?}", world.log);
        }
        // No server takes what a move leaves for damage.
        for store in &world.stores {
            let mut found = Vec::new();
            store
                .space_check(&mut |at, fault| {
                    if matches!(fault, Fault::Writer | Fault::SpaceRev) {
                        found.push(format!("{at:?} {fault}"));
                    }
                })
                .unwrap();
            assert!(found.is_empty(), "seed {seed}: {found:?}: {:#?}", world.log);
        }
    }
    for (what, all) in &wrong {
        eprintln!(
            "{what}: {} of {seeds} histories, as in\n{}",
            all.len(),
            all[0]
        );
    }
    wrong
}

#[test]
fn by_move_in_who_is_a_writer_is_as_if_there_had_been_one_host() {
    let ways = Ways {
        by: &[By::MoveIn],
        all_move: false,
        gap: false,
        silent: false,
    };
    assert_eq!(play(ways, 120).len(), 0);
}

#[test]
fn by_move_in_with_a_write_in_between_who_is_a_writer_is_as_if_there_had_been_one_host() {
    let ways = Ways {
        by: &[By::MoveIn],
        all_move: false,
        gap: true,
        silent: false,
    };
    assert_eq!(play(ways, 120).len(), 0);
}

#[test]
fn by_any_way_nobody_is_kept_out_who_was_let_in_again() {
    let ways = Ways {
        by: &[By::MoveIn, By::MoveOut, By::App],
        all_move: false,
        gap: true,
        silent: false,
    };
    assert_eq!(play(ways, 120).len(), 0);
}

#[test]
fn if_everybody_moves_nobody_is_kept_out_who_was_let_in_again() {
    let ways = Ways {
        by: &[By::MoveIn, By::MoveOut, By::App],
        all_move: true,
        gap: true,
        silent: false,
    };
    assert_eq!(play(ways, 120).len(), 0);
}

/// Where nobody says who was taken out they may be back, as the docs name it. But for
/// that nobody is kept out here either.
#[test]
fn if_no_copy_says_who_was_taken_out_nobody_is_kept_out_who_was_let_in_again() {
    let ways = Ways {
        by: &[By::MoveIn, By::MoveOut, By::App],
        all_move: true,
        gap: true,
        silent: true,
    };
    assert_eq!(play(ways, 120).len(), 0);
}
