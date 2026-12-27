//! Fourth review, of the mend 1314376: for how long two people who are known in a
//! space can keep a third from having a turn, while strangers have all that
//! strangers may. The same as `tests/review34_doors_many_networks.rs`, with the
//! time given and not waited for.
//!
//! From three networks each they can for as long as they go on, and no longer:
//! `docs/spaces.md`, "what is bounded", says so. It takes the two and the
//! strangers, and with either alone nobody is kept from anything. What they had at
//! all their networks could be counted against the turns that strangers may not
//! have. But then one app whose address hangs would cost its person those turns at
//! every other app of theirs, and that one app and a crowd of strangers would be
//! enough.

use super::*;
use std::net::Ipv4Addr;

/// Somebody who asks at once again whenever a turn of theirs is over, with
/// servers that never answer, from each of their networks for as long as they
/// may there.
struct Busy<'t> {
    /// Who they are, by the networks they ask from.
    from: Vec<Asker>,
    /// The turn they have, and when it is over.
    has: Option<(Turn<'t>, u64)>,
}

/// How long the other server is waited for: `PATIENCE` in `space/sync.rs`.
const HANGS: u64 = 10;

/// Somebody at these networks, by the name of a person if they are known.
fn busy<'t>(known: Option<u64>, networks: std::ops::Range<u8>) -> Busy<'t> {
    let asker = |n| Asker {
        from: Some(Ipv4Addr::new(198, 18, n, 0).into()),
        signed_in: false,
        known,
        app: None,
    };
    Busy {
        from: networks.map(asker).collect(),
        has: None,
    }
}

/// Strangers who have all that strangers may, from twelve networks.
fn crowd<'t>() -> Vec<Busy<'t>> {
    (0..4).map(|n| busy(None, n * 3..n * 3 + 3)).collect()
}

/// In how many seconds of each five minutes `next`, who has asked for nothing yet,
/// could have a turn, while all of these do what they can until so many seconds
/// are over.
///
/// `next` is somebody who is known, or another app of one of them.
fn free_for<'t>(next: Asker, mut all: Vec<Busy<'t>>, turns: &'t Turns, over: u64) -> [usize; 3] {
    let mut free = [0; 3];
    for second in 0..900u64 {
        for one in &mut all {
            if let Some((mut turn, _)) = one.has.take_if(|(_, over)| *over <= second) {
                turn.began -= Duration::from_secs(HANGS);
            }
            if one.has.is_some() || second >= over {
                continue;
            }
            for asker in &one.from {
                if !hold(&turns.state).has_room(*asker) {
                    continue;
                }
                if let Ok(turn) = turns.take(*asker, second * 1000) {
                    one.has = Some((turn, second + HANGS));
                    break;
                }
            }
        }
        let has_room = hold(&turns.state).has_room(next);
        free[usize::try_from(second / 300).unwrap()] += usize::from(has_room);
    }
    free
}

/// Somebody who is known, with one app, that asks from a network of its own.
fn somebody(known: u64) -> Asker {
    busy(Some(known), 200..201).from[0]
}

/// The same for a third who is known, beside two others who are, with so many
/// networks each, and a crowd of strangers if there is one.
fn free_for_a_third(networks: u8, strangers: bool, over: u64) -> [usize; 3] {
    let turns = Turns::within(FOR_SPACES);
    let mut all = if strangers { crowd() } else { Vec::new() };
    all.push(busy(Some(1), 100..100 + networks));
    all.push(busy(Some(2), 100..100 + networks));
    free_for(somebody(3), all, &turns, over)
}

/// Two are kept back from strangers. Two people who are known can have both, and
/// then a third who is known is told to come again. It is over with the turn that
/// each has when they stop, and nothing of it is held against the third.
#[test]
fn two_who_are_known_at_several_networks_keep_a_third_out_only_while_they_go_on() {
    let free = free_for_a_third(3, true, 600);
    assert_eq!(free[..2], [0, 0], "docs/spaces.md says that they can");
    assert!(free[2] >= 290, "{free:?}");
}

/// Each of the two at one network, as whoever has one app that hangs, or at two.
#[test]
fn two_who_are_known_at_fewer_networks_leave_a_third_a_part_of_every_five_minutes() {
    for (networks, least) in [(1, 180), (2, 60)] {
        let free = free_for_a_third(networks, true, 900);
        let all = free.iter().all(|&seconds| seconds >= least);
        assert!(all, "at {networks}: {free:?}");
    }
}

/// Without a crowd of strangers the two keep nobody out, from however many
/// networks they ask.
#[test]
fn two_who_are_known_keep_nobody_out_by_themselves() {
    assert_eq!(free_for_a_third(50, false, 900), [300; 3]);
}

/// Nor do strangers and one who is known.
#[test]
fn strangers_and_one_who_is_known_at_many_networks_leave_the_next_a_turn_at_any_time() {
    let turns = Turns::within(FOR_SPACES);
    let mut all = crowd();
    all.push(busy(Some(1), 100..150));
    assert_eq!(free_for(somebody(2), all, &turns, 900), [300; 3]);
}

/// Of two apps of one person the one whose address hangs keeps the other out for
/// about two minutes in five, and no longer when strangers have all that is theirs.
#[test]
fn an_app_that_hangs_leaves_the_persons_next_one_most_of_every_five_minutes_in_a_crowd() {
    let turns = Turns::within(FOR_SPACES);
    let mut all = crowd();
    all.push(busy(Some(1), 100..101));
    let free = free_for(somebody(1), all, &turns, 900);
    assert!(free.iter().all(|&seconds| seconds >= 180), "{free:?}");
}
