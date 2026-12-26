//! Fourth review, of the mend 351233d: a registration that has lapsed passes to
//! whoever it is renewed for next, if whoever made it has four others.
//!
//! The random history in `review33_keys_taken_over.rs` asks the store whom a
//! registration counts as and which are live, and holds what comes next to that.
//! If a registration changed hands or ended without a word, it would go by the
//! new state and not see it. Here all of that is known from what was done alone:
//! who made each, for whom it was renewed, until when it was promised, and what
//! has been told. The store is asked only to be compared.
//!
//! Two spaces have the same services with the same secrets, so that whoever has
//! many in the one must have none the fewer in the other.
//!
//! What is held: whose each is; that it is live until when it was promised and
//! no longer; who is refused and who is let in; that nobody has more than four;
//! that none goes to make room while it is live unless it has to; and that word
//! of a lapse comes to who has lapsed, and once.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_store::space::{Bound, Outcome, Owed, SpaceError};
use solarpds_store::{Error, PowerState};
use solarpds_testkit::Rng;
use space_support::{ALICE, BOB, START, uri};
use space_world::{CAROL, DAVE, HOUR, MINUTE, OPEN, READS, World, did, world};
use std::collections::{BTreeMap, BTreeSet};

/// The bounds, as `docs/spaces.md` has them.
const ALL: usize = 64;
const UNNAMED: usize = 48;
const EACH: usize = 4;

/// What is known of one registration.
#[derive(Debug, Clone)]
struct Seat {
    /// Whose it is.
    who: String,
    /// Until when it was promised.
    until: u64,
    /// Whether it has taken word that it lapsed, and has not come back since.
    told: bool,
}

/// What is known of a space.
#[derive(Debug, Default)]
struct Room {
    seats: BTreeMap<String, Seat>,
    readers: BTreeSet<String>,
    deleted: bool,
}

/// What ought to come of asking to be told.
#[derive(Debug, PartialEq, Eq)]
enum Ought {
    /// It stays whose it is.
    Renew,
    /// It is theirs from now on.
    Pass,
    /// It is new. The other is whose place it may take, if it has to take one.
    Make(Option<BTreeSet<String>>),
    Refuse,
}

impl Room {
    fn live(&self, now: u64) -> BTreeMap<&str, u64> {
        let live = self.seats.iter().filter(|(_, seat)| seat.until > now);
        live.map(|(at, seat)| (&**at, seat.until)).collect()
    }

    /// How many `who` has that are live, but for one.
    fn of(&self, who: &str, but: &str, now: u64) -> usize {
        let of = |(at, seat): &(&String, &Seat)| {
            seat.who == who && seat.until > now && at.as_str() != but
        };
        self.seats.iter().filter(of).count()
    }

    fn is_known(&self, who: &str) -> bool {
        who == ALICE || who == BOB || self.readers.contains(who)
    }

    fn ought(&self, at: &str, who: &str, now: u64, closed: bool) -> Ought {
        let named = |who: &str| who.starts_with("did:");
        let unnamed = self.seats.values().filter(|s| !named(&s.who)).count();
        if let Some(seat) = self.seats.get(at) {
            if seat.until > now || self.of(&seat.who, at, now) < EACH {
                return Ought::Renew;
            }
            let room = named(who) || !named(&seat.who) || unnamed < UNNAMED;
            return if room && !closed && self.of(who, at, now) < EACH {
                Ought::Pass
            } else {
                Ought::Refuse
            };
        }
        if self.of(who, at, now) >= EACH {
            return Ought::Refuse;
        }
        let among_unnamed = !named(who) && unnamed >= UNNAMED;
        if !among_unnamed && self.seats.len() < ALL {
            return Ought::Make(None);
        }
        let those = |which: &dyn Fn(&Seat) -> bool| -> BTreeSet<String> {
            let those = self.seats.iter().filter(|(_, seat)| which(seat));
            those.map(|(at, _)| at.clone()).collect()
        };
        let lapsed = those(&|s| s.until <= now && (!among_unnamed || !named(&s.who)));
        if !lapsed.is_empty() {
            return Ought::Make(Some(lapsed));
        }
        let strangers = those(&|s| !self.is_known(&s.who));
        if self.is_known(who) && !strangers.is_empty() {
            return Ought::Make(Some(strangers));
        }
        Ought::Refuse
    }
}

struct History {
    w: World,
    now: u64,
    closed: bool,
    rooms: BTreeMap<String, Room>,
    happened: BTreeMap<&'static str, usize>,
}

impl History {
    fn note(&mut self, what: &'static str) {
        *self.happened.entry(what).or_default() += 1;
    }

    /// Whose each is, off the disk.
    fn whose(&self, space: &str) -> BTreeMap<String, String> {
        self.w
            .conn
            .prepare("SELECT endpoint, who FROM space_listener WHERE space = ?1")
            .unwrap()
            .query_map([self.w.id(space)], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn listen(&mut self, space: &str, at: &str, who: &str, until: u64) {
        let (now, closed) = (self.now, self.closed);
        let ought = self.rooms[space].ought(at, who, now, closed);
        let said = self.w.listen(space, (at, who), until, now);
        let whose = self.whose(space);
        let room = self.rooms.get_mut(space).unwrap();
        let what = match (&said, ought) {
            (Err(SpaceError::Deleted), _) => {
                assert!(room.deleted);
                "deleted"
            }
            (Err(SpaceError::Store(Error::WritesClosed)), _) => {
                assert!(closed && !room.seats.contains_key(at));
                "closed"
            }
            (Err(SpaceError::TooMany(Bound::Listeners)), Ought::Refuse) => "refused",
            (Ok(_), Ought::Renew) => {
                let seat = room.seats.get_mut(at).unwrap();
                seat.until = seat.until.max(until);
                seat.told = false;
                "renewed"
            }
            (Ok(_), Ought::Pass) => {
                let seat = room.seats.get_mut(at).unwrap();
                *seat = Seat {
                    who: who.to_owned(),
                    until,
                    told: false,
                };
                "passed on"
            }
            (Ok(_), Ought::Make(goes)) => {
                assert!(!closed);
                let gone = |at: &&String| !whose.contains_key(*at);
                let gone: Vec<_> = room.seats.keys().filter(gone).cloned().collect();
                match goes {
                    None => assert_eq!(gone, [""; 0]),
                    Some(any) => assert!(gone.len() == 1 && any.contains(&gone[0]), "{gone:?}"),
                }
                let mut what = "made";
                for at in gone {
                    let live = room.seats.remove(&at).unwrap().until > now;
                    what = if live { "gave way" } else { "made room" };
                }
                let seat = Seat {
                    who: who.to_owned(),
                    until,
                    told: false,
                };
                room.seats.insert(at.to_owned(), seat);
                what
            }
            (said, ought) => panic!("{at} for {who}: {said:?}, and it ought to {ought:?}"),
        };
        self.note(what);
    }

    /// Tells some of those who are owed word.
    fn tell(&mut self, rng: &mut Rng) {
        for owed in self.w.owed() {
            let Owed::Listener {
                space,
                endpoint,
                deleted,
                ..
            } = &owed
            else {
                continue;
            };
            let room = self.rooms.get_mut(space).unwrap();
            let seat = room.seats.get_mut(endpoint).expect("nobody has asked");
            assert_eq!(*deleted, room.deleted);
            if !deleted {
                assert!(seat.until <= self.now, "{endpoint} is live and owed word");
                assert!(!seat.told, "{endpoint} is told twice");
            }
            let outcome = match rng.below(6) {
                0 | 1 => continue,
                2 => Outcome::Again,
                3 => Outcome::Refused,
                _ => Outcome::Told,
            };
            self.w
                .store
                .space_outcome(&owed, outcome, self.now)
                .unwrap();
            // Of what is said while nothing is written down only that it was
            // heard is remembered. It is left out here.
            if outcome == Outcome::Again {
                continue;
            }
            if *deleted || outcome == Outcome::Refused {
                room.seats.remove(endpoint);
            } else {
                seat.told = true;
            }
            self.note("told");
        }
    }

    fn bring_back(&mut self, space: &str) {
        self.w.create(space, OPEN, self.now);
        self.rooms.get_mut(space).unwrap().deleted = false;
        self.note("made again");
    }

    fn check(&self) {
        for (space, room) in &self.rooms {
            let of_store = self.w.store.space_listening(space, self.now).unwrap();
            let of_store: BTreeMap<&str, u64> = of_store
                .iter()
                .map(|one| (&*one.endpoint, one.expires_micros))
                .collect();
            let live = room.live(self.now);
            if room.deleted {
                assert_eq!(of_store, BTreeMap::new());
            } else {
                assert_eq!(of_store, live);
            }
            let whose: BTreeMap<String, String> = room
                .seats
                .iter()
                .map(|(at, seat)| (at.clone(), seat.who.clone()))
                .collect();
            assert_eq!(self.whose(space), whose);
            for seat in room.seats.values() {
                assert!(room.of(&seat.who, "", self.now) <= EACH);
            }
            assert!(room.seats.len() <= ALL);
        }
    }
}

fn history(seed: u64, steps: usize) -> BTreeMap<&'static str, usize> {
    let w = world(&format!("review34-doors-listeners-{seed}"));
    let mut rng = Rng::new(0x34_0000 + seed);
    // In a third of them all places are taken, in a third people have many.
    let kind = seed % 3;
    let mut rooms = BTreeMap::new();
    for name in ["one", "two"] {
        let space = uri(ALICE, name);
        w.create(&space, OPEN, START);
        let mut room = Room::default();
        for n in 0..30 {
            let who = format!("did:web:m{n}.test");
            w.put_members(&space, &[(&who, READS)], START);
            room.readers.insert(who);
        }
        rooms.insert(space, room);
    }
    let mut h = History {
        w,
        now: START,
        closed: false,
        rooms,
        happened: BTreeMap::new(),
    };
    let services = if kind == 1 { 100 } else { 24 };
    for _ in 0..steps {
        h.now += 1 + rng.below(if kind == 1 { 4_000_000 } else { 5 * MINUTE });
        let space = uri(ALICE, if rng.below(4) == 0 { "two" } else { "one" });
        let deleted = h.rooms[&space].deleted;
        match rng.below(100) {
            // One that is closed or deleted is not for long.
            93..=98 if deleted && !h.closed => h.bring_back(&space),
            0..=74 => {
                let at = format!("https://n{}.test/", rng.below(services));
                let who = match rng.below(if kind == 2 { 6 } else { 12 }) {
                    0 => ALICE.to_owned(),
                    1 | 2 => BOB.to_owned(),
                    3 => CAROL.to_owned(),
                    4 => DAVE.to_owned(),
                    5 => "192.0.2.1".to_owned(),
                    6 => format!("did:web:m{}.test", rng.below(30)),
                    7 | 8 => format!("192.0.2.{}", rng.below(20)),
                    _ => format!("did:web:s{}.test", rng.below(30)),
                };
                let until = h.now + if rng.below(3) == 0 { 7 * MINUTE } else { HOUR };
                h.listen(&space, &at, &who, until);
            }
            75..=82 if !h.closed && !deleted => {
                h.w.write(&h.w.alice, &space, h.now);
                h.note("wrote");
            }
            83..=89 if !h.closed => h.tell(&mut rng),
            90 => {
                let at = format!("https://n{}.test/", rng.below(services));
                if !h.closed && !deleted {
                    let hosted = h.w.hosted(&space);
                    let seats = &mut h.rooms.get_mut(&space).unwrap().seats;
                    let who = seats.remove(&at).map(|seat| seat.who);
                    let who = who.as_deref().unwrap_or(CAROL);
                    h.w.store
                        .space_unlisten(&hosted, &at, "secret", who)
                        .unwrap();
                }
            }
            91 | 92 if !h.closed && !deleted => {
                let who = if rng.below(2) == 0 { CAROL } else { DAVE };
                let hosted = h.w.hosted(&space);
                let readers = &mut h.rooms.get_mut(&space).unwrap().readers;
                if readers.remove(who) {
                    h.w.store
                        .space_members_remove(&hosted, &[did(who)], h.now)
                        .unwrap();
                } else {
                    readers.insert(who.to_owned());
                    h.w.put_members(&space, &[(who, READS)], h.now);
                }
            }
            93 | 94 if h.closed || rng.below(5) == 0 => {
                h.closed = !h.closed;
                h.w.power(if h.closed {
                    PowerState::WindingDown
                } else {
                    PowerState::Awake
                });
            }
            95 | 96 if !h.closed && !deleted && rng.below(if kind == 1 { 30 } else { 6 }) == 0 => {
                let hosted = h.w.hosted(&space);
                h.w.store.space_delete(&hosted, h.now).unwrap();
                let readers = h.w.members(&space).into_keys().collect();
                let room = h.rooms.get_mut(&space).unwrap();
                room.deleted = true;
                // All are owed word that it is gone, and if it is there again,
                // once more that they have lapsed.
                room.readers = readers;
                for seat in room.seats.values_mut() {
                    seat.told = false;
                }
            }
            // What was only remembered is lost by this, and the time to which
            // each was promised to hear with it. Whose it is, is not.
            97 => {
                h.w = h.w.restart();
                h.note("restarted");
                for (space, room) in &mut h.rooms {
                    let id = h.w.id(space);
                    for (at, seat) in &mut room.seats {
                        let row = h.w.conn.query_row(
                            "SELECT expires, owed = 3 FROM space_listener
                             WHERE space = ?1 AND endpoint = ?2",
                            (id, at),
                            |r| Ok((r.get::<_, i64>(0)?, r.get(1)?)),
                        );
                        let (until, told) = row.unwrap();
                        let until = u64::try_from(until).unwrap();
                        assert!(until <= seat.until);
                        (seat.until, seat.told) = (until, told);
                    }
                }
            }
            _ => {}
        }
        h.check();
    }
    h.happened
}

/// Random histories of all that. `SEEDS` asks for more of them.
#[test]
fn whose_each_is_and_until_when_is_what_was_asked_and_answered() {
    let seeds: u64 = std::env::var("SEEDS").map_or(6, |n| n.parse().unwrap());
    let mut happened: BTreeMap<&str, usize> = BTreeMap::new();
    for seed in 0..seeds {
        for (what, times) in history(seed, 1_200) {
            *happened.entry(what).or_default() += times;
        }
    }
    println!("{happened:?}");
    for what in [
        "renewed",
        "passed on",
        "made",
        "made room",
        "gave way",
        "refused",
        "told",
        "made again",
        "restarted",
        "closed",
        "deleted",
    ] {
        assert!(happened.contains_key(what), "{what} never happened");
    }
}
