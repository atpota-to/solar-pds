//! The histories of `review32_chaos_world.rs` once more, with what the mends at
//! the doors and those of what others are told need of each other. One step in
//! four is a busy one (`History::is_busy`): nine strangers take every turn they
//! can have at the servers, with tokens and word of people nobody has heard of
//! and whose servers never answer, and the app that says who may read hangs, or
//! is not there. Meanwhile people write, one or many at once, are let in and
//! taken out, take credentials back, fill what is remembered of those, ask for
//! somebody else than before, move, and have their accounts turned off and on,
//! and servers stop and start. What is held is the same, and that a server that
//! only remembers a credential to be taken back goes by it until it stops.
//!
//! It is a copy of that file and not a part of it, so that seeds there go on
//! meaning what they meant. What is not held there is not held here, and the
//! same variables say what to run:
//!
//!     CHAOS_SEEDS=100..150 cargo test -p solarpds \
//!         --test review33_between_crowd histories -- --nocapture
//!
//! Seeds 1 to 6, 100 to 149 and, leaning on moves, credentials and policies, 300
//! to 317 were well. `a_long_life` of 60 rounds is not, here or there: after a
//! thousand steps somebody goes back to a server that has an old copy of a space
//! they have deleted or emptied since, for which see `review32_home_emptied.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::duplicate_mod
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
#[path = "../../server/tests/space_support/home.rs"]
mod home;
mod mover;
#[allow(dead_code)]
mod review32_chaos;
#[path = "../../server/tests/space_support/mod.rs"]
mod space_support;

use mover::Pds;
use review32_chaos::net::{Mood, Net};
use review32_chaos::reader::{Gate, Reader, authority, secs};
use review32_chaos::{
    APP, NOTE, NoAnswer, SERVERS, Stop, Template, World, be_a_server, host, now, outside, own_clock,
};
use serde_json::{Value, json};
use solarpds_store::space::Owed;
use solarpds_syntax::{SpaceRef, Tid};
use solarpds_testkit::Rng;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The process that is one of the servers.
#[test]
fn a_server() {
    be_a_server();
}

/// The histories, some fixed ones unless `CHAOS_SEEDS` names others.
#[test]
fn histories() {
    if outside("histories") {
        return;
    }
    let seeds = std::env::var("CHAOS_SEEDS").unwrap_or("1..2".into());
    let (from, to) = seeds.split_once("..").unwrap();
    let (from, to): (u64, u64) = (from.parse().unwrap(), to.parse().unwrap());
    let loud = std::env::var_os("CHAOS_LOUD").is_some();
    let steps = std::env::var("CHAOS_STEPS").map_or(40, |n| n.parse().unwrap());
    let template = Template::new();
    let mut failed = Vec::new();
    for seed in from..to {
        let began = std::time::Instant::now();
        let mut history = History::new(&template, seed, loud);
        let run = std::panic::AssertUnwindSafe(|| history.run(steps));
        if let Err(why) = std::panic::catch_unwind(run) {
            let why = why.downcast_ref::<String>().cloned();
            history.wrong.push(format!("the test itself: {why:?}"));
        }
        let took = began.elapsed().as_secs_f32();
        if history.wrong.is_empty() {
            println!("seed {seed}: well, {took:.1} s, {}", history.counts());
        } else {
            if loud {
                history.show_sent();
            }
            println!("seed {seed}: WRONG, {took:.1} s, {}", history.counts());
            for wrong in &history.wrong {
                println!("    seed {seed}: {}", history.world.short(wrong));
            }
            failed.push(seed);
            if std::env::var_os("CHAOS_KEEP").is_some() {
                let kept = std::env::temp_dir().join(format!("chaos-kept-{seed}"));
                let _ = std::fs::remove_dir_all(&kept);
                std::fs::create_dir_all(&kept).unwrap();
                for entry in std::fs::read_dir(&history.world.dir.0).unwrap() {
                    let entry = entry.unwrap();
                    if entry.file_type().unwrap().is_file() {
                        std::fs::copy(entry.path(), kept.join(entry.file_name())).unwrap();
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "these went wrong: {failed:?}");
}

/// One long history in which no server is stopped, and what each takes along
/// the way: threads and memory of its own once all is told, after each fifty
/// steps. `CHAOS_ROUNDS` is how many of those there are.
#[test]
fn a_long_life() {
    if outside("a_long_life") {
        return;
    }
    let rounds = std::env::var("CHAOS_ROUNDS").map_or(2, |n| n.parse().unwrap());
    let template = Template::new();
    let mut history = History::new(&template, 7, std::env::var_os("CHAOS_LOUD").is_some());
    history.steady = true;
    let mut taken = Vec::new();
    history.begin();
    for round in 0..rounds {
        history.steps(50);
        history.heal();
        for secs in [3, 61, 61, 125, 11 * MINUTE, HOUR + 60, 2 * HOUR] {
            history.wait(secs);
        }
        let now: Vec<_> = history
            .world
            .servers
            .iter()
            .map(|one| one.taken())
            .collect();
        for (n, now) in now.iter().enumerate() {
            println!(
                "after {} steps s{n} has {} threads {:?} and {} KiB",
                (round + 1) * 50,
                now.threads,
                now.names,
                now.anon_kib
            );
        }
        taken.push(now);
    }
    assert!(history.wrong.is_empty(), "{:?}", history.wrong);
    let (first, last) = (&taken[0], &taken[taken.len() - 1]);
    for (n, (first, last)) in first.iter().zip(last).enumerate() {
        assert!(last.threads <= first.threads + 1, "s{n} keeps threads");
        assert!(last.anon_kib < first.anon_kib + 3072, "s{n} keeps memory");
    }
}

/// Who may do what in a space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// Those on its list, and everybody else if they may read or write.
    Members { read: bool, write: bool },
    /// Whoever the app says.
    Managed,
    /// Its authority alone.
    Personal,
}

/// Who is on a space's list, and whether they may read and write.
type Members = BTreeMap<usize, (bool, bool)>;

/// A space.
struct Room {
    uri: String,
    key: String,
    authority: usize,
    rule: Rule,
    members: Members,
    /// Whether it is there.
    there: bool,
    /// Whether its host may have forgotten who wrote in it, since it was
    /// deleted, as its store was put back. A follower who was not there then
    /// is told of nobody who is not in it any more, by the reference too.
    forgot: bool,
}

/// What is known of one person in one space.
#[derive(Debug, Default, Clone)]
struct Standing {
    /// The step at which their repo last got a new revision, and which.
    wrote: Option<(usize, String)>,
    /// The last step after which they might have written, and might not.
    could: Option<usize>,
    could_not: Option<usize>,
    /// The last step at which they may have been taken out of the writers.
    struck: Option<usize>,
    /// When they last might have read, by the right time.
    read: Option<u64>,
    /// Everything their repo has been: its revisions with what was in it.
    states: Vec<(String, BTreeMap<String, String>)>,
    /// The same from before a store was put back that had nothing of it yet.
    before: Vec<(String, BTreeMap<String, String>)>,
}

/// Somebody who is halfway to another server.
struct Moving {
    who: usize,
    to: usize,
    /// The server they leave, as the program sees it.
    door: Pds,
}

/// A copy of a server's store, and how things stood when it was taken.
struct Copied {
    n: usize,
    /// The rule, the members and whether it is there of each room.
    rooms: Vec<(Rule, Members, bool)>,
    active: Vec<bool>,
    /// How many moves and wrong clocks there had been.
    before: [usize; 2],
}

/// One history.
struct History<'t> {
    rng: Rng,
    world: World,
    rooms: Vec<Room>,
    standing: BTreeMap<(usize, usize), Standing>,
    readers: Vec<Reader>,
    /// The number of the step.
    step: usize,
    moving: Option<Moving>,
    copied: Option<Copied>,
    /// Whether no server is stopped and every clock is right.
    steady: bool,
    /// Credentials that a server was told are taken back, by server.
    revoked: Vec<(usize, usize, String)>,
    /// The same of those that server only remembers, as nobody there had written
    /// in the space, with who took them back.
    ahead: Vec<(usize, usize, String, usize)>,
    /// How far off a clock has been, in seconds.
    most_off: u64,
    did: BTreeMap<&'static str, usize>,
    wrong: Vec<String>,
    _template: &'t Template,
}

/// A minute.
const MINUTE: u64 = 60;
/// An hour.
const HOUR: u64 = 60 * MINUTE;

impl<'t> History<'t> {
    fn new(template: &'t Template, seed: u64, loud: bool) -> History<'t> {
        let world = World::new(template, own_clock(), seed, loud);
        let readers = (0..SERVERS)
            .map(|n| {
                let people = world.people.iter().filter(|one| one.home == n);
                Reader::new(n, people.map(|one| one.n).collect())
            })
            .collect();
        History {
            rng: Rng::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5bd1_e995),
            world,
            rooms: Vec::new(),
            standing: BTreeMap::new(),
            readers,
            step: 0,
            moving: None,
            copied: None,
            steady: false,
            revoked: Vec::new(),
            ahead: Vec::new(),
            most_off: 0,
            did: BTreeMap::new(),
            wrong: Vec::new(),
            _template: template,
        }
    }

    fn say(&self, what: impl std::fmt::Display) {
        self.world.say(format!("#{} {what}", self.step));
    }

    fn wrong(&mut self, what: impl std::fmt::Display) {
        self.say(format!("WRONG {what}"));
        if self.wrong.len() < 20 {
            self.wrong.push(what.to_string());
        }
    }

    /// Prints everything the servers had to say to others.
    fn show_sent(&self) {
        for one in &self.world.net.state().sent {
            let body = if one.body.is_null() {
                String::new()
            } else {
                one.body.to_string()
            };
            let at = one.at as i64 - now() as i64 + self.world.clock.day / 1000;
            let line = format!(
                "sent {at:>7} s{} {} {} {body} -> {:?} {}",
                one.by, one.method, one.url, one.status, one.error
            );
            println!("{}", self.world.short(&line));
        }
    }

    fn counts(&self) -> String {
        let all = self.did.iter().map(|(what, n)| format!("{what} {n}"));
        all.collect::<Vec<_>>().join(", ")
    }

    fn name(&self, who: usize) -> &str {
        &self.world.people[who].name
    }

    // ── What is right ──

    fn may_read(&self, room: usize, who: usize) -> bool {
        let room = &self.rooms[room];
        if !room.there || !self.world.people[room.authority].active {
            return false;
        }
        room.authority == who
            || match room.rule {
                Rule::Members { read, .. } => {
                    read || room.members.get(&who).is_some_and(|(read, _)| *read)
                }
                Rule::Managed => self.app_says(&room.uri, who).0,
                Rule::Personal => false,
            }
    }

    fn may_write(&self, room: usize, who: usize) -> bool {
        let room = &self.rooms[room];
        if !room.there {
            return false;
        }
        room.authority == who
            || match room.rule {
                Rule::Members { write, .. } => {
                    room.members.get(&who).map_or(write, |(_, write)| *write)
                }
                Rule::Managed => self.app_says(&room.uri, who).1,
                Rule::Personal => false,
            }
    }

    fn app_says(&self, room: &str, who: usize) -> (bool, bool) {
        let key = (room.to_owned(), self.world.people[who].did.clone());
        let state = self.world.net.state();
        state.says.get(&key).copied().unwrap_or_default()
    }

    /// Whether anybody may read a room without saying who they are.
    fn open_to_all(&self, room: usize) -> bool {
        let there = self.world.people[self.rooms[room].authority].active;
        there
            && self.rooms[room].there
            && matches!(self.rooms[room].rule, Rule::Members { read: true, .. })
    }

    /// Whether a reader may read a room for one of their people.
    fn lets_in(&self, room: usize, reader: usize) -> bool {
        self.open_to_all(room)
            || self.readers[reader]
                .people
                .iter()
                .any(|who| self.world.people[*who].active && self.may_read(room, *who))
    }

    /// Looks at everything there is after a step.
    fn look(&mut self) {
        let stores: Vec<_> = (0..SERVERS).map(|n| self.world.store(n)).collect();
        for room in 0..self.rooms.len() {
            let uri = self.rooms[room].uri.clone();
            for who in 0..self.world.people.len() {
                let (did, home) = (&self.world.people[who].did, self.world.people[who].home);
                let store = &stores[home];
                let account = store.account(did).unwrap().unwrap();
                let head = store
                    .space_head(&account, SpaceRef::new(&uri).unwrap())
                    .unwrap();
                let could = self.may_write(room, who);
                let reads = self.may_read(room, who);
                let step = self.step;
                let standing = self.standing.entry((room, who)).or_default();
                if could {
                    standing.could = Some(step);
                } else {
                    standing.could_not = Some(step);
                }
                if reads {
                    standing.read = Some(now());
                }
                let Some(head) = head else {
                    // What its authority wrote goes with a space.
                    if self.rooms[room].authority == who {
                        standing.wrote = None;
                        standing.states.clear();
                    } else if !standing.states.is_empty() {
                        let what = format!("{did} has nothing in {uri} any more");
                        standing.states.clear();
                        self.wrong.push(what);
                    }
                    continue;
                };
                let rev = head.rev.to_string();
                if standing.states.last().is_some_and(|(at, _)| *at == rev) {
                    continue;
                }
                let mut records = BTreeMap::new();
                store
                    .space_records(&head, None, None, true, false, &mut |path, cid, _| {
                        records.insert(path.to_owned(), cid.to_string());
                        true
                    })
                    .unwrap();
                if standing.states.last().is_some_and(|(at, _)| *at > rev) {
                    let before = standing.states.last().unwrap().0.clone();
                    let what = format!("{did} went back in {uri} from {before} to {rev}");
                    self.wrong.push(what);
                    continue;
                }
                standing.wrote = Some((step, rev.clone()));
                standing.states.push((rev, records));
            }
        }
    }

    /// Notes that somebody may have been taken out of a room's writers.
    fn strike(&mut self, room: usize, who: Option<usize>) {
        for ((of, one), standing) in &mut self.standing {
            if *of == room && who.is_none_or(|who| who == *one) {
                standing.struck = Some(self.step);
            }
        }
    }

    // ── What happens ──

    fn run(&mut self, steps: usize) {
        self.begin();
        self.steps(steps);
        self.settle();
    }

    /// Has everybody sign in and make their spaces.
    fn begin(&mut self) {
        for who in 0..self.world.people.len() {
            self.world.sign_in(who).unwrap();
        }
        // One of each kind, whoever's they are.
        let one = |read, write| Rule::Members { read, write };
        let kinds = [
            one(false, false),
            Rule::Managed,
            one(true, false),
            one(true, true),
        ];
        for (n, rule) in kinds.into_iter().enumerate() {
            let authority = self.rng.index(self.world.people.len());
            self.make_room(n, authority, rule);
        }
        if self.rng.chance(1, 3) {
            let authority = self.rng.index(self.world.people.len());
            self.make_room(4, authority, Rule::Personal);
        }
    }

    /// So many things at random.
    fn steps(&mut self, steps: usize) {
        for _ in 0..steps {
            self.next_step();
            self.a_step();
            // Now and then the next thing happens while the servers still talk
            // of the last one.
            if !self.rng.chance(1, 3) {
                self.world.quiet();
            }
            self.look();
            self.check_revoked();
        }
    }

    /// Goes on to the next step.
    fn next_step(&mut self) {
        self.step += 1;
        self.world
            .pass(Duration::from_millis(1 + self.rng.below(900)));
    }

    fn count(&mut self, what: &'static str) {
        *self.did.entry(what).or_default() += 1;
    }

    /// The policy of a rule.
    fn policy(&mut self, rule: Rule) -> Value {
        match rule {
            Rule::Members { read, write } => json!({
                "$type": "com.atproto.memberspace.policy",
                "publicRead": read, "publicWrite": write,
                "publishPolicy": self.rng.chance(1, 4),
                "publishMembers": self.rng.chance(1, 4),
            }),
            Rule::Managed => json!({
                "$type": "com.atproto.managedspace.policy", "managingApp": APP,
            }),
            Rule::Personal => json!({"$type": "com.atproto.personalspace.policy"}),
        }
    }

    fn make_room(&mut self, n: usize, authority: usize, rule: Rule) {
        let key = format!("r{n}");
        let policy = self.policy(rule);
        let input = json!({"spaceType": "com.example.room", "skey": key, "policy": policy});
        let made = self
            .world
            .post(authority, "space.createSpace", &input)
            .unwrap();
        assert_eq!(made.status, 200, "{}", made.text());
        let uri = made.json()["space"].as_str().unwrap().to_owned();
        self.say(format!("{} makes {uri}: {policy}", self.name(authority)));
        self.rooms.push(Room {
            uri,
            key,
            authority,
            rule,
            members: BTreeMap::new(),
            there: true,
            forgot: false,
        });
        let room = self.rooms.len() - 1;
        for who in 0..self.world.people.len() {
            if self.rng.chance(1, 2) {
                let may = (self.rng.chance(4, 5), self.rng.chance(4, 5));
                self.let_in(room, who, Some(may));
            }
        }
        self.look();
    }

    /// Lets somebody into a room, or puts them out, by whatever its rule goes
    /// by.
    fn let_in(&mut self, room: usize, who: usize, may: Option<(bool, bool)>) {
        let (uri, authority) = (self.rooms[room].uri.clone(), self.rooms[room].authority);
        let did = self.world.people[who].did.clone();
        match self.rooms[room].rule {
            Rule::Personal => {}
            Rule::Managed => {
                self.say(format!(
                    "the app says {may:?} of {} in {uri}",
                    self.name(who)
                ));
                let mut state = self.world.net.state();
                state.says.insert((uri, did), may.unwrap_or_default());
            }
            Rule::Members { .. } => {
                let (method, input) = match may {
                    Some((read, write)) => (
                        "memberspace.putMembers",
                        json!({"space": uri, "members": [{"did": did, "read": read, "write": write}]}),
                    ),
                    None => (
                        "memberspace.removeMembers",
                        json!({"space": uri, "dids": [did]}),
                    ),
                };
                if self.does(authority, method, &input) {
                    let members = &mut self.rooms[room].members;
                    let was = match may {
                        Some(may) => members.insert(who, may),
                        None => members.remove(&who),
                    };
                    if may.is_none() && was.is_some() || may.is_some_and(|(_, write)| !write) {
                        self.strike(room, Some(who));
                    }
                }
            }
        }
    }

    /// Has somebody do something, and says whether it was done. That it was
    /// not has to have a reason.
    fn does(&mut self, who: usize, method: &str, input: &Value) -> bool {
        let said = self.world.post(who, method, input);
        let short = format!("{} {method} {input}", self.name(who));
        match said {
            Err(NoAnswer(why)) => {
                self.say(format!("{short}: {why}"));
                false
            }
            Ok(reply) if reply.status == 200 => {
                self.say(format!("{short}: done"));
                true
            }
            Ok(reply) => {
                let what = format!("{short}: {} {}", reply.status, reply.text());
                self.say(&what);
                let error = reply.error().1;
                let reason = match error.as_str() {
                    "AccountDeactivated" | "RepoDeactivated" => !self.world.people[who].active,
                    "invalid_token" | "InvalidToken" => true,
                    // Nobody writes in a space of their own that they deleted,
                    // and what others wrote stays theirs.
                    "SpaceNotFound" => self.rooms.iter().any(|room| {
                        input["space"] == *room.uri && room.authority == who && !room.there
                    }),
                    _ => false,
                };
                if !reason {
                    self.wrong(what);
                }
                false
            }
        }
    }

    /// Somebody at random.
    fn anybody(&mut self) -> usize {
        self.rng.index(self.world.people.len())
    }

    /// One thing at random.
    fn a_step(&mut self) {
        let mut what = self.rng.below(100);
        // `CHAOS_LEAN=88` has every fourth step be a move, and so on.
        if let Ok(lean) = std::env::var("CHAOS_LEAN")
            && self.rng.chance(1, 4)
        {
            what = lean.parse().unwrap();
        }
        if self.rng.chance(1, 4) {
            self.is_busy();
            return;
        }
        match what {
            0..33 => self.writes(),
            33..40 => self.all_at_once(),
            40..50 => {
                self.count("let in or out");
                let (room, who) = (self.rng.index(self.rooms.len()), self.anybody());
                let may = match self.rng.below(5) {
                    0 | 1 => None,
                    2 => Some((true, false)),
                    3 => Some((false, true)),
                    _ => Some((true, true)),
                };
                self.let_in(room, who, may);
            }
            50..55 => self.changes_policy(),
            55..58 => {
                self.count("struck");
                let (room, who) = (self.rng.index(self.rooms.len()), self.anybody());
                let (uri, authority) = (self.rooms[room].uri.clone(), self.rooms[room].authority);
                let input = json!({"space": uri, "repo": self.world.people[who].did});
                if self.rooms[room].there && self.does(authority, "space.removeWriter", &input) {
                    self.strike(room, Some(who));
                }
            }
            58..61 => self.ends_or_begins(),
            61..64 => self.takes_back(),
            64..67 => {
                self.count("signed out");
                let who = self.anybody();
                self.say(format!("{} is signed out", self.name(who)));
                self.world.sign_out(who);
            }
            67..74 | 82..85 | 99 if self.steady => self.writes(),
            67..74 => self.starts_or_stops(),
            74..82 => self.goes_wrong(),
            82..85 => {
                self.count("clock");
                let n = self.rng.index(SERVERS);
                let off: i64 = match self.world.off(n) {
                    0 => [3600, -3600, 400, -400][self.rng.index(4)],
                    _ => 0,
                };
                self.say(format!("the clock of s{n} is {off} s ahead"));
                self.most_off = self.most_off.max(off.unsigned_abs());
                self.world.set_clock(n, off);
            }
            85..88 => self.switches_account(),
            88..91 => self.moves(),
            97.. if !self.steady => self.copies_or_puts_back(),
            _ => {
                self.count("time");
                let some = [
                    3,
                    3,
                    30,
                    61,
                    61,
                    130,
                    700,
                    700,
                    HOUR + 5,
                    26 * HOUR,
                    96 * HOUR,
                ];
                let secs = some[self.rng.index(some.len())];
                self.say(format!("{secs} s go by"));
                self.world.pass(Duration::from_secs(secs));
            }
        }
        // Now and then one of the readers looks at what it was told.
        if self.rng.chance(2, 5) {
            self.world.quiet();
            if self.rng.chance(1, 2) {
                self.world.pass(Duration::from_secs(3));
                self.world.quiet();
            }
            let (n, ask) = (self.rng.index(SERVERS), self.rng.chance(1, 2));
            self.reads(n, ask);
        }
        for who in 0..self.world.people.len() {
            // Whoever is signed out signs in again after a while.
            if !self.world.is_in(who) && self.rng.chance(1, 4) {
                self.signs_in(who);
            }
        }
    }

    fn signs_in(&mut self, who: usize) {
        let home = self.world.people[who].home;
        if self.world.servers[home].runs() && self.world.people[who].active {
            let done = self.world.sign_in(who);
            self.say(format!("{} signs in: {done:?}", self.name(who)));
        }
    }

    /// Has a reader look at what there is.
    fn reads(&mut self, n: usize, ask: bool) {
        let rooms: Vec<String> = self.rooms.iter().map(|room| room.uri.clone()).collect();
        self.readers[n].sync(&mut self.world, &rooms, ask);
        self.check_got(n);
    }

    /// Holds that nobody was given what they may not have.
    fn check_got(&mut self, n: usize) {
        let got = std::mem::take(&mut self.readers[n].got);
        let wrong = std::mem::take(&mut self.readers[n].wrong);
        for what in wrong {
            self.wrong(format!("reader{n}: {what}"));
        }
        for one in got {
            let room = self
                .rooms
                .iter()
                .position(|room| room.uri == one.space)
                .unwrap();
            let of = one.of.as_deref().map(|did| {
                let mut all = self.world.people.iter();
                all.position(|one| one.did == did).unwrap()
            });
            if let Some(of) = of
                && !self.world.people[of].active
            {
                self.wrong(format!(
                    "reader{n} was given {}'s, who is not active: {one:?}",
                    self.name(of)
                ));
            }
            if self.lets_in(room, n) {
                continue;
            }
            let last = self.readers[n].people.iter();
            let last = last
                .filter_map(|who| self.standing.get(&(room, *who))?.read)
                .max();
            let until = last.unwrap_or(0) + 10 * MINUTE + 65 + self.most_off;
            if one.at > until {
                self.wrong(format!(
                    "reader{n} was given this and may not read: {one:?}, until {until}"
                ));
            }
        }
    }

    /// Holds that a server that was told of a credential's end goes by it.
    fn check_revoked(&mut self) {
        // What is only remembered is forgotten when the server stops.
        let servers = &self.world.servers;
        self.ahead
            .retain(|(n, .., starts)| servers[*n].runs() && servers[*n].starts == *starts);
        let ahead = self.ahead.iter();
        let ahead = ahead.map(|(n, whose, one, _)| (*n, *whose, one.clone()));
        let all: Vec<_> = self.revoked.iter().cloned().chain(ahead).collect();
        for (n, whose, credential) in all {
            let claims = space_support::oauth::claims(&credential);
            if claims["exp"].as_u64().unwrap() <= now() {
                self.revoked.retain(|(_, _, one)| *one != credential);
                self.ahead.retain(|(_, _, one, _)| *one != credential);
                continue;
            }
            let space = claims["sub"].as_str().unwrap().to_owned();
            // Somebody whose repo it would be given, were it any good.
            let store = self.world.store(n);
            let here = self.world.people.iter().find(|one| {
                let account = store.account(&one.did).unwrap();
                let account = account.filter(|_| one.home == n && one.active);
                account.is_some_and(|account| {
                    let space = SpaceRef::new(&space).unwrap();
                    store.space_head(&account, space).unwrap().is_some()
                })
            });
            let Some(did) = here.map(|one| one.did.clone()) else {
                continue;
            };
            self.count("held to be no good");
            let keys = &mut self.readers[whose].keys;
            keys.credential = credential.clone();
            let headers = keys.headers(&did);
            let form = space_support::oauth::form(&[("space", &space), ("repo", &did)]);
            let path = format!("/xrpc/com.atproto.space.getLatestCommit?{form}");
            let said = self
                .world
                .net
                .ask_server(n, 60, "GET", &path, &headers, b"");
            if let Ok(reply) = &said {
                self.say(format!("  it says {} {}", reply.status, reply.text()));
            }
            // One that is any good is asked for more: this lacks a MAC.
            if let Ok(reply) = said
                && ![401, 503].contains(&reply.status)
            {
                self.wrong(format!(
                    "s{n} goes by a credential that was taken back: {claims}"
                ));
            }
        }
    }

    fn writes(&mut self) {
        self.count("write");
        let (room, who) = (self.rng.index(self.rooms.len()), self.anybody());
        self.write(room, who);
    }

    /// Somebody writes in a room, whether they may or not: their own server
    /// takes it, and whether it counts is for the space's host to say.
    fn write(&mut self, room: usize, who: usize) -> bool {
        match self.a_write(room, who) {
            Some((method, input)) => self.does(who, method, &input),
            None => false,
        }
    }

    /// Something for somebody to write, unless nobody takes it from them.
    fn a_write(&mut self, room: usize, who: usize) -> Option<(&'static str, Value)> {
        let uri = self.rooms[room].uri.clone();
        let did = self.world.people[who].did.clone();
        let standing = self.standing.get(&(room, who));
        let there: Vec<String> = standing
            .and_then(|standing| standing.states.last())
            .map(|(_, records)| {
                let names = records
                    .keys()
                    .filter_map(|path| path.strip_prefix(&format!("{NOTE}/")));
                names.map(str::to_owned).collect()
            })
            .unwrap_or_default();
        if self.rooms[room].rule == Rule::Personal && self.rooms[room].authority != who {
            return None;
        }
        let key = format!("n{}", self.rng.below(6));
        let note = |text: String| json!({"$type": NOTE, "text": text});
        let text = format!("{} {}", self.step, self.rng.below(1000));
        let mut input = json!({"space": uri, "repo": did});
        let mut put = |more: Value| space_support::put_over(&mut input, more);
        let method = match self.rng.below(12) {
            0 | 1 if !there.is_empty() => {
                let rkey = &there[self.rng.index(there.len())];
                put(json!({"collection": NOTE, "rkey": rkey}));
                "space.deleteRecord"
            }
            2 if self.rng.chance(1, 3) && !there.is_empty() => "space.clearRecords",
            3 | 4 => {
                let mut writes = Vec::new();
                for (i, rkey) in there.iter().take(3).enumerate() {
                    let kind = format!(
                        "com.atproto.space.applyWrites#{}",
                        ["delete", "update", "delete"][i]
                    );
                    let mut one = json!({"$type": kind, "collection": NOTE, "rkey": rkey});
                    if i == 1 {
                        one["value"] = note(text.clone());
                    }
                    writes.push(one);
                }
                for i in 0..self.rng.below(4) {
                    writes.push(json!({
                        "$type": "com.atproto.space.applyWrites#create",
                        "collection": NOTE, "rkey": format!("b{}-{i}", self.step), "value": note(text.clone()),
                    }));
                }
                put(json!({"writes": writes}));
                "space.applyWrites"
            }
            _ => {
                put(json!({"collection": NOTE, "rkey": key, "record": note(text)}));
                "space.putRecord"
            }
        };
        Some((method, input))
    }

    /// Everybody writes in a room at the same time, while its authority puts
    /// people in and out, or while a server is killed.
    fn all_at_once(&mut self) {
        self.count("all at once");
        let room = self.rng.index(self.rooms.len());
        let authority = self.rooms[room].authority;
        let mut asks = Vec::new();
        for who in 0..self.world.people.len() {
            if who == authority || !self.rng.chance(3, 4) {
                continue;
            }
            let writes: Vec<_> = (0..1 + self.rng.below(3))
                .filter_map(|_| self.a_write(room, who))
                .collect();
            asks.extend(
                writes
                    .into_iter()
                    .map(|(method, input)| (who, method, input)),
            );
        }
        let mut kill = None;
        if !self.steady && self.rng.chance(1, 2) {
            let n = self.rng.index(SERVERS);
            if self.world.servers[n].runs() {
                kill = Some((n, self.rng.below(60_000)));
            }
        } else if matches!(self.rooms[room].rule, Rule::Members { .. }) && self.rooms[room].there {
            for _ in 0..3 {
                let who = self.anybody();
                let (read, write) = (self.rng.chance(1, 2), self.rng.chance(1, 2));
                let did = self.world.people[who].did.clone();
                let listed = json!([{"did": did, "read": read, "write": write}]);
                let input = json!({"space": self.rooms[room].uri, "members": listed});
                asks.push((authority, "memberspace.putMembers", input));
            }
        }
        self.say(format!(
            "{} writes at once in {}, {kill:?}",
            asks.len(),
            self.rooms[room].uri
        ));
        let said = self.world.post_at_once(&asks, kill);
        for ((who, method, input), said) in asks.iter().zip(said) {
            let short = format!("{} {method} {input}", self.name(*who));
            match said {
                Ok(reply) if reply.status == 200 => {
                    self.say(format!("  {short}: done"));
                    if *method == "memberspace.putMembers" {
                        self.is_put_in(room, &input["members"][0]);
                    }
                }
                Ok(reply) => {
                    let what = format!("{short}: {} {}", reply.status, reply.text());
                    self.say(format!("  {what}"));
                    // Two that write the same may be in each other's way, and
                    // whoever's token has run out is told so.
                    let error = reply.error().1;
                    let known = [
                        "invalid_token",
                        "AccountDeactivated",
                        "RecordAlreadyExists",
                        "RecordNotFound",
                    ];
                    if !known.contains(&error.as_str()) {
                        self.wrong(what);
                    }
                }
                Err(NoAnswer(why)) => self.say(format!("  {short}: {why}")),
            }
        }
    }

    /// Keeps that somebody is on a list, who may have written just before or
    /// just after.
    fn is_put_in(&mut self, room: usize, listed: &Value) {
        let people = &self.world.people;
        let who = people
            .iter()
            .position(|one| listed["did"] == *one.did)
            .unwrap();
        let could = self.may_write(room, who);
        let may = [&listed["read"], &listed["write"]].map(|may| may.as_bool().unwrap());
        self.rooms[room].members.insert(who, (may[0], may[1]));
        let step = self.step;
        let standing = self.standing.entry((room, who)).or_default();
        if could {
            standing.could = Some(step);
        } else {
            standing.could_not = Some(step);
        }
        if !may[1] {
            self.strike(room, Some(who));
        }
    }

    fn changes_policy(&mut self) {
        self.count("policy");
        let room = self.rng.index(self.rooms.len());
        let authority = self.rooms[room].authority;
        let rule = match self.rng.below(12) {
            0 | 1 => Rule::Managed,
            2 => Rule::Personal,
            _ => Rule::Members {
                read: self.rng.chance(1, 3),
                write: self.rng.chance(1, 3),
            },
        };
        let input = json!({"space": self.rooms[room].uri, "policy": self.policy(rule)});
        if self.rooms[room].there && self.does(authority, "space.updateSpace", &input) {
            let listed = |rule| matches!(rule, Rule::Members { .. });
            if listed(self.rooms[room].rule) && !listed(rule) {
                self.rooms[room].members.clear();
            }
            self.rooms[room].rule = rule;
        }
    }

    fn ends_or_begins(&mut self) {
        self.count("space ends");
        let room = self.rng.index(self.rooms.len());
        let (authority, there) = (self.rooms[room].authority, self.rooms[room].there);
        if there {
            let input = json!({"space": self.rooms[room].uri});
            if self.does(authority, "space.deleteSpace", &input) {
                self.rooms[room].there = false;
                self.rooms[room].forgot = true;
                self.rooms[room].members.clear();
                self.strike(room, None);
            }
        } else {
            let rule = Rule::Members {
                read: self.rng.chance(1, 3),
                write: self.rng.chance(1, 2),
            };
            let policy = self.policy(rule);
            let input = json!({
                "spaceType": "com.example.room", "skey": self.rooms[room].key, "policy": policy,
            });
            if self.does(authority, "space.createSpace", &input) {
                self.rooms[room].there = true;
                self.rooms[room].rule = rule;
                self.strike(room, None);
            }
        }
    }

    /// The authority of a space takes a reader's credential back, and tells
    /// every server, whether anybody writes there from it or not.
    fn takes_back(&mut self) {
        self.count("taken back");
        let reader = self.rng.index(SERVERS);
        let room = self.rng.index(self.rooms.len());
        let uri = self.rooms[room].uri.clone();
        let copy = self.readers[reader].copies.get(&uri);
        let Some((credential, _)) = copy.and_then(|copy| copy.credential.clone()) else {
            return;
        };
        let jti = space_support::oauth::claims(&credential)["jti"].clone();
        let of = self.rooms[room].authority;
        for n in 0..SERVERS {
            let writes = self.world.people.iter().any(|one| {
                let standing = self.standing.get(&(room, one.n));
                one.home == n && standing.is_some_and(|standing| standing.wrote.is_some())
            });
            let said = self.says_taken_back(of, n, &uri, std::slice::from_ref(&jti));
            self.say(format!(
                "s{n} is told that reader{reader}'s for {uri} is no good: {said:?}"
            ));
            match said {
                Ok((200, _)) if writes => self.revoked.push((n, reader, credential.clone())),
                Ok((200, _)) => {
                    let starts = self.world.servers[n].starts;
                    self.ahead.push((n, reader, credential.clone(), starts));
                }
                Ok((429, _)) if !writes => self.count("too many taken back"),
                Ok((status, _)) if self.world.off(n) == 0 && status != 503 => {
                    self.wrong(format!("s{n} did not take a credential back: {said:?}"));
                }
                _ => {}
            }
        }
    }

    /// Somebody tells a server that credentials for a space of theirs are no
    /// good any more.
    fn says_taken_back(
        &self,
        of: usize,
        n: usize,
        space: &str,
        ids: &[Value],
    ) -> Result<(u16, String), NoAnswer> {
        let lxm = "com.atproto.space.notifyCredentialsRevoked";
        let to = self.world.people.iter().find(|one| one.home == n);
        let to = to.map_or("did:web:nobody.test", |one| &one.did);
        let sender = &self.world.people[of].person;
        let mut headers = sender.service_token(to, lxm, json!({}));
        headers += "Content-Type: application/json\r\n";
        let body = json!({"space": space, "credentials": ids}).to_string();
        let path = format!("/xrpc/{lxm}");
        let net = &self.world.net;
        let said = net.ask_server(n, 70, "POST", &path, &headers, body.as_bytes())?;
        Ok((said.status, said.text()))
    }

    /// Somebody takes back so many credentials for a space of theirs that never
    /// was that a server has no room for more of theirs.
    fn fills_what_is_taken_back(&mut self) {
        self.count("fills");
        let (who, n) = (self.anybody(), self.rng.index(SERVERS));
        let space = format!(
            "at:space/{}/com.example.room/never",
            self.world.people[who].did
        );
        for _ in 0..2 {
            let ids: Vec<Value> = (0..100)
                .map(|_| json!(format!("none-{}", self.rng.below(u64::MAX))))
                .collect();
            let said = self.says_taken_back(who, n, &space, &ids);
            self.say(format!("{} fills s{n}: {said:?}", self.name(who)));
        }
    }

    /// One of the readers asks for one of their people, or for nobody,
    /// whichever it was for before: so whoever answers for their being told is
    /// another now and then.
    fn asks_as_another(&mut self) {
        self.count("asks as another");
        let (n, room) = (self.rng.index(SERVERS), self.rng.index(self.rooms.len()));
        let mut all: Vec<_> = self.readers[n].people.iter().copied().map(Some).collect();
        all.push(None);
        let who = all[self.rng.index(all.len())];
        let uri = self.rooms[room].uri.clone();
        let gate = self.readers[n].ask_as(&mut self.world, &uri, who);
        let name = who.map_or("nobody", |who| self.name(who));
        self.say(format!("reader{n} asks for {name} in {uri}: {gate:?}"));
        self.check_got(n);
    }

    /// The account that keeps a space which the app manages is off, people
    /// write there, and it is on again.
    fn is_off_for_a_while(&mut self) {
        let managed = self.rooms.iter().enumerate();
        let managed: Vec<_> = managed
            .filter(|(_, room)| room.rule == Rule::Managed && room.there)
            .map(|(n, room)| (n, room.authority))
            .collect();
        if managed.is_empty() {
            return;
        }
        let (room, who) = managed[self.rng.index(managed.len())];
        let is_moving = |moving: &Moving| moving.who == who;
        if self.moving.as_ref().is_some_and(is_moving)
            || self.world.servers[self.world.people[who].home].asleep
        {
            return;
        }
        self.count("off for a while");
        if self.world.people[who].active {
            self.switch(who, false);
            self.look();
        }
        for _ in 0..1 + self.rng.below(3) {
            self.next_step();
            let writer = self.anybody();
            self.write(room, writer);
            self.look();
        }
        if self.rng.chance(1, 2) {
            self.world.pass(Duration::from_secs(61));
        }
        self.next_step();
        self.switch(who, true);
        self.look();
    }

    /// Strangers take every turn they can have at the servers, and the app
    /// hangs, or not. While they do, several things happen one after the
    /// other, and nobody waits until the last is over.
    fn is_busy(&mut self) {
        self.count("busy");
        let before = {
            let mut state = self.world.net.state();
            state.ears = Mood::Down;
            let moods = [Mood::Hangs, Mood::Hangs, Mood::Down, Mood::Well];
            std::mem::replace(&mut state.app, moods[self.rng.index(4)])
        };
        self.say(format!(
            "strangers come, and the app: {:?}",
            self.world.net.state().app
        ));
        let over = Arc::new(AtomicBool::new(false));
        let spaces: Vec<String> = self.rooms.iter().map(|room| room.uri.clone()).collect();
        let hands: Vec<_> = (0..9)
            .map(|hand| {
                let (net, over, spaces) = (self.world.net.clone(), over.clone(), spaces.clone());
                let seed = self.rng.below(u64::MAX);
                std::thread::spawn(move || a_stranger(&net, &over, &spaces, hand, seed))
            })
            .collect();
        for _ in 0..2 + self.rng.below(5) {
            self.next_step();
            match self.rng.below(16) {
                0..4 => self.writes(),
                4 | 5 => self.all_at_once(),
                6 => {
                    let (room, who) = (self.rng.index(self.rooms.len()), self.anybody());
                    self.let_in(room, who, None);
                }
                7 => {
                    let (room, who) = (self.rng.index(self.rooms.len()), self.anybody());
                    self.let_in(room, who, Some((true, true)));
                }
                8 => self.takes_back(),
                9 => self.fills_what_is_taken_back(),
                10 | 11 => self.asks_as_another(),
                12 => self.is_off_for_a_while(),
                13 => self.moves(),
                14 if !self.steady => self.starts_or_stops(),
                _ => {
                    let secs = [3, 61, 125][self.rng.index(3)];
                    self.world.pass(Duration::from_secs(secs));
                }
            }
            self.look();
            self.check_revoked();
            if self.rng.chance(1, 4) {
                let n = self.rng.index(SERVERS);
                self.reads(n, true);
            }
        }
        over.store(true, Ordering::SeqCst);
        let mut told: BTreeMap<u16, usize> = BTreeMap::new();
        for hand in hands {
            for (status, n) in hand.join().unwrap() {
                *told.entry(status).or_default() += n;
            }
        }
        self.say(format!("the strangers were told {told:?}"));
        self.world.net.state().app = before;
        self.say("the strangers are gone");
        self.world.quiet();
    }

    fn starts_or_stops(&mut self) {
        let n = self.rng.index(SERVERS);
        if self.world.servers[n].runs() {
            let how = [Stop::Killed, Stop::Asleep][self.rng.index(2)];
            self.count(if how == Stop::Killed { "kill" } else { "sleep" });
            self.say(format!("s{n} stops: {how:?}"));
            self.world.stop(n, how);
            if self.rng.chance(1, 2) {
                return;
            }
            self.world
                .pass(Duration::from_secs(1 + self.rng.below(100)));
        }
        self.begins(n);
    }

    /// Starts a server that does not run, and gives it the two seconds in
    /// which it takes no tokens.
    /// Takes a copy of a store, or puts back the one there is.
    fn copies_or_puts_back(&mut self) {
        let done = |did: &BTreeMap<&'static str, usize>, what| did.get(what).copied().unwrap_or(0);
        let before = [done(&self.did, "move"), done(&self.did, "clock")];
        let Some(copied) = self.copied.take() else {
            let n = self.rng.index(SERVERS);
            if !self.world.servers[n].runs() || self.world.off(n) != 0 {
                return;
            }
            self.say(format!("s{n}'s store is copied"));
            self.world.copy_store(n);
            self.world.pass(Duration::from_secs(2));
            let rooms = self.rooms.iter();
            self.copied = Some(Copied {
                n,
                rooms: rooms
                    .map(|room| (room.rule, room.members.clone(), room.there))
                    .collect(),
                active: self.world.people.iter().map(|one| one.active).collect(),
                before,
            });
            return;
        };
        // With people elsewhere by now, or revisions of an hour that has not
        // come, there is more to put right than those commands do.
        if copied.before != before || self.moving.is_some() {
            return;
        }
        self.count("put back");
        let n = copied.n;
        self.say(format!("s{n}'s store is put back"));
        self.world.quiet();
        self.world.put_back(n);
        self.world.pass(Duration::from_secs(2));
        for who in 0..self.world.people.len() {
            if self.world.people[who].home == n {
                self.world.people[who].active = copied.active[who];
            }
        }
        self.revoked.retain(|(at, ..)| *at != n);
        // The new revision that everything has now is not one that anybody
        // wrote: whoever was taken out stays out.
        let step = self.step;
        for ((_, who), standing) in &mut self.standing {
            let wrote = standing.wrote.as_ref().map(|(at, _)| *at);
            if self.world.people[*who].home == n && standing.struck >= wrote {
                standing.struck = standing.struck.map(|_| step);
            }
        }
        // What they wrote for the first time since is gone.
        let store = self.world.store(n);
        for ((room, who), standing) in &mut self.standing {
            let one = &self.world.people[*who];
            if one.home == n {
                let account = store.account(&one.did).unwrap().unwrap();
                let uri = SpaceRef::new(&self.rooms[*room].uri).unwrap();
                if store.space_head(&account, uri).unwrap().is_none() {
                    standing.wrote = None;
                    standing.before.append(&mut standing.states);
                }
            }
        }
        for (room, (rule, members, there)) in copied.rooms.into_iter().enumerate() {
            if self.world.people[self.rooms[room].authority].home != n {
                continue;
            }
            // Whoever is on the list is asked what they have. Of anybody else
            // it is known only if they had written before the copy.
            for who in 0..self.world.people.len() {
                let is_listed = members.get(&who).is_some_and(|(_, write)| *write);
                if self.world.people[who].home != n
                    && !(is_listed && matches!(rule, Rule::Members { .. }))
                {
                    self.strike(room, Some(who));
                }
            }
            let one = &mut self.rooms[room];
            (one.rule, one.members, one.there) = (rule, members, there);
            one.forgot = true;
        }
    }

    fn begins(&mut self, n: usize) {
        self.say(format!("s{n} starts"));
        self.world.start(n);
        self.world.pass(Duration::from_secs(2));
    }

    fn goes_wrong(&mut self) {
        self.count("goes wrong");
        let (a, b) = (self.rng.index(SERVERS), self.rng.index(SERVERS));
        let moods = [
            Mood::Down,
            Mood::Hangs,
            Mood::Says(500),
            Mood::Says(530),
            Mood::Well,
        ];
        let mood = moods[self.rng.index(moods.len())];
        let front = [0, 404, 501, 302, 503, 530][self.rng.index(6)];
        let what = self.rng.below(9);
        let lost = 1 + self.rng.below(3) as u32;
        let mut state = self.world.net.state();
        let said = match what {
            0 if !state.cut_off.remove(&a) => {
                state.cut_off.insert(a);
                format!("s{a} cannot be reached")
            }
            0 => format!("s{a} can be reached again"),
            1 if !state.apart.remove(&(a, b)) => {
                state.apart.insert((a, b));
                format!("s{a} does not reach s{b}")
            }
            1 => format!("s{a} reaches s{b} again"),
            2 => {
                state.lose[a] += lost;
                format!("{lost} answers of s{a} are lost")
            }
            8 => {
                state.front = front;
                format!("whoever is in front of a server that is off says {front}")
            }
            7 => {
                state.slow = if state.slow == 0 { 40 } else { 0 };
                format!("everything takes up to {} ms", state.slow)
            }
            3 => {
                state.directory = mood;
                format!("the directory: {mood:?}")
            }
            4 | 5 => {
                state.app = mood;
                format!("the app: {mood:?}")
            }
            _ => {
                state.readers[a].mood = mood;
                format!("reader{a}: {mood:?}")
            }
        };
        drop(state);
        self.say(said);
    }

    fn switches_account(&mut self) {
        self.count("account");
        let who = self.anybody();
        if self.moving.as_ref().is_some_and(|moving| moving.who == who) {
            return;
        }
        let (home, active) = (self.world.people[who].home, self.world.people[who].active);
        if self.world.servers[home].asleep {
            return;
        }
        self.switch(who, !active);
    }

    fn switch(&mut self, who: usize, on: bool) {
        let home = self.world.people[who].home;
        let word = if on { "activate" } else { "deactivate" };
        let did = self.world.people[who].did.clone();
        let (db, plc) = (format!("s{home}.db"), self.world.directory.url.clone());
        let mut args = vec![word, &db, &did];
        if on {
            args.extend(["--plc", &plc]);
        }
        let said = self.world.command(home, &args);
        self.say(format!("{word} {}: {said:?}", self.name(who)));
        match said {
            Ok(_) => {
                self.world.people[who].active = on;
            }
            Err(why) => self.wrong(format!("{word}: {why}")),
        }
    }

    fn moves(&mut self) {
        self.count("move");
        if let Some(moving) = self.moving.take() {
            // Now and then somebody thinks better of it.
            if self.rng.chance(1, 5) {
                self.say(format!("{} stays", self.name(moving.who)));
                // What was brought there stays there, for `move-in` to go on
                // from, which the other way round is not tried.
                let one = &mut self.world.people[moving.who];
                if !one.been.contains(&moving.to) {
                    one.been.push(moving.to);
                }
                return;
            }
            self.arrives(moving);
            return;
        }
        let (who, to) = (self.anybody(), self.rng.index(SERVERS));
        let one = &self.world.people[who];
        let asleep = |n: usize| self.world.servers[n].asleep || self.world.off(n) != 0;
        if to == one.home || !one.active || asleep(to) || asleep(one.home) {
            return;
        }
        if !one.been.contains(&to) && self.rng.chance(1, 3) {
            let said = self.world.move_out(who, to);
            self.say(format!("{} moves out to s{to}: {said:?}", self.name(who)));
            if let Err(why) = said
                && !why.contains("too far ahead of the clock")
            {
                self.wrong(format!("move-out: {why}"));
            }
            return;
        }
        let door = self.world.door(who);
        let said = self.world.move_in(who, to, &door, false);
        self.say(format!(
            "{} begins to move to s{to}: {said:?}",
            self.name(who)
        ));
        if let Err(why) = said {
            if !why.contains("too far ahead of the clock") {
                self.wrong(format!("move-in: {why}"));
            }
            return;
        }
        self.moving = Some(Moving { who, to, door });
        if self.rng.chance(1, 2) {
            let moving = self.moving.take().unwrap();
            self.arrives(moving);
        }
    }

    /// Somebody who is halfway to another server goes the rest of the way.
    fn arrives(&mut self, moving: Moving) {
        let Moving { who, to, door } = moving;
        let asleep = |n: usize| self.world.servers[n].asleep || self.world.off(n) != 0;
        if asleep(to) || asleep(self.world.people[who].home) {
            self.moving = Some(Moving { who, to, door });
            return;
        }
        let mut said = self.world.move_in(who, to, &door, true);
        self.say(format!("{} arrives at s{to}: {said:?}", self.name(who)));
        if said
            .as_ref()
            .is_err_and(|why| why.contains("run move-in again without --token"))
        {
            // They have written in a space since that they had nothing in.
            said = self.world.move_in(who, to, &door, false);
            if said.is_ok() {
                said = self.world.move_in(who, to, &door, true);
            }
            self.say(format!(
                "{} arrives at s{to} after all: {said:?}",
                self.name(who)
            ));
        }
        // What was written while a clock was ahead is taken once that time has
        // come. Until then they stay where they are.
        if let Err(why) = said
            && !why.contains("too far ahead of the clock")
        {
            self.wrong(format!("the end of move-in: {why}"));
        }
    }

    // ── In the end ──

    /// Puts everything right.
    fn heal(&mut self) {
        {
            let mut state = self.world.net.state();
            state.cut_off.clear();
            state.apart.clear();
            state.lose = [0; SERVERS];
            state.slow = 0;
            state.front = 0;
            state.directory = Mood::Well;
            state.app = Mood::Well;
            state.ears = Mood::Well;
            for reader in &mut state.readers {
                reader.mood = Mood::Well;
            }
        }
        for n in 0..SERVERS {
            if self.world.off(n) != 0 {
                self.say(format!("the clock of s{n} is put right"));
                self.world.set_clock(n, 0);
            }
            if !self.world.servers[n].runs() {
                self.begins(n);
            }
        }
        if let Some(moving) = self.moving.take()
            && self.rng.chance(2, 3)
        {
            self.arrives(moving);
        }
        for who in 0..self.world.people.len() {
            if !self.world.people[who].active && self.rng.chance(2, 3) {
                self.switch(who, true);
            }
            if !self.world.is_in(who) {
                self.signs_in(who);
            }
        }
    }

    /// What a server owes, but for what nobody can take: word for a space
    /// whose authority is not active. What was taken or refused is written down with the
    /// next write, or once everything has been told after a start: until then
    /// it is only remembered, and does not count here.
    fn owed(&self, n: usize) -> Vec<String> {
        let owed = self.world.store(n).space_owed(1000).unwrap();
        let mut out = Vec::new();
        for one in owed {
            let (Owed::Repo { space, .. }
            | Owed::Judge { space, .. }
            | Owed::Listener { space, .. }) = &one;
            let of = authority(space);
            let there = self.world.people.iter().find(|one| one.did == of).unwrap();
            let state = self.world.net.state();
            let is_taken = |did: &str, rev: &str| {
                state.sent.iter().any(|sent| {
                    let no = sent.status == Some(400) && sent.error != "FutureRev";
                    (sent.status == Some(200) || no)
                        && sent.body["space"] == **space
                        && sent.body["repo"] == *did
                        && sent.body["repoRev"] == *rev
                })
            };
            let taken = match &one {
                Owed::Repo { did, rev, .. } => is_taken(did, &rev.to_string()),
                _ => false,
            };
            if there.active && !taken {
                out.push(format!("s{n} owes {one:?}"));
            }
        }
        out
    }

    /// Lets some time go by with everybody doing what they do.
    fn wait(&mut self, secs: u64) {
        self.world.pass(Duration::from_secs(secs));
        self.world.quiet();
        for _ in 0..2 {
            self.world.pass(Duration::from_millis(2100));
            self.world.quiet();
        }
    }

    fn settle(&mut self) {
        self.next_step();
        self.say("everything is put right");
        self.heal();
        self.world.quiet();
        self.look();
        for secs in [3, 61, 61, 125, 11 * MINUTE] {
            self.wait(secs);
        }
        for _ in 0..4 {
            self.wait(HOUR + 60);
        }
        // Whoever has been signed in for weeks may have to do so again.
        for who in 0..self.world.people.len() {
            self.signs_in(who);
        }
        for n in 0..SERVERS {
            self.reads(n, true);
        }
        self.world.quiet();
        self.hosts_know("after everything was put right");
        self.readers_have("after everything was put right", true);
        if !self.wrong.is_empty() {
            return;
        }
        self.goes_on();
        self.is_at_rest();
        self.check_stores();
    }

    /// Everybody writes once more, and those who read hear of it without
    /// asking anybody but the writers' servers.
    fn goes_on(&mut self) {
        self.next_step();
        self.say("everybody writes once more");
        for room in 0..self.rooms.len() {
            for who in 0..self.world.people.len() {
                if self.world.people[who].active && self.world.is_in(who) {
                    self.write(room, who);
                }
            }
        }
        self.world.quiet();
        self.look();
        for secs in [3, 3, 61] {
            self.wait(secs);
        }
        self.hosts_know("after everybody wrote");
        for n in 0..SERVERS {
            self.reads(n, false);
            let copies = self.readers[n].copies.iter();
            let gaps = copies.filter(|(_, copy)| copy.gap && copy.gate == Some(Gate::Open));
            let gaps: Vec<_> = gaps.map(|(space, _)| space.clone()).collect();
            if !gaps.is_empty() {
                self.wrong(format!(
                    "reader{n} missed something while all was well: {gaps:?}"
                ));
            }
        }
        self.readers_have("after everybody wrote", false);
    }

    /// Holds that each space's host knows of whom it should.
    fn hosts_know(&mut self, when: &str) {
        for room in 0..self.rooms.len() {
            let of = self.rooms[room].authority;
            if !self.rooms[room].there || !self.world.people[of].active {
                continue;
            }
            let uri = self.rooms[room].uri.clone();
            let listed = self.listed(room);
            for who in 0..self.world.people.len() {
                let standing = &self.standing[&(room, who)];
                let Some((wrote, rev)) = standing.wrote.clone() else {
                    continue;
                };
                let at = listed.get(&self.world.people[who].did).cloned();
                let name = self.name(who).to_owned();
                let is_struck = standing.struck.is_some_and(|step| step >= wrote);
                let could = standing.could_not.is_none_or(|step| step < wrote);
                let could_not = standing.could.is_none_or(|step| step < wrote);
                let unknown = at.as_ref() != Some(&rev);
                if self.world.people[who].active && could && !is_struck && unknown {
                    // Whoever stood before the host said that it was not there.
                    // Only those are asked again of whom it knows.
                    let is_known = at.is_some()
                        || matches!(self.rooms[room].rule, Rule::Members { .. })
                            && self.rooms[room].members.get(&who).is_some_and(|may| may.1);
                    if !is_known
                        && [302, 404, 501]
                            .iter()
                            .any(|status| self.said_of(&uri, who, &rev, *status) > 0)
                    {
                        self.count("lost by a front");
                        continue;
                    }
                    self.wrong(format!(
                        "{when}: {uri} is not known to have {name}'s repo at {rev}, written at step \
                         {wrote}, but at {at:?}"
                    ));
                }
                if could_not && at.as_ref() == Some(&rev) {
                    self.wrong(format!(
                        "{when}: {uri} has {name}'s {rev}, who might not write"
                    ));
                }
            }
        }
    }

    /// How often this was the answer to word of a revision.
    fn said_of(&self, uri: &str, who: usize, rev: &str, status: u16) -> usize {
        let did = &self.world.people[who].did;
        let state = self.world.net.state();
        let said = state.sent.iter().filter(|one| {
            one.status == Some(status)
                && one.url.ends_with("/com.atproto.space.notifyRepoUpdate")
                && one.body["space"] == *uri
                && one.body["repo"] == *did
                && one.body["repoRev"] == *rev
        });
        said.count()
    }

    /// The writers of a room by its host, but those taken out.
    fn listed(&self, room: usize) -> BTreeMap<String, String> {
        let store = self
            .world
            .store(self.world.people[self.rooms[room].authority].home);
        let mut listed = BTreeMap::new();
        let hosted = store.hosted_space(SpaceRef::new(&self.rooms[room].uri).unwrap());
        let hosted = hosted
            .unwrap()
            .expect("a space that is not where it should be");
        store
            .space_writers(&hosted, None, &mut |writer| {
                if !writer.removed {
                    listed.insert(writer.did, writer.repo_rev.to_string());
                }
                true
            })
            .unwrap();
        listed
    }

    /// Holds that each reader has what they should. `asked` is whether they
    /// have just asked for a credential for each.
    fn readers_have(&mut self, when: &str, asked: bool) {
        for room in 0..self.rooms.len() {
            for n in 0..SERVERS {
                self.reader_has(when, room, n, asked);
            }
        }
    }

    fn reader_has(&mut self, when: &str, room: usize, n: usize, asked: bool) {
        let uri = self.rooms[room].uri.clone();
        let when = format!("{when}: reader{n} of {uri}");
        let copy = &self.readers[n].copies[&uri];
        let (gate, trouble) = (copy.gate.clone(), copy.trouble.clone());
        if !self.lets_in(room, n) {
            if asked && !matches!(gate, Some(Gate::Shut | Gate::Gone | Gate::Unsure(_))) {
                self.wrong(format!("{when} is let in: {gate:?}"));
            }
            return;
        }
        if gate != Some(Gate::Open) {
            self.wrong(format!("{when} is not let in: {gate:?}"));
            return;
        }
        let repos: BTreeMap<String, (String, BTreeMap<String, String>)> = copy
            .repos
            .iter()
            .map(|(did, (rev, copy))| (did.clone(), (rev.clone(), copy.records.clone())))
            .collect();
        for (did, known) in self.listed(room) {
            let who = self
                .world
                .people
                .iter()
                .position(|one| one.did == did)
                .unwrap();
            let name = self.name(who).to_owned();
            if !self.world.people[who].active {
                continue;
            }
            let standing = &self.standing[&(room, who)];
            // Their server may have been put back to before they first wrote.
            let Some(last) = standing.states.last() else {
                continue;
            };
            let Some(has) = repos.get(&did) else {
                self.wrong(format!("{when} has nothing of {name}, {trouble:?}"));
                continue;
            };
            // Whoever may not write any more is told of to nobody. Somebody who
            // has moved has a later revision of the same.
            let is_told = known == last.0;
            let right = if is_told {
                has.1 == last.1
            } else {
                has.0 >= known && (standing.states.contains(has) || standing.before.contains(has))
            };
            if !right {
                self.wrong(format!(
                    "{when} has {name}'s at {}, and it is at {}, known at {known}: {trouble:?}",
                    has.0, last.0
                ));
            }
        }
        // Whoever was taken out of the writers is in nobody's copy.
        if self.rooms[room].forgot {
            return;
        }
        let listed = self.listed(room);
        for (did, (rev, _)) in &repos {
            let struck = self
                .world
                .people
                .iter()
                .any(|one| one.did == *did && self.standing[&(room, one.n)].struck.is_some());
            if struck && !listed.contains_key(did) {
                self.wrong(format!(
                    "{when} still has {did}'s, of {rev}, who was taken out"
                ));
            }
        }
    }

    /// Holds that no server has anything to do, and does nothing.
    fn is_at_rest(&mut self) {
        // What a host has taken is written down at the first round after a
        // start: until then it is only remembered.
        for n in 0..SERVERS {
            self.world.stop(n, Stop::Killed);
        }
        for n in 0..SERVERS {
            self.world.start(n);
        }
        for secs in [2, 61, 61, 11 * MINUTE] {
            self.wait(secs);
        }
        let mut away = false;
        for n in 0..SERVERS {
            for owed in self.owed(n) {
                self.wrong(owed);
            }
            away |= !self.world.store(n).space_owed(1).unwrap().is_empty();
        }
        // Somebody who is not active keeps those awake who owe them word, and
        // those who ask after them.
        if away || self.world.people.iter().any(|one| !one.active) {
            return;
        }
        for server in &self.world.servers {
            server.clock.restless(false);
        }
        std::thread::sleep(Duration::from_millis(400));
        let before: Vec<_> = self.world.servers.iter().map(|s| s.taken()).collect();
        std::thread::sleep(Duration::from_millis(700));
        for (n, before) in before.iter().enumerate() {
            let after = self.world.servers[n].taken();
            if before.turns != after.turns {
                self.wrong(format!("s{n} is not at rest: {before:?}, {after:?}"));
            }
            if after.names.iter().any(|name| name.starts_with("noti")) {
                self.wrong(format!("s{n} has somebody waiting to tell: {after:?}"));
            }
        }
        for server in &self.world.servers {
            server.clock.restless(true);
        }
    }

    /// Holds that every store is whole.
    fn check_stores(&mut self) {
        for n in 0..SERVERS {
            let db = format!("s{n}.db");
            if let Err(why) = self.world.command(n, &["spaces", "check", &db]) {
                self.wrong(format!("spaces check {db}: {why}"));
            }
            let db = rusqlite::Connection::open(self.world.dir.file(&db)).unwrap();
            for check in ["PRAGMA integrity_check", "PRAGMA foreign_key_check"] {
                let mut said = db.prepare(check).unwrap();
                let rows = said.query_map([], |row| row.get::<_, String>(0)).unwrap();
                let rows: Vec<String> = rows.map(|row| row.unwrap()).collect();
                if rows.iter().any(|row| row != "ok") {
                    self.wrong(format!("s{n}, {check}: {rows:?}"));
                }
            }
        }
    }
}

/// One of the strangers, who asks one thing after the other until it is over.
/// Gives how often they were told what.
fn a_stranger(
    net: &Net,
    over: &AtomicBool,
    spaces: &[String],
    hand: u64,
    seed: u64,
) -> BTreeMap<u16, usize> {
    let mut told = BTreeMap::new();
    let mut rng = Rng::new(seed);
    let keys = space_support::syncer::Syncer::new(200 + hand as u8);
    let mut eve = space_support::Person::new("eve", "tar.test");
    let kind = "Content-Type: application/json\r\n";
    while !over.load(Ordering::SeqCst) {
        let n = rng.index(SERVERS);
        let space = &spaces[rng.index(spaces.len())];
        // Nobody has heard of this one, and to find out who it is takes long.
        eve.did = format!("did:web:tar{}.test", rng.below(1_000_000));
        let mut input = json!({"space": space, "credentialKey": keys.credential_key()});
        let mut method = "authorizeSpaceSync";
        let mut headers = String::from(kind);
        match rng.below(8) {
            0..3 => {
                input["delegationToken"] = json!(delegation(&eve, space));
            }
            3 | 4 => {
                method = "notifyRepoUpdate";
                let nsid = format!("com.atproto.space.{method}");
                headers += &eve.service_token(&authority(space), &nsid, json!({}));
                input = json!({
                    "space": space, "repo": eve.did,
                    "repoRev": Tid::from_parts(now() * 1_000_000, 1).unwrap().to_string(),
                    "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"},
                });
            }
            5 => {
                let ear = rng.below(3);
                input["notify"] = json!({
                    "endpoint": format!("https://ear{ear}.test/xrpc/com.atproto.space.notifySpaceUpdate"),
                    "token": format!("ear-{ear}"),
                });
            }
            _ => {}
        }
        let path = format!("/xrpc/com.atproto.space.{method}");
        let network = 100 + rng.index(100);
        let said = net.ask_server(
            n,
            network,
            "POST",
            &path,
            &headers,
            input.to_string().as_bytes(),
        );
        match said {
            Ok(reply) => *told.entry(reply.status).or_default() += 1,
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    told
}

/// A token of somebody's that asks to be let in for them.
fn delegation(who: &space_support::Person, space: &str) -> String {
    let claims = json!({
        "iss": who.did, "sub": space, "aud": format!("{}#atproto_pds", authority(space)),
        "iat": now(), "exp": now() + 300, "jti": space_support::oauth::unique(),
    });
    let header = json!({
        "typ": "atproto-space-delegation+jwt", "alg": space_support::alg(&who.key), "kid": "#atproto",
    });
    space_support::oauth::sign(&who.key, &header, &claims)
}

/// So that a reader of the output knows which server is which.
#[test]
fn the_servers_have_names() {
    assert_eq!(host(0), "s0.test");
    assert!(secs("3zzzzzzzzzzzz") > 0);
}
