//! Random histories of one space that goes round three servers, whose people write, are
//! taken out and are asked, before a move, after it and in the midst of one, against a
//! model of who ought to be on its list of writers: whoever wrote later than they were
//! taken out. A reader follows along, who has to end up with the same list.
//!
//! `MOVES_SEED` and `MOVES_HISTORIES` choose others, up to 30 in one run. How somebody
//! stands of whom nobody can know it, such as one who was taken out at the old server
//! after the last copy, is taken as it is until they write or are taken out again.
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
use solarpds_store::space::{CameFrom, Fault, Hosted, OnList, Outcome, Owed, SpaceError};
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, Tid};
use solarpds_testkit::Rng;
use space_support::{ALICE, START, account, put, record, space, uri, without_taken_out};
use std::collections::BTreeSet;

const SECOND: u64 = 1_000_000;
const MINUTE: u64 = 60 * SECOND;
const ANYONE: &str = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;
const MEMBERS: &str = r#"{"$type":"com.atproto.memberspace.policy"}"#;
const PEOPLE: [&str; 6] = [
    "did:plc:bobbobbobbobbobbobbobbob",
    "did:plc:carolcarolcarolcarolcaro",
    "did:plc:davedavedavedavedavedave",
    "did:plc:evelevelevelevelevelevel",
    "did:plc:farfarfarfarfarfarfarfar",
    "did:plc:gusgusgusgusgusgusgusgus",
];
/// Where each lives; 3 is none of the three.
const LIVES: [usize; 6] = [0, 0, 1, 2, 3, 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    Field,
    List,
    Both,
    /// As this program between two of the three. The last is as the reference: it takes in
    /// no word of who was taken out, names in its list only those it took out itself, and
    /// asks nobody.
    Forgets,
}

/// The server that forgets, if one does.
const FORGETS: usize = 2;

#[derive(Debug, Clone, Default)]
struct Who {
    wrote: u64,
    out: u64,
    /// When they were last taken out, as far as the space's host can know it.
    taken: u64,
    /// The same, whoever can know it: a host that the space comes back to may.
    ever: u64,
    /// The last time of being taken out that each of the three has done or been told of.
    told: [u64; 3],
    rev: Option<Tid>,
    /// Nothing can be said of them until they write or are taken out next.
    open: bool,
}

struct World {
    stores: Vec<Store>,
    host: usize,
    people: Vec<Who>,
    now: u64,
    rng: Rng,
    own: String,
    anyone: bool,
    says: Says,
    deaf: bool,
    moving: bool,
    /// Nothing gets through to the host: what the others have to tell it they still owe
    /// it when the space goes on.
    cut_off: bool,
    last: Option<Tid>,
    knows: BTreeSet<String>,
    /// What was not heard when it was written, and is said again some other time.
    late: Vec<(usize, Tid)>,
    log: Vec<String>,
    /// What was wrong with what came late.
    wrong: Vec<String>,
    dir: TempDir,
}

fn policy(json: &str) -> Policy {
    Policy::read(&solarpds_drisl::from_json(json.as_bytes()).unwrap()).unwrap()
}

fn did(d: &str) -> Did<'_> {
    Did::new(d).unwrap()
}

impl World {
    fn new(name: &str, seed: u64, anyone: bool, says: Says, deaf: bool) -> World {
        let dir = TempDir::new(&format!("moves-{name}-{seed}"));
        let stores: Vec<_> = ["a.db", "b.db", "c.db"]
            .map(|n| Store::open(&dir.file(n)).unwrap())
            .into();
        for store in &stores {
            account(store, ALICE, true);
        }
        for store in &stores[1..] {
            store.deactivate(ALICE, START).unwrap();
        }
        for (n, at) in LIVES.iter().enumerate() {
            if *at < 3 {
                account(&stores[*at], PEOPLE[n], true);
            }
        }
        let w = World {
            stores,
            host: 0,
            people: vec![Who::default(); PEOPLE.len()],
            now: START + MINUTE,
            rng: Rng::new(seed),
            own: uri(ALICE, "own"),
            anyone,
            says,
            deaf,
            moving: false,
            cut_off: false,
            last: None,
            knows: BTreeSet::new(),
            late: Vec::new(),
            log: Vec::new(),
            wrong: Vec::new(),
            dir,
        };
        let json = if anyone { ANYONE } else { MEMBERS };
        w.stores[0]
            .space_create(&w.alice(0), space(&w.own), &policy(json), w.now)
            .unwrap();
        if !anyone {
            let may = Member {
                read: true,
                write: true,
            };
            let all: Vec<_> = PEOPLE.iter().map(|d| (did(d), may)).collect();
            w.stores[0]
                .space_members_put(&w.hosted(0), &all, w.now)
                .unwrap();
        }
        w
    }

    fn alice(&self, at: usize) -> Account {
        self.stores[at].account(ALICE).unwrap().unwrap()
    }

    fn hosted(&self, at: usize) -> Hosted {
        self.stores[at]
            .hosted_space(space(&self.own))
            .unwrap()
            .unwrap()
    }

    fn tick(&mut self) -> u64 {
        self.now += SECOND + self.rng.below(20 * MINUTE);
        self.now
    }

    fn mins(&self) -> u64 {
        (self.now - START) / MINUTE
    }

    fn is_in(&self, at: usize, n: usize) -> bool {
        self.stores[at]
            .space_is_writer(&self.hosted(at), did(PEOPLE[n]))
            .unwrap()
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            for at in 0..3 {
                for owed in self.stores[at].space_owed(1000).unwrap() {
                    let (Owed::Judge {
                        did: who,
                        rev,
                        data,
                        ..
                    }
                    | Owed::Repo {
                        did: who,
                        rev,
                        data,
                        ..
                    }) = &owed
                    else {
                        continue;
                    };
                    let to = if matches!(owed, Owed::Judge { .. }) {
                        at
                    } else if self.cut_off {
                        continue;
                    } else {
                        self.host
                    };
                    let took = self.stores[to].space_wrote(
                        &self.hosted(to),
                        None,
                        did(who),
                        *rev,
                        data,
                        self.now,
                    );
                    let n = PEOPLE.iter().position(|d| d == who);
                    self.log.push(format!(
                        "    {to} hears of {n:?} from {at}: {}",
                        matches!(took, Ok(Some(_)))
                    ));
                    let outcome = match took {
                        Ok(_) => Outcome::Told,
                        Err(SpaceError::MayNotWrite) => Outcome::Refused,
                        Err(e) => panic!("{e}"),
                    };
                    self.stores[at]
                        .space_outcome(&owed, outcome, self.now)
                        .unwrap();
                }
            }
        }
    }

    fn head_of(&self, n: usize) -> Option<(Tid, [u8; 32])> {
        if LIVES[n] == 3 {
            return self.people[n].rev.map(|r| (r, [7; 32]));
        }
        let store = &self.stores[LIVES[n]];
        let who = store.account(PEOPLE[n]).unwrap().unwrap();
        let head = store.space_head(&who, space(&self.own)).unwrap();
        head.map(|h| (h.rev, h.data))
    }

    /// Whether this server is one that forgets.
    fn forgets(&self, at: usize) -> bool {
        self.says == Says::Forgets && at == FORGETS
    }

    fn asks(&mut self) {
        if self.forgets(self.host) {
            return;
        }
        let store = &self.stores[self.host];
        let writers = |listed| store.space_writers_elsewhere(listed, None, self.now, 100);
        let mut all = writers(true).unwrap();
        all.extend(writers(false).unwrap());
        all.extend(store.space_members_unheard(self.now, 64).unwrap());
        for one in all {
            let n = PEOPLE.iter().position(|d| *d == one.did).unwrap();
            let Some((rev, data)) = self.head_of(n).filter(|(r, _)| Some(*r) > one.repo_rev) else {
                continue;
            };
            let took = store
                .space_wrote(
                    &self.hosted(self.host),
                    None,
                    did(PEOPLE[n]),
                    rev,
                    &data,
                    self.now,
                )
                .unwrap();
            self.log.push(format!(
                "    {n} is asked, and that is news: {}",
                took.is_some()
            ));
        }
    }

    fn write(&mut self, n: usize) {
        let now = self.tick();
        self.people[n].wrote = now;
        let was_open = std::mem::take(&mut self.people[n].open);
        self.log.push(format!("{n} writes at {}", self.mins()));
        if LIVES[n] == 3 {
            let rev = Tid::from_parts(now, 0).unwrap();
            self.people[n].rev = Some(rev);
            if self.deaf && self.rng.below(4) == 0 {
                self.log.push("    and it is not heard".into());
                self.late.push((n, rev));
                // Until somebody asks nobody can know, and in a space for anyone nobody asks.
                // Nor does it settle what was not known before.
                self.people[n].open = self.anyone || was_open;
                return;
            }
            self.stores[self.host]
                .space_wrote(
                    &self.hosted(self.host),
                    None,
                    did(PEOPLE[n]),
                    rev,
                    &[7; 32],
                    now,
                )
                .unwrap();
        } else {
            let store = &self.stores[LIVES[n]];
            let who = store.account(PEOPLE[n]).unwrap().unwrap();
            let bytes = record("com.example.note", &format!("at {now}"), &[]);
            store
                .space_write(
                    &who,
                    space(&self.own),
                    &[put("com.example.note/a", &bytes)],
                    now,
                )
                .unwrap()
                .unwrap();
            // Whether the next host hears of it is up to when it gets through.
            self.people[n].open = self.cut_off && LIVES[n] != self.host;
        }
        self.settle();
    }

    /// A server that was asleep, or tried in vain, says now what somebody wrote then.
    fn says_late(&mut self) {
        // One that has forgotten who is out lets them in by it.
        if self.late.is_empty() || self.forgets(self.host) {
            return;
        }
        let at = self.rng.below(self.late.len() as u64) as usize;
        let (n, rev) = self.late.remove(at);
        let now = self.tick();
        let took = self.stores[self.host]
            .space_wrote(
                &self.hosted(self.host),
                None,
                did(PEOPLE[n]),
                rev,
                &[7; 32],
                now,
            )
            .unwrap();
        let wrote = rev.timestamp_micros();
        self.log.push(format!(
            "{} hears late that {n} wrote at {}: {}",
            self.host,
            (wrote - START) / MINUTE,
            took.is_some()
        ));
        let is = self.is_in(self.host, n);
        if (took.is_some() && wrote <= self.people[n].taken) || (!is && wrote > self.people[n].ever)
        {
            let last = self.log.len().saturating_sub(45);
            self.wrong.push(self.log[last..].join("\n"));
        }
        // What is said to the old host after the last copy the new one cannot know.
        if took.is_some() && !self.moving {
            (self.people[n].wrote, self.people[n].open) = (self.now, false);
        }
    }

    fn remove(&mut self, n: usize) {
        let now = self.tick();
        let done = self.stores[self.host]
            .space_writer_remove(&self.hosted(self.host), did(PEOPLE[n]), now)
            .unwrap();
        self.log.push(format!(
            "{n} is taken out at {}: {}",
            self.mins(),
            done.is_some()
        ));
        if done.is_some() {
            self.people[n].out = now;
            (self.people[n].taken, self.people[n].ever) = (now, now);
            self.people[n].told[self.host] = now;
            self.people[n].open = false;
        }
    }

    /// Somebody who keeps a copy asks for what is new.
    fn follows(&mut self) {
        let hosted = self.hosted(self.host);
        let (last, knows) = (&mut self.last, &mut self.knows);
        self.stores[self.host]
            .space_writers(&hosted, *last, &mut |w| {
                *last = Some(w.space_rev);
                if w.removed {
                    knows.remove(&w.did);
                } else {
                    knows.insert(w.did);
                }
                true
            })
            .unwrap();
    }

    fn act(&mut self) {
        if self.rng.below(4) == 0 {
            self.follows();
        }
        let n = self.rng.below(PEOPLE.len() as u64) as usize;
        match self.rng.below(13) {
            0..6 => self.write(n),
            6..10 => self.remove(n),
            10 => {
                self.tick();
                self.log.push("the host asks".into());
                self.asks();
            }
            11 => self.says_late(),
            // Nobody puts a store back in the midst of a move. And a server that says
            // nothing of those taken out in its archive is none of this program, and has
            // no such command: whom it gave a new revision passes for having written.
            _ if self.moving || self.says == Says::List || self.forgets(self.host) => {}
            _ => {
                let now = self.tick();
                self.log.push(format!("the host {} renews", self.host));
                self.stores[self.host].space_renew(now).unwrap();
                self.settle();
            }
        }
    }

    /// What a server says to those who follow the space.
    fn list(&self, from: usize) -> Vec<OnList> {
        let mut all = Vec::new();
        self.stores[from]
            .space_writers(&self.hosted(from), None, &mut |w| {
                all.push(OnList {
                    did: w.did,
                    repo_rev: (!w.removed).then_some(w.repo_rev),
                    space_rev: w.space_rev,
                });
                true
            })
            .unwrap();
        all
    }

    fn moves(&mut self) {
        let from = self.host;
        let to = (from + 1 + self.rng.below(2) as usize) % 3;
        self.moving = true;
        let mut asked_from = 0;
        self.log.push(format!(
            "the keeper goes from {from} to {to} at {}",
            self.mins()
        ));
        for look in 0..2 {
            let now = self.tick();
            let own = self.own.clone();
            let since = self.stores[to].space_copy_since(space(&own), now).unwrap();
            asked_from = since.timestamp_micros() - 5 * MINUTE;
            let listed = (self.says != Says::Field).then(|| (now, self.list(from)));
            if self.rng.below(2) == 0 {
                self.log.push("  between the list and the archive".into());
                self.act();
            }
            let mut copy = Vec::new();
            self.stores[from]
                .space_meta_export(&self.hosted(from), &mut copy)
                .unwrap();
            if self.says == Says::List || self.forgets(from) {
                copy = without_taken_out(&copy);
            }
            let forgets = self.forgets(to);
            for who in &mut self.people {
                let told = who.told[to].max(who.told[from]);
                who.told[to] = if forgets { 0 } else { told };
            }
            if self.rng.below(2) == 0 {
                self.log
                    .push("  between the archive and its taking in".into());
                self.gap(look == 1, to);
            }
            let came = CameFrom {
                server: "https://old.example.com",
                repo_follows: false,
                since: Some(since),
                listed: listed.as_ref().map(|(at, all)| (*at, &all[..])),
            };
            let at = self.now + 1;
            self.stores[to]
                .space_meta_import_from(&self.alice(to), space(&own), &mut &copy[..], came, at)
                .unwrap();
            self.log.push(format!("  taken in at {}", self.mins()));
            if self.forgets(to) {
                rusqlite::Connection::open(self.dir.file("c.db"))
                    .unwrap()
                    .execute("DELETE FROM space_writer WHERE removed IS NOT NULL", [])
                    .unwrap();
            }
            self.now += 2;
            self.settle();
            for _ in 0..self.rng.below(3) {
                self.gap(look == 1, to);
            }
        }
        if self.forgets(from) {
            self.unknown_at(to, asked_from);
        }
        self.stores[to].activate(ALICE, self.now + 1).unwrap();
        self.stores[from].deactivate(ALICE, self.now + 2).unwrap();
        self.now += 3;
        // `move-out` always does. By a list that another program left behind somebody can be
        // back who was taken out at the next server, if a third has forgotten it.
        if self.rng.below(2) == 0 || self.says == Says::Forgets {
            self.log.push(format!("  {from} lets go"));
            self.stores[from].spaces_left(&self.alice(from)).unwrap();
        }
        self.host = to;
        self.moving = false;
        self.cut_off = self.forgets(to) && self.rng.below(2) == 0;
        if self.cut_off {
            self.log.push(format!("  nothing gets through to {to}"));
        }
        if self.forgets(to) {
            // It does not tell a reader who is out: that one begins anew.
            (self.last, self.knows) = (None, BTreeSet::new());
        }
        self.settle();
        self.asks();
        self.settle();
    }

    /// The space comes from the server that forgets. Whoever was taken out before it was
    /// there the next may ask for what they wrote before that, if that is later than all
    /// it takes the copy to have and it was not told itself.
    fn unknown_at(&mut self, to: usize, asked_from: u64) {
        for who in &mut self.people {
            if who.wrote < who.out && who.wrote > asked_from && who.told[to] < who.out {
                who.open = true;
            }
        }
    }

    /// Something happens after the last copy: of what cannot be known at the new host
    /// nothing is asked.
    fn gap(&mut self, last: bool, to: usize) {
        let all = |w: &World| -> Vec<_> {
            let one = |(n, who): (usize, &Who)| (who.wrote, who.out, w.is_in(w.host, n));
            w.people.iter().enumerate().map(one).collect()
        };
        let before = all(self);
        let taken: Vec<_> = self.people.iter().map(|who| who.taken).collect();
        self.act();
        if !last {
            return;
        }
        for (who, taken) in self.people.iter_mut().zip(taken) {
            who.taken = taken;
        }
        for (n, (was, is)) in before.into_iter().zip(all(self)).enumerate() {
            let wrote = is.0 != was.0;
            // The old host may have heard only then of what they wrote long before.
            let heard = !wrote && is.2 != was.2;
            let asks = !self.anyone && !self.forgets(to);
            if is.1 != was.1 || heard || (wrote && !asks && LIVES[n] != to) {
                self.people[n].open = true;
            }
        }
    }
}

fn play(name: &str, anyone: bool, says: Says, deaf: bool) {
    let number = |name, or| std::env::var(name).map_or(or, |n| n.parse::<u64>().unwrap());
    let (from, seeds) = (number("MOVES_SEED", 0), number("MOVES_HISTORIES", 3));
    let mut wrong = Vec::new();
    for seed in from..from + seeds {
        let mut w = World::new(name, seed, anyone, says, deaf);
        'one: for step in 0..80 {
            if w.rng.below(7) == 0 {
                w.moves();
            } else {
                w.act();
            }
            w.follows();
            let is: BTreeSet<String> = (0..PEOPLE.len())
                .filter(|n| w.is_in(w.host, *n))
                .map(|n| PEOPLE[n].to_owned())
                .collect();
            let mut knows = w.knows.clone();
            knows.remove(ALICE);
            let odd =
                |n: usize| !w.people[n].open && knows.contains(PEOPLE[n]) != is.contains(PEOPLE[n]);
            if (0..PEOPLE.len()).any(odd) {
                let last = w.log.len().saturating_sub(45);
                wrong.push(format!(
                    "seed {seed} step {step}: a reader has {knows:?} for {is:?}\n{}",
                    w.log[last..].join("\n")
                ));
                break 'one;
            }
            for (n, lives) in LIVES.into_iter().enumerate() {
                let is = w.is_in(w.host, n);
                if w.people[n].open {
                    // What it is by now is what it is.
                    if is {
                        w.people[n].wrote = w.now;
                    } else {
                        w.people[n].out = w.now;
                    }
                    continue;
                }
                let ought = w.people[n].wrote > w.people[n].out;
                let unheard = ought && !is && lives == 3 && deaf;
                if is != ought && !unheard {
                    let last = w.log.len().saturating_sub(45);
                    wrong.push(format!(
                        "seed {seed} step {step}: {n} is in: {is}, ought: {ought}\n{}",
                        w.log[last..].join("\n")
                    ));
                    break 'one;
                }
            }
        }
        let late = w.wrong.first();
        wrong.extend(late.map(|log| format!("seed {seed}, word that came late:\n{log}")));
        for store in &w.stores {
            store
                .space_check(&mut |at, f| {
                    if matches!(f, Fault::Writer | Fault::SpaceRev) {
                        wrong.push(format!("seed {seed}: {at:?} {f}"));
                    }
                })
                .unwrap();
        }
    }
    let first = wrong.first().map_or("", String::as_str);
    assert!(wrong.is_empty(), "{} wrong, as in {first}", wrong.len());
}

#[test]
fn among_members_with_an_archive_that_says_who_was_taken_out() {
    play("mf", false, Says::Field, false);
}

#[test]
fn among_members_with_only_the_list_of_the_old_server() {
    play("ml", false, Says::List, false);
}

#[test]
fn among_members_with_both() {
    play("mb", false, Says::Both, false);
}

#[test]
fn among_anyone_with_an_archive_that_says_who_was_taken_out() {
    play("af", true, Says::Field, false);
}

#[test]
fn among_anyone_with_only_the_list_of_the_old_server() {
    play("al", true, Says::List, false);
}

#[test]
fn among_anyone_where_word_comes_late() {
    play("anyone-late", true, Says::Field, true);
}

#[test]
fn among_members_where_word_is_missed_now_and_then() {
    play("md", false, Says::Both, true);
}

#[test]
fn among_members_with_a_server_that_forgets_who_was_taken_out() {
    play("mg", false, Says::Forgets, false);
}

#[test]
fn among_anyone_with_a_server_that_forgets_who_was_taken_out() {
    play("ag", true, Says::Forgets, false);
}
