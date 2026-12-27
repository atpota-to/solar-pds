//! What waits to be told to those who listen, and what is left of it when
//! there is too much, by steps that are made up.

use super::*;

/// A revision, by its number.
fn rev(n: u64) -> Tid {
    Tid::from_parts(1_790_000_000_000_000 + n, 0).unwrap()
}

/// What a writer did.
fn wrote(did: &str, n: u64) -> News {
    News::Wrote {
        did: did.into(),
        rev: rev(n),
        data: [n as u8; 32],
    }
}

/// The step of a space from one revision to the next.
fn step(n: u64) -> SpaceStep {
    SpaceStep {
        rev: rev(n),
        prev: n.checked_sub(1).filter(|prev| *prev > 0).map(rev),
    }
}

/// One such step, as it waits.
fn update(did: &str, n: u64) -> Update {
    Update {
        news: Arc::new(wrote(did, n)),
        rev: step(n).rev,
        prev: step(n).prev,
    }
}

/// Everything there is in a queue.
fn all(mut queue: Queue) -> Vec<Update> {
    std::iter::from_fn(|| queue.next()).collect()
}

/// Whether someone who has heard everything up to `before` misses nothing by
/// what these say.
fn unbroken(updates: &[Update], before: Option<Tid>) -> bool {
    let mut at = before;
    updates.iter().all(|update| {
        let follows = update.prev == at && Some(update.rev) > at;
        at = Some(update.rev);
        follows
    })
}

/// Whose news they are, and where the space is with each.
fn who(updates: &[Update]) -> Vec<(&str, u64)> {
    let base = rev(0).timestamp_micros();
    let at = |update: &Update| update.rev.timestamp_micros() - base;
    updates.iter().map(|u| (u.news.did(), at(u))).collect()
}

/// What each of these says it follows that whoever has heard those before it,
/// and `before`, has not heard.
fn gaps(told: &[Update], before: Option<Tid>) -> Vec<Tid> {
    let heard = std::iter::once(before).chain(told.iter().map(|one| Some(one.rev)));
    let missing = told
        .iter()
        .zip(heard)
        .filter(|(one, last)| one.prev != *last);
    missing.filter_map(|(one, _)| one.prev).collect()
}

#[test]
fn steps_are_told_in_the_order_they_were_made_in() {
    let mut queue = Queue::default();
    // Two that were made at the same moment may be handed in either way.
    for n in [1, 3, 2, 5, 4, 6] {
        queue.add(update(&format!("did:web:{n}.test"), n));
    }
    let told = all(queue);
    assert!(unbroken(&told, None), "{told:?}");
    assert_eq!(told.len(), 6);
}

#[test]
fn of_two_steps_by_one_writer_the_later_is_told_and_no_gap_is_left() {
    let mut queue = Queue::default();
    for (did, n) in [("ann", 1), ("ben", 2), ("ann", 3), ("cat", 4)] {
        queue.add(update(did, n));
    }
    // What came after the one that is left out follows what came before it.
    let told = all(queue.clone());
    assert_eq!(who(&told), [("ben", 2), ("ann", 3), ("cat", 4)]);
    assert!(unbroken(&told, None), "{told:?}");
    // The same where nothing came between.
    queue.add(update("cat", 5));
    queue.add(update("cat", 6));
    let told = all(queue);
    assert_eq!(who(&told), [("ben", 2), ("ann", 3), ("cat", 6)]);
    assert!(unbroken(&told, None), "{told:?}");
    // One who wrote and was then taken out is told of as taken out.
    let mut queue = Queue::default();
    queue.add(update("ann", 1));
    queue.add(Update {
        news: Arc::new(News::Removed { did: "ann".into() }),
        ..update("ann", 2)
    });
    let told = all(queue);
    assert!(matches!(&*told[0].news, News::Removed { .. }));
    assert_eq!((told.len(), told[0].prev), (1, None));
}

#[test]
fn whoever_wrote_and_how_often_a_listener_misses_nothing_it_is_not_told_of() {
    // Every way there is of six steps by three writers.
    for case in 0..3usize.pow(6) {
        let mut queue = Queue::default();
        let writer = |n: u64| ["ann", "ben", "cat"][case / 3usize.pow(n as u32) % 3];
        for n in 0..6 {
            queue.add(update(writer(n), n + 10));
        }
        let told = all(queue);
        assert!(unbroken(&told, Some(rev(9))), "{case}: {told:?}");
        for did in ["ann", "ben", "cat"] {
            let last = (0..6).filter(|n| writer(*n) == did).max();
            let there: Vec<u64> = who(&told)
                .into_iter()
                .filter(|(who, _)| *who == did)
                .map(|(_, n)| n - 10)
                .collect();
            assert_eq!(there, last.into_iter().collect::<Vec<_>>(), "{case}");
        }
    }
}

/// Two or three who write at the same moment may hand in their steps in any
/// order. Whoever has heard everything before them must not be told of a gap
/// where there is none, since it would then ask for all that it has already.
#[test]
fn review31_in_whatever_order_steps_are_handed_in_no_gap_is_made_up() {
    const ORDERS: [[u64; 3]; 6] = [
        [1, 2, 3],
        [1, 3, 2],
        [2, 1, 3],
        [2, 3, 1],
        [3, 1, 2],
        [3, 2, 1],
    ];
    let mut wrong = Vec::new();
    for case in 0..27 {
        let writer = |n: u64| ["ann", "ben", "cat"][case / 3usize.pow(n as u32 - 1) % 3];
        for order in ORDERS {
            let mut queue = Queue::default();
            for n in order {
                queue.add(update(writer(n), n));
            }
            let told = all(queue);
            if !unbroken(&told, None) || told.last().map(|last| last.rev) != Some(rev(3)) {
                let by = order.map(|n| (writer(n), n));
                wrong.push(format!("{by:?} is told as {:?}", who(&told)));
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:#?}", wrong.len());
}

#[test]
fn a_gap_that_was_there_is_not_closed() {
    // The second was lost before it came here.
    let mut queue = Queue::default();
    queue.add(update("ann", 1));
    queue.add(update("ben", 3));
    queue.add(update("ann", 4));
    let told = all(queue);
    assert_eq!(who(&told), [("ann", 1), ("ben", 3), ("ann", 4)]);
    assert_eq!(told[1].prev, Some(rev(2)));
    // It shows wherever it is, and in whatever order the others came.
    for case in 0..27 {
        let writer = |n: u64| ["ann", "ben", "cat"][case / 3usize.pow(n as u32 - 1) % 3];
        for order in [
            [1, 2, 3],
            [1, 3, 2],
            [2, 1, 3],
            [2, 3, 1],
            [3, 1, 2],
            [3, 2, 1],
        ] {
            let mut queue = Queue::default();
            for n in order.into_iter().filter(|n| *n != 2) {
                queue.add(update(writer(n), n));
            }
            assert_eq!(gaps(&all(queue), None), [rev(2)], "{case} {order:?}");
        }
    }
}

/// Of a great many steps some are lost, and the others come in any order. What
/// is told is what it would be if they had come in the right one: of each run
/// that hangs together what is the last by its writer, and its end.
#[test]
fn every_gap_that_there_is_can_be_seen_and_no_other() {
    let mut luck = 1_u64;
    let mut random = |below: u64| {
        luck = luck.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (luck >> 33) % below
    };
    for case in 0..2_000 {
        let steps = 2 + random(30);
        let writer: Vec<String> = (0..=steps).map(|_| random(5).to_string()).collect();
        let one_in = 2 + random(9);
        let mut here: Vec<u64> = (1..=steps).filter(|_| random(one_in) != 0).collect();
        let is_last = |n: u64, here: &[u64]| {
            let by = |m: &&u64| **m > n && writer[**m as usize] == writer[n as usize];
            !here.iter().any(|m| by(&m)) || !here.contains(&(n + 1))
        };
        let mut wanted: Vec<(u64, u64)> = Vec::new();
        let mut before = 0;
        for n in &here {
            if !here.contains(&(n - 1)) {
                before = n - 1;
            }
            if is_last(*n, &here) {
                wanted.push((*n, before));
                before = *n;
            }
        }
        for at in (1..here.len()).rev() {
            here.swap(at, random(at as u64 + 1) as usize);
        }
        let mut queue = Queue::default();
        for n in &here {
            queue.add(update(&writer[*n as usize], *n));
        }
        let told: Vec<(Tid, Option<Tid>)> =
            all(queue).iter().map(|one| (one.rev, one.prev)).collect();
        let wanted: Vec<(Tid, Option<Tid>)> = wanted
            .iter()
            .map(|(n, before)| (rev(*n), (*before > 0).then(|| rev(*before))))
            .collect();
        assert_eq!(told, wanted, "{case}: {here:?} by {writer:?}");
    }
}

/// One who writes all the time and of whose steps every other is lost does not
/// fill the memory.
#[test]
fn steps_that_cannot_be_put_together_take_no_more_room_than_others() {
    let mut queue = Queue::default();
    for n in 1..=1_000 {
        queue.add(update("ann", 2 * n));
        assert!(queue.0.len() <= MOST_WAITING);
    }
    assert_eq!(all(queue.clone()).last().unwrap().rev, rev(2_000));
    // And one that comes when it is long too late is let go, not a later one.
    queue.add(update("ben", 1));
    let told = all(queue);
    assert_eq!(told.len(), MOST_WAITING);
    assert!(told.iter().all(|one| one.news.did() == "ann"));
}

#[test]
fn what_there_is_no_room_for_leaves_a_gap_that_can_be_seen() {
    let mut queue = Queue::default();
    let writer = |n: u64| format!("did:web:{n}.test");
    for n in 1..=100 {
        queue.add(update(&writer(n), n));
    }
    let told = all(queue);
    assert_eq!(told.len(), MOST_WAITING);
    // Those that are left hang together, and the first says what is missing.
    let first = 100 - MOST_WAITING as u64 + 1;
    assert_eq!(who(&told)[0].1, first);
    assert!(unbroken(&told, Some(rev(first - 1))));
}

#[test]
fn one_space_is_told_of_no_oftener_than_every_two_seconds() {
    let mut updates = Updates::default();
    updates.add("a", wrote("ann", 1), step(1), 1000);
    // One that was quiet is told of at once.
    assert_eq!(updates.due(1000), ["a"]);
    assert_eq!(all(updates.take("a", true, 1000)).len(), 1);
    assert!(updates.next_ms().is_none(), "there is nothing to wait for");
    updates.add("a", wrote("ann", 2), step(2), 1001);
    updates.add("a", wrote("ben", 3), step(3), 1500);
    updates.add("b", wrote("ann", 1), step(1), 1500);
    assert_eq!(updates.due(1500), ["b"]);
    assert_eq!(all(updates.take("b", true, 1500)).len(), 1);
    assert_eq!(updates.next_ms(), Some(1000 + PACE_MS));
    assert!(updates.due(999 + PACE_MS).is_empty());
    assert_eq!(updates.due(1000 + PACE_MS), ["a"]);
    // Those that came meanwhile go together.
    assert_eq!(all(updates.take("a", true, 1000 + PACE_MS)).len(), 2);
}

#[test]
fn a_space_that_nobody_listens_to_leaves_nothing_behind() {
    let mut updates = Updates::default();
    updates.add("a", wrote("ann", 1), step(1), 0);
    updates.take("a", false, 0);
    assert!(updates.0.is_empty());
    // One that was told of is let go once it may be told of again.
    updates.add("a", wrote("ann", 2), step(2), 0);
    updates.take("a", true, 0);
    assert_eq!(updates.0.len(), 1);
    updates.add("b", wrote("ann", 1), step(1), PACE_MS);
    let left: Vec<&str> = updates.0.iter().map(|w| w.space.as_str()).collect();
    assert_eq!(left, ["b"]);
    // And one of a crowd makes room.
    for n in 0..2 * MOST_SPACES {
        updates.add(&format!("{n}"), wrote("ann", 1), step(1), PACE_MS);
    }
    assert_eq!(updates.0.len(), MOST_SPACES);
    let last = format!("{}", 2 * MOST_SPACES - 1);
    assert_eq!(updates.0.last().unwrap().space, last);
    updates.clear();
    assert!(updates.due(u64::MAX).is_empty());
}

/// One who listens.
fn listener(token: &str, expires: u64) -> Listener {
    Listener {
        space: "a".into(),
        endpoint: "https://reader.test".into(),
        token: token.into(),
        expires,
        is_known: true,
    }
}

#[test]
fn a_listener_that_does_not_answer_is_told_nothing_for_a_while() {
    let mut quiet = Quiet::default();
    let one = listener("one", 100);
    assert!(!quiet.has(&one, 0));
    // One miss is not counted against it, but it is counted.
    let mut now = 0;
    quiet.add(&one, None, now);
    assert!(!quiet.has(&one, now));
    for minutes in [1, 2, 4, 8, 16, 32, 60, 60] {
        quiet.add(&one, None, now);
        let until = now + minutes * MINUTE_MS;
        assert!(quiet.has(&one, until - 1), "{minutes}");
        assert!(!quiet.has(&one, until), "{minutes}");
        now = until;
    }
    // Another who is told at the same address is another.
    quiet.add(&one, None, now);
    assert!(!quiet.has(&listener("two", 100), now));
    // One that answers is told everything again, and nothing is left of what
    // was counted.
    quiet.remove(&one);
    assert!(!quiet.has(&one, now));
    quiet.add(&one, None, now);
    assert!(!quiet.has(&one, now), "it begins anew");
    quiet.add(&one, None, now);
    assert!(!quiet.has(&one, now + MINUTE_MS));
    // One that says how long is given that, up to an hour, the first time too.
    let two = listener("two", 100);
    quiet.add(&two, Some(1800), now);
    assert!(quiet.has(&two, now + 30 * MINUTE_MS - 1));
    assert!(!quiet.has(&two, now + 30 * MINUTE_MS));
    quiet.add(&two, Some(u64::MAX), now);
    assert!(!quiet.has(&two, now + HOUR_MS));
}

#[test]
fn a_listener_that_registers_again_is_there_after_all() {
    let mut quiet = Quiet::default();
    let misses_two = |quiet: &mut Quiet, one: &Listener| {
        for _ in 0..2 {
            quiet.add(one, None, 0);
        }
    };
    misses_two(&mut quiet, &listener("one", 100));
    assert!(quiet.has(&listener("one", 100), 1));
    assert!(!quiet.has(&listener("one", 200), 1));
    // That is not forgotten when it is looked at once.
    assert!(!quiet.has(&listener("one", 200), 2));
    misses_two(&mut quiet, &listener("one", 200));
    assert!(quiet.has(&listener("one", 200), 3));
    quiet.clear();
    assert!(!quiet.has(&listener("one", 200), 3));
    for n in 0..5000 {
        quiet.add(&listener(&format!("{n}"), 100), None, n);
    }
    assert_eq!(quiet.0.len(), MOST_QUIET);
}

#[path = "review31_truth_updates.rs"]
mod review31_truth_updates;
