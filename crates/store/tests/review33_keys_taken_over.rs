//! Third review, of the mend for crowd-5, by which somebody known in a space took
//! over the registration that they renewed from somebody who is not.
//!
//! What it cost whoever took one over. It counted as theirs for good, and they
//! may have four: the app went on renewing it for its other people, so it did
//! not end though they never used that app again. And it had to be written down,
//! where a renewal was only remembered, so it could fail where that did not. So
//! nobody takes one over any more that is live.
//!
//! And what was so before that too: once one had lapsed, nobody could have it
//! again while whoever it counted as had four others. Now it passes to the next
//! who asks and has room for it.
//!
//! Then a random history of all that happens to registrations, with writes that
//! fail in between, against what the rules in `listeners.rs` say.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_store::Error;
use solarpds_store::PowerState;
use solarpds_store::space::{
    Bound, Hosted, Listener, MAX_LISTENERS, MAX_LISTENERS_EACH, MAX_LISTENERS_UNNAMED, Outcome,
    Owed, SpaceError,
};
use solarpds_testkit::Rng;
use space_support::{ALICE, BOB, START, uri};
use space_world::{CAROL, DAVE, HOUR, MINUTE, OPEN, READS, World, did, world};
use std::collections::BTreeMap;

/// Anybody may read a space of Alice's, and strangers read it in four apps, each
/// of which asks to be told of changes and does so again every fifty minutes.
/// `tries` opens it once in each of these apps. For three days after that they
/// ask every hour to be let in with a fifth app, which nobody else uses. How
/// often they are refused.
fn refused_after_trying(name: &str, tries: Option<&str>, asks: &str) -> usize {
    let w = world(name);
    let own = uri(ALICE, "own");
    w.create(&own, OPEN, START);
    w.put_members(&own, &[(CAROL, READS)], START);
    let app = |n: usize| format!("https://app{n}.test/");
    let stranger = |n: usize| format!("did:web:stranger{n}.test");
    for n in 0..MAX_LISTENERS_EACH {
        let first = (&*app(n), &*stranger(n));
        w.listen(&own, first, START + HOUR, START).unwrap();
        if let Some(who) = tries {
            w.listen(&own, (&app(n), who), START + HOUR, START).unwrap();
        }
    }
    let mut refused = 0;
    let mut renewed = START;
    for hour in 1..=72 {
        let now = START + hour * HOUR;
        while renewed + 50 * MINUTE <= now {
            renewed += 50 * MINUTE;
            for n in 0..MAX_LISTENERS_EACH {
                let again = (&*app(n), &*stranger(n));
                w.listen(&own, again, renewed + HOUR, renewed).unwrap();
            }
        }
        match w.listen(&own, ("https://fifth.test/", asks), now + MINUTE, now) {
            Ok(_) => {}
            Err(SpaceError::TooMany(Bound::Listeners)) => refused += 1,
            Err(e) => panic!("{e:?}"),
        }
    }
    refused
}

/// The control: whoever has not opened it in the four is let in with the fifth.
#[test]
fn whoever_has_tried_no_app_is_let_in_with_a_new_one() {
    for (n, who) in [ALICE, BOB, CAROL].into_iter().enumerate() {
        let name = format!("review33-keys-tried-none-{n}");
        assert_eq!(refused_after_trying(&name, None, who), 0, "{who}");
        // And whoever is a stranger there may try what they like.
        let name = format!("review33-keys-tried-stranger-{n}");
        let stranger = "did:web:another.test";
        let refused = refused_after_trying(&name, Some(stranger), stranger);
        assert_eq!(refused, 0);
    }
}

/// Alice, whose space it is, and Bob, who lives here as well, and Carol, who is
/// on the list, have each looked at it once in four apps that others brought.
#[test]
fn whoever_is_known_and_has_tried_four_apps_once_is_let_in_with_a_new_one() {
    let mut hours = BTreeMap::new();
    for (n, who) in [ALICE, BOB, CAROL].into_iter().enumerate() {
        let name = format!("review33-keys-tried-{n}");
        hours.insert(who, refused_after_trying(&name, Some(who), who));
    }
    assert!(
        hours.values().all(|&refused| refused == 0),
        "refused in so many of 72 hours: {hours:?}"
    );
}

/// Strangers read the space in five apps. Bob has looked at it in the first four
/// of them, if he `looks` at all. Nobody opens the first for a while, so that
/// its registration lapses; the others go on, and Bob looks at the fifth. Then
/// the first is opened again, every hour for a day, by the one who brought it
/// and by Carol, who is on the list and never opened another. How often each is
/// refused.
fn refused_in_the_first_app(name: &str, looks: bool) -> [usize; 2] {
    let w = world(name);
    let own = uri(ALICE, "own");
    w.create(&own, OPEN, START);
    w.put_members(&own, &[(CAROL, READS)], START);
    let app = |n: usize| format!("https://app{n}.test/");
    let stranger = |n: usize| format!("did:web:stranger{n}.test");
    let opens = |n: usize, who: &str, now| w.listen(&own, (&app(n), who), now + HOUR, now);
    for n in 0..=MAX_LISTENERS_EACH {
        opens(n, &stranger(n), START).unwrap();
    }
    if looks {
        for n in 0..MAX_LISTENERS_EACH {
            opens(n, BOB, START).unwrap();
        }
    }
    let mut refused = [0; 2];
    for half in 1..=48 {
        let now = START + half * 30 * MINUTE;
        for n in 1..=MAX_LISTENERS_EACH {
            opens(n, &stranger(n), now).unwrap();
        }
        // The first has lapsed by now.
        if half == 3 && looks {
            opens(MAX_LISTENERS_EACH, BOB, now).unwrap();
        }
        if half >= 4 && half % 2 == 0 {
            for (who, times) in [&*stranger(0), CAROL].into_iter().zip(&mut refused) {
                match opens(0, who, now) {
                    Ok(_) => {}
                    Err(SpaceError::TooMany(Bound::Listeners)) => *times += 1,
                    Err(e) => panic!("{e:?}"),
                }
            }
        }
    }
    refused
}

/// One person's four are no reason to refuse an app to all the others who use
/// it, and who have none, or one.
#[test]
fn an_app_is_not_refused_to_all_its_people_for_how_many_one_of_them_has() {
    let refused = refused_in_the_first_app("review33-keys-first-app", true);
    assert_eq!(refused, [0; 2], "of 23 times each");
}

/// The control: Bob has opened none of them.
#[test]
fn an_app_that_lapsed_is_let_in_again() {
    let refused = refused_in_the_first_app("review33-keys-first-app-control", false);
    assert_eq!(refused, [0; 2]);
}

/// An app is opened by whoever `first` opens it and then by Bob. Then nobody
/// does for longer than its registration lasts, and Bob has four services of
/// his own told of the space, for a day. The space is written to and all who
/// are owed word get it. How many of those who open the app every hour are let
/// in: Carol, who is on the list, Alice, whose space it is, and a stranger.
fn let_in_while_bob_has_four(name: &str, first: &str) -> [usize; 3] {
    let w = world(name);
    let own = uri(ALICE, "own");
    w.create(&own, OPEN, START);
    w.put_members(&own, &[(CAROL, READS)], START);
    let opens = |at: &str, who: &str, now| w.listen(&own, (at, who), now + HOUR, now);
    for who in [first, BOB] {
        opens("https://app.test/", who, START).unwrap();
    }
    let mut let_in = [0; 3];
    for hour in 2..26 {
        let now = START + hour * HOUR;
        for n in 0..MAX_LISTENERS_EACH {
            opens(&format!("https://bob{n}.test/"), BOB, now).unwrap();
        }
        w.write(&w.alice, &own, now + MINUTE);
        for owed in w.owed() {
            w.store
                .space_outcome(&owed, Outcome::Told, now + MINUTE)
                .unwrap();
        }
        for (who, times) in [CAROL, ALICE, DAVE].into_iter().zip(&mut let_in) {
            match opens("https://app.test/", who, now + 2 * MINUTE) {
                Ok(_) => *times += 1,
                Err(SpaceError::TooMany(Bound::Listeners)) => {}
                Err(e) => panic!("{e:?}"),
            }
        }
    }
    let_in
}

/// Bob opened it after a stranger had.
#[test]
fn nobody_shuts_everybody_out_of_an_app_that_they_took_over() {
    let let_in = let_in_while_bob_has_four("review33-keys-shuts-taken", "did:web:stranger.test");
    assert_eq!(let_in, [24; 3]);
}

/// He was the first to open it.
#[test]
fn nobody_shuts_everybody_out_of_an_app_that_they_opened_first() {
    let let_in = let_in_while_bob_has_four("review33-keys-shuts-first", BOB);
    assert_eq!(let_in, [24; 3]);
}

/// The control: it counts as Carol's.
#[test]
fn an_app_that_somebody_else_opened_first_is_open_to_all() {
    let let_in = let_in_while_bob_has_four("review33-keys-shuts-control", CAROL);
    assert_eq!(let_in, [24; 3]);
}

/// The store cannot be written for a while, as when the disk is full or another
/// command holds it. A renewal was only remembered, and needs no writing: the
/// app of whoever is known is let in as any other is.
#[test]
fn whoever_is_known_is_let_in_as_a_stranger_is_when_nothing_can_be_written() {
    let w = world("review33-keys-unwritable");
    let own = uri(ALICE, "own");
    w.create(&own, OPEN, START);
    let (app, first) = ("https://app.test/", "did:web:first.test");
    w.listen(&own, (app, first), START + HOUR, START).unwrap();
    w.conn
        .execute_batch(
            "CREATE TRIGGER full BEFORE UPDATE ON space_listener
             BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;",
        )
        .unwrap();
    let another = "did:web:another.test";
    let by_stranger = w.listen(&own, (app, another), START + 2 * HOUR, START);
    assert!(by_stranger.is_ok(), "{by_stranger:?}");
    let by_bob = w.listen(&own, (app, BOB), START + 3 * HOUR, START);
    assert!(by_bob.is_ok(), "{by_bob:?}");
}

/// A service has renewed, which is only remembered. The space is deleted, the
/// service cannot be told of that at once, and the space is made again. It was
/// promised to hear until the later end, and does.
#[test]
fn what_was_renewed_is_not_forgotten_when_word_of_a_deletion_fails_and_the_space_is_back() {
    let w = world("review33-keys-back-again");
    let own = uri(ALICE, "own");
    w.create(&own, OPEN, START);
    let (app, who) = ("https://app.test/", "did:web:first.test");
    w.listen(&own, (app, who), START + HOUR, START).unwrap();
    let renewed = START + 50 * MINUTE;
    w.listen(&own, (app, who), renewed + HOUR, renewed).unwrap();
    let hosted = w.hosted(&own);
    w.store.space_delete(&hosted, renewed + MINUTE).unwrap();
    for owed in w.owed() {
        let failed = w
            .store
            .space_outcome(&owed, Outcome::Again, renewed + MINUTE);
        failed.unwrap();
    }
    w.create(&own, OPEN, renewed + 2 * MINUTE);
    assert_eq!(w.told(&own, START + 2 * HOUR - 11 * MINUTE), [app]);
}

/// A row, with what is remembered of it laid over it by the store.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    id: i64,
    who: String,
    /// When its row says that it ends, and what it is owed.
    row: (i64, i64),
}

/// The space of a history, and what each service has been promised.
struct History {
    w: World,
    own: String,
    now: u64,
    /// Until when each that was let in was told that it would hear, by its
    /// address.
    promised: BTreeMap<String, u64>,
    /// How often each thing has happened, so that none is left out.
    happened: BTreeMap<&'static str, usize>,
}

impl History {
    fn rows(&self) -> BTreeMap<String, Seen> {
        self.w
            .conn
            .prepare("SELECT endpoint, id, who, expires, owed FROM space_listener")
            .unwrap()
            .query_map([], |r| {
                let row = (r.get(3)?, r.get(4)?);
                let (id, who) = (r.get(1)?, r.get(2)?);
                Ok((r.get(0)?, Seen { id, who, row }))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// Who is told at this moment, and until when.
    fn live(&self) -> BTreeMap<String, u64> {
        let found = self.w.store.space_listening(&self.own, self.now).unwrap();
        let live = found.into_iter();
        live.map(|one| (one.endpoint, one.expires_micros)).collect()
    }

    fn known(&self, who: &str) -> bool {
        let Ok(who) = solarpds_syntax::Did::new(who) else {
            return false;
        };
        self.w
            .store
            .space_knows(&self.w.hosted(&self.own), who)
            .unwrap()
    }

    fn is_deleted(&self) -> bool {
        self.w.hosted(&self.own).policy().is_none()
    }

    fn note(&mut self, what: &'static str) {
        *self.happened.entry(what).or_default() += 1;
    }

    /// Has every write to the registrations fail, or no longer.
    fn fail(&self, fails: bool) {
        for what in ["INSERT", "UPDATE", "DELETE"] {
            let line = if fails {
                format!(
                    "CREATE TRIGGER full_{what} BEFORE {what} ON space_listener
                     BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;"
                )
            } else {
                format!("DROP TRIGGER full_{what};")
            };
            self.w.conn.execute_batch(&line).unwrap();
        }
    }

    /// Asks to be told, and holds what comes of it to the rules.
    fn listen(&mut self, at: &str, who: &str, until: u64, closed: bool, fails: bool) {
        let (before, live) = (self.rows(), self.live());
        let had = before.get(at).cloned();
        let of = |who: &str, but: &str| {
            let theirs = live.keys().filter(|&at| at != but && before[at].who == who);
            theirs.count()
        };
        let gone = self.is_deleted();
        let hosted: Hosted = self.w.hosted(&self.own);
        let said = self.w.store.space_listen(
            &hosted,
            Listener {
                endpoint: at,
                token: "secret",
                who,
                expires_micros: until,
            },
            self.now,
        );
        let after = self.rows();
        let is_named = |who: &str| who.starts_with("did:");
        let unnamed = before.values().filter(|row| !is_named(&row.who)).count();
        let takes = had.as_ref().is_some_and(|had| {
            !live.contains_key(at)
                && of(&had.who, at) >= MAX_LISTENERS_EACH
                && of(who, at) < MAX_LISTENERS_EACH
                && (is_named(who) || !is_named(&had.who) || unnamed < MAX_LISTENERS_UNNAMED)
        });
        match &said {
            Ok(_) => {
                assert!(!gone);
                let ends = self.live()[at];
                assert!(ends >= until, "{at} was promised {until} and has {ends}");
                let ends = ends.max(until);
                self.promised.insert(at.to_owned(), ends);
                let whose = &after[at].who;
                match &had {
                    None => {
                        assert_eq!(whose, who);
                        self.note("made");
                    }
                    Some(_) if takes => {
                        assert!(!closed);
                        assert_eq!(whose, who);
                        self.note("passed on");
                    }
                    Some(had) => {
                        assert_eq!(whose, &had.who, "renewed by {who}");
                        self.note("renewed");
                    }
                }
                let lost: Vec<_> = before
                    .keys()
                    .filter(|&at| !after.contains_key(at))
                    .collect();
                assert!(lost.len() <= 1);
                if let Some(&lost) = lost.first() {
                    assert!(had.is_none());
                    if live.contains_key(lost) {
                        assert_eq!(live.len(), MAX_LISTENERS);
                        assert!(self.known(who) && !self.known(&before[lost].who));
                        self.note("gave way");
                    } else {
                        self.note("made room");
                    }
                    self.promised.remove(lost);
                }
            }
            Err(SpaceError::Deleted) => assert!(gone),
            Err(SpaceError::Store(Error::WritesClosed)) => {
                assert!(closed && had.is_none());
            }
            Err(SpaceError::TooMany(Bound::Listeners)) => {
                assert!(!live.contains_key(at), "one that is live was refused");
                assert!(!takes || closed, "there was room for it");
                self.note("refused");
            }
            Err(SpaceError::Store(_)) if fails => {
                // What only had to be remembered would not have failed. One
                // that is owed word by its row is written as well.
                let owed = had.as_ref().is_some_and(|had| had.row.1 != 0);
                assert!(!live.contains_key(at) || owed, "{said:?}");
                self.note("failed");
            }
            Err(e) => panic!("{e:?}"),
        }
        if said.is_err() {
            assert_eq!(before, after);
            assert_eq!(live, self.live());
        }
    }

    /// Whatever has happened: all who were promised to hear do, no more are
    /// there than can be, and none has too many.
    fn check(&self) {
        let rows = self.rows();
        assert!(rows.len() <= MAX_LISTENERS);
        if self.is_deleted() {
            assert_eq!(self.live().len(), 0);
            return;
        }
        let live = self.live();
        let mut each: BTreeMap<&str, usize> = BTreeMap::new();
        for at in live.keys() {
            *each.entry(&rows[at].who).or_default() += 1;
        }
        assert!(each.values().all(|&n| n <= MAX_LISTENERS_EACH), "{each:?}");
        for (at, &until) in &self.promised {
            let ends = live.get(at).copied();
            assert!(
                until <= self.now || ends.is_some_and(|ends| ends >= until),
                "{at} was promised {until}, it is {}, and it has {ends:?}: {:?}",
                self.now,
                rows.get(at)
            );
        }
    }
}

fn history(seed: u64, steps: usize) -> BTreeMap<&'static str, usize> {
    let w = world(&format!("review33-keys-history-{seed}"));
    let own = uri(ALICE, "own");
    w.create(&own, OPEN, START);
    // More who are on the list, and seldom ask.
    for n in 0..40 {
        w.put_members(&own, &[(&format!("did:web:m{n}.test"), READS)], START);
    }
    let mut h = History {
        w,
        own,
        now: START,
        promised: BTreeMap::new(),
        happened: BTreeMap::new(),
    };
    let mut rng = Rng::new(0x33_0000 + seed);
    let mut state = PowerState::Awake;
    let mut wrote = 0u64;
    for _ in 0..steps {
        // In every other one so little time goes by, and so little else happens,
        // that all the places are taken.
        let crowded = seed % 2 == 1;
        let passes = if crowded { 3_000_000 } else { 4 * MINUTE };
        h.now += rng.below(passes) + 1;
        let closed = state != PowerState::Awake;
        let fails = rng.below(8) == 0;
        match rng.below(100) {
            0..=69 => {
                let at = format!("https://n{}.test/", rng.below(90));
                let who = match rng.below(10) {
                    0 => ALICE.to_owned(),
                    1 | 2 => BOB.to_owned(),
                    3 => CAROL.to_owned(),
                    4 if rng.below(2) == 0 => DAVE.to_owned(),
                    4 => format!("did:web:m{}.test", rng.below(40)),
                    5 | 6 => format!("192.0.2.{}", rng.below(12)),
                    _ => format!("did:web:s{}.test", rng.below(40)),
                };
                let short = !crowded && rng.below(5) == 0;
                let until = h.now + if short { 5 * MINUTE } else { HOUR };
                if fails {
                    h.fail(true);
                }
                h.listen(&at, &who, until, closed, fails);
                if fails {
                    h.fail(false);
                }
            }
            // Something happens in the space, at which those that have lapsed
            // are owed word of that.
            70..=77 if !closed && !h.is_deleted() => {
                wrote += 1;
                h.w.write(&h.w.alice, &h.own, h.now + wrote);
                h.note("wrote");
            }
            // Some are told, and others ask again while that is on its way.
            78..=87 => {
                let owed = h.w.owed();
                let owed: Vec<_> = owed.into_iter().filter(|_| rng.below(3) == 0).collect();
                for one in &owed {
                    let Owed::Listener { endpoint, .. } = one else {
                        continue;
                    };
                    if rng.below(3) == 0 && !h.is_deleted() {
                        let until = h.now + HOUR;
                        h.listen(endpoint, "did:web:s1.test", until, closed, false);
                        h.note("asked while told");
                    }
                }
                for one in owed {
                    let Owed::Listener {
                        endpoint, deleted, ..
                    } = &one
                    else {
                        continue;
                    };
                    let outcome = match rng.below(4) {
                        0 => Outcome::Again,
                        1 => Outcome::Refused,
                        _ => Outcome::Told,
                    };
                    if fails {
                        h.fail(true);
                    }
                    let done = h.w.store.space_outcome(&one, outcome, h.now);
                    if fails {
                        h.fail(false);
                    }
                    // Only then is it gone.
                    if *deleted && !h.rows().contains_key(endpoint) {
                        assert!(done.is_ok() && outcome != Outcome::Again);
                        h.promised.remove(endpoint);
                        h.note("knows it is gone");
                    }
                    h.note(if done.is_ok() { "told" } else { "told in vain" });
                }
            }
            88..=90 if !crowded || rng.below(8) == 0 => {
                let rows = h.rows();
                if let Some((at, seen)) = rows.iter().nth(rng.below(64) as usize) {
                    let hosted = h.w.hosted(&h.own);
                    let store = &h.w.store;
                    store
                        .space_unlisten(&hosted, at, "secret", &seen.who)
                        .unwrap();
                    h.promised.remove(at);
                    h.note("dropped");
                }
            }
            91..=93 if !closed && !h.is_deleted() => {
                let who = if rng.below(2) == 0 { CAROL } else { DAVE };
                if rng.below(3) == 0 {
                    let hosted = h.w.hosted(&h.own);
                    h.w.store
                        .space_members_remove(&hosted, &[did(who)], h.now)
                        .unwrap();
                } else {
                    h.w.put_members(&h.own, &[(who, READS)], h.now);
                }
                h.note("list changed");
            }
            94 | 95 => {
                state = match state {
                    PowerState::Awake => PowerState::WindingDown,
                    _ => PowerState::Awake,
                };
                h.w.power(state);
                h.note("power");
            }
            // The space goes, and comes again.
            96 if !closed && (!crowded || h.is_deleted() || rng.below(10) == 0) => {
                if h.is_deleted() {
                    h.w.create(&h.own.clone(), OPEN, h.now);
                    h.note("made again");
                } else {
                    let hosted = h.w.hosted(&h.own);
                    h.w.store.space_delete(&hosted, h.now).unwrap();
                    h.note("deleted");
                }
            }
            // A stop, by which what was only remembered is lost.
            97 => {
                h.w = h.w.restart();
                let rows = h.rows();
                h.promised.retain(|at, until| {
                    *until = rows.get(at).map_or(0, |seen| seen.row.0 as u64);
                    *until != 0
                });
                h.note("restarted");
            }
            _ => {}
        }
        h.check();
    }
    h.happened
}

/// Random histories of all that. `SEEDS` asks for more of them.
#[test]
fn whoever_was_promised_to_hear_does_whatever_else_happens() {
    let seeds: u64 = std::env::var("SEEDS").map_or(4, |n| n.parse().unwrap());
    let mut happened: BTreeMap<&str, usize> = BTreeMap::new();
    for seed in 0..seeds {
        for (what, times) in history(seed, 1_500) {
            *happened.entry(what).or_default() += times;
        }
    }
    println!("{happened:?}");
    for what in [
        "passed on",
        "gave way",
        "made room",
        "refused",
        "failed",
        "told in vain",
        "asked while told",
        "knows it is gone",
        "made again",
    ] {
        assert!(happened.contains_key(what), "{what} never happened");
    }
}
