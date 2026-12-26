//! What is done first, what waits and what it waits for, with no store and
//! nobody to tell: what is owed is made up, and so is what comes of it.

use super::super::News;
use super::super::hosts::HOUR_MS;
use super::*;
use crate::space_support::{Person, World, by_members, start};
use solarpds_store::space::SpaceStep;

/// The time at which all of this begins, so that nothing is taken for the
/// beginning of time.
const NOW: u64 = 1_000_000;

/// A revision, by its number.
fn rev(n: u64) -> Tid {
    Tid::from_parts(1_790_000_000_000_000 + n, 0).unwrap()
}

/// The authority of a space, on a server of its own.
fn authority(name: &str) -> String {
    format!("did:web:{name}.test")
}

/// Word of a repo that is owed to the host of a space of `name`'s.
fn owed(repo: i64, name: &str, n: u64, tries: u32) -> Owed {
    Owed::Repo {
        repo,
        space: format!("at:space/{}/com.example.room/a", authority(name)),
        did: "did:web:writer.test".into(),
        rev: rev(n),
        data: [n as u8; 32],
        owed_since: None,
        tries,
    }
}

/// The end of a registration, owed to a listener at `name`.
fn ended(row: i64, name: &str, deleted: bool) -> Owed {
    Owed::Listener {
        row,
        space: "at:space/did:web:own.test/com.example.room/a".into(),
        authority: authority("own"),
        endpoint: format!("https://{name}.test"),
        token: "secret".into(),
        deleted,
        space_rev: Some(rev(1)),
        owed_since: Some(5),
        tries: 0,
    }
}

/// A listener at `name`, of a space.
fn listener(space: &str, name: &str) -> Listener {
    Listener {
        space: space.into(),
        endpoint: format!("https://{name}.test"),
        token: "secret".into(),
        expires: 9,
        is_known: true,
    }
}

/// A step of a space, by a writer of its own.
fn happens(desk: &mut Desk, space: &str, n: u64, now_ms: u64) {
    let news = News::Removed {
        did: format!("did:web:{n}.test"),
    };
    let step = SpaceStep {
        rev: rev(n),
        prev: Some(rev(n - 1)),
    };
    desk.updates.add(space, news, step, now_ms);
}

/// Writers elsewhere, one of each of these names. Only a store can say who
/// they are, so there is one for as long as that takes.
pub(in crate::space::notifier) fn far(names: &[&str]) -> Vec<FarWriter> {
    let ann = Person::new("ann", "home.test");
    let home = start(&World::new(), "home.test", &[&ann]);
    let space = ann.space("a");
    home.keep_space(&ann, &space, &by_members(true, true), &[]);
    let db = rusqlite::Connection::open(&home.path).unwrap();
    let store = home.store();
    let now = 1_790_000_000_000_000;
    for name in names {
        db.execute(
            "INSERT INTO space_writer (space, did, repo_rev, data, space_rev)
             VALUES ((SELECT id FROM space WHERE uri = ?1), ?2, ?3, zeroblob(32), 1)",
            (
                &space,
                authority(name),
                i64::try_from(rev(1).as_u64()).unwrap(),
            ),
        )
        .unwrap();
    }
    let found = store.space_writers_elsewhere(false, None, now, 1000);
    let found = found.unwrap();
    assert_eq!(found.len(), names.len());
    found
}

impl Desk {
    /// A look at a store that has all of this and nothing else.
    fn looks(&mut self, all: &[Owed], now_ms: u64) {
        self.begin_look(3);
        for one in all {
            self.offer(one.clone(), now_ms);
        }
        self.end_look(self.look);
    }

    /// A store that has no more writers elsewhere, nor anybody else to ask.
    fn has_no_more(&mut self, now_ms: u64) {
        while self.wants_writers().is_some() {
            self.writers(Vec::new(), now_ms);
        }
    }

    /// What there is to start on, all at once, by the number it has in the
    /// store.
    fn starts(&mut self) -> Vec<(u64, i64)> {
        std::iter::from_fn(|| {
            let id = self.next()?;
            match self.take(id).unwrap() {
                Task::Owed(Owed::Repo { repo, .. } | Owed::Judge { repo, .. }) => Some((id, repo)),
                Task::Owed(Owed::Listener { row, .. }) => Some((id, -row)),
                Task::Live(..) => Some((id, 1000)),
                Task::Far(_) => Some((id, 2000)),
            }
        })
        .collect()
    }

    /// The same, one after the other: each ends like this before the next.
    fn goes(&mut self, end: End, now_ms: u64) -> Vec<i64> {
        std::iter::from_fn(|| {
            let id = self.next()?;
            let task = self.take(id).unwrap();
            self.done(id, end, 0, now_ms, u16::MAX);
            Some(match task {
                Task::Owed(Owed::Repo { repo, .. } | Owed::Judge { repo, .. }) => repo,
                Task::Owed(Owed::Listener { row, .. }) => -row,
                Task::Live(..) => 1000,
                Task::Far(_) => 2000,
            })
        })
        .collect()
    }
}

/// Only what goes by the store's number.
fn numbers(started: &[(u64, i64)]) -> Vec<i64> {
    started.iter().map(|(_, number)| *number).collect()
}

#[test]
fn one_server_is_told_one_thing_at_a_time_and_others_meanwhile() {
    let mut desk = Desk::default();
    let all = [
        owed(1, "one", 1, 0),
        owed(2, "one", 1, 0),
        owed(3, "two", 1, 0),
        owed(4, "three", 1, 0),
    ];
    desk.looks(&all, NOW);
    // Of three at once one is kept for whoever waits: see below.
    let started = desk.starts();
    assert_eq!(numbers(&started), [1, 3]);
    assert_eq!(desk.going(), 2);
    assert!(!desk.has_work());
    // The next is for the one that has had nothing yet.
    desk.done(started[0].0, End::Answered, 0, NOW, 0);
    assert_eq!(numbers(&desk.starts()), [4]);
    desk.done(started[1].0, End::Answered, 0, NOW, 0);
    assert_eq!(numbers(&desk.starts()), [2]);
    // With little power there is one at a time altogether.
    let mut desk = Desk::default();
    desk.begin_look(1);
    for one in &all {
        desk.offer(one.clone(), NOW);
    }
    desk.end_look(1);
    assert_eq!(numbers(&desk.starts()), [1]);
}

#[test]
fn what_people_wrote_goes_first_then_what_listeners_hear_then_the_asking_and_ends_last() {
    let mut desk = Desk {
        ask: true,
        ..Desk::default()
    };
    desk.begin_asking(5, NOW);
    desk.writers(far(&["one"]), NOW);
    happens(&mut desk, "a", 1, NOW);
    desk.spread("a", &[listener("a", "two")], NOW);
    desk.looks(&[ended(7, "three", true), owed(1, "four", 1, 0)], NOW);
    assert_eq!(desk.goes(End::Answered, NOW), [1, 1000, 2000, -7]);
    assert!(
        desk.turns.is_empty(),
        "nothing is left of whose turn it was"
    );
}

/// Has these servers remembered as slow.
fn are_slow(desk: &mut Desk, names: &[&str]) {
    for name in names {
        desk.note_slow(&authority(name), SLOW_MS);
        desk.note_slow(&format!("https://{name}.test"), SLOW_MS);
    }
}

#[test]
fn no_more_than_one_slow_server_is_told_something_while_a_quick_one_could_be() {
    let mut desk = Desk::default();
    are_slow(&mut desk, &["one", "two"]);
    let all = [
        owed(1, "one", 1, 0),
        owed(2, "two", 1, 0),
        owed(3, "one", 1, 0),
    ];
    desk.looks(&all, NOW);
    let slow = desk.starts();
    assert_eq!(numbers(&slow), [1]);
    assert!(!desk.has_work());
    // What is written meanwhile for a quick one goes at once, each time.
    let mut all = all.to_vec();
    all.push(ended(5, "five", true));
    all.push(owed(4, "four", 1, 0));
    desk.looks(&all, NOW);
    let quick = desk.starts();
    assert_eq!(numbers(&quick), [4]);
    desk.done(quick[0].0, End::Answered, 3, NOW, 0);
    all.pop();
    desk.looks(&all, NOW);
    assert!(!desk.has_work());
    // The slow ones take turns with each other, and with whatever else may
    // take long.
    let mut next = slow;
    let mut told = Vec::new();
    while let Some((id, number)) = next.pop() {
        told.push(number);
        desk.done(id, End::Answered, 2000, NOW, 0);
        next = desk.starts();
        assert!(next.len() <= 1);
    }
    assert_eq!(told, [1, -5, 2, 3]);
    // One that has been quick since is a quick one.
    let mut desk = Desk::default();
    are_slow(&mut desk, &["one", "two"]);
    desk.looks(&[owed(1, "one", 1, 0)], NOW);
    assert_eq!(desk.goes(End::Answered, NOW), [1]);
    desk.looks(&[owed(1, "one", 2, 0), owed(2, "two", 1, 0)], NOW);
    assert_eq!(numbers(&desk.starts()), [1, 2]);
}

/// There is always more of each kind of thing, for servers that are slow and
/// for others.
#[test]
fn however_much_there_is_of_one_kind_every_other_gets_done_too() {
    for slow_ms in [0, 2000] {
        let mut desk = Desk::default();
        are_slow(&mut desk, &["one", "two"]);
        desk.asking = Some(Asking::new(0, NOW));
        let writers = far(&["w1", "w2", "w3"]);
        let mut under_way: Vec<(u64, i64)> = Vec::new();
        let mut done = BTreeMap::new();
        for n in 1..=200u64 {
            let now = NOW + n * 2000;
            happens(&mut desk, "a", n, now);
            desk.spread("a", &[listener("a", "two"), listener("a", "six")], now);
            if desk.wants_writers().is_some() {
                desk.writers(writers.clone(), now);
            }
            let mut all: Vec<Owed> = (0..20).map(|at| owed(at, "one", n, 0)).collect();
            all.extend((20..40).map(|at| owed(at, "five", n, 0)));
            all.extend((1..=100).map(|at| ended(at, &format!("e{at}"), true)));
            desk.looks(&all, now);
            under_way.extend(desk.starts());
            assert!(under_way.len() <= 2);
            if !under_way.is_empty() {
                let (id, number) = under_way.remove(0);
                let kind = match number {
                    0..20 => "slow",
                    20..40 => "quick",
                    1000 => "live",
                    2000 => "far",
                    _ => "end",
                };
                *done.entry(kind).or_insert(0) += 1;
                let took = if kind == "slow" { 2000 } else { slow_ms };
                desk.done(id, End::Answered, took, now, 0);
            }
        }
        assert_eq!(done.len(), 5, "{done:?}");
        assert!(done.values().all(|n| *n >= 10), "{done:?}");
    }
}

#[test]
fn what_people_write_has_room_however_many_ends_there_are_to_tell() {
    let mut desk = Desk::default();
    let mut all: Vec<Owed> = (0..500).map(|n| ended(n, &format!("e{n}"), true)).collect();
    desk.looks(&all, NOW);
    assert_eq!(desk.jobs.len(), MOST_ENDS);
    all.extend((1..=100).map(|n| owed(n, &format!("s{n}"), 1, 0)));
    desk.looks(&all, NOW);
    assert_eq!(desk.jobs.len(), MOST);
    // All of them are told in the end.
    let mut told = 0;
    while !all.is_empty() {
        let round = desk.goes(End::Answered, NOW);
        assert!(!round.is_empty(), "it stops with {} left", all.len());
        told += round.len();
        all.retain(|one| {
            let number = match Key::of(one) {
                Key::Repo(repo) => repo + 10_000,
                Key::Listener(row) => row,
            };
            !round
                .iter()
                .any(|n| number == if *n > 0 { n + 10_000 } else { -n })
        });
        desk.looks(&all, NOW);
    }
    assert_eq!(told, 600);
    // Nor do those who listen keep what people write from being told.
    let mut desk = Desk::default();
    desk.begin_look(3);
    let crowd: Vec<Listener> = (0..1000).map(|n| listener("a", &format!("l{n}"))).collect();
    happens(&mut desk, "a", 1, NOW);
    desk.spread("a", &crowd, NOW);
    assert_eq!(desk.jobs.len(), MOST_LISTENERS);
    assert!(desk.is_news(&owed(1, "one", 1, 0), NOW));
    desk.looks(&[owed(1, "one", 1, 0)], NOW);
    assert_eq!(numbers(&desk.starts())[0], 1);
}

#[test]
fn who_waits_for_a_repo_does_not_wait_for_slow_servers_first() {
    let mut desk = Desk::default();
    let slow = [
        owed(1, "one", 1, 0),
        owed(2, "two", 1, 0),
        owed(3, "three", 1, 0),
    ];
    desk.looks(&slow, NOW);
    assert_eq!(numbers(&desk.starts()), [1, 2]);
    let wait = desk.wait_for(9, 2);
    let mut all = slow.to_vec();
    all.push(owed(9, "nine", 1, 0));
    desk.begin_look(3);
    for one in all {
        desk.offer(one, NOW);
    }
    desk.end_look(2);
    // There is one more at work for it, before what has been here longer.
    let nine = desk.starts();
    assert_eq!(numbers(&nine), [9]);
    assert!(!desk.is_over(wait));
    // It is over as soon as that one is, however it went.
    desk.done(nine[0].0, End::Failed(None), 0, NOW, 0);
    assert!(desk.is_over(wait));
    assert_eq!(desk.going(), 2);
    desk.stops_waiting(wait);
    assert!(desk.waits.is_empty());
}

#[test]
fn who_waits_waits_for_the_try_that_has_what_they_wrote() {
    let mut desk = Desk::default();
    desk.looks(&[owed(1, "one", 1, 0)], NOW);
    let first = desk.starts();
    // They write while the word before theirs is on its way.
    let wait = desk.wait_for(1, 5);
    desk.begin_look(3);
    desk.offer(owed(1, "one", 2, 0), NOW);
    desk.end_look(5);
    desk.done(first[0].0, End::Answered, 0, NOW, 0);
    assert!(!desk.is_over(wait), "what they wrote has not been told");
    assert!(desk.wants_look(NOW), "nobody would tell it");
    // Nor is it over because something else is.
    desk.end_waits();
    assert!(!desk.is_over(wait));
    desk.begin_look(3);
    desk.offer(owed(1, "one", 2, 0), NOW);
    desk.end_look(5);
    let second = desk.starts();
    assert_eq!(numbers(&second), [1]);
    desk.done(second[0].0, End::Answered, 0, NOW, 0);
    assert!(desk.is_over(wait));
    // If the word on its way has turned out to be theirs, once is enough.
    desk.looks(&[owed(1, "one", 3, 0)], NOW);
    let third = desk.starts();
    let wait = desk.wait_for(1, 100);
    desk.begin_look(3);
    desk.offer(owed(1, "one", 4, 0), NOW);
    desk.end_look(100);
    assert!(!desk.renew(third[0].0, &owed(1, "one", 4, 0)));
    desk.done(third[0].0, End::Answered, 0, NOW, 0);
    assert!(desk.is_over(wait));
    assert!(!desk.wants_look(NOW));
}

#[test]
fn a_look_that_began_before_the_poke_says_nothing_to_who_waits() {
    let mut desk = Desk::default();
    desk.begin_look(3);
    let wait = desk.wait_for(1, 5);
    desk.end_look(4);
    assert!(!desk.is_over(wait));
    desk.begin_look(3);
    desk.end_look(5);
    assert!(desk.is_over(wait), "there is nothing to wait for");
}

#[test]
fn who_waits_for_a_server_that_is_left_alone_is_let_go_at_once() {
    let mut desk = Desk::default();
    desk.looks(&[owed(1, "one", 1, 0)], NOW);
    assert_eq!(desk.goes(End::Failed(None), NOW), [1]);
    let wait = desk.wait_for(2, 7);
    desk.begin_look(3);
    desk.offer(owed(1, "one", 1, 1), NOW);
    desk.offer(owed(2, "one", 1, 0), NOW);
    desk.end_look(7);
    assert!(!desk.has_work());
    assert!(desk.is_over(wait));
    // The same if that is found out while theirs is in line.
    desk.begin_anew();
    let wait = desk.wait_for(2, 8);
    desk.begin_look(1);
    desk.offer(owed(2, "one", 1, 0), NOW);
    desk.offer(owed(1, "one", 1, 1), NOW);
    desk.end_look(8);
    assert_eq!(desk.goes(End::Failed(None), NOW), [2]);
    assert!(desk.is_over(wait));
    // And if everything stops.
    let wait = desk.wait_for(3, 9);
    desk.stop();
    assert!(desk.is_over(wait));
}

#[test]
fn a_server_that_is_down_is_tried_once_when_its_wait_is_over_and_then_told_the_rest() {
    let mut desk = Desk::default();
    let all: Vec<Owed> = (1..=5).map(|n| owed(n, "one", 1, 0)).collect();
    desk.looks(&all, NOW);
    assert_eq!(desk.goes(End::Failed(None), NOW), [1]);
    // A poke does not make it any sooner. Something newer is tried within
    // seconds, once.
    let mut all = all;
    desk.looks(&all, NOW + 1);
    assert!(!desk.has_work());
    assert_eq!(desk.next_ms(), Some(NOW + MINUTE_MS));
    all[2] = owed(3, "one", 2, 0);
    desk.looks(&all, NOW + 1);
    assert!(!desk.has_work());
    let soon = NOW + 2000;
    assert_eq!(desk.next_ms(), Some(soon));
    desk.looks(&all, soon);
    assert_eq!(desk.goes(End::Failed(None), soon), [3]);
    all[2] = owed(3, "one", 2, 1);
    desk.looks(&all, soon);
    assert!(!desk.has_work());
    let due = desk.next_ms().unwrap();
    assert_eq!(due, soon + MINUTE_MS);
    assert!(!desk.wants_look(due - 1));
    assert!(desk.wants_look(due));
    all[0] = owed(1, "one", 1, 1);
    desk.looks(&all, due);
    // One goes ahead, and that is another than the last time.
    let probe = desk.starts();
    assert_eq!(numbers(&probe), [2]);
    desk.done(probe[0].0, End::Failed(None), 0, due, u16::MAX);
    assert!(!desk.has_work());
    assert_eq!(desk.next_ms(), Some(due + 2 * MINUTE_MS));
    all[1] = owed(2, "one", 1, 1);
    let due = due + 2 * MINUTE_MS;
    desk.looks(&all, due);
    assert_eq!(desk.goes(End::Answered, due), [4, 5, 1, 2, 3]);
    assert_eq!(desk.next_ms(), None);
}

/// Failures at one server until it is left alone for an hour. Gives when the
/// last was.
fn down_for_long(desk: &mut Desk, all: &[Owed]) -> u64 {
    let mut now = NOW;
    for _ in 0..7 {
        desk.looks(all, now);
        assert_eq!(desk.goes(End::Failed(None), now).len(), 1);
        now = desk.next_ms().unwrap();
    }
    now - HOUR_MS
}

#[test]
fn what_is_written_while_a_server_is_down_waits_for_a_minute_and_not_for_an_hour() {
    let mut desk = Desk::default();
    let mut all = vec![owed(1, "one", 1, 0), owed(2, "one", 1, 0)];
    let last = down_for_long(&mut desk, &all);
    // Someone writes, and it is not forgotten when to try that.
    all[1] = owed(2, "one", 2, 3);
    let soon = last + MINUTE_MS;
    desk.looks(&all, last + 1);
    assert!(!desk.has_work());
    assert_eq!(desk.next_ms(), Some(soon));
    desk.looks(&all, soon);
    assert_eq!(desk.goes(End::Failed(None), soon), [2]);
    // The same is not tried like that again, and what it was is no newer than
    // itself.
    desk.looks(&all, soon + MINUTE_MS);
    assert!(!desk.has_work());
    assert_eq!(desk.next_ms(), Some(last + HOUR_MS));
    // The next is. The server is back, and so everything goes at once.
    all.push(owed(3, "one", 3, 0));
    desk.looks(&all, soon + MINUTE_MS);
    assert_eq!(desk.goes(End::Answered, soon + MINUTE_MS), [3]);
    assert!(desk.wants_look(soon + MINUTE_MS));
    desk.looks(&all[..2], soon + MINUTE_MS);
    assert_eq!(desk.goes(End::Answered, soon + MINUTE_MS), [1, 2]);
}

#[test]
fn whoever_writes_on_to_a_server_that_is_down_has_it_asked_once_a_minute_at_most() {
    let mut desk = Desk::default();
    let mut all = vec![owed(1, "one", 1, 0), owed(2, "one", 1, 0)];
    let last = down_for_long(&mut desk, &all);
    // One writes ten times a minute, and the other does not.
    let mut asked = [0, 0];
    for tenth in 1..=600 {
        let now = last + tenth * MINUTE_MS / 10;
        all[1] = owed(2, "one", 1 + tenth, 3);
        desk.looks(&all, now);
        for repo in desk.goes(End::Failed(None), now) {
            asked[repo as usize - 1] += 1;
        }
    }
    // Neither does that keep what the other wrote from being tried in its
    // turn.
    assert!((58..=60).contains(&asked[1]), "{asked:?}");
    assert_eq!(asked[0], 1);
}

/// From the moment it goes down on.
#[test]
fn a_server_that_goes_down_while_people_write_is_tried_twice_and_then_once_a_minute() {
    let mut desk = Desk::default();
    let mut tried = Vec::new();
    for ten in 0..6 * 60 {
        let now = NOW + ten * 10_000;
        desk.looks(&[owed(1, "one", 1 + ten, 3)], now);
        if !desk.goes(End::Failed(None), now).is_empty() {
            tried.push(ten * 10);
        }
    }
    assert_eq!(tried[..4], [0, 10, 70, 130], "in seconds");
    let gaps = tried[1..].windows(2).map(|two| two[1] - two[0]);
    assert_eq!(gaps.min(), Some(60));
}

#[test]
fn what_cannot_be_taken_now_waits_by_itself_and_longer_each_time() {
    let mut desk = Desk::default();
    let bad = owed(1, "one", 1, 0);
    let all = [bad.clone(), owed(2, "one", 1, 0), owed(3, "one", 1, 0)];
    desk.looks(&all, NOW);
    let id = desk.next().unwrap();
    desk.done(id, End::NotNow(None), 0, NOW, u16::MAX);
    // The server is there, and is told everything else, now and later.
    assert_eq!(desk.goes(End::Answered, NOW), [2, 3]);
    let mut now = NOW;
    let mut waits = Vec::new();
    for _ in 0..9 {
        desk.looks(&[bad.clone(), owed(2, "one", 2, 0)], now);
        assert_eq!(desk.goes(End::Answered, now), [2], "only the other");
        let next = desk.next_ms().unwrap();
        waits.push((next - now) / MINUTE_MS);
        now = next;
        desk.looks(std::slice::from_ref(&bad), now);
        assert_eq!(desk.goes(End::NotNow(None), now), [1]);
    }
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
    // A newer revision of the same is told at once, and its own wait begins
    // from the beginning.
    let newer = [owed(1, "one", 2, 0)];
    assert!(desk.is_news(&newer[0], now));
    desk.looks(&newer, now);
    assert_eq!(desk.goes(End::NotNow(None), now), [1]);
    assert_eq!(desk.next_ms(), Some(now + MINUTE_MS));
    desk.looks(&newer, now + 1);
    assert!(!desk.has_work());
    // One that says how long is given that long, and no longer than others.
    let later = now + MINUTE_MS;
    desk.looks(&newer, later);
    assert_eq!(desk.goes(End::NotNow(Some(600)), later), [1]);
    assert_eq!(desk.next_ms(), Some(later + 10 * MINUTE_MS));
    // Once it has been taken nothing of that is left.
    desk.looks(&newer, later + 10 * MINUTE_MS);
    assert_eq!(desk.goes(End::Answered, later + 10 * MINUTE_MS), [1]);
    assert!(desk.held.is_empty());
}

#[test]
fn a_refusal_is_not_forgotten_for_an_answer_that_was_none() {
    let mut desk = Desk::default();
    let one = [owed(1, "one", 1, 0)];
    desk.looks(&one, NOW);
    assert_eq!(desk.goes(End::Refused, NOW), [1]);
    desk.looks(&one, NOW + MINUTE_MS);
    let later = NOW + MINUTE_MS;
    assert_eq!(desk.goes(End::NotNow(None), later), [1]);
    desk.looks(&one, later + MINUTE_MS);
    let id = desk.next().unwrap();
    assert!(desk.renew(id, &one[0]), "the next no is the last");
}

#[test]
fn what_there_has_been_too_much_of_waits_as_long_as_was_asked_whatever_is_written() {
    let mut desk = Desk::default();
    let all = |n: u64| [owed(1, "one", n, 0), owed(2, "one", n, 0)];
    desk.looks(&all(1), NOW);
    let id = desk.next().unwrap();
    desk.done(id, End::TooMuch(Some(600)), 0, NOW, u16::MAX);
    assert_eq!(desk.goes(End::Answered, NOW), [2]);
    let asked = NOW + 10 * MINUTE_MS;
    desk.looks(&all(2), asked - 1);
    assert_eq!(desk.goes(End::Answered, asked - 1), [2], "only the other");
    assert_eq!(desk.next_ms(), Some(asked));
    desk.looks(&all(2)[..1], asked);
    assert_eq!(desk.goes(End::TooMuch(None), asked), [1]);
    // Nobody said how long, so only the same waits.
    desk.looks(&all(2)[..1], asked);
    assert!(!desk.has_work());
    desk.looks(&all(3)[..1], asked);
    assert!(desk.has_work());
}

#[test]
fn when_more_waits_by_itself_than_can_be_remembered_its_server_waits() {
    let mut desk = Desk::default();
    let crowd = |n: i64| -> Vec<Owed> { (0..n).map(|n| owed(n, "one", 1, 0)).collect() };
    let most = MOST_HELD as i64;
    let mut all = crowd(most + 100);
    let mut told = 0;
    let mut tells = |desk: &mut Desk, all: &[Owed], now: u64| {
        let before = told;
        loop {
            desk.looks(all, now);
            let round = desk.goes(End::NotNow(None), now).len();
            told += round;
            if round == 0 {
                return told - before;
            }
        }
    };
    // Each is told once, up to the first there is no room to remember.
    assert_eq!(tells(&mut desk, &all, NOW), MOST_HELD + 1);
    assert_eq!(desk.held.len(), MOST_HELD);
    assert_eq!(tells(&mut desk, &all, NOW + 1), 0);
    // Who is owed nothing any more takes up no room.
    all.drain(..200);
    assert_eq!(tells(&mut desk, &all, NOW + 1), 0);
    assert_eq!(desk.held.len(), MOST_HELD - 200);
    desk.hosts.begin_anew();
    assert_eq!(tells(&mut desk, &all, NOW + 1), 100);
}

#[test]
fn a_server_that_says_when_to_come_back_is_not_asked_before_that() {
    let mut desk = Desk::default();
    desk.looks(&[owed(1, "one", 1, 0), owed(2, "two", 1, 0)], NOW);
    let started = desk.starts();
    desk.done(started[0].0, End::Failed(Some(1200)), 0, NOW, u16::MAX);
    desk.done(started[1].0, End::Failed(None), 0, NOW, u16::MAX);
    assert_eq!(desk.next_ms(), Some(NOW + MINUTE_MS));
    let due = NOW + 1_200_000;
    let all = [owed(1, "one", 1, 1)];
    desk.looks(&all, due - 1);
    assert!(!desk.has_work());
    assert_eq!(desk.next_ms(), Some(due));
    desk.looks(&all, due);
    assert!(desk.has_work());
}

#[test]
fn the_wait_of_an_account_is_the_wait_of_its_server_once_that_is_known() {
    let mut desk = Desk::default();
    let all = [
        owed(1, "one", 1, 0),
        owed(2, "two", 1, 0),
        owed(3, "one", 1, 0),
    ];
    desk.looks(&all, NOW);
    let started = desk.starts();
    assert_eq!(numbers(&started), [1, 2]);
    let (one, two) = (started[0].0, started[1].0);
    // Both turn out to be at the same server: the second goes back.
    assert_eq!(desk.claim(one, "https://both.test", NOW), None);
    assert_eq!(
        desk.claim(two, "https://both.test", NOW),
        Some(End::Returned)
    );
    desk.done(two, End::Returned, 0, NOW, 0);
    assert_eq!(desk.going(), 1);
    assert!(!desk.has_work(), "that server is being told something");
    desk.done(one, End::Failed(None), 0, NOW, u16::MAX);
    assert!(!desk.has_work(), "and now it is left alone");
    desk.looks(&all, NOW);
    assert!(!desk.has_work());
    // One that is found out to be there only now is not told anything either.
    desk.looks(&[owed(4, "three", 1, 0)], NOW);
    let third = desk.starts();
    let end = desk.claim(third[0].0, "https://both.test", NOW).unwrap();
    assert_eq!(end, End::Alone);
    desk.done(third[0].0, end, 0, NOW, 0);
    assert_eq!(desk.next_ms(), Some(NOW + MINUTE_MS));
    // When it is over it is over for all three, one after the other.
    let mut all = all.to_vec();
    all.push(owed(4, "three", 1, 0));
    desk.looks(&all, NOW + MINUTE_MS);
    assert_eq!(numbers(&desk.starts()).len(), 1);
}

#[test]
fn an_account_whose_server_is_not_known_waits_by_itself() {
    let mut desk = Desk::default();
    let all = [
        owed(1, "one", 1, 0),
        owed(2, "one", 1, 0),
        owed(3, "two", 1, 0),
    ];
    desk.looks(&all, NOW);
    let started = desk.starts();
    desk.done(started[0].0, End::Nowhere, 0, NOW, u16::MAX);
    desk.done(started[1].0, End::Answered, 0, NOW, 0);
    assert!(!desk.has_work(), "the other of that account waits too");
    assert_eq!(desk.next_ms(), Some(NOW + MINUTE_MS));
    // Once it is known again its wait is over.
    desk.looks(&all[..2], NOW + MINUTE_MS);
    let probe = desk.starts();
    assert_eq!(
        desk.claim(probe[0].0, "https://one.test", NOW + MINUTE_MS),
        None
    );
    desk.done(probe[0].0, End::Answered, 0, NOW + MINUTE_MS, 0);
    assert_eq!(desk.goes(End::Answered, NOW + MINUTE_MS), [2]);
    // One that has left its server is not taken to be there.
    desk.may_have_moved(&authority("one"));
    desk.looks(&all[..1], NOW + MINUTE_MS);
    assert_eq!(desk.jobs[0].place, authority("one"));
}

#[test]
fn a_refusal_counts_the_second_time_and_only_for_the_same_revision() {
    let mut desk = Desk::default();
    let refused = |desk: &mut Desk, all: &[Owed], now: u64| {
        desk.looks(all, now);
        let id = desk.next()?;
        let Some(Task::Owed(owed)) = desk.take(id) else {
            panic!("there is something else");
        };
        let refused = desk.renew(id, &owed);
        desk.done(id, End::Refused, 0, now, 0);
        Some(refused)
    };
    let first = [owed(1, "one", 1, 0)];
    assert_eq!(refused(&mut desk, &first, NOW), Some(false));
    assert_eq!(refused(&mut desk, &first, NOW + 1), None, "it is too soon");
    assert_eq!(desk.next_ms(), Some(NOW + MINUTE_MS));
    // The server is there, and is told other things.
    let other = [owed(1, "one", 1, 0), owed(2, "one", 1, 0)];
    desk.looks(&other, NOW + 1);
    assert_eq!(desk.goes(End::Answered, NOW + 1), [2]);
    let later = NOW + MINUTE_MS;
    assert_eq!(refused(&mut desk, &first, later), Some(true));
    let newer = [owed(1, "one", 2, 0)];
    assert_eq!(refused(&mut desk, &newer, later), Some(false));
    // Whoever finds out at the last moment that it is another asks again.
    desk.looks(&newer, later + MINUTE_MS);
    let id = desk.next().unwrap();
    assert!(desk.renew(id, &newer[0]));
    assert!(!desk.renew(id, &owed(1, "one", 3, 0)));
}

#[test]
fn what_is_held_until_something_changes_keeps_no_timer() {
    let mut desk = Desk::default();
    let first = [owed(1, "one", 1, 0)];
    desk.looks(&first, NOW);
    assert_eq!(desk.goes(End::Held(None), NOW), [1]);
    desk.looks(&first, NOW + 1000 * MINUTE_MS);
    assert!(!desk.has_work());
    assert_eq!(desk.next_ms(), None);
    assert!(!desk.is_news(&first[0], NOW));
    // The next write is told, and so is this one after the next start.
    let newer = owed(1, "one", 2, 0);
    assert!(desk.is_news(&newer, NOW));
    desk.looks(&[newer], NOW);
    assert_eq!(desk.goes(End::Answered, NOW), [1]);
    desk.looks(&first, NOW);
    desk.goes(End::Held(None), NOW);
    desk.begin_anew();
    desk.looks(&first, NOW);
    assert!(desk.has_work());
    // What is held until some time is tried again then.
    let later = End::Held(Some(NOW + 7));
    assert_eq!(desk.goes(later, NOW), [1]);
    assert_eq!(desk.next_ms(), Some(NOW + 7));
    // Of what a listener is owed the end of the space is another thing than
    // the end of its registration.
    desk.looks(&[ended(1, "two", false)], NOW);
    assert_eq!(desk.goes(End::Held(None), NOW), [-1]);
    desk.looks(&[ended(1, "two", false)], NOW);
    assert!(!desk.has_work());
    desk.looks(&[ended(1, "two", true)], NOW);
    assert!(desk.has_work());
}

#[test]
fn only_what_could_be_told_now_and_is_not_here_yet_is_news() {
    let mut desk = Desk::default();
    let one = owed(1, "one", 1, 0);
    assert!(desk.is_news(&one, NOW));
    desk.looks(std::slice::from_ref(&one), NOW);
    assert!(!desk.is_news(&one, NOW), "it is in line");
    assert!(desk.is_news(&owed(1, "one", 2, 0), NOW));
    let started = desk.starts();
    assert!(!desk.is_news(&one, NOW), "it is on its way");
    desk.done(started[0].0, End::Failed(None), 0, NOW, u16::MAX);
    assert!(!desk.is_news(&one, NOW), "its server is down");
    let newer = owed(1, "one", 2, 0);
    assert!(
        desk.is_news(&newer, NOW),
        "its time is before the next look"
    );
    desk.looks(std::slice::from_ref(&newer), NOW);
    assert!(!desk.is_news(&newer, NOW), "it is looked at in time");
    assert!(desk.is_news(&one, NOW + MINUTE_MS));
    assert!(desk.is_news(&owed(1, "two", 1, 0), NOW));
    // Nor is what there is no room for.
    let many: Vec<Owed> = (10..60).map(|n| owed(n, "three", 1, 0)).collect();
    desk.looks(&many, NOW);
    assert!(!desk.is_news(&many[40], NOW));
}

#[test]
fn a_crowd_for_one_server_leaves_room_for_the_others_and_is_told_in_the_end() {
    let mut desk = Desk::default();
    let mut all: Vec<Owed> = (0..5000).map(|n| owed(n, "one", 1, 0)).collect();
    all.push(owed(9999, "two", 1, 0));
    desk.looks(&all, NOW);
    assert_eq!(desk.jobs.len(), MOST_AT_PLACE + 1);
    let mut told = Vec::new();
    while !all.is_empty() {
        let round = desk.goes(End::Answered, NOW);
        assert!(!round.is_empty(), "it stops with {} left", all.len());
        all.retain(|one| !round.iter().any(|n| Key::Repo(*n) == Key::of(one)));
        told.extend(round);
        assert_eq!(desk.wants_look(NOW), !all.is_empty());
        desk.looks(&all, NOW);
    }
    assert_eq!(told.len(), 5001);
    // As many servers with as much for each are no more than there is room
    // for.
    let all: Vec<Owed> = (0..2000)
        .map(|n| owed(n, &format!("s{}", n % 100), 1, 0))
        .collect();
    desk.looks(&all, NOW);
    assert_eq!(desk.jobs.len(), MOST);
    // What somebody waits for has its place all the same.
    desk.wait_for(1999, 1);
    desk.looks(&all, NOW);
    assert_eq!(desk.jobs.len(), MOST + 1);
    assert_eq!(numbers(&desk.starts())[0], 1999);
    // A server that fails makes room for others.
    let first = desk.jobs[0].id;
    desk.looks(&all, NOW);
    desk.done(first, End::Failed(None), 0, NOW, 0);
    assert!(desk.wants_look(NOW));
}

#[test]
fn every_repo_owed_to_a_server_that_is_down_is_tried_in_turn() {
    let mut desk = Desk::default();
    let mut all: Vec<Owed> = (0..60).map(|n| owed(n, "one", 1, 0)).collect();
    let mut now = NOW;
    let mut tried: Vec<i64> = Vec::new();
    for _ in 0..60 {
        desk.looks(&all, now);
        let next = desk.goes(End::Failed(None), now);
        assert_eq!(next.len(), 1);
        tried.extend(&next);
        all[next[0] as usize] = owed(next[0], "one", 1, 1);
        now = desk.next_ms().unwrap();
    }
    tried.sort_unstable();
    assert_eq!(tried, (0..60).collect::<Vec<i64>>());
}

#[test]
fn what_the_store_has_no_more_is_not_told() {
    let mut desk = Desk::default();
    let all = [
        owed(1, "one", 1, 0),
        owed(2, "one", 1, 0),
        owed(3, "one", 1, 0),
    ];
    desk.looks(&all, NOW);
    let first = desk.starts();
    desk.looks(&all[2..], NOW);
    // The one on its way is let finish.
    assert_eq!(desk.going(), 1);
    desk.done(first[0].0, End::Answered, 0, NOW, 0);
    assert_eq!(desk.goes(End::Answered, NOW), [3]);
}

#[test]
fn what_listeners_hear_goes_by_turns_and_the_slow_come_last() {
    let mut desk = Desk::default();
    desk.begin_look(3);
    happens(&mut desk, "a", 1, NOW);
    happens(&mut desk, "a", 2, NOW);
    let all = [listener("a", "slow"), listener("a", "quick")];
    desk.spread("a", &all, NOW);
    let hear = |desk: &mut Desk, took: &dyn Fn(&str) -> u64| {
        std::iter::from_fn(|| {
            let id = desk.next()?;
            let Some(Task::Live(listener, update)) = desk.take(id) else {
                panic!("there is something else");
            };
            let at = listener.endpoint;
            desk.done(id, End::Answered, took(&at), NOW, 0);
            let n = update.rev.timestamp_micros() - rev(0).timestamp_micros();
            Some((at.trim_start_matches("https://").to_owned(), n))
        })
        .map(|(at, n)| (at.trim_end_matches(".test").to_owned(), n))
        .collect::<Vec<_>>()
    };
    let took = |at: &str| if at.contains("slow") { 4000 } else { 3 };
    let told = |all: &[(&str, u64)]| -> Vec<(String, u64)> {
        all.iter().map(|(at, n)| ((*at).into(), *n)).collect()
    };
    let first = hear(&mut desk, &took);
    assert_eq!(
        first,
        told(&[("slow", 1), ("quick", 1), ("quick", 2), ("slow", 2)])
    );
    // From then on it is known which is which.
    let later = NOW + 10_000;
    happens(&mut desk, "a", 3, later);
    desk.spread("a", &all, later);
    assert_eq!(hear(&mut desk, &took), told(&[("quick", 3), ("slow", 3)]));
}

/// Whoever may read a space can have it told to as many servers as there are
/// places, each of which takes as long as it may, whatever it did before.
#[test]
fn nobody_who_is_known_waits_for_what_strangers_hear() {
    let stranger = |n: usize| Listener {
        is_known: false,
        ..listener("a", &format!("stranger{n}"))
    };
    let mut all: Vec<Listener> = (0..50).map(stranger).collect();
    all.push(listener("a", "quick"));
    all.push(listener("a", "slow"));
    let hears = |desk: &mut Desk| {
        let id = desk.next()?;
        match desk.take(id) {
            Some(Task::Live(listener, _)) => {
                let name = listener.endpoint.trim_start_matches("https://");
                Some((id, name.trim_end_matches(".test").to_owned()))
            }
            Some(Task::Far(_)) => Some((id, "far".into())),
            _ => panic!("there is something else"),
        }
    };
    let is_strangers = |name: &str| name.starts_with("stranger");
    let mut desk = Desk::default();
    desk.begin_look(3);
    desk.note_slow("https://slow.test", 4000);
    for n in 1..=20 {
        let now = NOW + n * 10_000;
        happens(&mut desk, "a", n, now);
        desk.spread("a", &all, now);
        // One of those is told at a time, though all were quick until now, and
        // the one who is known and quick beside it.
        let (mut first, mut second) = (hears(&mut desk).unwrap(), hears(&mut desk).unwrap());
        assert_eq!(hears(&mut desk), None);
        if n > 1 {
            // Whoever was told last time is still at it.
            assert_eq!(first.1, "quick", "{n}");
        }
        if second.1 == "quick" {
            std::mem::swap(&mut first, &mut second);
        }
        desk.done(first.0, End::Answered, 3, now, 0);
        // The one who is known and slow has a turn after one of them at most.
        let mut before = 0;
        while second.1 != "slow" {
            assert!(is_strangers(&second.1), "{}", second.1);
            before += 1;
            desk.done(second.0, End::Answered, 3, now, 0);
            second = hears(&mut desk).unwrap();
            assert_eq!(hears(&mut desk), None, "one of them at a time");
        }
        assert!(before <= 1, "{before}");
        desk.done(second.0, End::Answered, 4000, now, 0);
    }

    // With one at a time altogether they come after everybody who is known, and
    // after the writers elsewhere, whom it is asked where their repos are.
    let mut desk = Desk::default();
    desk.begin_look(1);
    happens(&mut desk, "a", 1, NOW);
    desk.spread("a", &all[48..], NOW);
    desk.ask = true;
    desk.begin_asking(5, NOW);
    desk.writers(far(&["w"]), NOW);
    let mut told = Vec::new();
    while let Some((id, name)) = hears(&mut desk) {
        desk.done(id, End::Answered, 0, NOW, 0);
        told.push(name);
    }
    assert_eq!(told, ["quick", "slow", "far", "stranger48", "stranger49"]);

    // One whose registration has passed to somebody who is known hears what
    // waits for it as they do.
    happens(&mut desk, "a", 2, NOW + 10_000);
    desk.spread("a", &all[..2], NOW + 10_000);
    all[1].is_known = true;
    happens(&mut desk, "a", 3, NOW + 20_000);
    desk.spread("a", &all[..2], NOW + 20_000);
    assert_eq!(hears(&mut desk).unwrap().1, "stranger1");
}

#[test]
fn a_listener_that_does_not_answer_misses_what_happens_and_others_do_not() {
    let mut desk = Desk::default();
    desk.begin_look(3);
    let all = [listener("a", "one"), listener("a", "two")];
    for n in [1, 2] {
        happens(&mut desk, "a", n, NOW);
    }
    desk.spread("a", &all, NOW);
    let started = desk.starts();
    assert_eq!(started.len(), 2);
    desk.done(started[0].0, End::Failed(None), 0, NOW, u16::MAX);
    desk.done(started[1].0, End::Unheard(None), 0, NOW, 0);
    // Neither is told the second. No timer is kept: it is not owed.
    assert!(!desk.has_work());
    assert_eq!(desk.next_ms(), None);
    let next = |desk: &mut Desk, n: u64, now: u64| {
        happens(desk, "a", n, now);
        desk.spread("a", &all, now);
        let heard: Vec<String> = std::iter::from_fn(|| {
            let id = desk.next()?;
            let Some(Task::Live(listener, _)) = desk.take(id) else {
                panic!("there is something else");
            };
            desk.done(id, End::Answered, 0, now, 0);
            Some(listener.endpoint)
        })
        .collect();
        heard
    };
    // The one that answered is told of what comes next, and the one whose
    // server is down is as soon as that is given another try.
    assert_eq!(next(&mut desk, 3, NOW + 1), ["https://two.test"]);
    let both = ["https://one.test", "https://two.test"];
    assert_eq!(next(&mut desk, 4, NOW + 2000), both);
    // A server that said that it could not hear just then is not taken for
    // one that is down: what is owed to it goes at once.
    happens(&mut desk, "a", 5, NOW + 20 * MINUTE_MS);
    desk.spread("a", &all, NOW + 20 * MINUTE_MS);
    let started = desk.starts();
    desk.done(started[1].0, End::Unheard(None), 0, NOW, 0);
    desk.looks(&[ended(1, "two", true)], NOW + 20 * MINUTE_MS);
    assert_eq!(numbers(&desk.starts()), [-1]);
}

/// Two who listen at one address, which is one server that is down.
#[test]
fn a_listeners_server_that_is_down_is_tried_no_oftener_for_every_one_who_listens_there() {
    let mut desk = Desk::default();
    desk.begin_look(3);
    let all: Vec<Listener> = (0..20)
        .map(|n| Listener {
            token: format!("{n}"),
            ..listener("a", "one")
        })
        .collect();
    let mut tried = Vec::new();
    for n in 1..=10 * 60 {
        let now = NOW + n * 6000;
        happens(&mut desk, "a", n, now);
        desk.spread("a", &all, now);
        let failed = desk.goes(End::Failed(None), now).len();
        assert!(failed <= 1);
        if failed == 1 {
            tried.push(n * 6);
        }
    }
    assert_eq!(tried[..4], [6, 12, 72, 132], "in seconds");
    assert!(tried[1..].windows(2).all(|two| two[1] - two[0] >= 60));
    // One who listens alone is tried less and less often.
    let mut desk = Desk::default();
    desk.begin_look(3);
    let mut tried = Vec::new();
    for n in 1..=5 * 60 {
        let now = NOW + n * MINUTE_MS;
        happens(&mut desk, "a", n, now);
        desk.spread("a", &all[..1], now);
        if !desk.goes(End::Failed(None), now).is_empty() {
            tried.push(n);
        }
    }
    assert_eq!(tried, [1, 2, 3, 5, 9, 17, 33, 65, 125, 185, 245]);
}

#[test]
fn a_crowd_of_listeners_takes_no_more_room_than_there_is() {
    let mut desk = Desk::default();
    desk.begin_look(3);
    let all: Vec<Listener> = (0..1000).map(|n| listener("a", &format!("l{n}"))).collect();
    happens(&mut desk, "a", 1, NOW);
    desk.spread("a", &all, NOW);
    assert_eq!(desk.jobs.len(), MOST_LISTENERS);
    // Those who are in line hear more at once and not twice.
    for n in 2..200 {
        happens(&mut desk, "a", n, NOW + n * 2000);
        desk.spread("a", &all[..10], NOW + n * 2000);
    }
    assert_eq!(desk.jobs.len(), MOST_LISTENERS);
    // Those who are there for strangers leave room for the others.
    let mut desk = Desk::default();
    desk.begin_look(3);
    let crowd = |is_known: bool| -> Vec<Listener> {
        let crowd = all.iter().cloned();
        crowd.map(|one| Listener { is_known, ..one }).collect()
    };
    happens(&mut desk, "a", 1, NOW);
    desk.spread("a", &crowd(false), NOW);
    assert_eq!(desk.jobs.len(), MOST_STRANGERS);
    happens(&mut desk, "a", 2, NOW + 2000);
    desk.spread("a", &crowd(true)[MOST_STRANGERS..], NOW + 2000);
    assert_eq!(desk.jobs.len(), MOST_LISTENERS);
    // None of whom there is no room for has taken the place of another.
    let strangers = desk.jobs.iter().filter(|job| job.what.is_strangers());
    assert_eq!(strangers.count(), MOST_STRANGERS);
}

#[test]
fn writers_elsewhere_are_asked_one_at_a_time_page_by_page() {
    let mut desk = Desk::default();
    desk.begin_look(3);
    assert!(desk.wants_writers().is_none(), "nobody has asked for it");
    desk.begin_asking(5, NOW);
    assert!(desk.wants_writers().is_none());
    desk.ask = true;
    desk.begin_asking(5, NOW);
    // First whoever is on a list, of whom there is nobody.
    for first in [More::Members(None), More::Unheard] {
        assert_eq!(desk.wants_writers(), Some(first));
        desk.writers(Vec::new(), NOW);
    }
    assert_eq!(desk.wants_writers(), Some(More::Writers(None)));
    let all = far(&["a", "b", "c", "d"]);
    // One of them is on a server that is down.
    for _ in 0..2 {
        desk.hosts.failed(&authority("b"), None, NOW, 0);
    }
    desk.writers(all[..3].to_vec(), NOW);
    assert!(desk.wants_writers().is_none());
    let mut asked = Vec::new();
    for _ in 0..2 {
        let started = desk.starts();
        assert_eq!(started.len(), 1);
        let Some(Task::Far(writer)) = desk.take(started[0].0) else {
            panic!("there is something else");
        };
        asked.push(writer.did);
        assert!(desk.wants_writers().is_none());
        desk.done(started[0].0, End::Answered, 0, NOW, 0);
    }
    assert_eq!(asked, [authority("a"), authority("c")]);
    // Then comes the next page, from after the last of this one.
    assert!(desk.wants_look(NOW));
    assert_eq!(desk.wants_writers(), Some(More::Writers(Some(&all[2]))));
    desk.writers(all[3..].to_vec(), NOW);
    let started = desk.starts();
    desk.done(started[0].0, End::Failed(None), 0, NOW, 0);
    assert_eq!(desk.wants_writers(), Some(More::Writers(Some(&all[3]))));
    desk.has_no_more(NOW);
    assert!(desk.wants_writers().is_none());
    // The two who were not there are to be asked again, and nobody else.
    let later = NOW + MINUTE_MS;
    desk.begin_look(3);
    desk.begin_asking(6, NOW);
    assert_eq!(desk.next_ms(), Some(later));
    assert!(!desk.has_work() && desk.wants_look(later));
    desk.begin_look(3);
    desk.begin_asking(6, later);
    for name in ["b", "d"] {
        assert!(desk.wants_writers().is_none());
        let started = desk.starts();
        let Some(Task::Far(writer)) = desk.take(started[0].0) else {
            panic!("there is something else");
        };
        assert_eq!((writer.did, started.len()), (authority(name), 1));
        desk.done(started[0].0, End::Answered, 0, later, 0);
    }
    assert!(desk.asking.is_none() && desk.jobs.is_empty());
    assert_eq!(desk.next_ms(), None, "nobody is to be asked again");
}

/// All of them are on one server, and one connection to it is cut, by a question
/// or by something else. It is waited for a moment, and then it goes on where it
/// was: whoever was missed before is not asked before their time for it, and
/// nobody else is missed. If it fails once more it is taken to be down.
#[test]
fn after_one_failure_the_next_writer_is_waited_for_and_not_missed() {
    let at = "https://all.test";
    let ask = |desk: &mut Desk, now: u64, name: &str, end: End| {
        let id = desk.next().unwrap();
        let Some(Task::Far(writer)) = desk.take(id) else {
            panic!("there is something else");
        };
        assert_eq!(writer.did, authority(name));
        let claimed = desk.claim(id, at, now);
        desk.done(id, claimed.unwrap_or(end), 0, now, 0);
        claimed
    };
    let goes_on = |desk: &mut Desk, now: u64| {
        desk.begin_look(3);
        desk.begin_asking(5, now);
    };
    let begins = || {
        let mut desk = Desk {
            ask: true,
            ..Desk::default()
        };
        goes_on(&mut desk, NOW);
        desk.writers(far(&["a", "b", "c", "d"]), NOW);
        desk
    };
    let soon = NOW + 2_000;
    let mut desk = begins();
    assert_eq!(ask(&mut desk, NOW, "a", End::Failed(None)), None);
    // It is not known yet that the next is there too.
    assert_eq!(ask(&mut desk, NOW, "b", End::Answered), Some(End::Alone));
    assert!(!desk.has_work() && desk.wants_writers().is_none());
    assert_eq!(desk.next_ms(), Some(soon));
    goes_on(&mut desk, soon - 1);
    assert!(!desk.has_work());
    goes_on(&mut desk, soon);
    desk.hosts.is_at(&authority("c"), at);
    assert_eq!(ask(&mut desk, soon, "b", End::Answered), None);
    // Word for somebody there fails, while the next is in line.
    desk.hosts.is_at(&authority("one"), at);
    desk.offer(owed(1, "one", 1, 0), soon);
    let id = desk.next().unwrap();
    assert!(matches!(desk.take(id), Some(Task::Owed(_))));
    desk.done(id, End::Failed(None), 0, soon, 0);
    assert!(!desk.has_work());
    goes_on(&mut desk, soon + 2_000);
    // It is down after all.
    assert_eq!(ask(&mut desk, soon + 2_000, "c", End::Failed(None)), None);
    assert_eq!(
        ask(&mut desk, soon + 2_000, "d", End::Answered),
        Some(End::Alone)
    );
    desk.has_no_more(soon + 2_000);
    let later = soon + 2_000 + MINUTE_MS;
    assert_eq!(desk.asking.as_ref().unwrap().again_ms(), Some(later));
    goes_on(&mut desk, later);
    for name in ["a", "c", "d"] {
        assert_eq!(ask(&mut desk, later, name, End::Answered), None);
    }
    assert!(desk.asking.is_none() && desk.jobs.is_empty());
    // One that wants to be left alone for longer is not waited for.
    let mut desk = begins();
    assert_eq!(ask(&mut desk, NOW, "a", End::Failed(Some(600))), None);
    for name in ["b", "c", "d"] {
        assert_eq!(ask(&mut desk, NOW, name, End::Answered), Some(End::Alone));
    }
    desk.has_no_more(NOW);
    assert_eq!(desk.next_ms(), Some(NOW + MINUTE_MS));
}

/// Whoever is to be asked at a server that turns out to be left alone, or that
/// something else fails at meanwhile, is asked once that is over.
#[test]
fn a_writer_whose_server_is_left_alone_is_asked_later_and_wakes_nobody_for_it() {
    let at = "https://both.test";
    let begins = |desk: &mut Desk| {
        desk.begin_look(3);
        desk.ask = true;
        desk.begin_asking(5, NOW);
        desk.writers(far(&["a"]), NOW);
    };
    // It is found out when he is looked up.
    let mut desk = Desk::default();
    desk.hosts.failed(at, Some(600), NOW, 0);
    begins(&mut desk);
    let id = desk.next().unwrap();
    assert_eq!(desk.claim(id, at, NOW), Some(End::Alone));
    desk.done(id, End::Alone, 0, NOW, 0);
    desk.has_no_more(NOW);
    assert_eq!(desk.next_ms(), Some(NOW + MINUTE_MS));
    // By then it still is, and he is not forgotten for that.
    let mut now = NOW;
    while !desk.has_work() {
        now = desk.next_ms().unwrap();
        desk.begin_look(3);
        desk.begin_asking(5, now);
    }
    assert_eq!(now, NOW + 15 * MINUTE_MS);
    // Word of a repo that is for the same server fails while he is in line.
    let mut desk = Desk::default();
    desk.hosts.is_at(&authority("a"), at);
    desk.hosts.is_at(&authority("one"), at);
    begins(&mut desk);
    desk.offer(owed(1, "one", 1, 0), NOW);
    let id = desk.next().unwrap();
    assert!(matches!(desk.take(id), Some(Task::Owed(_))));
    desk.done(id, End::Failed(None), 0, NOW, u16::MAX);
    assert!(desk.jobs.is_empty());
    desk.has_no_more(NOW);
    desk.begin_look(3);
    desk.begin_asking(5, NOW + MINUTE_MS);
    assert_eq!(numbers(&desk.starts()), [2000]);
}

#[test]
fn nobody_is_asked_twice_within_an_hour_and_what_was_cut_short_is_made_up_for() {
    const HOUR: u64 = 3_600_000_000;
    let mut desk = Desk::default();
    let begins = |desk: &mut Desk, now: u64| {
        desk.begin_look(3);
        desk.begin_asking(now, NOW);
        let begins = desk.wants_writers().is_some();
        if begins {
            desk.has_no_more(NOW);
        }
        begins
    };
    let start = 10 * HOUR;
    desk.begin_anew();
    assert!(begins(&mut desk, start));
    assert!(
        !begins(&mut desk, start + 2 * HOUR),
        "it has not slept since"
    );
    // There was nobody to ask, so that was not one of the times that count.
    assert_eq!(desk.asked_micros, None);
    // A nap: they are not asked, but once the hour is over they are.
    desk.begin_anew();
    desk.asked_micros = Some(start);
    assert!(!begins(&mut desk, start + HOUR - 5_000_001));
    assert_eq!(desk.next_ms(), Some(NOW + 5_001));
    assert!(begins(&mut desk, start + HOUR));
    assert_eq!(desk.next_ms(), None);
    // A clock that was put back says nothing.
    desk.begin_anew();
    assert!(begins(&mut desk, start - 1));
    // One that is cut short is begun again.
    desk.begin_anew();
    desk.begin_look(3);
    desk.begin_asking(start + 5 * HOUR, NOW);
    desk.writers(far(&["a", "b"]), NOW);
    let started = desk.starts();
    desk.stop();
    desk.done(started[0].0, End::Answered, 0, NOW, 0);
    assert!(!desk.has_work());
    assert_eq!(desk.next_ms(), None);
    assert!(!begins(&mut desk, start + 6 * HOUR - 1));
    assert!(begins(&mut desk, start + 6 * HOUR));
}

#[test]
fn when_everything_stops_nothing_is_begun_and_nothing_keeps_it() {
    let mut desk = Desk::default();
    desk.looks(
        &[
            owed(1, "one", 1, 0),
            owed(2, "one", 1, 0),
            owed(3, "two", 1, 0),
        ],
        NOW,
    );
    happens(&mut desk, "a", 1, NOW);
    let started = desk.starts();
    desk.stop();
    assert!(!desk.has_work());
    assert_eq!(desk.next_ms(), None);
    assert!(!desk.wants_look(u64::MAX));
    assert_eq!(desk.going(), 2, "those on their way are let finish");
    for (id, _) in started {
        desk.done(id, End::Failed(None), 0, NOW, 0);
    }
    assert_eq!(desk.going(), 0);
    assert_eq!(desk.next_ms(), None);
    assert!(!desk.wants_look(u64::MAX));
    assert!(desk.jobs.is_empty());
    assert!(desk.updates.due(u64::MAX).is_empty());
}

#[test]
fn what_went_wrong_on_this_side_is_not_held_against_the_server() {
    let mut desk = Desk::default();
    let all = [owed(1, "one", 1, 0), owed(2, "one", 1, 0)];
    desk.looks(&all, NOW);
    let first = desk.starts();
    desk.done(first[0].0, End::Ours, 0, NOW, 0);
    assert_eq!(desk.goes(End::Answered, NOW), [2]);
    assert_eq!(desk.next_ms(), Some(NOW + MINUTE_MS));
    // A thing that is another by now is looked up again.
    desk.looks(&all[1..], NOW);
    let second = desk.starts();
    desk.done(second[0].0, End::Changed, 0, NOW, 0);
    assert!(desk.wants_look(NOW));
    // And of a job that nobody knows any more nothing comes.
    desk.done(12345, End::Answered, 0, NOW, 0);
    assert!(desk.claim(12345, "https://one.test", NOW).is_none());
    assert!(desk.take(12345).is_none());
}

#[path = "review31_truth_desk.rs"]
mod review31_truth_desk;
